//! T-6, the customer move (designer r22). Never signs or submits.
//!
//! - `snapshot` reads every legacy `DdcCustomers::Ledger` value at the finalized head (decoded by consumed bytes),
//!   each customer's free balance and contract entry, and computes S_c, M_c, V_c and dust.
//! - `build` packs the move into a few `sudo(utility.batch_all([..]))` calls, each sized by the runtime's own weight
//!   and length estimate against the block limits (T34). Per customer, in snapshot order: non-dust
//!   `sudo_as(pallet, transfer_keep_alive(c, T))` then `sudo_as(c, Contracts::call(contract, V, storage_deposit_limit
//!   = S, deposit()))`, the pair never split across batches; dust the transfer only. For each batch it also writes
//!   the first sudo-multisig signer's `approve_as_multi`. With `--status`, only what the read-back shows as not
//!   moved is rebuilt: pending customers in full, and a deposit-only element for a customer whose transfer landed
//!   and whose one deposit failed. A transfer that landed is never rebuilt.
//! - `status` scans finalized blocks for this tool's own calls, sent directly or inside `Multisig::as_multi`
//!   (matched by exact bytes), reads each element's `Sudo::SudoAsDone` result and each transfer's
//!   `Balances::Transfer` event, and classifies every customer: pending, deposited, released,
//!   transferred-deposit-failed, or anomaly.
//! - `retry` writes ONE deposit-only call for a customer whose transfer is final and whose only deposit failed, if
//!   the contract balance is unchanged and the customer's free balance covers V + S + ED. A transfer is never
//!   rebuilt.
//! - `finish` refuses until every customer is deposited or released, then writes
//!   `sudo(System::kill_prefix(Ledger prefix, count))`.

mod model;

use std::collections::BTreeMap;
use std::hash::Hasher;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use blake2::digest::consts::U32;
use blake2::{Blake2b, Digest};
use clap::{Parser, Subcommand};
use parity_scale_codec::{Compact, Decode, Encode};
use serde::{Deserialize, Serialize};
use subxt::backend::legacy::LegacyRpcMethods;
use subxt::backend::rpc::RpcClient;
use subxt::dynamic::{self, Value};
use subxt::ext::scale_value::{Composite, ValueDef};
use subxt::utils::H256;
use subxt::{OnlineClient, PolkadotConfig};
use twox_hash::XxHash64;

use model::{Customer, Seen, State};

type Client = OnlineClient<PolkadotConfig>;

const DEPOSIT: &str = "DdcBalancesDepositor::deposit";
const GET_BALANCE: &str = "DdcBalancesFetcher::get_balance";
const PALLET_ID: &[u8; 8] = b"accounts";
const KEYS_PAGE: u32 = 512;
const GAS_MARGIN_PCT: u64 = 50;
/// Free balance, in EDs, the deposit call needs left after value and storage deposit (check_limit).
const MIN_LEFTOVER_EDS: u128 = 2;
/// Every batch stays within this share (per mille) of the max extrinsic weight (both parts) and of the max block length.
const MAX_SHARE_PER_MILLE: u128 = 900;
const PER_MILLE: u128 = 1000;
/// pallet-multisig's account derivation: blake2_256(("modlpy/utilisuba", sorted signatories, threshold)).
const MULTISIG_ENTROPY: &[u8; 16] = b"modlpy/utilisuba";
const EXPLORER_DECODE: &str =
	"https://explorer.dev.cere.network/?rpc=wss%3A%2F%2Frpc.mainnet.cere.network%2Fws#/extrinsics/decode/";
/// A decode link longer than this is not practical to share.
const SHAREABLE_URL_CHARS: usize = 8000;
const ELEMENT_TRANSFER: &str = "transfer";
const ELEMENT_DEPOSIT: &str = "deposit";
const KIND_BATCH: &str = "batch";

#[derive(Parser)]
struct Args {
	#[arg(long)]
	rpc: String,
	#[command(subcommand)]
	cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
	Snapshot {
		#[arg(long)]
		contract: H256,
		/// The contract's minimum deposit (planck), MIN_EXISTENTIAL_DEPOSIT in contracts/customer-deposit.
		#[arg(long)]
		contract_min: u128,
		/// Storage items and bytes a NEW contract entry adds (k4: 2 items, 65 bytes); priced by the chain's
		/// Contracts::DepositPerItem / DepositPerByte.
		#[arg(long, default_value_t = 2)]
		new_entry_items: u128,
		#[arg(long, default_value_t = 65)]
		new_entry_bytes: u128,
		/// Free balance c must keep after the deposit, in EDs: M_c = max(0, k·ED + L_c − f_c) (designer r55: 2).
		/// pallet-contracts 45.0.1 check_limit (storage/meter.rs) requires free ≥ V + S + 2·ED for the deposit
		/// call; a smaller k is refused.
		#[arg(long, default_value_t = MIN_LEFTOVER_EDS)]
		leftover_eds: u128,
		#[arg(long)]
		out: PathBuf,
	},
	Build {
		#[arg(long)]
		snapshot: PathBuf,
		#[arg(long)]
		out_dir: PathBuf,
		/// Names this run's batches (`batch-<label>-NN`), so a resumed run never overwrites an earlier one.
		#[arg(long)]
		label: String,
		/// A `status` file: build only what its read-back shows as not moved. Without it, every customer.
		#[arg(long)]
		status: Option<PathBuf>,
		/// The sudo multisig's members (hex or SS58); with --threshold they must derive the chain's sudo key.
		#[arg(long, num_args = 1.., required = true)]
		members: Vec<String>,
		#[arg(long)]
		threshold: u16,
		/// The member who opens every batch's multisig operation (its approve_as_multi is written per batch).
		#[arg(long)]
		first_signer: String,
		/// TEST NETS ONLY: write this customer's deposit with a storage deposit limit of 0, to force that element
		/// to fail.
		#[arg(long)]
		force_fail_deposit: Option<String>,
	},
	Status {
		#[arg(long)]
		snapshot: PathBuf,
		#[arg(long)]
		calls_dir: PathBuf,
		#[arg(long)]
		out: PathBuf,
	},
	Retry {
		#[arg(long)]
		snapshot: PathBuf,
		#[arg(long)]
		status: PathBuf,
		#[arg(long)]
		account: String,
		#[arg(long)]
		calls_dir: PathBuf,
	},
	/// Dry-runs c's deposit from its CURRENT balance (it must already hold T, e.g. transferred-deposit-failed or a
	/// fork after the transfer) with V from k = 1 (r22) and k = 2 (r55).
	CheckMargin {
		#[arg(long)]
		snapshot: PathBuf,
		#[arg(long)]
		account: String,
	},
	Finish {
		#[arg(long)]
		snapshot: PathBuf,
		#[arg(long)]
		status: PathBuf,
		#[arg(long)]
		out: PathBuf,
	},
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
	block: String,
	block_number: u32,
	contract: String,
	pallet_account: String,
	pallet_free: u128,
	ed: u128,
	contract_min: u128,
	new_entry_deposit: u128,
	leftover_eds: u128,
	gas: (u64, u64),
	ledger_keys: usize,
	sum_t: u128,
	customers: Vec<Customer>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Element {
	account: String,
	/// `transfer` (pallet → c, T_c) or `deposit` (c → contract, V_c).
	kind: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct BatchInfo {
	weight_ref_time: u64,
	weight_proof_size: u64,
	call_bytes: usize,
	share_ref_time_per_mille: u128,
	share_proof_size_per_mille: u128,
	share_length_per_mille: u128,
	/// The first signer's `Multisig::approve_as_multi(threshold, others, None, call_hash, 0)`.
	signer1: String,
	signer1_call_data: String,
	signer1_call_hash: String,
	signer1_decode_url: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct CallFile {
	account: String,
	kind: String,
	call_data: String,
	call_hash: String,
	/// A batch's elements, in order; each emits exactly one `Sudo::SudoAsDone`.
	#[serde(default)]
	elements: Vec<Element>,
	#[serde(default)]
	batch: Option<BatchInfo>,
}

#[derive(Serialize, Deserialize)]
struct StatusFile {
	head: String,
	states: BTreeMap<String, State>,
	seen: BTreeMap<String, Seen>,
	counts: BTreeMap<String, usize>,
	pallet_drop: u128,
	transferred_sum: u128,
	ledger_keys_remaining: usize,
	/// Deposited customers whose free balance is not max(f_c, k·ED + L_c): (now, expected).
	free_mismatches: BTreeMap<String, (u128, u128)>,
	/// Batches found finalized, with the block they are in.
	#[serde(default)]
	batches_finalized: BTreeMap<String, String>,
	/// Batches found finalized without any element result: the whole batch was undone, nothing in it applied.
	#[serde(default)]
	batches_reverted: Vec<String>,
}

fn hex0x(b: &[u8]) -> String {
	format!("0x{}", hex::encode(b))
}

fn unhex(s: &str) -> Result<Vec<u8>> {
	Ok(hex::decode(s.trim_start_matches("0x"))?)
}

fn acct(s: &str) -> Result<[u8; 32]> {
	unhex(s)?.try_into().map_err(|_| anyhow!("{s} is not 32 bytes"))
}

fn blake2_256(d: &[u8]) -> [u8; 32] {
	Blake2b::<U32>::digest(d).into()
}

fn xxh64(d: &[u8], seed: u64) -> [u8; 8] {
	let mut h = XxHash64::with_seed(seed);
	h.write(d);
	h.finish().to_le_bytes()
}

fn ledger_prefix() -> Vec<u8> {
	[xxh64(b"DdcCustomers", 0), xxh64(b"DdcCustomers", 1), xxh64(b"Ledger", 0), xxh64(b"Ledger", 1)]
		.concat()
}

fn pallet_account() -> [u8; 32] {
	let mut a = [0u8; 32];
	a[..4].copy_from_slice(b"modl");
	a[4..12].copy_from_slice(PALLET_ID);
	a
}

fn selector(label: &str) -> [u8; 4] {
	blake2_256(label.as_bytes())[..4].try_into().expect("4 bytes")
}

fn call(pallet: &str, name: &str, fields: Vec<(&str, Value)>) -> Value {
	Value::unnamed_variant(pallet, [Value::named_variant(name, fields)])
}

fn id(a: &[u8; 32]) -> Value {
	Value::unnamed_variant("Id", [Value::from_bytes(a)])
}

async fn ledger_keys(rpc: &LegacyRpcMethods<PolkadotConfig>, at: H256) -> Result<Vec<Vec<u8>>> {
	let prefix = ledger_prefix();
	let mut out = Vec::new();
	let mut start: Option<Vec<u8>> = None;
	loop {
		let page = rpc.state_get_keys_paged(&prefix, KEYS_PAGE, start.as_deref(), Some(at)).await?;
		for k in &page {
			if !k.starts_with(&prefix) {
				bail!("a key outside the Ledger prefix");
			}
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

/// (free, reserved, frozen) of `System::Account`; zeros for an account that does not exist.
async fn balances(api: &Client, at: H256, a: &[u8; 32]) -> Result<(u128, u128, u128)> {
	let v = api
		.storage()
		.at(at)
		.fetch(&dynamic::storage("System", "Account", vec![Value::from_bytes(a)]))
		.await?;
	let Some(v) = v else { return Ok((0, 0, 0)) };
	let v = v.to_value()?;
	let data = named(&v, "data").ok_or_else(|| anyhow!("AccountInfo without data"))?;
	let get = |n: &str| named(data, n).and_then(|f| f.as_u128()).ok_or_else(|| anyhow!("no {n}"));
	Ok((get("free")?, get("reserved")?, get("frozen")?))
}

async fn free(api: &Client, at: H256, a: &[u8; 32]) -> Result<u128> {
	Ok(balances(api, at, a).await?.0)
}

/// What c's free balance must keep beyond ED because of its lock (see `model::plan`).
fn lock_excess(reserved: u128, frozen: u128, ed: u128) -> u128 {
	frozen.saturating_sub(reserved).saturating_sub(ed)
}

fn named<'a>(
	v: &'a subxt::ext::scale_value::Value<u32>,
	n: &str,
) -> Option<&'a subxt::ext::scale_value::Value<u32>> {
	match &v.value {
		ValueDef::Composite(Composite::Named(fs)) => {
			fs.iter().find(|(k, _)| k == n).map(|(_, v)| v)
		},
		_ => None,
	}
}

/// A ContractsApi_call dry run: (gas required, output data), or an error if it failed or reverted.
async fn dry_call(
	api: &Client,
	at: H256,
	origin: &[u8; 32],
	contract: &[u8; 32],
	value: u128,
	input: &[u8],
) -> Result<((u64, u64), Vec<u8>)> {
	let mut args = origin.encode();
	contract.encode_to(&mut args);
	value.encode_to(&mut args);
	None::<()>.encode_to(&mut args);
	None::<u128>.encode_to(&mut args);
	input.to_vec().encode_to(&mut args);
	let out: Vec<u8> = api.runtime_api().at(at).call_raw("ContractsApi_call", Some(&args)).await?;
	let mut r = &out[..];
	let _consumed = (Compact::<u64>::decode(&mut r)?.0, Compact::<u64>::decode(&mut r)?.0);
	let required = (Compact::<u64>::decode(&mut r)?.0, Compact::<u64>::decode(&mut r)?.0);
	let _kind = u8::decode(&mut r)?;
	let _amount = u128::decode(&mut r)?;
	let _debug = Vec::<u8>::decode(&mut r)?;
	if u8::decode(&mut r)? != 0 {
		bail!("the dry-run call failed: {}", dispatch_error(api, &mut r));
	}
	let flags = u32::decode(&mut r)?;
	let data = Vec::<u8>::decode(&mut r)?;
	if flags & 1 != 0 {
		bail!("the dry-run call reverted");
	}
	Ok((required, data))
}

/// A DispatchError as "Pallet::Error" for module errors, else its variant index.
fn dispatch_error(api: &Client, r: &mut &[u8]) -> String {
	match u8::decode(r) {
		Ok(3) => match (u8::decode(r), <[u8; 4]>::decode(r)) {
			(Ok(p), Ok(e)) => {
				let md = api.metadata();
				let pallet = md.pallet_by_index(p);
				let name = pallet
					.as_ref()
					.and_then(|x| x.error_variant_by_index(e[0]))
					.map(|v| v.name.clone());
				format!(
					"{}::{}",
					pallet.map(|x| x.name().to_string()).unwrap_or(p.to_string()),
					name.unwrap_or(e[0].to_string())
				)
			},
			_ => "undecodable module error".into(),
		},
		Ok(v) => format!("DispatchError variant {v}"),
		Err(_) => "undecodable".into(),
	}
}

/// The contract's `get_balance(c)` total, or `None` without an entry.
async fn contract_total(
	api: &Client,
	at: H256,
	contract: &[u8; 32],
	c: &[u8; 32],
) -> Result<Option<u128>> {
	let mut input = selector(GET_BALANCE).to_vec();
	input.extend_from_slice(c);
	let (_, data) = dry_call(api, at, c, contract, 0, &input).await?;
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

/// A deposit dry run as `who` with `value` and storage deposit limit `limit`.
async fn dry_deposit(
	api: &Client,
	at: H256,
	who: &[u8; 32],
	contract: &[u8; 32],
	value: u128,
	limit: u128,
) -> Result<()> {
	let mut args = who.encode();
	contract.encode_to(&mut args);
	value.encode_to(&mut args);
	None::<()>.encode_to(&mut args);
	Some(limit).encode_to(&mut args);
	selector(DEPOSIT).to_vec().encode_to(&mut args);
	let out: Vec<u8> = api.runtime_api().at(at).call_raw("ContractsApi_call", Some(&args)).await?;
	let mut r = &out[..];
	for _ in 0..4 {
		Compact::<u64>::decode(&mut r)?;
	}
	let _kind = u8::decode(&mut r)?;
	let _amount = u128::decode(&mut r)?;
	let _debug = Vec::<u8>::decode(&mut r)?;
	if u8::decode(&mut r)? != 0 {
		bail!("dry run FAILED: {}", dispatch_error(api, &mut r));
	}
	if u32::decode(&mut r)? & 1 != 0 {
		bail!("dry run REVERTED");
	}
	Ok(())
}

async fn constant(api: &Client, pallet: &str, name: &str) -> Result<u128> {
	api.constants()
		.at(&dynamic::constant(pallet, name))?
		.to_value()?
		.as_u128()
		.ok_or_else(|| anyhow!("{pallet}::{name} is not an integer"))
}

async fn snapshot(
	api: &Client,
	rpc: &LegacyRpcMethods<PolkadotConfig>,
	contract: [u8; 32],
	min: u128,
	items: u128,
	bytes: u128,
	leftover_eds: u128,
) -> Result<Snapshot> {
	let head = api.backend().latest_finalized_block_ref().await?.hash();
	let number = api.blocks().at(head).await?.number();
	let ed = constant(api, "Balances", "ExistentialDeposit").await?;
	let new_entry_deposit = items * constant(api, "Contracts", "DepositPerItem").await?
		+ bytes * constant(api, "Contracts", "DepositPerByte").await?;
	let pallet = pallet_account();
	let (gas, _) = dry_call(api, head, &pallet, &contract, min, &selector(DEPOSIT)).await?;
	let margin = |x: u64| x + x * GAS_MARGIN_PCT / 100;
	let keys = ledger_keys(rpc, head).await?;
	let mut customers = Vec::new();
	for k in &keys {
		let raw = rpc
			.state_get_storage(k, Some(head))
			.await?
			.ok_or_else(|| anyhow!("a Ledger key without a value"))?;
		let (owner, t) = model::decode_ledger(&raw).with_context(|| hex0x(k))?;
		if k[k.len() - 32..] != owner {
			bail!("Ledger key {} holds another owner", hex0x(k));
		}
		let (f, reserved, frozen) = balances(api, head, &owner).await?;
		let prior = contract_total(api, head, &contract, &owner).await?;
		customers.push(model::plan(
			hex0x(&owner),
			t,
			f,
			prior,
			new_entry_deposit,
			model::Keep { base: leftover_eds * ed, lock_excess: lock_excess(reserved, frozen, ed) },
			min,
		));
	}
	Ok(Snapshot {
		block: format!("{head:?}"),
		block_number: number,
		contract: hex0x(&contract),
		pallet_account: hex0x(&pallet),
		pallet_free: free(api, head, &pallet).await?,
		ed,
		contract_min: min,
		new_entry_deposit,
		leftover_eds,
		gas: (margin(gas.0), margin(gas.1)),
		ledger_keys: keys.len(),
		sum_t: customers.iter().map(|c| c.t).sum(),
		customers,
	})
}

fn deposit_call(s: &Snapshot, c: &Customer, limit: u128) -> Result<Value> {
	Ok(call(
		"Contracts",
		"call",
		vec![
			("dest", id(&acct(&s.contract)?)),
			("value", Value::u128(c.v)),
			(
				"gas_limit",
				Value::named_composite([
					("ref_time", Value::u128(s.gas.0 as u128)),
					("proof_size", Value::u128(s.gas.1 as u128)),
				]),
			),
			("storage_deposit_limit", Value::unnamed_variant("Some", [Value::u128(limit)])),
			("data", Value::from_bytes(selector(DEPOSIT))),
		],
	))
}

fn sudo_as(who: &[u8; 32], inner: Value) -> Value {
	call("Sudo", "sudo_as", vec![("who", id(who)), ("call", inner)])
}

fn write_call(
	api: &Client,
	dir: &Path,
	account: &str,
	kind: &str,
	p: &subxt::tx::DynamicPayload,
) -> Result<CallFile> {
	let data = api.tx().call_data(p)?;
	let f = CallFile {
		account: account.into(),
		kind: kind.into(),
		call_hash: hex0x(&blake2_256(&data)),
		call_data: hex0x(&data),
		elements: vec![],
		batch: None,
	};
	std::fs::write(dir.join(format!("{kind}-{account}.json")), serde_json::to_vec_pretty(&f)?)?;
	Ok(f)
}

/// An account given as 0x-hex or SS58.
fn account_arg(s: &str) -> Result<[u8; 32]> {
	if s.starts_with("0x") {
		return acct(s);
	}
	let a: subxt::utils::AccountId32 = s.parse().map_err(|e| anyhow!("{s}: {e:?}"))?;
	Ok(a.0)
}

/// pallet-multisig `multi_account_id`: blake2_256 of ("modlpy/utilisuba", sorted signatories, threshold).
fn multisig_account(members: &[[u8; 32]], threshold: u16) -> [u8; 32] {
	let mut sorted = members.to_vec();
	sorted.sort();
	blake2_256(&(MULTISIG_ENTROPY, sorted, threshold).encode())
}

fn others(members: &[[u8; 32]], who: &[u8; 32]) -> Vec<[u8; 32]> {
	let mut o: Vec<[u8; 32]> = members.iter().filter(|m| *m != who).copied().collect();
	o.sort();
	o
}

/// (max extrinsic ref_time, max extrinsic proof_size, max block length) for the normal class.
async fn limits(api: &Client) -> Result<(u64, u64, u64)> {
	let bw = api.constants().at(&dynamic::constant("System", "BlockWeights"))?.to_value()?;
	let normal = named(&bw, "per_class")
		.and_then(|p| named(p, "normal"))
		.ok_or_else(|| anyhow!("BlockWeights without per_class.normal"))?;
	let max = named(normal, "max_extrinsic").ok_or_else(|| anyhow!("no max_extrinsic"))?;
	let weight = match &max.value {
		ValueDef::Variant(v) if v.name == "Some" => {
			v.values.values().next().ok_or_else(|| anyhow!("empty max_extrinsic"))?
		},
		_ => bail!("max_extrinsic is not Some"),
	};
	let get = |n: &str| named(weight, n).and_then(|x| x.as_u128()).ok_or_else(|| anyhow!("no {n}"));
	let bl = api.constants().at(&dynamic::constant("System", "BlockLength"))?.to_value()?;
	let len = named(&bl, "max")
		.and_then(|m| named(m, "normal"))
		.and_then(|x| x.as_u128())
		.ok_or_else(|| anyhow!("BlockLength without max.normal"))?;
	Ok((get("ref_time")? as u64, get("proof_size")? as u64, len as u64))
}

/// `TransactionPaymentCallApi_query_call_info(call, len)`: the call's (ref_time, proof_size).
async fn call_weight(api: &Client, at: H256, data: &[u8]) -> Result<(u64, u64)> {
	let mut args = data.to_vec();
	(data.len() as u32).encode_to(&mut args);
	let out: Vec<u8> = api
		.runtime_api()
		.at(at)
		.call_raw("TransactionPaymentCallApi_query_call_info", Some(&args))
		.await?;
	let mut r = &out[..];
	Ok((Compact::<u64>::decode(&mut r)?.0, Compact::<u64>::decode(&mut r)?.0))
}

fn per_mille(x: u64, max: u64) -> u128 {
	x as u128 * PER_MILLE / max as u128
}

/// The elements a customer still needs. `None` without a status: the whole move. With one: only what the read-back
/// shows as not moved; a customer whose transfer landed never gets a transfer element again.
fn elements_for(c: &Customer, state: Option<&State>, seen: Option<&Seen>) -> Result<Vec<Element>> {
	let transfer = Element { account: c.account.clone(), kind: ELEMENT_TRANSFER.into() };
	let deposit = Element { account: c.account.clone(), kind: ELEMENT_DEPOSIT.into() };
	let full = if c.dust { vec![transfer] } else { vec![transfer, deposit.clone()] };
	let Some(state) = state else { return Ok(full) };
	let landed = seen.is_some_and(|x| !x.transfers.is_empty());
	Ok(match state {
		State::Pending if landed => bail!("{} is pending but a transfer landed", c.account),
		State::Pending => full,
		State::TransferredDepositFailed => vec![deposit],
		State::Deposited | State::Released => vec![],
		State::Anomaly(why) => {
			bail!("refusing: {} is an anomaly ({why}); resolve it first", c.account)
		},
	})
}

/// Checks a deposit-only element is worth sending (the same checks as `retry`); Err with the reason if not.
async fn deposit_retry_ok(api: &Client, at: H256, s: &Snapshot, c: &Customer) -> Result<()> {
	let who = acct(&c.account)?;
	let now = contract_total(api, at, &acct(&s.contract)?, &who).await?;
	if now != c.prior_contract {
		bail!("the contract balance changed ({:?} -> {now:?})", c.prior_contract);
	}
	let (f, reserved, frozen) = balances(api, at, &who).await?;
	let excess = lock_excess(reserved, frozen, s.ed);
	let need = c.v + c.s + s.leftover_eds * s.ed + excess;
	if f < need {
		bail!("free {f} does not cover V + S + {}·ED + {excess} = {need}", s.leftover_eds);
	}
	Ok(())
}

fn element_call(
	s: &Snapshot,
	c: &Customer,
	e: &Element,
	pallet: &[u8; 32],
	force_fail: Option<&str>,
) -> Result<Value> {
	let who = acct(&c.account)?;
	Ok(match e.kind.as_str() {
		ELEMENT_TRANSFER => sudo_as(
			pallet,
			call(
				"Balances",
				"transfer_keep_alive",
				vec![("dest", id(&who)), ("value", Value::u128(c.t))],
			),
		),
		ELEMENT_DEPOSIT => {
			let limit = if force_fail == Some(c.account.as_str()) { 0 } else { c.s };
			sudo_as(&who, deposit_call(s, c, limit)?)
		},
		other => bail!("unknown element kind {other}"),
	})
}

fn batch_payload(calls: Vec<Value>) -> subxt::tx::DynamicPayload {
	dynamic::tx(
		"Sudo",
		"sudo",
		vec![(
			"call",
			call("Utility", "batch_all", vec![("calls", Value::unnamed_composite(calls))]),
		)],
	)
}

struct BuildArgs<'a> {
	dir: &'a Path,
	label: &'a str,
	status: Option<&'a StatusFile>,
	members: Vec<[u8; 32]>,
	threshold: u16,
	first_signer: [u8; 32],
	force_fail: Option<&'a str>,
}

async fn build(api: &Client, s: &Snapshot, b: BuildArgs<'_>) -> Result<Vec<CallFile>> {
	std::fs::create_dir_all(b.dir)?;
	let head = api.backend().latest_finalized_block_ref().await?.hash();
	let sudo_key = api
		.storage()
		.at(head)
		.fetch(&dynamic::storage("Sudo", "Key", ()))
		.await?
		.ok_or_else(|| anyhow!("no Sudo::Key"))?;
	let sudo_key = flat_bytes(&sudo_key.to_value()?);
	if sudo_key != multisig_account(&b.members, b.threshold) {
		bail!(
			"the members with threshold {} do not derive the chain's sudo key {}",
			b.threshold,
			hex0x(&sudo_key)
		);
	}
	if !b.members.contains(&b.first_signer) {
		bail!("the first signer is not a member");
	}
	if let Some(st) = b.status {
		if st.pallet_drop != st.transferred_sum {
			bail!(
				"refusing: the pallet account fell by {} but this tool's transfers sum to {}; an unexplained outflow",
				st.pallet_drop,
				st.transferred_sum
			);
		}
	}
	let pallet = acct(&s.pallet_account)?;
	// one group per customer: its elements stay in the same batch
	let mut groups: Vec<(&Customer, Vec<Element>)> = Vec::new();
	for c in &s.customers {
		let els = elements_for(
			c,
			b.status.map(|st| &st.states[&c.account]),
			b.status.map(|st| &st.seen[&c.account]),
		)?;
		if els.is_empty() {
			continue;
		}
		if els.len() == 1 && els[0].kind == ELEMENT_DEPOSIT {
			if let Err(e) = deposit_retry_ok(api, head, s, c).await {
				eprintln!(
					"  {}: no deposit-only element ({e}); it stays transferred-deposit-failed",
					c.account
				);
				continue;
			}
		}
		groups.push((c, els));
	}
	let (max_ref, max_proof, max_len) = limits(api).await?;
	let cap = |x: u64| (x as u128 * MAX_SHARE_PER_MILLE / PER_MILLE) as u64;
	let fits = |w: (u64, u64), len: usize| {
		w.0 <= cap(max_ref) && w.1 <= cap(max_proof) && len as u64 <= cap(max_len)
	};
	let mut batches: Vec<Vec<(&Customer, Element)>> = Vec::new();
	let mut current: Vec<(&Customer, Element)> = Vec::new();
	for (c, els) in groups {
		let mut trial = current.clone();
		trial.extend(els.iter().map(|e| (c, e.clone())));
		let calls = trial
			.iter()
			.map(|(c, e)| element_call(s, c, e, &pallet, b.force_fail))
			.collect::<Result<Vec<_>>>()?;
		let data = api.tx().call_data(&batch_payload(calls))?;
		if fits(call_weight(api, head, &data).await?, data.len()) {
			current = trial;
		} else if current.is_empty() {
			bail!("{}'s elements alone do not fit one extrinsic", c.account);
		} else {
			batches.push(std::mem::take(&mut current));
			current.extend(els.into_iter().map(|e| (c, e)));
		}
	}
	if !current.is_empty() {
		batches.push(current);
	}
	let mut out = Vec::new();
	let others1 = others(&b.members, &b.first_signer);
	for (n, batch) in batches.iter().enumerate() {
		let name = format!("batch-{}-{:02}", b.label, n + 1);
		let calls = batch
			.iter()
			.map(|(c, e)| element_call(s, c, e, &pallet, b.force_fail))
			.collect::<Result<Vec<_>>>()?;
		let data = api.tx().call_data(&batch_payload(calls))?;
		let (r, p) = call_weight(api, head, &data).await?;
		if !fits((r, p), data.len()) {
			bail!("{name} does not fit after packing");
		}
		let hash = blake2_256(&data);
		let approve = dynamic::tx(
			"Multisig",
			"approve_as_multi",
			vec![
				("threshold", Value::u128(b.threshold as u128)),
				(
					"other_signatories",
					Value::unnamed_composite(others1.iter().map(Value::from_bytes)),
				),
				("maybe_timepoint", Value::unnamed_variant("None", [])),
				("call_hash", Value::from_bytes(hash)),
				(
					"max_weight",
					Value::named_composite([
						("ref_time", Value::u128(0)),
						("proof_size", Value::u128(0)),
					]),
				),
			],
		);
		let approve_data = api.tx().call_data(&approve)?;
		let url = format!("{EXPLORER_DECODE}{}", hex0x(&approve_data));
		let f = CallFile {
			account: "-".into(),
			kind: KIND_BATCH.into(),
			call_hash: hex0x(&hash),
			call_data: hex0x(&data),
			elements: batch.iter().map(|(_, e)| e.clone()).collect(),
			batch: Some(BatchInfo {
				weight_ref_time: r,
				weight_proof_size: p,
				call_bytes: data.len(),
				share_ref_time_per_mille: per_mille(r, max_ref),
				share_proof_size_per_mille: per_mille(p, max_proof),
				share_length_per_mille: per_mille(data.len() as u64, max_len),
				signer1: hex0x(&b.first_signer),
				signer1_call_hash: hex0x(&blake2_256(&approve_data)),
				signer1_call_data: hex0x(&approve_data),
				signer1_decode_url: (url.len() <= SHAREABLE_URL_CHARS).then_some(url),
			}),
		};
		std::fs::write(b.dir.join(format!("{name}.json")), serde_json::to_vec_pretty(&f)?)?;
		std::fs::write(b.dir.join(format!("{name}.call.hex")), format!("{}\n", f.call_data))?;
		out.push(f);
	}
	Ok(out)
}

/// This tool's call files in `dir`, by call data, each with its file stem.
fn load_calls(dir: &Path) -> Result<BTreeMap<Vec<u8>, (String, CallFile)>> {
	let mut out = BTreeMap::new();
	for e in std::fs::read_dir(dir)? {
		let p = e?.path();
		if p.extension().and_then(|x| x.to_str()) == Some("json") {
			let f: CallFile = serde_json::from_slice(&std::fs::read(&p)?)?;
			let stem = p.file_stem().and_then(|x| x.to_str()).unwrap_or("?").to_string();
			out.insert(unhex(&f.call_data)?, (stem, f));
		}
	}
	Ok(out)
}

/// The call inside `Multisig::as_multi(threshold, other_signatories, maybe_timepoint, call, max_weight)`, as the
/// bytes from its start to the end of the extrinsic's call (the max_weight follows it). `None` for another call.
fn as_multi_inner(call_bytes: &[u8], as_multi_index: (u8, u8)) -> Option<&[u8]> {
	if call_bytes.len() < 2 || (call_bytes[0], call_bytes[1]) != as_multi_index {
		return None;
	}
	let mut r = &call_bytes[2..];
	let _threshold = u16::decode(&mut r).ok()?;
	let _others = Vec::<[u8; 32]>::decode(&mut r).ok()?;
	let _timepoint = Option::<(u32, u32)>::decode(&mut r).ok()?;
	Some(r)
}

/// The call this extrinsic carries that is one of `calls`: its own bytes, or the call inside `as_multi`, followed
/// there by exactly a max_weight (two compacts).
fn match_call<'a>(
	ext_call: &[u8],
	as_multi_index: Option<(u8, u8)>,
	calls: &'a BTreeMap<Vec<u8>, (String, CallFile)>,
) -> Option<&'a (String, CallFile)> {
	if let Some(f) = calls.get(ext_call) {
		return Some(f);
	}
	let inner = as_multi_inner(ext_call, as_multi_index?)?;
	calls.iter().find_map(|(data, f)| {
		let mut rest = inner.strip_prefix(data.as_slice())?;
		Compact::<u64>::decode(&mut rest).ok()?;
		Compact::<u64>::decode(&mut rest).ok()?;
		rest.is_empty().then_some(f)
	})
}

/// One finalized batch's evidence, applied to `seen`: each element's SudoAsDone result in order, and each
/// successful transfer's amount from its `Balances::Transfer { from: pallet, to: c }` event. Returns false when the
/// batch shows no element result at all (undone as a whole: nothing in it applied).
fn apply_batch(
	f: &CallFile,
	results: &[bool],
	transfers: &mut Vec<([u8; 32], u128)>,
	seen: &mut BTreeMap<String, Seen>,
) -> Result<bool> {
	if results.is_empty() {
		return Ok(false);
	}
	if results.len() != f.elements.len() {
		bail!("{} element results for {} elements", results.len(), f.elements.len());
	}
	for (e, ok) in f.elements.iter().zip(results) {
		let entry = seen
			.get_mut(&e.account)
			.ok_or_else(|| anyhow!("a batch element for an unknown customer"))?;
		match (e.kind.as_str(), ok) {
			(ELEMENT_TRANSFER, true) => {
				let to = acct(&e.account)?;
				let i = transfers.iter().position(|(t, _)| *t == to).ok_or_else(|| {
					anyhow!("{}'s transfer element without its Transfer event", e.account)
				})?;
				entry.transfers.push(transfers.remove(i).1);
			},
			(ELEMENT_TRANSFER, false) => entry.transfer_failures += 1,
			(ELEMENT_DEPOSIT, ok) => entry.deposits.push(*ok),
			(other, _) => bail!("unknown element kind {other}"),
		}
	}
	Ok(true)
}

fn flat_bytes(v: &subxt::ext::scale_value::Value<u32>) -> Vec<u8> {
	fn walk(v: &subxt::ext::scale_value::Value<u32>, out: &mut Vec<u8>) {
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

fn sudo_ok(fields: &Composite<u32>) -> bool {
	fields
		.values()
		.next()
		.is_some_and(|v| matches!(&v.value, ValueDef::Variant(var) if var.name == "Ok"))
}

async fn status(
	api: &Client,
	rpc: &LegacyRpcMethods<PolkadotConfig>,
	s: &Snapshot,
	dir: &Path,
) -> Result<StatusFile> {
	let calls = load_calls(dir)?;
	let head = api.backend().latest_finalized_block_ref().await?.hash();
	let head_number = api.blocks().at(head).await?.number();
	let pallet = acct(&s.pallet_account)?;
	let mut seen: BTreeMap<String, Seen> =
		s.customers.iter().map(|c| (c.account.clone(), Seen::default())).collect();
	let md = api.metadata();
	let as_multi_index = md
		.pallet_by_name("Multisig")
		.and_then(|p| p.call_variant_by_name("as_multi").map(|v| (p.index(), v.index)));
	let mut batches_finalized = BTreeMap::new();
	let mut batches_reverted = Vec::new();
	for n in s.block_number..=head_number {
		let Some(h) = rpc.chain_get_block_hash(Some(n.into())).await? else { continue };
		let block = api.blocks().at(h).await?;
		for ext in block.extrinsics().await?.iter() {
			let Some((name, f)) = match_call(ext.call_bytes(), as_multi_index, &calls) else {
				continue;
			};
			let mut sudo_results = Vec::new();
			// (to, amount) of every Transfer from the pallet account in this extrinsic, in order
			let mut pallet_transfers: Vec<([u8; 32], u128)> = Vec::new();
			for ev in ext.events().await?.iter() {
				let ev = ev?;
				match (ev.pallet_name(), ev.variant_name()) {
					("Sudo", "SudoAsDone") => sudo_results.push(sudo_ok(&ev.field_values()?)),
					("Balances", "Transfer") => {
						let v = ev.field_values()?;
						let get = |n: &str| match &v {
							Composite::Named(fs) => {
								fs.iter().find(|(k, _)| k == n).map(|(_, x)| x.clone())
							},
							_ => None,
						};
						if let (Some(from), Some(to), Some(amount)) =
							(get("from"), get("to"), get("amount"))
						{
							if flat_bytes(&from) == pallet {
								let to: [u8; 32] = flat_bytes(&to)
									.try_into()
									.map_err(|_| anyhow!("a Transfer to a non-32-byte account"))?;
								pallet_transfers.push((
									to,
									amount.as_u128().ok_or_else(|| anyhow!("a Transfer amount"))?,
								));
							}
						}
					},
					_ => {},
				}
			}
			if f.kind == KIND_BATCH {
				batches_finalized.insert(name.clone(), format!("#{n}"));
				if !apply_batch(f, &sudo_results, &mut pallet_transfers, &mut seen)? {
					batches_reverted.push(name.clone());
				}
				continue;
			}
			let entry = seen
				.get_mut(&f.account)
				.ok_or_else(|| anyhow!("a call for an unknown customer"))?;
			let to = acct(&f.account)?;
			let transferred = pallet_transfers.iter().find(|(t, _)| *t == to).map(|(_, a)| *a);
			match f.kind.as_str() {
				"move" | "dust" => {
					if sudo_results.first() == Some(&false) {
						entry.transfer_failures += 1;
					}
					if sudo_results.first() == Some(&true) {
						entry.transfers.push(transferred.ok_or_else(|| {
							anyhow!("a transfer element without its Transfer event")
						})?);
					}
					if f.kind == "move" {
						if let Some(ok) = sudo_results.get(1) {
							entry.deposits.push(*ok);
						}
					}
				},
				"retry" => entry.deposits.push(sudo_results.first() == Some(&true)),
				_ => bail!("unknown call kind {}", f.kind),
			}
		}
	}
	let contract = acct(&s.contract)?;
	let mut states = BTreeMap::new();
	let mut counts: BTreeMap<String, usize> = BTreeMap::new();
	let mut transferred_sum = 0u128;
	for c in &s.customers {
		let sn = &seen[&c.account];
		transferred_sum += sn.transfers.iter().sum::<u128>();
		let now = contract_total(api, head, &contract, &acct(&c.account)?).await?;
		let st = model::classify(c, sn, now);
		let key = match &st {
			State::Anomaly(_) => "Anomaly".to_string(),
			other => format!("{other:?}"),
		};
		*counts.entry(key).or_default() += 1;
		states.insert(c.account.clone(), st);
	}
	let mut free_mismatches = BTreeMap::new();
	for c in &s.customers {
		if states[&c.account] == State::Deposited {
			let now = free(api, head, &acct(&c.account)?).await?;
			let expected = c.f.max(s.leftover_eds * s.ed + c.lock_excess);
			if now != expected {
				free_mismatches.insert(c.account.clone(), (now, expected));
			}
		}
	}
	Ok(StatusFile {
		head: format!("{head:?}"),
		states,
		seen,
		counts,
		pallet_drop: s.pallet_free.saturating_sub(free(api, head, &pallet).await?),
		transferred_sum,
		ledger_keys_remaining: ledger_keys(rpc, head).await?.len(),
		free_mismatches,
		batches_finalized,
		batches_reverted,
	})
}

async fn retry(
	api: &Client,
	s: &Snapshot,
	st: &StatusFile,
	account: &str,
	dir: &Path,
) -> Result<CallFile> {
	let c = s
		.customers
		.iter()
		.find(|c| c.account == account)
		.ok_or_else(|| anyhow!("{account} is not in the snapshot"))?;
	match st.states.get(account) {
		Some(State::TransferredDepositFailed) => {},
		other => bail!("refusing: {account} is {other:?}, not transferred-with-one-failed-deposit"),
	}
	let head = api.backend().latest_finalized_block_ref().await?.hash();
	let who = acct(account)?;
	let now = contract_total(api, head, &acct(&s.contract)?, &who).await?;
	if now != c.prior_contract {
		bail!("refusing: the contract balance changed ({:?} -> {now:?})", c.prior_contract);
	}
	let (f, reserved, frozen) = balances(api, head, &who).await?;
	let excess = lock_excess(reserved, frozen, s.ed);
	let need = c.v + c.s + s.leftover_eds * s.ed + excess;
	if f < need {
		if excess > 0 {
			bail!(
				"refusing: {account} has a lock (frozen {frozen}, reserved {reserved}): free {f} does not cover \
				 V + S + {}·ED + {excess} = {need}, so a retry would fail. It stays released (balance locked)",
				s.leftover_eds
			);
		}
		bail!("refusing: free {f} does not cover V + S + {}·ED = {need}", s.leftover_eds);
	}
	write_call(
		api,
		dir,
		account,
		"retry",
		&dynamic::tx("Sudo", "sudo", vec![("call", sudo_as(&who, deposit_call(s, c, c.s)?))]),
	)
}

fn read<T: for<'de> Deserialize<'de>>(p: &Path) -> Result<T> {
	serde_json::from_slice(&std::fs::read(p).with_context(|| format!("read {}", p.display()))?)
		.map_err(Into::into)
}

#[tokio::main]
async fn main() -> Result<()> {
	let args = Args::parse();
	let api = Client::from_url(&args.rpc)
		.await
		.with_context(|| format!("connect {}", args.rpc))?;
	let rpc = LegacyRpcMethods::<PolkadotConfig>::new(RpcClient::from_url(&args.rpc).await?);
	match args.cmd {
		Cmd::Snapshot {
			contract,
			contract_min,
			new_entry_items,
			new_entry_bytes,
			leftover_eds,
			out,
		} => {
			if leftover_eds < MIN_LEFTOVER_EDS {
				bail!("--leftover-eds {leftover_eds} is below {MIN_LEFTOVER_EDS}: deposits would fail (designer r55)");
			}
			let s = snapshot(
				&api,
				&rpc,
				contract.0,
				contract_min,
				new_entry_items,
				new_entry_bytes,
				leftover_eds,
			)
			.await?;
			let dust = s.customers.iter().filter(|c| c.dust).count();
			let locked: Vec<_> =
				s.customers.iter().filter(|c| c.locked).map(|c| &c.account).collect();
			eprintln!(
				"{} ledgers at #{}: {} non-dust, {} dust ({} of them released (balance locked): {:?}); sum T {}; pallet free {}; new-entry deposit {}",
				s.ledger_keys,
				s.block_number,
				s.customers.len() - dust,
				dust,
				locked.len(),
				locked,
				s.sum_t,
				s.pallet_free,
				s.new_entry_deposit
			);
			std::fs::write(&out, serde_json::to_vec_pretty(&s)?)?;
		},
		Cmd::Build {
			snapshot,
			out_dir,
			label,
			status,
			members,
			threshold,
			first_signer,
			force_fail_deposit,
		} => {
			let s: Snapshot = read(&snapshot)?;
			let st: Option<StatusFile> = status.as_deref().map(read).transpose()?;
			let batches = build(
				&api,
				&s,
				BuildArgs {
					dir: &out_dir,
					label: &label,
					status: st.as_ref(),
					members: members
						.iter()
						.map(String::as_str)
						.map(account_arg)
						.collect::<Result<_>>()?,
					threshold,
					first_signer: account_arg(&first_signer)?,
					force_fail: force_fail_deposit.as_deref(),
				},
			)
			.await?;
			let elements: usize = batches.iter().map(|f| f.elements.len()).sum();
			eprintln!(
				"{} batches, {elements} elements (= signing rounds: {})",
				batches.len(),
				batches.len()
			);
			for (n, f) in batches.iter().enumerate() {
				let b = f.batch.as_ref().expect("a batch");
				eprintln!(
					"  batch-{label}-{:02}: {} elements, {} B, ref_time {}‰, proof_size {}‰, length {}‰, hash {}",
					n + 1,
					f.elements.len(),
					b.call_bytes,
					b.share_ref_time_per_mille,
					b.share_proof_size_per_mille,
					b.share_length_per_mille,
					f.call_hash
				);
			}
		},
		Cmd::Status { snapshot, calls_dir, out } => {
			let s: Snapshot = read(&snapshot)?;
			let st = status(&api, &rpc, &s, &calls_dir).await?;
			eprintln!(
				"{:?}; transferred {} of sum T {}; pallet fell by {}; ledger keys left {}",
				st.counts, st.transferred_sum, s.sum_t, st.pallet_drop, st.ledger_keys_remaining
			);
			for (a, state) in &st.states {
				if matches!(state, State::Anomaly(_) | State::TransferredDepositFailed) {
					eprintln!("  {a}: {state:?}");
				}
			}
			for c in s.customers.iter().filter(|c| c.locked) {
				eprintln!("  {}: {:?} (balance locked)", c.account, st.states[&c.account]);
			}
			std::fs::write(&out, serde_json::to_vec_pretty(&st)?)?;
		},
		Cmd::Retry { snapshot, status, account, calls_dir } => {
			let s: Snapshot = read(&snapshot)?;
			let st: StatusFile = read(&status)?;
			let f = retry(&api, &s, &st, &account, &calls_dir).await?;
			eprintln!("retry for {account}: hash {}", f.call_hash);
		},
		Cmd::CheckMargin { snapshot, account } => {
			let s: Snapshot = read(&snapshot)?;
			let c = s
				.customers
				.iter()
				.find(|c| c.account == account)
				.ok_or_else(|| anyhow!("{account} not in the snapshot"))?;
			let head = api.backend().latest_finalized_block_ref().await?.hash();
			let who = acct(&account)?;
			let contract = acct(&s.contract)?;
			for k in [1u128, 2] {
				let m = (k * s.ed).saturating_sub(c.f);
				let v = c.t.saturating_sub(c.s).saturating_sub(m);
				let r = dry_deposit(&api, head, &who, &contract, v, c.s).await;
				println!(
					"k={k}: M={m} V={v} -> {}",
					match r {
						Ok(()) => "dry run OK".to_string(),
						Err(e) => format!("{e}"),
					}
				);
			}
		},
		Cmd::Finish { snapshot, status, out } => {
			let s: Snapshot = read(&snapshot)?;
			let st: StatusFile = read(&status)?;
			let open: Vec<_> = st
				.states
				.iter()
				.filter(|(_, x)| !matches!(x, State::Deposited | State::Released))
				.collect();
			if !open.is_empty() {
				bail!(
					"refusing kill_prefix: {} customers not deposited or released: {:?}",
					open.len(),
					open
				);
			}
			let p = dynamic::tx(
				"Sudo",
				"sudo",
				vec![(
					"call",
					call(
						"System",
						"kill_prefix",
						vec![
							("prefix", Value::from_bytes(ledger_prefix())),
							("subkeys", Value::u128(s.ledger_keys as u128)),
						],
					),
				)],
			);
			let data = api.tx().call_data(&p)?;
			let f = CallFile {
				account: "-".into(),
				kind: "kill_prefix".into(),
				call_hash: hex0x(&blake2_256(&data)),
				call_data: hex0x(&data),
				elements: vec![],
				batch: None,
			};
			eprintln!("kill_prefix of {} Ledger keys: hash {}", s.ledger_keys, f.call_hash);
			std::fs::write(&out, serde_json::to_vec_pretty(&f)?)?;
		},
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use blake2::digest::consts::U16;

	use super::*;

	#[test]
	fn the_ledger_prefix_and_pallet_account_are_the_known_values() {
		assert_eq!(
			hex::encode(&ledger_prefix()[..16]),
			hex::encode([xxh64(b"DdcCustomers", 0), xxh64(b"DdcCustomers", 1)].concat())
		);
		assert_eq!(&pallet_account()[..12], b"modlaccounts");
		assert_eq!(hex::encode(selector(DEPOSIT)), "2d1d8745");
	}

	const MAINNET_LEDGERS: usize = 535;
	const MAINNET_LEDGERS_TOTAL: u128 = 276_423_050_915_189;

	#[test]
	fn every_mainnet_ledger_decodes_and_sums_to_the_known_total() {
		let fixture: serde_json::Value =
			serde_json::from_str(include_str!("../fixtures/mainnet_DdcCustomers_Ledger.json"))
				.unwrap();
		let entries = fixture["entries"].as_array().unwrap();
		assert_eq!(entries.len(), MAINNET_LEDGERS);
		let mut sum = 0u128;
		for e in entries {
			let key = hex::decode(e["key"].as_str().unwrap().trim_start_matches("0x")).unwrap();
			let raw = hex::decode(e["value"].as_str().unwrap().trim_start_matches("0x")).unwrap();
			let (owner, t) = model::decode_ledger(&raw).unwrap();
			let expected =
				[ledger_prefix(), Blake2b::<U16>::digest(owner).to_vec(), owner.to_vec()].concat();
			assert_eq!(key, expected);
			sum += t;
		}
		assert_eq!(sum, MAINNET_LEDGERS_TOTAL);
	}

	const MEMBERS: [&str; 4] = [
		"0x1427a7d72e300fe7eec8bcdc691ad6ca5c21c610f9e313634e25e47b6f3f434e",
		"0x22028aed8ca26d1367441a9dfc9cee9cc1e63da36d925505974760ff0045c844",
		"0xa02246bc69a079696584d4fb539fadcc6d26aea73c9422b1ecf2b02f91ac1e70",
		"0xf25a2dc4993922c28a1c96f733bee6e4edb7184c30d8caf4c46cb962e62c1430",
	];
	const MAINNET_SUDO: &str = "0xfd65e09afde7235bcb0e73728653a885c2b42c8458c88b7c93dcc722c4803c71";

	#[test]
	fn the_mainnet_sudo_members_with_threshold_3_derive_the_sudo_key() {
		let m: Vec<[u8; 32]> = MEMBERS.iter().map(|x| acct(x).unwrap()).collect();
		assert_eq!(hex0x(&multisig_account(&m, 3)), MAINNET_SUDO);
		let mut shuffled = m.clone();
		shuffled.reverse();
		assert_eq!(hex0x(&multisig_account(&shuffled, 3)), MAINNET_SUDO);
		assert_ne!(hex0x(&multisig_account(&m, 2)), MAINNET_SUDO);
		assert_ne!(hex0x(&multisig_account(&m[..3], 3)), MAINNET_SUDO);
		assert_eq!(
			account_arg("6VEsLYHNFvAEuA8YiJFcecZEhz73jADXpiYzi4ykVdXrcvtj").unwrap(),
			acct(MAINNET_SUDO).unwrap()
		);
	}

	fn as_multi_bytes(
		index: (u8, u8),
		timepoint: Option<(u32, u32)>,
		call: &[u8],
		weight: (u64, u64),
	) -> Vec<u8> {
		let mut v = vec![index.0, index.1];
		3u16.encode_to(&mut v);
		vec![[1u8; 32], [2u8; 32], [3u8; 32]].encode_to(&mut v);
		timepoint.encode_to(&mut v);
		v.extend_from_slice(call);
		Compact(weight.0).encode_to(&mut v);
		Compact(weight.1).encode_to(&mut v);
		v
	}

	fn file(elements: Vec<(&str, &str)>) -> CallFile {
		CallFile {
			account: "-".into(),
			kind: KIND_BATCH.into(),
			call_data: "0x".into(),
			call_hash: "0x".into(),
			elements: elements
				.into_iter()
				.map(|(a, k)| Element { account: a.into(), kind: k.into() })
				.collect(),
			batch: None,
		}
	}

	#[test]
	fn a_batch_is_found_inside_as_multi_or_sent_directly_and_nothing_else_matches() {
		let batch = vec![0x0e, 0x00, 0x29, 0x02, 0x08, 0xaa, 0xbb];
		let mut calls = BTreeMap::new();
		calls.insert(batch.clone(), ("batch-a-01".to_string(), file(vec![])));
		let idx = (0x1f, 0x01);
		assert!(match_call(&batch, Some(idx), &calls).is_some());
		for tp in [None, Some((28_327_620, 1))] {
			let wrapped = as_multi_bytes(idx, tp, &batch, (324_176_445_360, 7_004_044));
			assert_eq!(
				match_call(&wrapped, Some(idx), &calls).map(|x| x.0.as_str()),
				Some("batch-a-01")
			);
		}
		let mut trailing = as_multi_bytes(idx, None, &batch, (1, 2));
		trailing.push(0);
		assert!(match_call(&trailing, Some(idx), &calls).is_none());
		let other_call = as_multi_bytes((0x1f, 0x02), None, &batch, (1, 2));
		assert!(match_call(&other_call, Some(idx), &calls).is_none());
		let mut longer = batch.clone();
		longer.push(0xcc);
		assert!(
			match_call(&as_multi_bytes(idx, None, &longer, (1, 2)), Some(idx), &calls).is_none()
		);
	}

	fn hexacct(b: u8) -> String {
		hex0x(&[b; 32])
	}

	#[test]
	fn each_element_result_goes_to_its_customer_and_a_transfer_needs_its_event() {
		let (a, b) = (hexacct(0xa), hexacct(0xb));
		let f = file(vec![(&a, ELEMENT_TRANSFER), (&a, ELEMENT_DEPOSIT), (&b, ELEMENT_TRANSFER)]);
		let mut seen: BTreeMap<String, Seen> =
			[(a.clone(), Seen::default()), (b.clone(), Seen::default())].into();
		let mut transfers = vec![([0xb; 32], 5), ([0xa; 32], 10)];
		assert!(apply_batch(&f, &[true, false, true], &mut transfers, &mut seen).unwrap());
		assert_eq!(
			(seen[&a].transfers.clone(), seen[&a].deposits.clone()),
			(vec![10], vec![false])
		);
		assert_eq!(seen[&b].transfers, vec![5]);
		// an undone batch leaves no element result and no evidence
		let mut fresh: BTreeMap<String, Seen> =
			[(a.clone(), Seen::default()), (b.clone(), Seen::default())].into();
		assert!(!apply_batch(&f, &[], &mut vec![], &mut fresh).unwrap());
		assert!(fresh[&a].transfers.is_empty() && fresh[&a].deposits.is_empty());
		// a successful transfer element must have its Transfer event; result counts must match the elements
		assert!(
			apply_batch(&f, &[true, true, true], &mut vec![([0xb; 32], 5)], &mut fresh).is_err()
		);
		assert!(apply_batch(&f, &[true], &mut vec![], &mut fresh).is_err());
		// a failed transfer element is counted, never taken as moved
		let mut failed: BTreeMap<String, Seen> =
			[(a.clone(), Seen::default()), (b.clone(), Seen::default())].into();
		let t = file(vec![(&a, ELEMENT_TRANSFER)]);
		assert!(apply_batch(&t, &[false], &mut vec![], &mut failed).unwrap());
		assert_eq!((failed[&a].transfers.len(), failed[&a].transfer_failures), (0, 1));
	}

	fn customer(dust: bool) -> Customer {
		Customer {
			account: hexacct(0xc),
			t: 10,
			f: 0,
			prior_contract: None,
			s: 0,
			m: 0,
			v: 5,
			dust,
			lock_excess: 0,
			locked: false,
		}
	}

	#[test]
	fn a_resumed_run_rebuilds_only_what_did_not_move_and_never_a_landed_transfer() {
		let kinds = |v: Vec<Element>| v.into_iter().map(|e| e.kind).collect::<Vec<_>>();
		let c = customer(false);
		let d = customer(true);
		assert_eq!(
			kinds(elements_for(&c, None, None).unwrap()),
			[ELEMENT_TRANSFER, ELEMENT_DEPOSIT]
		);
		assert_eq!(kinds(elements_for(&d, None, None).unwrap()), [ELEMENT_TRANSFER]);
		let none = Seen::default();
		let landed = Seen { transfers: vec![10], ..Default::default() };
		assert_eq!(
			kinds(elements_for(&c, Some(&State::Pending), Some(&none)).unwrap()),
			[ELEMENT_TRANSFER, ELEMENT_DEPOSIT]
		);
		assert_eq!(
			kinds(elements_for(&c, Some(&State::TransferredDepositFailed), Some(&landed)).unwrap()),
			[ELEMENT_DEPOSIT]
		);
		for st in [State::Deposited, State::Released] {
			assert!(elements_for(&c, Some(&st), Some(&landed)).unwrap().is_empty());
		}
		assert!(elements_for(&c, Some(&State::Pending), Some(&landed)).is_err());
		assert!(elements_for(&c, Some(&State::Anomaly("x".into())), Some(&landed)).is_err());
		// whatever the state, a customer with a landed transfer never gets a transfer element again
		for st in
			[State::Pending, State::TransferredDepositFailed, State::Deposited, State::Released]
		{
			if let Ok(els) = elements_for(&c, Some(&st), Some(&landed)) {
				assert!(els.iter().all(|e| e.kind != ELEMENT_TRANSFER), "{st:?}");
			}
		}
	}

	#[test]
	fn the_blake2_128_concat_key_ends_in_the_account() {
		let a = [5u8; 32];
		let k = [ledger_prefix(), Blake2b::<U16>::digest(a).to_vec(), a.to_vec()].concat();
		assert_eq!(&k[k.len() - 32..], &a);
	}
}
