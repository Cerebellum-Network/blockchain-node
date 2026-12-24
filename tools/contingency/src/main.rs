//! T-8: the finality contingencies, encoded for a given metadata (old and new), each decoded back through the same
//! metadata so the bytes can be checked, plus the GRANDPA set-id read-back. Never signs or submits.
//!
//! - C2a: sudo(utility.force_batch([sudo_as(controller(s), Staking::chill()) for s in S_dead,
//!   Staking::force_new_era()])) — the shape T-2 (dead-voters) emits.
//! - C2b: sudo(Grandpa::note_stalled(delay, best_finalized_block_number)).

use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use blake2::digest::consts::U32;
use blake2::{Blake2b, Digest};
use clap::Parser;
use parity_scale_codec::Decode;
use serde::Serialize;
use serde_json::{json, Value as J};
use subxt::client::RuntimeVersion;
use subxt::dynamic::{self, Value};
use subxt::ext::scale_value::{self, Composite, Primitive, ValueDef};
use subxt::utils::H256;
use subxt::{Metadata, OfflineClient, OnlineClient, PolkadotConfig};

const DEFAULT_DELAY: u32 = 100;

#[derive(Parser)]
enum Cmd {
	/// Encode C2a and C2b against each metadata given (files of `state_getMetadata` hex, or `--rpc` for live).
	Encode {
		/// Metadata files, each labelled `label=path` (e.g. old=mainnet-73158.hex new=hw.hex).
		#[arg(long = "metadata", num_args = 1)]
		metadata: Vec<String>,
		/// Live metadata from this node, labelled `live`.
		#[arg(long)]
		rpc: Option<String>,
		/// S_dead stashes (hex), e.g. from dead-voters' report.json `s_dead`.
		#[arg(long = "stash", num_args = 1)]
		stashes: Vec<H256>,
		/// Their controllers, in the same order; default the stash itself.
		#[arg(long = "controller", num_args = 1)]
		controllers: Vec<H256>,
		#[arg(long)]
		best_finalized: u32,
		#[arg(long, default_value_t = DEFAULT_DELAY)]
		delay: u32,
		#[arg(long)]
		out: PathBuf,
	},
	/// GRANDPA's current set id, and whether a stall or a pending change is recorded.
	SetId {
		#[arg(long)]
		rpc: String,
	},
}

fn hex0x(b: &[u8]) -> String {
	format!("0x{}", hex::encode(b))
}

fn call(pallet: &str, name: &str, fields: Vec<(&str, Value)>) -> Value {
	Value::unnamed_variant(pallet, [Value::named_variant(name, fields)])
}

fn to_json(v: &scale_value::Value<u32>) -> J {
	match &v.value {
		ValueDef::Composite(Composite::Named(fs)) => {
			J::Object(fs.iter().map(|(k, v)| (k.clone(), to_json(v))).collect())
		},
		ValueDef::Composite(Composite::Unnamed(vs)) => {
			if !vs.is_empty()
				&& vs
					.iter()
					.all(|x| matches!(x.value, ValueDef::Primitive(Primitive::U128(n)) if n < 256))
				&& vs.len() == 32
			{
				J::String(hex0x(
					&vs.iter().map(|x| x.as_u128().unwrap_or(0) as u8).collect::<Vec<_>>(),
				))
			} else {
				J::Array(vs.iter().map(to_json).collect())
			}
		},
		ValueDef::Variant(var) => {
			let inner = match &var.values {
				Composite::Named(fs) => {
					J::Object(fs.iter().map(|(k, v)| (k.clone(), to_json(v))).collect())
				},
				Composite::Unnamed(vs) if vs.len() == 1 => to_json(&vs[0]),
				Composite::Unnamed(vs) => J::Array(vs.iter().map(to_json).collect()),
			};
			json!({ var.name.clone(): inner })
		},
		ValueDef::Primitive(Primitive::U128(n)) => J::String(n.to_string()),
		ValueDef::Primitive(p) => J::String(format!("{p:?}")),
		ValueDef::BitSequence(b) => J::String(format!("{b:?}")),
	}
}

fn offline(md: Metadata) -> OfflineClient<PolkadotConfig> {
	// Call data does not depend on the genesis hash or the versions; they are placeholders.
	OfflineClient::new(H256::zero(), RuntimeVersion { spec_version: 0, transaction_version: 0 }, md)
}

#[derive(Serialize)]
struct Encoded {
	metadata: String,
	call: String,
	call_data: String,
	call_hash: String,
	/// The bytes decoded back as this metadata's RuntimeCall.
	decoded: J,
}

fn encode_one(
	label: &str,
	md: &Metadata,
	name: &str,
	p: &subxt::tx::DynamicPayload,
) -> Result<Encoded> {
	let client = offline(md.clone());
	let data = client.tx().call_data(p)?;
	let ty = md.outer_enums().call_enum_ty();
	let mut input = &data[..];
	let v = scale_value::scale::decode_as_type(&mut input, ty, md.types())
		.map_err(|e| anyhow!("decode back: {e}"))?;
	if !input.is_empty() {
		bail!("{name} under {label}: {} bytes left after decoding back", input.len());
	}
	let hash: [u8; 32] = Blake2b::<U32>::digest(&data).into();
	Ok(Encoded {
		metadata: label.into(),
		call: name.into(),
		call_hash: hex0x(&hash),
		call_data: hex0x(&data),
		decoded: to_json(&v),
	})
}

fn c2a(stashes: &[H256], controllers: &[H256]) -> Result<subxt::tx::DynamicPayload> {
	if !controllers.is_empty() && controllers.len() != stashes.len() {
		bail!("{} controllers for {} stashes", controllers.len(), stashes.len());
	}
	if stashes.is_empty() {
		bail!("C2a needs at least one S_dead stash");
	}
	let mut items: Vec<Value> = stashes
		.iter()
		.enumerate()
		.map(|(i, s)| {
			let ctrl = controllers.get(i).unwrap_or(s);
			call(
				"Sudo",
				"sudo_as",
				vec![
					("who", Value::unnamed_variant("Id", [Value::from_bytes(ctrl.0)])),
					("call", call("Staking", "chill", vec![])),
				],
			)
		})
		.collect();
	items.push(call("Staking", "force_new_era", vec![]));
	Ok(dynamic::tx(
		"Sudo",
		"sudo",
		vec![(
			"call",
			call("Utility", "force_batch", vec![("calls", Value::unnamed_composite(items))]),
		)],
	))
}

fn c2b(delay: u32, best: u32) -> subxt::tx::DynamicPayload {
	dynamic::tx(
		"Sudo",
		"sudo",
		vec![(
			"call",
			call(
				"Grandpa",
				"note_stalled",
				vec![
					("delay", Value::u128(delay as u128)),
					("best_finalized_block_number", Value::u128(best as u128)),
				],
			),
		)],
	)
}

fn read_metadata(path: &str) -> Result<Metadata> {
	let text = std::fs::read_to_string(path).with_context(|| format!("read {path}"))?;
	let bytes = hex::decode(text.trim().trim_matches('"').trim_start_matches("0x"))?;
	Metadata::decode(&mut &bytes[..]).map_err(|e| anyhow!("{path}: {e}"))
}

#[tokio::main]
async fn main() -> Result<()> {
	match Cmd::parse() {
		Cmd::Encode { metadata, rpc, stashes, controllers, best_finalized, delay, out } => {
			let mut mds: Vec<(String, Metadata)> = Vec::new();
			for m in &metadata {
				let (label, path) =
					m.split_once('=').ok_or_else(|| anyhow!("--metadata takes label=path"))?;
				mds.push((label.into(), read_metadata(path)?));
			}
			if let Some(url) = &rpc {
				mds.push((
					"live".into(),
					OnlineClient::<PolkadotConfig>::from_url(url).await?.metadata(),
				));
			}
			if mds.is_empty() {
				bail!("give --metadata label=path and/or --rpc");
			}
			let mut all = Vec::new();
			for (label, md) in &mds {
				for (name, p) in
					[("C2a", c2a(&stashes, &controllers)?), ("C2b", c2b(delay, best_finalized))]
				{
					let e = encode_one(label, md, name, &p)?;
					eprintln!(
						"{label} {name}: {} bytes, hash {}",
						e.call_data.len() / 2 - 1,
						e.call_hash
					);
					all.push(e);
				}
			}
			std::fs::write(&out, serde_json::to_vec_pretty(&all)?)?;
		},
		Cmd::SetId { rpc } => {
			let api = OnlineClient::<PolkadotConfig>::from_url(&rpc).await?;
			let at = api.backend().latest_finalized_block_ref().await?.hash();
			let fetch = |item: &'static str| {
				let api = api.clone();
				async move {
					api.storage()
						.at(at)
						.fetch(&dynamic::storage("Grandpa", item, ()))
						.await
						.map(|v| v.map(|v| v.to_value()))
				}
			};
			let set_id =
				fetch("CurrentSetId").await?.transpose()?.and_then(|v| v.as_u128()).unwrap_or(0);
			let stalled = fetch("Stalled").await?.transpose()?.map(|v| to_json(&v));
			let pending = fetch("PendingChange").await?.transpose()?.map(|v| to_json(&v));
			let number = api.blocks().at(at).await?.number();
			println!(
				"{}",
				json!({"finalized": number, "set_id": set_id.to_string(), "stalled": stalled, "pending_change": pending})
			);
		},
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn c2a_refuses_an_empty_s_dead_or_mismatched_controllers() {
		assert!(c2a(&[], &[]).is_err());
		assert!(c2a(&[H256::zero()], &[H256::zero(), H256::zero()]).is_err());
		assert!(c2a(&[H256::zero()], &[]).is_ok());
	}
}
