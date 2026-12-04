//! T-7: capture the values the upgrade's acceptance tests name, then compare a capture from before with one from
//! after. Read-only.
//!
//! `capture` records, at the finalized head, every entry of the items below as raw bytes plus a JSON decoding made
//! with the runtime live at that moment (so a pre-E capture is decoded with pre-E types), the raw key count of each
//! item's prefix (absence is proven by keys, not by metadata), the four pallets' storage versions, and per legacy
//! customer: T, free balance and (with `--contract`) the contract balance.
//!
//! `compare --stage e` checks BN-1 (session keys), BN-2 (storage nodes), BN-3 (clusters, protocol params), the
//! storage versions, BN-5 (legacy billing gone; DebtorCustomers/OwingProviders archived for D8) and BN-6 (holds).
//! `compare --stage t6` checks the per-customer identity and Σ for the customer move, and that the Ledger is gone.

mod checks;

use std::collections::BTreeMap;
use std::hash::Hasher;
use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, ValueEnum};
use parity_scale_codec::{Compact, Decode, Encode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};
use subxt::backend::legacy::LegacyRpcMethods;
use subxt::backend::rpc::RpcClient;
use subxt::ext::scale_value::{self, Composite, Primitive, ValueDef};
use subxt::utils::H256;
use subxt::{OnlineClient, PolkadotConfig};
use twox_hash::XxHash64;

use checks::{Entry, Items};

type Client = OnlineClient<PolkadotConfig>;

const ITEMS: &[(&str, &str)] = &[
	("Session", "NextKeys"),
	("Session", "QueuedKeys"),
	("DdcNodes", "StorageNodes"),
	("DdcClusters", "Clusters"),
	("DdcClusters", "ClustersGovParams"),
	("DdcPayouts", "ActiveBillingReports"),
	("DdcPayouts", "AuthorisedCaller"),
	("DdcPayouts", "DebtorCustomers"),
	("DdcPayouts", "OwingProviders"),
	("Balances", "Holds"),
	("DdcCustomers", "Ledger"),
];
const VERSIONED: &[&str] = &["DdcNodes", "DdcClusters", "DdcCustomers", "DdcPayouts"];
const KEYS_PAGE: u32 = 512;
const GET_BALANCE: &str = "DdcBalancesFetcher::get_balance";
const PALLET_ID: &[u8; 8] = b"accounts";
/// Mainnet's DelegatedStaking pallet index before and after the index change.
const DELEGATED_STAKING_FROM: u8 = 52;
const DELEGATED_STAKING_TO: u8 = 53;

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Stage {
	E,
	T6,
}

#[derive(Parser)]
enum Cmd {
	Capture {
		#[arg(long)]
		rpc: String,
		/// The deposit contract (post-E captures around T-6).
		#[arg(long)]
		contract: Option<H256>,
		/// Take the customer list (and T) from this earlier capture: after T-6 the Ledger is gone.
		#[arg(long)]
		accounts_from: Option<PathBuf>,
		#[arg(long)]
		out: PathBuf,
	},
	Compare {
		#[arg(long)]
		pre: PathBuf,
		#[arg(long)]
		post: PathBuf,
		#[arg(long, value_enum)]
		stage: Stage,
		/// T-10: the owner-ruled cost fields (JSON object of field → value); default all seven 0.
		#[arg(long)]
		costs: Option<PathBuf>,
		/// D8: where to write the pre-capture DebtorCustomers/OwingProviders (stage e).
		#[arg(long)]
		archive: Option<PathBuf>,
		/// T-6 rules: contract minimum, ED, new-entry deposit (planck) and the leftover in EDs.
		#[arg(long)]
		contract_min: Option<u128>,
		#[arg(long)]
		ed: Option<u128>,
		#[arg(long)]
		new_entry_deposit: Option<u128>,
		#[arg(long, default_value_t = 2)]
		leftover_eds: u128,
		#[arg(long)]
		out: PathBuf,
	},
}

#[derive(Serialize, Deserialize)]
struct CustomerCapture {
	t: u128,
	free: u128,
	contract: Option<u128>,
}

#[derive(Serialize, Deserialize)]
struct Capture {
	block: String,
	block_number: u32,
	spec_version: u32,
	items: BTreeMap<String, Items>,
	key_counts: BTreeMap<String, usize>,
	versions: BTreeMap<String, u16>,
	customers: BTreeMap<String, CustomerCapture>,
	pallet_free: u128,
}

fn xxh(d: &[u8], s: u64) -> [u8; 8] {
	let mut h = XxHash64::with_seed(s);
	h.write(d);
	h.finish().to_le_bytes()
}

fn twox_128(d: &[u8]) -> Vec<u8> {
	[xxh(d, 0), xxh(d, 1)].concat()
}

fn prefix(p: &str, i: &str) -> Vec<u8> {
	[twox_128(p.as_bytes()), twox_128(i.as_bytes())].concat()
}

fn hex0x(b: &[u8]) -> String {
	format!("0x{}", hex::encode(b))
}

fn to_json(v: &scale_value::Value<u32>) -> J {
	match &v.value {
		ValueDef::Composite(Composite::Named(fs)) => {
			J::Object(fs.iter().map(|(k, v)| (k.clone(), to_json(v))).collect())
		},
		ValueDef::Composite(Composite::Unnamed(vs)) => J::Array(vs.iter().map(to_json).collect()),
		ValueDef::Variant(var) => {
			let mut o = serde_json::Map::new();
			o.insert("variant".into(), J::String(var.name.clone()));
			match &var.values {
				Composite::Named(fs) => fs.iter().for_each(|(k, v)| {
					o.insert(k.clone(), to_json(v));
				}),
				Composite::Unnamed(vs) if !vs.is_empty() => {
					o.insert("values".into(), J::Array(vs.iter().map(to_json).collect()));
				},
				_ => {},
			}
			J::Object(o)
		},
		ValueDef::Primitive(p) => match p {
			Primitive::Bool(b) => J::Bool(*b),
			Primitive::U128(n) => J::String(n.to_string()),
			Primitive::I128(n) => J::String(n.to_string()),
			Primitive::String(s) => J::String(s.clone()),
			Primitive::Char(c) => J::String(c.to_string()),
			other => J::String(format!("{other:?}")),
		},
		ValueDef::BitSequence(b) => J::String(format!("{b:?}")),
	}
}

async fn keys(rpc: &LegacyRpcMethods<PolkadotConfig>, at: H256, p: &[u8]) -> Result<Vec<Vec<u8>>> {
	let mut out = Vec::new();
	let mut start: Option<Vec<u8>> = None;
	loop {
		let page = rpc.state_get_keys_paged(p, KEYS_PAGE, start.as_deref(), Some(at)).await?;
		if page.iter().any(|k| !k.starts_with(p)) {
			bail!("a key outside the prefix");
		}
		let n = page.len();
		start = page.last().cloned();
		out.extend(page);
		if n < KEYS_PAGE as usize {
			break;
		}
	}
	Ok(out)
}

async fn capture_item(
	api: &Client,
	rpc: &LegacyRpcMethods<PolkadotConfig>,
	at: H256,
	p: &str,
	i: &str,
) -> Result<(Items, usize)> {
	let pre = prefix(p, i);
	let ks = keys(rpc, at, &pre).await?;
	let md = api.metadata();
	let ty = md
		.pallet_by_name(p)
		.and_then(|x| x.storage())
		.and_then(|s| s.entry_by_name(i))
		.map(|e| e.entry_type().value_ty());
	let mut items = Items::new();
	for k in &ks {
		let raw = rpc
			.state_get_storage(k, Some(at))
			.await?
			.ok_or_else(|| anyhow!("a key without a value"))?;
		let value = match ty {
			Some(t) => scale_value::scale::decode_as_type(&mut &raw[..], t, md.types())
				.map(|v| to_json(&v))
				.unwrap_or_else(|e| json!({"undecodable": e.to_string()})),
			None => J::Null,
		};
		items.insert(hex0x(k), Entry { value, raw: hex0x(&raw) });
	}
	Ok((items, ks.len()))
}

async fn free(api: &Client, at: H256, a: &[u8; 32]) -> Result<u128> {
	let k = [prefix("System", "Account"), xxh_blake2_128_concat(a)].concat();
	let Some(raw) = api.storage().at(at).fetch_raw(k).await? else { return Ok(0) };
	// AccountInfo { nonce u32, consumers u32, providers u32, sufficients u32, data { free u128, .. } }.
	raw.get(16..32)
		.map(|b| u128::from_le_bytes(b.try_into().expect("16 bytes")))
		.ok_or_else(|| anyhow!("short AccountInfo"))
}

fn xxh_blake2_128_concat(a: &[u8; 32]) -> Vec<u8> {
	use blake2::{digest::consts::U16, Blake2b, Digest};
	[Blake2b::<U16>::digest(a).to_vec(), a.to_vec()].concat()
}

async fn contract_total(
	api: &Client,
	at: H256,
	contract: &[u8; 32],
	c: &[u8; 32],
) -> Result<Option<u128>> {
	let digest = {
		use blake2::{digest::consts::U32, Blake2b, Digest};
		Blake2b::<U32>::digest(GET_BALANCE.as_bytes())
	};
	let sel = &digest[..4];
	let mut input = sel.to_vec();
	input.extend_from_slice(c);
	let mut args = c.encode();
	contract.encode_to(&mut args);
	0u128.encode_to(&mut args);
	None::<()>.encode_to(&mut args);
	None::<u128>.encode_to(&mut args);
	input.encode_to(&mut args);
	let out: Vec<u8> = api.runtime_api().at(at).call_raw("ContractsApi_call", Some(&args)).await?;
	let mut r = &out[..];
	for _ in 0..4 {
		Compact::<u64>::decode(&mut r)?;
	}
	let _ = (u8::decode(&mut r)?, u128::decode(&mut r)?, Vec::<u8>::decode(&mut r)?);
	if u8::decode(&mut r)? != 0 {
		bail!("get_balance dry run failed");
	}
	let _flags = u32::decode(&mut r)?;
	let data = Vec::<u8>::decode(&mut r)?;
	let mut d = &data[..];
	if u8::decode(&mut d)? != 0 {
		bail!("get_balance returned a LangError");
	}
	Ok(match u8::decode(&mut d)? {
		0 => None,
		_ => {
			let _owner = <[u8; 32]>::decode(&mut d)?;
			Some(u128::decode(&mut d)?)
		},
	})
}

/// The legacy Ledger value: owner, compact total, ... (v7.3.16 AccountsLedger).
fn ledger_total(raw: &str) -> Result<u128> {
	let b = hex::decode(raw.trim_start_matches("0x"))?;
	let mut r = b.get(32..).ok_or_else(|| anyhow!("short ledger"))?;
	Ok(Compact::<u128>::decode(&mut r)?.0)
}

async fn capture(
	api: &Client,
	rpc: &LegacyRpcMethods<PolkadotConfig>,
	contract: Option<H256>,
	from: Option<&Capture>,
) -> Result<Capture> {
	let at = api.backend().latest_finalized_block_ref().await?.hash();
	let number = api.blocks().at(at).await?.number();
	let mut items = BTreeMap::new();
	let mut key_counts = BTreeMap::new();
	for (p, i) in ITEMS {
		let (it, n) = capture_item(api, rpc, at, p, i).await?;
		key_counts.insert(format!("{p}.{i}"), n);
		items.insert(format!("{p}.{i}"), it);
	}
	let mut versions = BTreeMap::new();
	for p in VERSIONED {
		let k = [twox_128(p.as_bytes()), twox_128(b":__STORAGE_VERSION__:")].concat();
		let v = rpc
			.state_get_storage(&k, Some(at))
			.await?
			.map(|b| u16::decode(&mut &b[..]))
			.transpose()?
			.unwrap_or(0);
		versions.insert(p.to_string(), v);
	}
	let accounts: Vec<([u8; 32], u128)> = match from {
		Some(f) => f
			.customers
			.iter()
			.map(|(k, c)| {
				Ok((
					hex::decode(k.trim_start_matches("0x"))?
						.try_into()
						.map_err(|_| anyhow!("account"))?,
					c.t,
				))
			})
			.collect::<Result<_>>()?,
		None => items["DdcCustomers.Ledger"]
			.iter()
			.map(|(k, e)| {
				let kb = hex::decode(k.trim_start_matches("0x"))?;
				Ok((kb[kb.len() - 32..].try_into().expect("32 bytes"), ledger_total(&e.raw)?))
			})
			.collect::<Result<_>>()?,
	};
	let mut customers = BTreeMap::new();
	for (owner, t) in accounts {
		let c = match contract {
			Some(h) => contract_total(api, at, &h.0, &owner).await?,
			None => None,
		};
		customers.insert(
			hex0x(&owner),
			CustomerCapture { t, free: free(api, at, &owner).await?, contract: c },
		);
	}
	let mut pallet = [0u8; 32];
	pallet[..4].copy_from_slice(b"modl");
	pallet[4..12].copy_from_slice(PALLET_ID);
	Ok(Capture {
		block: format!("{at:?}"),
		block_number: number,
		spec_version: api.runtime_version().spec_version,
		items,
		key_counts,
		versions,
		customers,
		pallet_free: free(api, at, &pallet).await?,
	})
}

fn read<T: for<'de> Deserialize<'de>>(p: &PathBuf) -> Result<T> {
	serde_json::from_slice(&std::fs::read(p).with_context(|| format!("read {}", p.display()))?)
		.map_err(Into::into)
}

#[tokio::main]
async fn main() -> Result<()> {
	match Cmd::parse() {
		Cmd::Capture { rpc, contract, accounts_from, out } => {
			let api = Client::from_url(&rpc).await?;
			let legacy = LegacyRpcMethods::<PolkadotConfig>::new(RpcClient::from_url(&rpc).await?);
			let from: Option<Capture> = accounts_from.map(|p| read(&p)).transpose()?;
			let c = capture(&api, &legacy, contract, from.as_ref()).await?;
			eprintln!(
				"captured #{} (spec {}): {:?}; versions {:?}; {} customers",
				c.block_number,
				c.spec_version,
				c.key_counts,
				c.versions,
				c.customers.len()
			);
			std::fs::write(&out, serde_json::to_vec_pretty(&c)?)?;
		},
		Cmd::Compare {
			pre,
			post,
			stage,
			costs,
			archive,
			contract_min,
			ed,
			new_entry_deposit,
			leftover_eds,
			out,
		} => {
			let (a, b): (Capture, Capture) = (read(&pre)?, read(&post)?);
			let mut r = checks::new_report();
			let item = |c: &Capture, n: &str| c.items.get(n).cloned().unwrap_or_default();
			match stage {
				Stage::E => {
					checks::session_keys(
						&mut r,
						"Session.NextKeys",
						&item(&a, "Session.NextKeys"),
						&item(&b, "Session.NextKeys"),
					);
					checks::queued_keys(
						&mut r,
						item(&a, "Session.QueuedKeys").values().next(),
						item(&b, "Session.QueuedKeys").values().next(),
					);
					checks::same_but(
						&mut r,
						"DdcNodes.StorageNodes",
						&item(&a, "DdcNodes.StorageNodes"),
						&item(&b, "DdcNodes.StorageNodes"),
						&["props.domain", "props.ssl"],
						&[],
					);
					checks::same_but(
						&mut r,
						"DdcClusters.Clusters",
						&item(&a, "DdcClusters.Clusters"),
						&item(&b, "DdcClusters.Clusters"),
						&[],
						&[("last_paid_era", json!("0"))],
					);
					let costs: Option<BTreeMap<String, String>> =
						costs.map(|p| read(&p)).transpose()?;
					checks::protocol_params(
						&mut r,
						&item(&a, "DdcClusters.ClustersGovParams"),
						&item(&b, "DdcClusters.ClustersGovParams"),
						costs.as_ref(),
					);
					checks::versions(
						&mut r,
						&b.versions,
						&[
							("DdcNodes", 3),
							("DdcClusters", 7),
							("DdcCustomers", 5),
							("DdcPayouts", 8),
						],
					);
					let post_counts: BTreeMap<String, Items> = b
						.key_counts
						.iter()
						.map(|(k, n)| {
							(
								k.clone(),
								(0..*n)
									.map(|i| {
										(
											i.to_string(),
											Entry { value: J::Null, raw: String::new() },
										)
									})
									.collect(),
							)
						})
						.collect();
					checks::absent(
						&mut r,
						&post_counts,
						&[
							"DdcPayouts.ActiveBillingReports",
							"DdcPayouts.AuthorisedCaller",
							"DdcPayouts.DebtorCustomers",
							"DdcPayouts.OwingProviders",
						],
					);
					checks::holds(
						&mut r,
						&item(&a, "Balances.Holds"),
						&item(&b, "Balances.Holds"),
						DELEGATED_STAKING_FROM,
						DELEGATED_STAKING_TO,
					);
					if let Some(p) = archive {
						std::fs::write(
							&p,
							serde_json::to_vec_pretty(
								&json!({"block": a.block, "DebtorCustomers": item(&a, "DdcPayouts.DebtorCustomers"), "OwingProviders": item(&a, "DdcPayouts.OwingProviders")}),
							)?,
						)?;
					}
				},
				Stage::T6 => {
					let rules = checks::Rules {
						contract_min: contract_min.ok_or_else(|| anyhow!("--contract-min"))?,
						ed: ed.ok_or_else(|| anyhow!("--ed"))?,
						new_entry_deposit: new_entry_deposit
							.ok_or_else(|| anyhow!("--new-entry-deposit"))?,
						leftover_eds,
					};
					let cs: Vec<checks::Customer> = a
						.customers
						.iter()
						.map(|(k, c)| {
							let after = b.customers.get(k);
							checks::Customer {
								account: k.clone(),
								t: c.t,
								free: (c.free, after.map_or(0, |x| x.free)),
								contract: (c.contract, after.and_then(|x| x.contract)),
							}
						})
						.collect();
					let missing: Vec<_> =
						a.customers.keys().filter(|k| !b.customers.contains_key(*k)).collect();
					if !missing.is_empty() && b.key_counts.get("DdcCustomers.Ledger") != Some(&0) {
						bail!(
							"the post capture lacks {} customers but still has Ledger keys",
							missing.len()
						);
					}
					checks::customers(
						&mut r,
						&cs,
						&rules,
						a.pallet_free.saturating_sub(b.pallet_free),
					);
				},
			}
			eprintln!("{} checks, {} mismatches", r.checks, r.mismatches.len());
			for m in &r.mismatches {
				eprintln!("  {m}");
			}
			std::fs::write(
				&out,
				serde_json::to_vec_pretty(
					&json!({"checks": r.checks, "mismatches": r.mismatches}),
				)?,
			)?;
			if !r.mismatches.is_empty() {
				bail!("{} mismatches", r.mismatches.len());
			}
		},
	}
	Ok(())
}
