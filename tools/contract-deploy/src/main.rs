//! T-5: deploy the customer-deposit contract and point the cluster's protocol params at it. Never signs or submits.
//!
//! - `instantiate`: refuses unless blake2-256(code) equals the expected code hash; dry-runs
//!   `ContractsApi_instantiate` for the gas, the storage deposit and the new address; encodes
//!   `Contracts::instantiate_with_code` for the deployer to sign. The upload is rejected while the runtime's
//!   contracts are disabled, so the dry run fails before E.
//! - `params`: reads the LIVE `DdcClusters::ClustersGovParams(cluster)`, replaces only `customer_deposit_contract`
//!   (the call replaces the whole struct), refuses unless exactly that field differs, and encodes
//!   `sudo(DdcClustersGov::update_cluster_protocol(cluster, params))`.
//! - `readback`: the contract's code hash, and a field-by-field params diff between two blocks.
//! - `balance`: a `get_balance` dry run against the contract.

mod defaults;

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use blake2::digest::consts::U32;
use blake2::{Blake2b, Digest};
use clap::{Parser, Subcommand};
use parity_scale_codec::{Compact, Decode, Encode};
use serde::Serialize;
use subxt::dynamic::{self, Value};
use subxt::ext::scale_value::{Composite, ValueDef};
use subxt::utils::H256;
use subxt::{OnlineClient, PolkadotConfig};

type Client = OnlineClient<PolkadotConfig>;

const CONTRACT_FIELD: &str = "customer_deposit_contract";
const CONSTRUCTOR: &str = "new";
const GET_BALANCE: &str = "DdcBalancesFetcher::get_balance";
/// Gas headroom over the dry run, in percent.
const GAS_MARGIN_PCT: u64 = 10;
/// ReturnFlags::REVERT.
const REVERT_FLAG: u32 = 1;

#[derive(Parser)]
struct Args {
	#[arg(long)]
	rpc: String,
	#[command(subcommand)]
	cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
	Instantiate {
		/// An inputs file (e.g. mainnet/inputs.json): code, expected code hash and cluster id, each overridable.
		#[arg(long)]
		inputs: Option<PathBuf>,
		/// The contract's wasm.
		#[arg(long)]
		code: Option<PathBuf>,
		#[arg(long)]
		expected_code_hash: Option<H256>,
		/// The account that will sign the instantiation (hex).
		#[arg(long)]
		deployer: H256,
		/// Constructor `new(cluster_id: [u8; 20], unlock_delay_blocks: u32)`.
		#[arg(long)]
		cluster_id: Option<String>,
		#[arg(long)]
		unlock_delay: u32,
		#[arg(long, default_value = "0x")]
		salt: String,
		/// Encode `Sudo::sudo_as(deployer, instantiate_with_code(..))` for the sudo key to sign, as Testnet did.
		#[arg(long)]
		via_sudo_as: bool,
		#[arg(long)]
		out: PathBuf,
	},
	Params {
		#[arg(long)]
		cluster_id: String,
		/// The deployed contract's address (hex).
		#[arg(long)]
		contract: H256,
		/// NEGATIVE CONTROL: build the params from type defaults instead of the live value.
		#[arg(long)]
		from_defaults: bool,
		#[arg(long)]
		out: PathBuf,
	},
	Readback {
		#[arg(long)]
		cluster_id: String,
		#[arg(long)]
		contract: H256,
		#[arg(long)]
		expected_code_hash: H256,
		#[arg(long)]
		before: H256,
		#[arg(long)]
		after: H256,
		#[arg(long)]
		out: PathBuf,
	},
	Balance {
		#[arg(long)]
		contract: H256,
		#[arg(long)]
		account: H256,
	},
}

fn blake2_256(d: &[u8]) -> [u8; 32] {
	Blake2b::<U32>::digest(d).into()
}

fn hex0x(b: &[u8]) -> String {
	format!("0x{}", hex::encode(b))
}

/// ink!'s default selector: the first four bytes of blake2-256 of the label.
fn selector(label: &str) -> [u8; 4] {
	blake2_256(label.as_bytes())[..4].try_into().expect("4 bytes")
}

fn cluster_id(s: &str) -> Result<[u8; 20]> {
	hex::decode(s.trim_start_matches("0x"))?
		.try_into()
		.map_err(|_| anyhow!("cluster id {s} is not 20 bytes"))
}

fn call(pallet: &str, name: &str, fields: Vec<(&str, Value)>) -> Value {
	Value::unnamed_variant(pallet, [Value::named_variant(name, fields)])
}

/// The fields of an inputs file (mainnet/inputs.json) the tool reads.
#[derive(serde::Deserialize)]
struct Inputs {
	code: String,
	expected_code_hash: H256,
	cluster_id: String,
}

fn read_inputs(p: &Path) -> Result<Inputs> {
	serde_json::from_slice(&std::fs::read(p).with_context(|| format!("read {}", p.display()))?)
		.map_err(Into::into)
}

#[derive(Serialize)]
struct Encoded {
	description: String,
	signer: String,
	call_data: String,
	call_hash: String,
	notes: Vec<String>,
}

fn encoded(
	api: &Client,
	description: String,
	signer: String,
	p: &subxt::tx::DynamicPayload,
	notes: Vec<String>,
) -> Result<Encoded> {
	let data = api.tx().call_data(p)?;
	Ok(Encoded {
		description,
		signer,
		call_hash: hex0x(&blake2_256(&data)),
		call_data: hex0x(&data),
		notes,
	})
}

/// The leading fields every ContractResult shares: gas consumed and required, storage deposit, debug message.
struct DryRun {
	gas_required: (u64, u64),
	storage_charge: u128,
}

fn decode_head(input: &mut &[u8]) -> Result<DryRun> {
	let _consumed = (Compact::<u64>::decode(input)?.0, Compact::<u64>::decode(input)?.0);
	let gas_required = (Compact::<u64>::decode(input)?.0, Compact::<u64>::decode(input)?.0);
	let kind = u8::decode(input)?;
	let amount = u128::decode(input)?;
	let _debug = Vec::<u8>::decode(input)?;
	Ok(DryRun { gas_required, storage_charge: if kind == 1 { amount } else { 0 } })
}

/// What `instantiate` deploys, and how it is wrapped.
struct Deploy {
	code: Vec<u8>,
	expected: H256,
	deployer: H256,
	cid: [u8; 20],
	unlock: u32,
	salt: Vec<u8>,
	via_sudo_as: bool,
}

async fn instantiate(api: &Client, d: Deploy) -> Result<(Encoded, [u8; 32])> {
	let Deploy { code, expected, deployer, cid, unlock, salt, via_sudo_as } = d;
	let got = blake2_256(&code);
	if got != expected.0 {
		bail!(
			"code hash {} is not the expected {:?}: refusing to deploy other code",
			hex0x(&got),
			expected
		);
	}
	let mut data = selector(CONSTRUCTOR).to_vec();
	data.extend_from_slice(&cid);
	data.extend_from_slice(&unlock.to_le_bytes());

	// ContractsApi_instantiate(origin, value, gas_limit, storage_deposit_limit, Code::Upload(code), data, salt).
	let mut args = deployer.0.encode();
	0u128.encode_to(&mut args);
	None::<()>.encode_to(&mut args);
	None::<u128>.encode_to(&mut args);
	0u8.encode_to(&mut args);
	code.encode_to(&mut args);
	data.encode_to(&mut args);
	salt.encode_to(&mut args);
	let out: Vec<u8> = api
		.runtime_api()
		.at_latest()
		.await?
		.call_raw("ContractsApi_instantiate", Some(&args))
		.await?;
	let mut input = &out[..];
	let head = decode_head(&mut input)?;
	match u8::decode(&mut input)? {
		0 => {},
		_ => bail!(
			"the instantiate dry run failed (contracts not enabled before E, or a dispatch error)"
		),
	}
	let flags = u32::decode(&mut input)?;
	let _ret = Vec::<u8>::decode(&mut input)?;
	let address = <[u8; 32]>::decode(&mut input)?;
	if flags & REVERT_FLAG != 0 {
		bail!("the constructor reverted in the dry run");
	}
	let margin = |x: u64| x + x * GAS_MARGIN_PCT / 100;
	let (rt, ps) = (margin(head.gas_required.0), margin(head.gas_required.1));
	let fields = vec![
		("value", Value::u128(0)),
		(
			"gas_limit",
			Value::named_composite([
				("ref_time", Value::u128(rt as u128)),
				("proof_size", Value::u128(ps as u128)),
			]),
		),
		(
			"storage_deposit_limit",
			Value::unnamed_variant("Some", [Value::u128(head.storage_charge)]),
		),
		("code", Value::from_bytes(&code)),
		("data", Value::from_bytes(&data)),
		("salt", Value::from_bytes(&salt)),
	];
	let (p, signer) = if via_sudo_as {
		let inner = Value::unnamed_variant(
			"Contracts",
			[Value::named_variant("instantiate_with_code", fields)],
		);
		let who = Value::unnamed_variant("Id", [Value::from_bytes(deployer.0)]);
		(
			dynamic::tx("Sudo", "sudo_as", vec![("who", who), ("call", inner)]),
			"sudo key".to_string(),
		)
	} else {
		(dynamic::tx("Contracts", "instantiate_with_code", fields), hex0x(&deployer.0))
	};
	let notes = vec![
		format!("predicted contract address {}", hex0x(&address)),
		format!("gas limit = dry run + {GAS_MARGIN_PCT}%: ref_time {rt}, proof_size {ps}"),
		format!("storage deposit limit = dry-run charge {}", head.storage_charge),
		format!("constructor data {}", hex0x(&data)),
	];
	let e = encoded(
		api,
		format!(
			"instantiate code {} for cluster {} as {}",
			hex0x(&got),
			hex0x(&cid),
			hex0x(&deployer.0)
		),
		signer,
		&p,
		notes,
	)?;
	Ok((e, address))
}

type DValue = subxt::ext::scale_value::Value<u32>;

async fn live_params(api: &Client, at: H256, cid: [u8; 20]) -> Result<DValue> {
	let addr = dynamic::storage("DdcClusters", "ClustersGovParams", vec![Value::from_bytes(cid)]);
	api.storage()
		.at(at)
		.fetch(&addr)
		.await?
		.ok_or_else(|| anyhow!("no ClustersGovParams for cluster {}", hex0x(&cid)))?
		.to_value()
		.map_err(Into::into)
}

fn named_fields(v: &Value) -> Result<Vec<(String, Value)>> {
	match &v.value {
		ValueDef::Composite(Composite::Named(fs)) => Ok(fs.clone()),
		_ => bail!("params are not a named struct"),
	}
}

/// Names of the fields whose values differ.
fn diff(a: &Value, b: &Value) -> Result<Vec<String>> {
	let (fa, fb) = (named_fields(a)?, named_fields(b)?);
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

fn with_contract(v: &Value, contract: &[u8; 32]) -> Result<Value> {
	let mut fs = named_fields(v)?;
	let slot = fs
		.iter_mut()
		.find(|(n, _)| n == CONTRACT_FIELD)
		.ok_or_else(|| anyhow!("no {CONTRACT_FIELD} field"))?;
	// AccountId32 decodes as a one-field composite around the 32 bytes: keep that shape so the diff compares like.
	let bytes = Value::unnamed_composite(contract.iter().map(|b| Value::u128(*b as u128)));
	slot.1 = match &slot.1.value {
		ValueDef::Composite(Composite::Unnamed(vs)) if vs.len() == 1 => {
			Value::unnamed_composite([bytes])
		},
		_ => bytes,
	};
	Ok(Value::named_composite(fs))
}

async fn params(
	api: &Client,
	cid: [u8; 20],
	contract: H256,
	from_defaults: bool,
) -> Result<(Encoded, Vec<String>)> {
	let at = api.backend().latest_finalized_block_ref().await?.hash();
	let live = live_params(api, at, cid).await?.map_context(|_| ());
	let base = if from_defaults {
		let md = api.metadata();
		let pallet = md
			.pallet_by_name("DdcClustersGov")
			.ok_or_else(|| anyhow!("no DdcClustersGov"))?;
		let v = pallet
			.call_variant_by_name("update_cluster_protocol")
			.ok_or_else(|| anyhow!("no update_cluster_protocol"))?;
		let f = v
			.fields
			.iter()
			.find(|f| f.name.as_deref() == Some("cluster_protocol_params"))
			.ok_or_else(|| anyhow!("no params field"))?;
		defaults::default_of(md.types(), f.ty.id)?
	} else {
		live.clone()
	};
	let new = with_contract(&base, &contract.0)?;
	let changed = diff(&live, &new)?;
	if changed != [CONTRACT_FIELD] {
		bail!("refusing: the new params differ from the live ones in {changed:?}, not only in {CONTRACT_FIELD}");
	}
	let p = dynamic::tx(
		"Sudo",
		"sudo",
		vec![(
			"call",
			call(
				"DdcClustersGov",
				"update_cluster_protocol",
				vec![("cluster_id", Value::from_bytes(cid)), ("cluster_protocol_params", new)],
			),
		)],
	);
	let e = encoded(
		api,
		format!("set {CONTRACT_FIELD} of cluster {} to {:?}", hex0x(&cid), contract),
		"sudo key".into(),
		&p,
		vec![format!("live params read at {at:?}; predicted diff {changed:?}")],
	)?;
	Ok((e, changed))
}

#[derive(Serialize)]
struct Check {
	what: String,
	ok: bool,
	detail: String,
}

async fn readback(
	api: &Client,
	cid: [u8; 20],
	contract: H256,
	expected: H256,
	before: H256,
	after: H256,
) -> Result<Vec<Check>> {
	let mut c = Vec::new();
	let info = api
		.storage()
		.at(after)
		.fetch(&dynamic::storage(
			"Contracts",
			"ContractInfoOf",
			vec![Value::from_bytes(contract.0)],
		))
		.await?;
	let code_hash = match info {
		Some(v) => {
			let v = v.to_value()?;
			match &v.value {
				ValueDef::Composite(Composite::Named(fs)) => fs
					.iter()
					.find(|(n, _)| n == "code_hash")
					.map(|(_, h)| h.clone())
					.map(|h| flatten_bytes(&h)),
				_ => None,
			}
		},
		None => None,
	};
	c.push(Check {
		what: "the contract exists with the expected code hash".into(),
		ok: code_hash.as_deref() == Some(expected.0.as_slice()),
		detail: format!("code_hash {:?}", code_hash.map(|h| hex0x(&h))),
	});
	let b = live_params(api, before, cid).await?.map_context(|_| ());
	let a = live_params(api, after, cid).await?.map_context(|_| ());
	let changed = diff(&b, &a)?;
	c.push(Check {
		what: format!("exactly one params field changed ({CONTRACT_FIELD})"),
		ok: changed == [CONTRACT_FIELD],
		detail: format!("{changed:?}"),
	});
	let expected_after = with_contract(&b, &contract.0)?;
	c.push(Check {
		what: format!("{CONTRACT_FIELD} equals the contract"),
		ok: a == expected_after,
		detail: String::new(),
	});
	Ok(c)
}

fn flatten_bytes<C>(v: &subxt::ext::scale_value::Value<C>) -> Vec<u8> {
	fn walk<C>(v: &subxt::ext::scale_value::Value<C>, out: &mut Vec<u8>) {
		match &v.value {
			ValueDef::Composite(c) => c.values().for_each(|x| walk(x, out)),
			_ => {
				if let Some(n) = v.as_u128() {
					out.push(n as u8)
				}
			},
		}
	}
	let mut out = Vec::new();
	walk(v, &mut out);
	out
}

/// `get_balance(account)` as a dry-run call: (raw ink! output, Some/None, total, active).
async fn balance(
	api: &Client,
	contract: H256,
	account: H256,
) -> Result<(String, Option<(u128, u128)>)> {
	let mut input = selector(GET_BALANCE).to_vec();
	input.extend_from_slice(&account.0);
	let mut args = account.0.encode();
	contract.0.encode_to(&mut args);
	0u128.encode_to(&mut args);
	None::<()>.encode_to(&mut args);
	None::<u128>.encode_to(&mut args);
	input.encode_to(&mut args);
	let out: Vec<u8> = api
		.runtime_api()
		.at_latest()
		.await?
		.call_raw("ContractsApi_call", Some(&args))
		.await?;
	let mut r = &out[..];
	decode_head(&mut r)?;
	if u8::decode(&mut r)? != 0 {
		bail!("the get_balance dry run failed");
	}
	let _flags = u32::decode(&mut r)?;
	let data = Vec::<u8>::decode(&mut r)?;
	// Result<Option<Ledger>, LangError>: Ok(0), then Option, then Ledger { owner, total, active, .. }.
	let mut d = &data[..];
	if u8::decode(&mut d)? != 0 {
		bail!("get_balance returned a LangError");
	}
	let ledger = match u8::decode(&mut d)? {
		0 => None,
		_ => {
			let _owner = <[u8; 32]>::decode(&mut d)?;
			Some((u128::decode(&mut d)?, u128::decode(&mut d)?))
		},
	};
	Ok((hex0x(&data), ledger))
}

#[tokio::main]
async fn main() -> Result<()> {
	let args = Args::parse();
	let api = Client::from_url(&args.rpc)
		.await
		.with_context(|| format!("connect {}", args.rpc))?;
	match args.cmd {
		Cmd::Instantiate {
			inputs,
			code,
			expected_code_hash,
			deployer,
			cluster_id: c,
			unlock_delay,
			salt,
			via_sudo_as,
			out,
		} => {
			let inp = match &inputs {
				Some(p) => {
					Some((p.parent().map(Path::to_path_buf).unwrap_or_default(), read_inputs(p)?))
				},
				None => None,
			};
			let code = match (code, &inp) {
				(Some(c), _) => c,
				(None, Some((dir, i))) => dir.join(&i.code),
				(None, None) => bail!("--code or --inputs is required"),
			};
			let expected = match (expected_code_hash, &inp) {
				(Some(h), _) => h,
				(None, Some((_, i))) => i.expected_code_hash,
				(None, None) => bail!("--expected-code-hash or --inputs is required"),
			};
			let c = match (c, &inp) {
				(Some(c), _) => c,
				(None, Some((_, i))) => i.cluster_id.clone(),
				(None, None) => bail!("--cluster-id or --inputs is required"),
			};
			let code = std::fs::read(&code).with_context(|| format!("read {}", code.display()))?;
			let salt = hex::decode(salt.trim_start_matches("0x"))?;
			let (e, address) = instantiate(
				&api,
				Deploy {
					code,
					expected,
					deployer,
					cid: cluster_id(&c)?,
					unlock: unlock_delay,
					salt,
					via_sudo_as,
				},
			)
			.await?;
			eprintln!("{} -> predicted {}; hash {}", e.description, hex0x(&address), e.call_hash);
			std::fs::write(&out, serde_json::to_vec_pretty(&e)?)?;
		},
		Cmd::Params { cluster_id: c, contract, from_defaults, out } => {
			let (e, changed) = params(&api, cluster_id(&c)?, contract, from_defaults).await?;
			eprintln!("{}; diff {changed:?}; hash {}", e.description, e.call_hash);
			std::fs::write(&out, serde_json::to_vec_pretty(&e)?)?;
		},
		Cmd::Readback { cluster_id: c, contract, expected_code_hash, before, after, out } => {
			let checks =
				readback(&api, cluster_id(&c)?, contract, expected_code_hash, before, after)
					.await?;
			for x in &checks {
				eprintln!("{} {}: {}", if x.ok { "OK  " } else { "FAIL" }, x.what, x.detail);
			}
			std::fs::write(&out, serde_json::to_vec_pretty(&checks)?)?;
			if !checks.iter().all(|c| c.ok) {
				bail!("read-back has failures");
			}
		},
		Cmd::Balance { contract, account } => {
			let (raw, ledger) = balance(&api, contract, account).await?;
			println!(
				"{}",
				serde_json::json!({"raw": raw, "ledger": ledger.map(|(t, a)| serde_json::json!({"total": t.to_string(), "active": a.to_string()}))})
			);
		},
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_bundled_mainnet_code_has_its_recorded_hash() {
		let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("mainnet");
		let i = read_inputs(&dir.join("inputs.json")).unwrap();
		let code = std::fs::read(dir.join(&i.code)).unwrap();
		assert_eq!(H256(blake2_256(&code)), i.expected_code_hash);
		assert_eq!(code.len(), 27_490);
		assert_eq!(cluster_id(&i.cluster_id).unwrap().len(), 20);
	}

	#[test]
	fn selectors_follow_the_ink_default_rule() {
		assert_eq!(hex::encode(selector(CONSTRUCTOR)), "9bae9d5e");
		assert_eq!(hex::encode(selector(GET_BALANCE)), "a40735c6");
	}

	#[test]
	fn the_diff_names_only_the_fields_that_differ() {
		let a = Value::named_composite([("x", Value::u128(1)), ("y", Value::u128(2))]);
		let b = Value::named_composite([("x", Value::u128(1)), ("y", Value::u128(3))]);
		assert_eq!(diff(&a, &b).unwrap(), vec!["y".to_string()]);
		assert!(diff(&a, &a).unwrap().is_empty());
	}

	#[test]
	fn replacing_the_contract_changes_only_that_field() {
		let acct =
			Value::unnamed_composite([Value::unnamed_composite((0..32).map(|_| Value::u128(0)))]);
		let live =
			Value::named_composite([("treasury_share", Value::u128(5)), (CONTRACT_FIELD, acct)]);
		let new = with_contract(&live, &[7u8; 32]).unwrap();
		assert_eq!(diff(&live, &new).unwrap(), vec![CONTRACT_FIELD.to_string()]);
	}
}
