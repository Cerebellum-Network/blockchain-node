//! Pre-E cleanup under the CURRENT index map (T-4). Every call is encoded against the live metadata of the chain
//! it is read from, so pallet/call indices are whatever that chain uses. Never signs or submits.
//!
//! `verify` re-reads every target of the targets file on chain. `encode` refuses if any target is missing and
//! writes one file per act:
//!   a  sudo(batch_all([Referenda::cancel, refund_decision_deposit, refund_submission_deposit]))
//!   b  sudo(force_batch([Scheduler::cancel(when, i) for every task in each named agenda]))
//!   c  sudo(Whitelist::remove_whitelisted_call(hash))
//!   d  sudo(force_batch([Preimage::unnote_preimage(h) for each named preimage]))
//!   e  TechComm::close(hash, index, weight bound, length bound)   (any signed account)
//!   f  sudo(force_batch([sudo_as(depositor, Multisig::cancel_as_multi(..)) for every multisig]))
//!   g  sudo(sudo_as(vault, Balances::transfer_all(Treasury, keep_alive = false)))
//! `readback` checks one act's acceptance between a block before and a block after its inclusion.

mod targets;

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use blake2::digest::consts::U32;
use blake2::{Blake2b, Digest};
use clap::{Parser, Subcommand, ValueEnum};
use parity_scale_codec::{Compact, Decode, Encode};
use serde::Serialize;
use subxt::dynamic::{self, Value};
use subxt::ext::scale_value::{Composite, ValueDef};
use subxt::utils::H256;
use subxt::{OnlineClient, PolkadotConfig};

use targets::{ss58, Targets};

type Client = OnlineClient<PolkadotConfig>;
type DValue = subxt::ext::scale_value::Value<u32>;

/// Mainnet's agendas whose calls predate the index change (r10 §10.3).
const DEFAULT_AGENDAS: &[u32] = &[13_896_000, 14_227_200];
/// ReferendumInfo::Ongoing and ::Cancelled variant indices.
const REFERENDUM_ONGOING: u8 = 0;
const REFERENDUM_CANCELLED: u8 = 3;

#[derive(Clone, Copy, PartialEq, ValueEnum, Debug, Serialize)]
enum Act {
	A,
	B,
	C,
	D,
	E,
	F,
	G,
}

#[derive(Parser)]
struct Args {
	#[arg(long)]
	rpc: String,
	#[arg(long)]
	targets: PathBuf,
	/// Preimages to unnote in act d (full hashes).
	#[arg(long = "preimage", num_args = 1)]
	preimages: Vec<H256>,
	/// Scheduler agendas to cancel in act b.
	#[arg(long = "agenda", num_args = 1)]
	agendas: Vec<u32>,
	#[command(subcommand)]
	cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
	/// Status, requesters and (for set_code) the wasm's blake2 of every preimage in the targets file.
	Preimages {
		#[arg(long)]
		at: Option<H256>,
		#[arg(long)]
		out: PathBuf,
	},
	/// sudo(force_batch([Preimage::unrequest_preimage(hash) × count])); refused while any live referrer exists.
	Unrequest {
		#[arg(long)]
		hash: H256,
		#[arg(long)]
		out: PathBuf,
	},
	Verify {
		#[arg(long)]
		out: PathBuf,
	},
	Encode {
		#[arg(long)]
		out_dir: PathBuf,
	},
	Readback {
		#[arg(long, value_enum)]
		act: Act,
		#[arg(long)]
		before: H256,
		#[arg(long)]
		after: H256,
		#[arg(long)]
		out: PathBuf,
	},
}

fn blake2_256(d: &[u8]) -> [u8; 32] {
	Blake2b::<U32>::digest(d).into()
}

fn hex0x(b: &[u8]) -> String {
	format!("0x{}", hex::encode(b))
}

fn call(pallet: &str, name: &str, fields: Vec<(&str, Value)>) -> Value {
	Value::unnamed_variant(pallet, [Value::named_variant(name, fields)])
}

fn id(acc: &[u8; 32]) -> Value {
	Value::unnamed_variant("Id", [Value::from_bytes(acc)])
}

fn field<'a>(v: &'a DValue, name: &str) -> Option<&'a DValue> {
	match &v.value {
		ValueDef::Composite(Composite::Named(fs)) => {
			fs.iter().find(|(n, _)| n == name).map(|(_, v)| v)
		},
		ValueDef::Variant(var) => match &var.values {
			Composite::Named(fs) => fs.iter().find(|(n, _)| n == name).map(|(_, v)| v),
			_ => None,
		},
		_ => None,
	}
}

fn as_u128(v: &DValue) -> Option<u128> {
	v.as_u128()
}

async fn raw(
	api: &Client,
	at: H256,
	pallet: &str,
	item: &str,
	keys: Vec<Value>,
) -> Result<Option<Vec<u8>>> {
	let addr = dynamic::storage(pallet, item, keys);
	Ok(api.storage().at(at).fetch(&addr).await?.map(|v| v.encoded().to_vec()))
}

async fn value(
	api: &Client,
	at: H256,
	pallet: &str,
	item: &str,
	keys: Vec<Value>,
) -> Result<Option<DValue>> {
	let addr = dynamic::storage(pallet, item, keys);
	match api.storage().at(at).fetch(&addr).await? {
		Some(v) => Ok(Some(v.to_value()?)),
		None => Ok(None),
	}
}

/// (free, reserved) of an account.
async fn balances(api: &Client, at: H256, acc: &[u8; 32]) -> Result<(u128, u128)> {
	let v = value(api, at, "System", "Account", vec![Value::from_bytes(acc)]).await?;
	let Some(v) = v else { return Ok((0, 0)) };
	let data = field(&v, "data").ok_or_else(|| anyhow!("AccountInfo without data"))?;
	let get = |n| {
		field(data, n)
			.and_then(as_u128)
			.ok_or_else(|| anyhow!("AccountData without {n}"))
	};
	Ok((get("free")?, get("reserved")?))
}

/// Indices of the `Some` tasks in Scheduler::Agenda(when).
async fn agenda_tasks(api: &Client, at: H256, when: u32) -> Result<Vec<u32>> {
	let Some(v) = value(api, at, "Scheduler", "Agenda", vec![Value::u128(when as u128)]).await?
	else {
		return Ok(Vec::new());
	};
	// A BoundedVec decodes as a one-field composite around the sequence: unwrap such wrappers.
	let mut v = &v;
	while let ValueDef::Composite(c) = &v.value {
		match c.values().collect::<Vec<_>>().as_slice() {
			[only] if matches!(only.value, ValueDef::Composite(_)) => v = only,
			_ => break,
		}
	}
	let ValueDef::Composite(c) = &v.value else { bail!("Agenda({when}) is not a sequence") };
	Ok(c.values()
		.enumerate()
		.filter(|(_, t)| matches!(&t.value, ValueDef::Variant(var) if var.name == "Some"))
		.map(|(i, _)| i as u32)
		.collect())
}

#[derive(Serialize, Default)]
struct VerifyReport {
	block: String,
	spec_version: u32,
	referendum_ongoing: bool,
	referendum_raw_matches_file: bool,
	agendas: BTreeMap<u32, Vec<u32>>,
	whitelisted_present: Vec<(String, bool)>,
	preimages_present: Vec<(String, bool)>,
	techcomm_proposal_present: bool,
	multisigs_present: usize,
	multisigs_missing: Vec<String>,
	multisigs_depositor_mismatch: Vec<String>,
	vault_free: u128,
	vault_free_in_file: u128,
	missing: Vec<String>,
}

async fn verify(
	api: &Client,
	t: &Targets,
	preimages: &[H256],
	agendas: &[u32],
) -> Result<VerifyReport> {
	let at = api.backend().latest_finalized_block_ref().await?.hash();
	let mut r = VerifyReport {
		block: format!("{at:?}"),
		spec_version: api.runtime_version().spec_version,
		..Default::default()
	};
	let idx = t.referendum51.index;
	let info =
		raw(api, at, "Referenda", "ReferendumInfoFor", vec![Value::u128(idx as u128)]).await?;
	r.referendum_ongoing = info.as_ref().is_some_and(|b| b.first() == Some(&REFERENDUM_ONGOING));
	r.referendum_raw_matches_file = info.as_ref().is_some_and(|b| hex0x(b) == t.referendum51.raw);
	if !r.referendum_ongoing {
		r.missing.push(format!("referendum {idx} is not Ongoing"));
	}
	for w in agendas {
		let tasks = agenda_tasks(api, at, *w).await?;
		if tasks.is_empty() {
			r.missing.push(format!("agenda {w} has no task"));
		}
		r.agendas.insert(*w, tasks);
	}
	for h in &t.whitelist.whitelisted_call_hashes {
		let ok = raw(
			api,
			at,
			"Whitelist",
			"WhitelistedCall",
			vec![Value::from_bytes(targets::h256(h)?)],
		)
		.await?
		.is_some();
		if !ok {
			r.missing.push(format!("whitelisted call {h}"));
		}
		r.whitelisted_present.push((h.clone(), ok));
	}
	for h in preimages {
		let k = vec![Value::from_bytes(h.0)];
		let ok = raw(api, at, "Preimage", "RequestStatusFor", k.clone()).await?.is_some()
			|| raw(api, at, "Preimage", "StatusFor", k).await?.is_some();
		if !ok {
			r.missing.push(format!("preimage {h:?}"));
		}
		r.preimages_present.push((format!("{h:?}"), ok));
	}
	let p = t.tech_comm_proposal()?;
	r.techcomm_proposal_present =
		raw(api, at, "TechComm", "ProposalOf", vec![Value::from_bytes(targets::h256(&p.hash)?)])
			.await?
			.is_some();
	if !r.techcomm_proposal_present {
		r.missing.push(format!("TechComm proposal {}", p.hash));
	}
	for m in &t.multisigs {
		let keys = vec![
			Value::from_bytes(ss58(&m.multisig_account)?),
			Value::from_bytes(targets::h256(&m.call_hash)?),
		];
		match value(api, at, "Multisig", "Multisigs", keys).await? {
			None => r.multisigs_missing.push(m.call_hash.clone()),
			Some(v) => {
				r.multisigs_present += 1;
				let dep = field(&v, "depositor").map(account_bytes);
				if dep.as_deref() != Some(ss58(&m.depositor)?.as_slice()) {
					r.multisigs_depositor_mismatch.push(m.call_hash.clone());
				}
			},
		}
	}
	// A multisig no longer on chain was executed or cancelled since the targets file was made: it needs no
	// cancel. It is reported (multisigs_missing) and left out of act f, but does not stop the other acts.
	if !r.multisigs_depositor_mismatch.is_empty() {
		r.missing.push(format!(
			"{} multisigs with another depositor",
			r.multisigs_depositor_mismatch.len()
		));
	}
	let vault = targets::hex32(&t.accounts.payouts_vault.hex)?;
	r.vault_free = balances(api, at, &vault).await?.0;
	r.vault_free_in_file = t.accounts.payouts_vault.account.data.free;
	if r.vault_free == 0 {
		r.missing.push("vault has no free balance".into());
	}
	Ok(r)
}

/// Bounded::Lookup { hash, .. } and Bounded::Legacy { hash } hashes anywhere in a decoded value.
fn bounded_hashes(v: &DValue, out: &mut Vec<Vec<u8>>) {
	match &v.value {
		ValueDef::Variant(var) if var.name == "Lookup" || var.name == "Legacy" => {
			if let Some(h) = field(v, "hash") {
				out.push(account_bytes(h));
			}
		},
		ValueDef::Variant(var) => var.values.values().for_each(|x| bounded_hashes(x, out)),
		ValueDef::Composite(c) => c.values().for_each(|x| bounded_hashes(x, out)),
		_ => {},
	}
}

fn key_u32(key: &[u8]) -> u32 {
	let n = key.len();
	u32::from_le_bytes(key[n - 4..].try_into().expect("4 bytes"))
}

/// Live referrers of a preimage: scheduled tasks and referendum proposals that look it up, and a whitelisting.
async fn referrers(api: &Client, at: H256, hash: &[u8; 32]) -> Result<Vec<String>> {
	let mut out = Vec::new();
	let mut it = api.storage().at(at).iter(dynamic::storage("Scheduler", "Agenda", ())).await?;
	while let Some(kv) = it.next().await {
		let kv = kv?;
		let mut hs = Vec::new();
		bounded_hashes(&kv.value.to_value()?, &mut hs);
		if hs.iter().any(|h| h.as_slice() == hash) {
			out.push(format!("Scheduler::Agenda({})", key_u32(&kv.key_bytes)));
		}
	}
	let mut it = api
		.storage()
		.at(at)
		.iter(dynamic::storage("Referenda", "ReferendumInfoFor", ()))
		.await?;
	while let Some(kv) = it.next().await {
		let kv = kv?;
		let v = kv.value.to_value()?;
		if !matches!(&v.value, ValueDef::Variant(var) if var.name == "Ongoing") {
			continue;
		}
		let mut hs = Vec::new();
		bounded_hashes(&v, &mut hs);
		if hs.iter().any(|h| h.as_slice() == hash) {
			out.push(format!("Referenda::ReferendumInfoFor({}) Ongoing", key_u32(&kv.key_bytes)));
		}
	}
	if raw(api, at, "Whitelist", "WhitelistedCall", vec![Value::from_bytes(hash)])
		.await?
		.is_some()
	{
		out.push("Whitelist::WhitelistedCall".into());
	}
	Ok(out)
}

#[derive(Serialize)]
struct PreimageReport {
	hash: String,
	store: Option<&'static str>,
	status: Option<String>,
	count: Option<u128>,
	len: Option<u128>,
	ticket: Option<(String, u128)>,
	bytes_stored: bool,
	set_code_wasm_blake2: Option<String>,
	referrers: Vec<String>,
}

/// For a stored preimage (a BoundedVec<u8>: compact length, then the call) that is System::set_code, the
/// blake2-256 of the wasm it carries.
fn set_code_wasm_blake2(stored: &[u8], system: u8, set_code: u8) -> Result<Option<String>> {
	let mut input = stored;
	let _ = Compact::<u32>::decode(&mut input)?;
	if input.len() <= 2 || input[0] != system || input[1] != set_code {
		return Ok(None);
	}
	let mut code = &input[2..];
	let n = Compact::<u32>::decode(&mut code)?.0 as usize;
	Ok(code.get(..n).map(|c| hex0x(&blake2_256(c))))
}

async fn preimage_report(api: &Client, at: H256, h: &[u8; 32]) -> Result<PreimageReport> {
	let mut r = PreimageReport {
		hash: hex0x(h),
		store: None,
		status: None,
		count: None,
		len: None,
		ticket: None,
		bytes_stored: false,
		set_code_wasm_blake2: None,
		referrers: referrers(api, at, h).await?,
	};
	for item in ["RequestStatusFor", "StatusFor"] {
		if let Some(v) = value(api, at, "Preimage", item, vec![Value::from_bytes(h)]).await? {
			r.store = Some(if item == "StatusFor" { "StatusFor" } else { "RequestStatusFor" });
			if let ValueDef::Variant(var) = &v.value {
				r.status = Some(var.name.clone());
			}
			r.count = find(&v, "count").and_then(first_u128);
			r.len = find(&v, "len").or_else(|| find(&v, "maybe_len")).and_then(first_u128);
			r.ticket = find(&v, "ticket")
				.or_else(|| find(&v, "deposit"))
				.or_else(|| find(&v, "maybe_ticket"))
				.and_then(who_amount)
				.map(|(w, a)| (hex0x(&w), a));
			break;
		}
	}
	if let Some(len) = r.len {
		let key = Value::unnamed_composite([Value::from_bytes(h), Value::u128(len)]);
		if let Some(bytes) = raw(api, at, "Preimage", "PreimageFor", vec![key]).await? {
			r.bytes_stored = true;
			let md = api.metadata();
			let sys = md.pallet_by_name("System").ok_or_else(|| anyhow!("no System pallet"))?;
			let set_code =
				sys.call_variant_by_name("set_code").ok_or_else(|| anyhow!("no set_code"))?;
			r.set_code_wasm_blake2 = set_code_wasm_blake2(&bytes, sys.index(), set_code.index)?;
		}
	}
	Ok(r)
}

/// A named field anywhere below single-value wrappers (enum variants and newtypes).
fn find<'a>(v: &'a DValue, name: &str) -> Option<&'a DValue> {
	if let Some(f) = field(v, name) {
		return Some(f);
	}
	let inner: Vec<&DValue> = match &v.value {
		ValueDef::Composite(c) => c.values().collect(),
		ValueDef::Variant(var) => var.values.values().collect(),
		_ => return None,
	};
	inner.into_iter().find_map(|x| find(x, name))
}

/// The first unsigned integer at or below `v`.
fn first_u128(v: &DValue) -> Option<u128> {
	if let Some(n) = v.as_u128() {
		return Some(n);
	}
	match &v.value {
		ValueDef::Composite(c) => c.values().find_map(first_u128),
		ValueDef::Variant(var) => var.values.values().find_map(first_u128),
		_ => None,
	}
}

/// A `(AccountId, amount)` pair, also inside `Option::Some` or a `Deposit { who, amount }` struct.
fn who_amount(v: &DValue) -> Option<([u8; 32], u128)> {
	if let (Some(w), Some(a)) = (field(v, "who"), field(v, "amount")) {
		return Some((account_bytes(w).try_into().ok()?, first_u128(a)?));
	}
	match &v.value {
		ValueDef::Variant(var) if var.name == "None" => None,
		ValueDef::Variant(var) => var.values.values().next().and_then(who_amount),
		ValueDef::Composite(c) => {
			let vs: Vec<&DValue> = c.values().collect();
			match vs.as_slice() {
				[who, amount] => Some((account_bytes(who).try_into().ok()?, first_u128(amount)?)),
				[one] => who_amount(one),
				_ => None,
			}
		},
		_ => None,
	}
}

/// The holder and amount of a preimage's ticket or deposit, from RequestStatusFor or StatusFor at `at`.
async fn preimage_ticket(api: &Client, at: H256, h: &H256) -> Result<Option<([u8; 32], u128)>> {
	for item in ["RequestStatusFor", "StatusFor"] {
		if let Some(v) = value(api, at, "Preimage", item, vec![Value::from_bytes(h.0)]).await? {
			let pair = find(&v, "ticket")
				.or_else(|| find(&v, "deposit"))
				.or_else(|| find(&v, "maybe_ticket"));
			return Ok(pair.and_then(who_amount));
		}
	}
	Ok(None)
}

/// An AccountId decoded as a composite of 32 u8 values.
fn account_bytes(v: &DValue) -> Vec<u8> {
	fn walk(v: &DValue, out: &mut Vec<u8>) {
		match &v.value {
			ValueDef::Composite(c) => c.values().for_each(|x| walk(x, out)),
			ValueDef::Primitive(_) => {
				if let Some(n) = v.as_u128() {
					out.push(n as u8)
				}
			},
			_ => {},
		}
	}
	let mut out = Vec::new();
	walk(v, &mut out);
	out
}

#[derive(Serialize)]
struct Encoded {
	act: Act,
	description: String,
	signer: &'static str,
	call_data: String,
	call_hash: String,
	notes: Vec<String>,
}

fn sudo(inner: Value) -> subxt::tx::DynamicPayload {
	dynamic::tx("Sudo", "sudo", vec![("call", inner)])
}

fn sudo_as(who: &[u8; 32], inner: Value) -> Value {
	call("Sudo", "sudo_as", vec![("who", id(who)), ("call", inner)])
}

fn batch(kind: &str, calls: Vec<Value>) -> Value {
	call("Utility", kind, vec![("calls", Value::unnamed_composite(calls))])
}

fn finish(
	api: &Client,
	act: Act,
	description: String,
	signer: &'static str,
	p: &subxt::tx::DynamicPayload,
) -> Result<Encoded> {
	let data = api.tx().call_data(p)?;
	Ok(Encoded {
		act,
		description,
		signer,
		call_hash: hex0x(&blake2_256(&data)),
		call_data: hex0x(&data),
		notes: vec![],
	})
}

/// The proposal's dispatch weight from TransactionPaymentCallApi_query_call_info.
async fn call_weight(api: &Client, call_data: &[u8]) -> Result<(u64, u64)> {
	let mut args = call_data.to_vec();
	(call_data.len() as u32).encode_to(&mut args);
	let out: Vec<u8> = api
		.runtime_api()
		.at_latest()
		.await?
		.call_raw("TransactionPaymentCallApi_query_call_info", Some(&args))
		.await?;
	let mut input = &out[..];
	let ref_time = Compact::<u64>::decode(&mut input)?.0;
	let proof_size = Compact::<u64>::decode(&mut input)?.0;
	Ok((ref_time, proof_size))
}

async fn encode(
	api: &Client,
	t: &Targets,
	preimages: &[H256],
	agendas: &BTreeMap<u32, Vec<u32>>,
) -> Result<Vec<Encoded>> {
	let mut out = Vec::new();
	let idx = Value::u128(t.referendum51.index as u128);
	let a = sudo(batch(
		"batch_all",
		vec![
			call("Referenda", "cancel", vec![("index", idx.clone())]),
			call("Referenda", "refund_decision_deposit", vec![("index", idx.clone())]),
			call("Referenda", "refund_submission_deposit", vec![("index", idx)]),
		],
	));
	out.push(finish(
		api,
		Act::A,
		format!("cancel referendum {} and refund both deposits", t.referendum51.index),
		"sudo key",
		&a,
	)?);

	let mut cancels = Vec::new();
	for (when, tasks) in agendas {
		for i in tasks {
			cancels.push(call(
				"Scheduler",
				"cancel",
				vec![("when", Value::u128(*when as u128)), ("index", Value::u128(*i as u128))],
			));
		}
	}
	let b = sudo(batch("force_batch", cancels));
	out.push(finish(
		api,
		Act::B,
		format!("cancel every task in agendas {:?}", agendas),
		"sudo key",
		&b,
	)?);

	let h = targets::h256(
		t.whitelist
			.whitelisted_call_hashes
			.first()
			.ok_or_else(|| anyhow!("no whitelisted call"))?,
	)?;
	let c = sudo(call(
		"Whitelist",
		"remove_whitelisted_call",
		vec![("call_hash", Value::from_bytes(h))],
	));
	out.push(finish(
		api,
		Act::C,
		format!("remove whitelisted call {}", hex0x(&h)),
		"sudo key",
		&c,
	)?);

	let d = sudo(batch(
		"force_batch",
		preimages
			.iter()
			.map(|p| call("Preimage", "unnote_preimage", vec![("hash", Value::from_bytes(p.0))]))
			.collect(),
	));
	out.push(finish(api, Act::D, format!("unnote preimages {preimages:?}"), "sudo key", &d)?);

	let p = t.tech_comm_proposal()?;
	let pcall = hex::decode(p.call.data.trim_start_matches("0x"))?;
	let (rt, ps) = call_weight(api, &pcall).await?;
	let e = dynamic::tx(
		"TechComm",
		"close",
		vec![
			("proposal_hash", Value::from_bytes(targets::h256(&p.hash)?)),
			("index", Value::u128(p.voting.index as u128)),
			(
				"proposal_weight_bound",
				Value::named_composite([
					("ref_time", Value::u128(rt as u128)),
					("proof_size", Value::u128(ps as u128)),
				]),
			),
			("length_bound", Value::u128(pcall.len() as u128)),
		],
	);
	let mut enc = finish(
		api,
		Act::E,
		format!("close TechComm proposal {} (index {})", p.hash, p.voting.index),
		"any signed account",
		&e,
	)?;
	enc.notes.push(format!(
		"weight bound from query_call_info: ref_time {rt}, proof_size {ps}; length bound {}",
		pcall.len()
	));
	out.push(enc);

	let spec = api.runtime_version().spec_version;
	let mut items = Vec::new();
	let mut notes = Vec::new();
	for m in &t.multisigs {
		let cm = &m.cancel;
		let others: Vec<Value> = cm
			.other_signatories
			.iter()
			.map(|s| Ok(Value::from_bytes(ss58(s)?)))
			.collect::<Result<_>>()?;
		let fields = vec![
			("threshold", Value::u128(cm.threshold as u128)),
			("other_signatories", Value::unnamed_composite(others)),
			(
				"timepoint",
				Value::named_composite([
					("height", Value::u128(cm.timepoint.height as u128)),
					("index", Value::u128(cm.timepoint.index as u128)),
				]),
			),
			("call_hash", Value::from_bytes(targets::h256(&cm.call_hash)?)),
		];
		if spec == targets::FILE_SPEC {
			let mine =
				api.tx()
					.call_data(&dynamic::tx("Multisig", "cancel_as_multi", fields.clone()))?;
			if hex0x(&mine) != cm.encoded_call_spec73158 {
				bail!(
					"cancel_as_multi for {} differs from the targets file's encoding",
					m.call_hash
				);
			}
		}
		let inner = call("Multisig", "cancel_as_multi", fields);
		items.push(sudo_as(&ss58(&m.depositor)?, inner));
	}
	notes.push(if spec == targets::FILE_SPEC {
		format!(
			"every inner cancel_as_multi equals the targets file's spec-{} encoding",
			targets::FILE_SPEC
		)
	} else {
		format!(
			"spec {spec} != {}: inner encodings not compared with the targets file",
			targets::FILE_SPEC
		)
	});
	let f = sudo(batch("force_batch", items));
	let mut enc = finish(
		api,
		Act::F,
		format!("cancel {} multisigs as their depositors", t.multisigs.len()),
		"sudo key",
		&f,
	)?;
	enc.notes = notes;
	out.push(enc);

	let vault = targets::hex32(&t.accounts.payouts_vault.hex)?;
	let treasury = targets::hex32(&t.accounts.treasury.hex)?;
	let g = sudo(sudo_as(
		&vault,
		call(
			"Balances",
			"transfer_all",
			vec![("dest", id(&treasury)), ("keep_alive", Value::bool(false))],
		),
	));
	out.push(finish(
		api,
		Act::G,
		"sweep the payouts vault to the Treasury".into(),
		"sudo key",
		&g,
	)?);
	Ok(out)
}

#[derive(Serialize)]
struct Check {
	what: String,
	ok: bool,
	detail: String,
}

fn check(what: impl Into<String>, ok: bool, detail: impl Into<String>) -> Check {
	Check { what: what.into(), ok, detail: detail.into() }
}

/// Reserved balance released for each holder between `before` and `after`, against the expected amounts.
async fn released(
	api: &Client,
	before: H256,
	after: H256,
	expected: &BTreeMap<[u8; 32], u128>,
	out: &mut Vec<Check>,
) -> Result<()> {
	for (acc, want) in expected {
		let (_, r0) = balances(api, before, acc).await?;
		let (_, r1) = balances(api, after, acc).await?;
		let got = r0.saturating_sub(r1);
		out.push(check(
			format!("reserved released for {}", hex0x(acc)),
			got == *want,
			format!("released {got}, expected {want}"),
		));
	}
	Ok(())
}

async fn readback(
	api: &Client,
	t: &Targets,
	act: Act,
	before: H256,
	after: H256,
	preimages: &[H256],
	agendas: &[u32],
) -> Result<Vec<Check>> {
	let mut c = Vec::new();
	match act {
		Act::A => {
			let idx = t.referendum51.index;
			let info =
				raw(api, after, "Referenda", "ReferendumInfoFor", vec![Value::u128(idx as u128)])
					.await?;
			let cancelled_refunded = info.as_ref().is_some_and(|b| {
				b.len() == 7 && b[0] == REFERENDUM_CANCELLED && b[5] == 0 && b[6] == 0
			});
			c.push(check(
				format!("referendum {idx} Cancelled with both deposits taken back"),
				cancelled_refunded,
				info.map(|b| hex0x(&b)).unwrap_or_default(),
			));
			// The deposits as the chain held them before the act, not as any file records them.
			let mut exp = BTreeMap::new();
			let v = value(
				api,
				before,
				"Referenda",
				"ReferendumInfoFor",
				vec![Value::u128(idx as u128)],
			)
			.await?
			.ok_or_else(|| anyhow!("no referendum {idx} before the act"))?;
			for name in ["submission_deposit", "decision_deposit"] {
				if let Some((who, amount)) = find(&v, name).and_then(who_amount) {
					*exp.entry(who).or_default() += amount;
				}
			}
			released(api, before, after, &exp, &mut c).await?;
		},
		Act::B => {
			for w in agendas {
				let tasks = agenda_tasks(api, after, *w).await?;
				c.push(check(
					format!("agenda {w} has no task"),
					tasks.is_empty(),
					format!("{tasks:?}"),
				));
			}
		},
		Act::C => {
			for h in &t.whitelist.whitelisted_call_hashes {
				let present = raw(
					api,
					after,
					"Whitelist",
					"WhitelistedCall",
					vec![Value::from_bytes(targets::h256(h)?)],
				)
				.await?
				.is_some();
				c.push(check(format!("whitelisted call {h} absent"), !present, ""));
			}
		},
		Act::D => {
			let mut exp = BTreeMap::new();
			for h in preimages {
				let k = vec![Value::from_bytes(h.0)];
				let present =
					raw(api, after, "Preimage", "RequestStatusFor", k.clone()).await?.is_some()
						|| raw(api, after, "Preimage", "StatusFor", k).await?.is_some();
				c.push(check(format!("preimage {h:?} absent"), !present, ""));
				if let Some((who, amount)) = preimage_ticket(api, before, h).await? {
					*exp.entry(who).or_default() += amount;
				}
			}
			released(api, before, after, &exp, &mut c).await?;
		},
		Act::E => {
			let p = t.tech_comm_proposal()?;
			let h = Value::from_bytes(targets::h256(&p.hash)?);
			let po = raw(api, after, "TechComm", "ProposalOf", vec![h.clone()]).await?.is_some();
			let vo = raw(api, after, "TechComm", "Voting", vec![h]).await?.is_some();
			let props = raw(api, after, "TechComm", "Proposals", vec![]).await?;
			let empty = props.as_deref().is_none_or(|b| b == [0u8]);
			c.push(check(
				"TechComm ProposalOf, Voting and Proposals empty",
				!po && !vo && empty,
				format!("ProposalOf {po}, Voting {vo}, Proposals {:?}", props.map(|b| hex0x(&b))),
			));
		},
		Act::F => {
			let mut left = 0;
			let mut exp = BTreeMap::new();
			for m in &t.multisigs {
				let keys = vec![
					Value::from_bytes(ss58(&m.multisig_account)?),
					Value::from_bytes(targets::h256(&m.call_hash)?),
				];
				if raw(api, after, "Multisig", "Multisigs", keys.clone()).await?.is_some() {
					left += 1;
				}
				if let Some(v) = value(api, before, "Multisig", "Multisigs", keys).await? {
					let dep = find(&v, "depositor").map(account_bytes);
					let amount = find(&v, "deposit").and_then(first_u128);
					if let (Some(d), Some(a)) = (dep, amount) {
						*exp.entry(
							d.try_into().map_err(|_| anyhow!("depositor is not 32 bytes"))?,
						)
						.or_default() += a;
					}
				}
			}
			c.push(check(
				"every listed multisig gone",
				left == 0,
				format!("{left} left of {}", t.multisigs.len()),
			));
			let total: u128 = exp.values().sum();
			c.push(check("total deposits held before the act", true, format!("{total} planck")));
			released(api, before, after, &exp, &mut c).await?;
		},
		Act::G => {
			let vault = targets::hex32(&t.accounts.payouts_vault.hex)?;
			let treasury = targets::hex32(&t.accounts.treasury.hex)?;
			let (v0, _) = balances(api, before, &vault).await?;
			let (v1, _) = balances(api, after, &vault).await?;
			let (t0, _) = balances(api, before, &treasury).await?;
			let (t1, _) = balances(api, after, &treasury).await?;
			c.push(check("vault free = 0", v1 == 0, format!("vault free {v0} -> {v1}")));
			c.push(check(
				"Treasury gained the vault's free balance",
				t1.saturating_sub(t0) == v0,
				format!("treasury +{}, vault had {v0}", t1.saturating_sub(t0)),
			));
		},
	}
	Ok(c)
}

#[tokio::main]
async fn main() -> Result<()> {
	let args = Args::parse();
	let t: Targets =
		serde_json::from_slice(&std::fs::read(&args.targets).context("read targets")?)?;
	let api = Client::from_url(&args.rpc)
		.await
		.with_context(|| format!("connect {}", args.rpc))?;
	let agendas: Vec<u32> =
		if args.agendas.is_empty() { DEFAULT_AGENDAS.to_vec() } else { args.agendas.clone() };
	let needs_preimages = match &args.cmd {
		Cmd::Verify { .. } | Cmd::Encode { .. } => true,
		Cmd::Readback { act, .. } => *act == Act::D,
		Cmd::Preimages { .. } | Cmd::Unrequest { .. } => false,
	};
	if args.preimages.is_empty() && needs_preimages {
		bail!("name the preimages to unnote with --preimage");
	}
	match args.cmd {
		Cmd::Verify { out } => {
			let r = verify(&api, &t, &args.preimages, &agendas).await?;
			std::fs::write(&out, serde_json::to_vec_pretty(&r)?)?;
			eprintln!(
				"verify at {} (spec {}): {} missing {:?}",
				r.block,
				r.spec_version,
				r.missing.len(),
				r.missing
			);
			if !r.missing.is_empty() {
				bail!("targets missing on chain");
			}
		},
		Cmd::Encode { out_dir } => {
			let r = verify(&api, &t, &args.preimages, &agendas).await?;
			if !r.missing.is_empty() {
				bail!("refusing to encode: targets missing on chain: {:?}", r.missing);
			}
			let mut t = t.clone();
			t.multisigs.retain(|m| !r.multisigs_missing.contains(&m.call_hash));
			if !r.multisigs_missing.is_empty() {
				eprintln!(
					"{} multisigs of the targets file are no longer on chain (executed or cancelled) and are left out of act f: {:?}",
					r.multisigs_missing.len(),
					r.multisigs_missing
				);
			}
			std::fs::create_dir_all(&out_dir)?;
			std::fs::write(out_dir.join("verify.json"), serde_json::to_vec_pretty(&r)?)?;
			for e in encode(&api, &t, &args.preimages, &r.agendas).await? {
				let name = format!("act-{:?}.json", e.act).to_lowercase();
				eprintln!(
					"{:?}: {} ({} bytes) hash {}",
					e.act,
					e.description,
					e.call_data.len() / 2 - 1,
					e.call_hash
				);
				std::fs::write(out_dir.join(name), serde_json::to_vec_pretty(&e)?)?;
			}
		},
		Cmd::Preimages { at, out } => {
			let at = match at {
				Some(h) => h,
				None => api.backend().latest_finalized_block_ref().await?.hash(),
			};
			let mut reports = Vec::new();
			for p in &t.preimages {
				let r = preimage_report(&api, at, &targets::h256(&p.hash)?).await?;
				eprintln!(
					"{} {:?}/{:?} count {:?} bytes {} referrers {:?}{}",
					r.hash,
					r.store,
					r.status,
					r.count,
					r.bytes_stored,
					r.referrers,
					r.set_code_wasm_blake2
						.as_ref()
						.map(|b| format!(" set_code wasm blake2 {b}"))
						.unwrap_or_default()
				);
				reports.push(r);
			}
			std::fs::write(&out, serde_json::to_vec_pretty(&(format!("{at:?}"), reports))?)?;
		},
		Cmd::Unrequest { hash, out } => {
			let at = api.backend().latest_finalized_block_ref().await?.hash();
			let r = preimage_report(&api, at, &hash.0).await?;
			if r.status.as_deref() != Some("Requested") {
				bail!("{} is not Requested ({:?}): nothing to unrequest", r.hash, r.status);
			}
			if !r.referrers.is_empty() {
				bail!("refusing to unrequest {}: live referrer(s) {:?}", r.hash, r.referrers);
			}
			let count = r.count.unwrap_or(0);
			if count == 0 {
				bail!("{} has a request count of 0", r.hash);
			}
			let calls = (0..count)
				.map(|_| {
					call(
						"Preimage",
						"unrequest_preimage",
						vec![("hash", Value::from_bytes(hash.0))],
					)
				})
				.collect();
			let e = finish(
				&api,
				Act::D,
				format!("unrequest {} x{count}", r.hash),
				"sudo key",
				&sudo(batch("force_batch", calls)),
			)?;
			eprintln!("{}: hash {}", e.description, e.call_hash);
			std::fs::write(&out, serde_json::to_vec_pretty(&e)?)?;
		},
		Cmd::Readback { act, before, after, out } => {
			let c = readback(&api, &t, act, before, after, &args.preimages, &agendas).await?;
			let ok = c.iter().all(|c| c.ok);
			std::fs::write(&out, serde_json::to_vec_pretty(&c)?)?;
			for x in &c {
				eprintln!("{} {}: {}", if x.ok { "OK  " } else { "FAIL" }, x.what, x.detail);
			}
			if !ok {
				bail!("act {act:?} read-back has failures");
			}
		},
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn stored(call: &[u8]) -> Vec<u8> {
		let mut v = Compact(call.len() as u32).encode();
		v.extend_from_slice(call);
		v
	}

	#[test]
	fn the_wasm_hash_is_taken_only_from_a_set_code_call() {
		let wasm = b"\0asm fixture";
		let mut call = vec![0u8, 2u8];
		call.extend(Compact(wasm.len() as u32).encode());
		call.extend_from_slice(wasm);
		assert_eq!(
			set_code_wasm_blake2(&stored(&call), 0, 2).unwrap(),
			Some(hex0x(&blake2_256(wasm)))
		);
		assert_eq!(set_code_wasm_blake2(&stored(&call), 0, 3).unwrap(), None);
		assert_eq!(set_code_wasm_blake2(&stored(&call), 1, 2).unwrap(), None);
	}

	#[test]
	fn a_bounded_lookup_hash_is_found_anywhere_in_a_value() {
		let h = [9u8; 32];
		let lookup = Value::named_variant(
			"Lookup",
			[
				("hash", Value::unnamed_composite(h.iter().map(|b| Value::u128(*b as u128)))),
				("len", Value::u128(3)),
			],
		);
		let wrapped = Value::unnamed_composite([Value::unnamed_variant("Some", [lookup])])
			.map_context(|_| 0u32);
		let mut out = Vec::new();
		bounded_hashes(&wrapped, &mut out);
		assert_eq!(out, vec![h.to_vec()]);
	}
}
