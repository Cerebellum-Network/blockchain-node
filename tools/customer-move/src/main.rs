//! T-6, the customer move (designer r22). Never signs or submits.
//!
//! - `snapshot` reads every legacy `DdcCustomers::Ledger` value at the finalized head (decoded by consumed bytes),
//!   each customer's free balance and contract entry, and computes S_c, M_c, V_c and dust.
//! - `build` writes one call per customer: non-dust `sudo(batch_all([sudo_as(pallet, transfer_keep_alive(c, T)),
//!   sudo_as(c, Contracts::call(contract, V, storage_deposit_limit = S, deposit()))]))`; dust the transfer only.
//! - `status` scans finalized blocks for this tool's own calls (matched by exact bytes) and classifies every
//!   customer: pending, deposited, released, transferred-deposit-failed, or anomaly.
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
		/// TEST NETS ONLY: write this customer's move with a storage deposit limit of 0, to force the deposit
		/// element to fail.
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

#[derive(Serialize, Deserialize)]
struct CallFile {
	account: String,
	kind: String,
	call_data: String,
	call_hash: String,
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
	};
	std::fs::write(dir.join(format!("{kind}-{account}.json")), serde_json::to_vec_pretty(&f)?)?;
	Ok(f)
}

fn build(api: &Client, s: &Snapshot, dir: &Path, force_fail: Option<&str>) -> Result<usize> {
	std::fs::create_dir_all(dir)?;
	let pallet = acct(&s.pallet_account)?;
	for c in &s.customers {
		let who = acct(&c.account)?;
		let transfer = sudo_as(
			&pallet,
			call(
				"Balances",
				"transfer_keep_alive",
				vec![("dest", id(&who)), ("value", Value::u128(c.t))],
			),
		);
		if c.dust {
			write_call(
				api,
				dir,
				&c.account,
				"dust",
				&dynamic::tx("Sudo", "sudo", vec![("call", transfer)]),
			)?;
		} else {
			let batch = call(
				"Utility",
				"batch_all",
				vec![(
					"calls",
					Value::unnamed_composite([transfer, {
						let limit = if force_fail == Some(c.account.as_str()) { 0 } else { c.s };
						sudo_as(&who, deposit_call(s, c, limit)?)
					}]),
				)],
			);
			write_call(
				api,
				dir,
				&c.account,
				"move",
				&dynamic::tx("Sudo", "sudo", vec![("call", batch)]),
			)?;
		}
	}
	Ok(s.customers.len())
}

fn load_calls(dir: &Path) -> Result<BTreeMap<Vec<u8>, CallFile>> {
	let mut out = BTreeMap::new();
	for e in std::fs::read_dir(dir)? {
		let p = e?.path();
		if p.extension().and_then(|x| x.to_str()) == Some("json") {
			let f: CallFile = serde_json::from_slice(&std::fs::read(&p)?)?;
			out.insert(unhex(&f.call_data)?, f);
		}
	}
	Ok(out)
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
	for n in s.block_number..=head_number {
		let Some(h) = rpc.chain_get_block_hash(Some(n.into())).await? else { continue };
		let block = api.blocks().at(h).await?;
		for ext in block.extrinsics().await?.iter() {
			let Some(f) = calls.get(ext.call_bytes()) else { continue };
			let entry = seen
				.get_mut(&f.account)
				.ok_or_else(|| anyhow!("a call for an unknown customer"))?;
			let mut sudo_results = Vec::new();
			let mut transferred = None;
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
						let (from, to, amount) = (get("from"), get("to"), get("amount"));
						if let (Some(from), Some(to), Some(amount)) = (from, to, amount) {
							if flat_bytes(&from) == pallet && flat_bytes(&to) == acct(&f.account)? {
								transferred = amount.as_u128();
							}
						}
					},
					_ => {},
				}
			}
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
		Cmd::Build { snapshot, out_dir, force_fail_deposit } => {
			let s: Snapshot = read(&snapshot)?;
			eprintln!(
				"{} calls written",
				build(&api, &s, &out_dir, force_fail_deposit.as_deref())?
			);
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

	#[test]
	fn the_blake2_128_concat_key_ends_in_the_account() {
		let a = [5u8; 32];
		let k = [ledger_prefix(), Blake2b::<U16>::digest(a).to_vec(), a.to_vec()].concat();
		assert_eq!(&k[k.len() - 32..], &a);
	}
}
