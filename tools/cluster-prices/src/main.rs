//! T-10: the owner-ruled cluster prices, as `sudo(DdcClustersGov::update_cluster_protocol(cluster, params))` where
//! params are the LIVE `DdcClusters::ClustersGovParams(cluster)` with ONLY the seven `cost_per_*` fields replaced
//! (the call replaces the whole struct). Never signs or submits.
//!
//! - `encode --prices <json>` refuses unless the prices file names exactly the seven cost fields and the new params
//!   differ from the live ones in exactly those fields.
//! - `readback --before --after` checks the field-by-field diff is exactly the seven fields, each equals the
//!   ruling, and the `after` block holds a `DdcClusters::ClusterProtocolParamsSet` for the cluster.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use blake2::digest::consts::U32;
use blake2::{Blake2b, Digest};
use clap::Parser;
use serde::Serialize;
use subxt::dynamic::{self, Value};
use subxt::ext::scale_value::{Composite, ValueDef};
use subxt::utils::H256;
use subxt::{OnlineClient, PolkadotConfig};

type Client = OnlineClient<PolkadotConfig>;

const COSTS: [&str; 7] = [
	"cost_per_mb_stored",
	"cost_per_mb_streamed",
	"cost_per_put_request",
	"cost_per_get_request",
	"cost_per_gpu_unit",
	"cost_per_cpu_unit",
	"cost_per_ram_unit",
];

#[derive(Parser)]
enum Cmd {
	Encode {
		#[arg(long)]
		rpc: String,
		#[arg(long)]
		cluster_id: String,
		/// JSON object: each of the seven cost fields → its owner-ruled value (planck-scale integer, as a string).
		#[arg(long)]
		prices: PathBuf,
		/// NEGATIVE CONTROL: also change this field (name=integer); the diff check must refuse it.
		#[arg(long)]
		also_change: Option<String>,
		#[arg(long)]
		out: PathBuf,
	},
	Readback {
		#[arg(long)]
		rpc: String,
		#[arg(long)]
		cluster_id: String,
		#[arg(long)]
		prices: PathBuf,
		#[arg(long)]
		before: H256,
		#[arg(long)]
		after: H256,
		#[arg(long)]
		out: PathBuf,
	},
}

fn hex0x(b: &[u8]) -> String {
	format!("0x{}", hex::encode(b))
}

fn cluster_id(s: &str) -> Result<[u8; 20]> {
	hex::decode(s.trim_start_matches("0x"))?
		.try_into()
		.map_err(|_| anyhow!("cluster id {s} is not 20 bytes"))
}

/// The ruling: exactly the seven cost fields, each an unsigned integer.
fn read_prices(p: &PathBuf) -> Result<BTreeMap<String, u128>> {
	let raw: BTreeMap<String, String> = serde_json::from_slice(
		&std::fs::read(p).with_context(|| format!("read {}", p.display()))?,
	)?;
	let keys: Vec<&str> = raw.keys().map(String::as_str).collect();
	let mut want = COSTS.to_vec();
	want.sort();
	if keys != want {
		bail!("the prices file must name exactly the seven cost fields, it names {keys:?}");
	}
	raw.into_iter()
		.map(|(k, v)| Ok((k, v.parse::<u128>().with_context(|| format!("{v} is not an integer"))?)))
		.collect()
}

async fn live_params(api: &Client, at: H256, cid: [u8; 20]) -> Result<Value> {
	let addr = dynamic::storage("DdcClusters", "ClustersGovParams", vec![Value::from_bytes(cid)]);
	Ok(api
		.storage()
		.at(at)
		.fetch(&addr)
		.await?
		.ok_or_else(|| anyhow!("no ClustersGovParams for cluster {}", hex0x(&cid)))?
		.to_value()?
		.map_context(|_| ()))
}

fn named(v: &Value) -> Result<Vec<(String, Value)>> {
	match &v.value {
		ValueDef::Composite(Composite::Named(fs)) => Ok(fs.clone()),
		_ => bail!("params are not a named struct"),
	}
}

fn diff(a: &Value, b: &Value) -> Result<Vec<String>> {
	let (fa, fb) = (named(a)?, named(b)?);
	if fa.iter().map(|(n, _)| n).ne(fb.iter().map(|(n, _)| n)) {
		bail!("the two params structs have different fields");
	}
	Ok(fa
		.iter()
		.zip(fb.iter())
		.filter(|((_, x), (_, y))| x != y)
		.map(|((n, _), _)| n.clone())
		.collect())
}

fn with(v: &Value, set: &BTreeMap<String, u128>) -> Result<Value> {
	let mut fs = named(v)?;
	for (k, val) in set {
		let slot = fs.iter_mut().find(|(n, _)| n == k).ok_or_else(|| anyhow!("no field {k}"))?;
		slot.1 = Value::u128(*val);
	}
	Ok(Value::named_composite(fs))
}

fn expected_diff(prices: &BTreeMap<String, u128>, live: &Value) -> Result<Vec<String>> {
	// A ruled value equal to the live one leaves that field unchanged; the diff names only real changes.
	let fs = named(live)?;
	Ok(fs
		.iter()
		.filter(|(n, v)| prices.get(n).is_some_and(|p| v.as_u128() != Some(*p)))
		.map(|(n, _)| n.clone())
		.collect())
}

#[derive(Serialize)]
struct Encoded {
	description: String,
	signer: &'static str,
	call_data: String,
	call_hash: String,
	predicted_diff: Vec<String>,
	live_params_at: String,
}

#[derive(Serialize)]
struct Check {
	what: String,
	ok: bool,
	detail: String,
}

#[tokio::main]
async fn main() -> Result<()> {
	match Cmd::parse() {
		Cmd::Encode { rpc, cluster_id: c, prices, also_change, out } => {
			let api = Client::from_url(&rpc).await?;
			let cid = cluster_id(&c)?;
			let prices = read_prices(&prices)?;
			let at = api.backend().latest_finalized_block_ref().await?.hash();
			let live = live_params(&api, at, cid).await?;
			let mut set = prices.clone();
			if let Some(extra) = also_change {
				let (k, v) = extra
					.split_once('=')
					.ok_or_else(|| anyhow!("--also-change takes name=integer"))?;
				set.insert(k.into(), v.parse()?);
			}
			let new = with(&live, &set)?;
			let changed = diff(&live, &new)?;
			let want = expected_diff(&prices, &live)?;
			if changed != want {
				bail!("refusing: the new params change {changed:?}, the ruling changes {want:?}");
			}
			let call = Value::unnamed_variant(
				"DdcClustersGov",
				[Value::named_variant(
					"update_cluster_protocol",
					[("cluster_id", Value::from_bytes(cid)), ("cluster_protocol_params", new)],
				)],
			);
			let data = api.tx().call_data(&dynamic::tx("Sudo", "sudo", vec![("call", call)]))?;
			let hash: [u8; 32] = Blake2b::<U32>::digest(&data).into();
			let e = Encoded {
				description: format!("set the seven cost fields of cluster {}", hex0x(&cid)),
				signer: "sudo key",
				call_hash: hex0x(&hash),
				call_data: hex0x(&data),
				predicted_diff: changed,
				live_params_at: format!("{at:?}"),
			};
			eprintln!("{}; diff {:?}; hash {}", e.description, e.predicted_diff, e.call_hash);
			std::fs::write(&out, serde_json::to_vec_pretty(&e)?)?;
		},
		Cmd::Readback { rpc, cluster_id: c, prices, before, after, out } => {
			let api = Client::from_url(&rpc).await?;
			let cid = cluster_id(&c)?;
			let prices = read_prices(&prices)?;
			let (b, a) =
				(live_params(&api, before, cid).await?, live_params(&api, after, cid).await?);
			let changed = diff(&b, &a)?;
			let want = expected_diff(&prices, &b)?;
			let mut checks = vec![Check {
				what: "the diff is exactly the ruled cost fields".into(),
				ok: changed == want,
				detail: format!("{changed:?}"),
			}];
			for (k, v) in &prices {
				let got =
					named(&a)?.into_iter().find(|(n, _)| n == k).and_then(|(_, x)| x.as_u128());
				checks.push(Check {
					what: format!("{k} equals the ruling"),
					ok: got == Some(*v),
					detail: format!("{got:?} vs {v}"),
				});
			}
			let mut set_event = false;
			for ev in api.blocks().at(after).await?.events().await?.iter() {
				let ev = ev?;
				if ev.pallet_name() == "DdcClusters"
					&& ev.variant_name() == "ClusterProtocolParamsSet"
					&& ev.field_bytes() == cid
				{
					set_event = true;
				}
			}
			checks.push(Check {
				what: "ClusterProtocolParamsSet for the cluster in the block".into(),
				ok: set_event,
				detail: String::new(),
			});
			for x in &checks {
				eprintln!("{} {}: {}", if x.ok { "OK  " } else { "FAIL" }, x.what, x.detail);
			}
			std::fs::write(&out, serde_json::to_vec_pretty(&checks)?)?;
			if !checks.iter().all(|c| c.ok) {
				bail!("read-back has failures");
			}
		},
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn params(costs: u128, bond: u128) -> Value {
		let mut fs: Vec<(String, Value)> = vec![("storage_bond_size".into(), Value::u128(bond))];
		fs.extend(COSTS.iter().map(|c| (c.to_string(), Value::u128(costs))));
		fs.push((
			"customer_deposit_contract".into(),
			Value::unnamed_composite((0..32).map(|_| Value::u128(0))),
		));
		Value::named_composite(fs)
	}

	#[test]
	fn setting_the_seven_costs_changes_exactly_those_fields() {
		let live = params(0, 100);
		let prices: BTreeMap<String, u128> = COSTS.iter().map(|c| (c.to_string(), 7)).collect();
		let new = with(&live, &prices).unwrap();
		let mut d = diff(&live, &new).unwrap();
		d.sort();
		let mut want: Vec<String> = COSTS.iter().map(|c| c.to_string()).collect();
		want.sort();
		assert_eq!(d, want);
		assert_eq!(expected_diff(&prices, &live).unwrap().len(), 7);
	}

	#[test]
	fn an_eighth_field_shows_in_the_diff() {
		let live = params(0, 100);
		let mut set: BTreeMap<String, u128> = COSTS.iter().map(|c| (c.to_string(), 7)).collect();
		set.insert("storage_bond_size".into(), 5);
		assert_eq!(diff(&live, &with(&live, &set).unwrap()).unwrap().len(), 8);
	}

	#[test]
	fn a_prices_file_must_name_exactly_the_seven_fields() {
		let dir = std::env::temp_dir().join(format!("prices-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		let six: BTreeMap<&str, &str> = COSTS[..6].iter().map(|c| (*c, "1")).collect();
		let p = dir.join("six.json");
		std::fs::write(&p, serde_json::to_vec(&six).unwrap()).unwrap();
		assert!(read_prices(&p).is_err());
		let seven: BTreeMap<&str, &str> = COSTS.iter().map(|c| (*c, "1")).collect();
		std::fs::write(&p, serde_json::to_vec(&seven).unwrap()).unwrap();
		assert_eq!(read_prices(&p).unwrap().len(), 7);
		std::fs::remove_dir_all(&dir).unwrap();
	}
}
