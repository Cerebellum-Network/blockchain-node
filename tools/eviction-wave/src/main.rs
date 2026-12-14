//! The eviction wave: sudo(utility.batch([sudo_as(controller(s), Staking::chill()) for every intention s not in
//! U_now])), encoded against the chain's live metadata, with its call hash. It never signs or submits.
//! `readback` judges a finalized block per planned stash: SudoAsDone Ok AND no longer in Staking::Validators;
//! everything else is on the resubmission list. No force_new_era.

mod wave;

use std::collections::BTreeSet;
use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use blake2::digest::consts::U32;
use blake2::{Blake2b, Digest};
use clap::{Parser, Subcommand};
use subxt::dynamic::{self, Value};
use subxt::utils::H256;
use subxt::{OnlineClient, PolkadotConfig};

use wave::{hex32, parse32, Census, Item, Plan, Stash};

type Client = OnlineClient<PolkadotConfig>;

const ACCOUNT_LEN: usize = 32;

#[derive(Parser)]
struct Args {
	/// RPC endpoint (ws:// or wss://).
	#[arg(long)]
	rpc: String,
	#[command(subcommand)]
	cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
	/// Encode the wave at the finalized head.
	Build {
		#[arg(long)]
		census: PathBuf,
		#[arg(long)]
		out: PathBuf,
	},
	/// Judge every planned item at a finalized block that includes the wave.
	Readback {
		#[arg(long)]
		plan: PathBuf,
		/// Hash of the block that includes the signed wave extrinsic.
		#[arg(long)]
		block: H256,
		#[arg(long)]
		out: PathBuf,
	},
}

fn blake2_256(data: &[u8]) -> [u8; 32] {
	Blake2b::<U32>::digest(data).into()
}

fn chill() -> Value {
	Value::unnamed_variant(
		"Staking",
		[Value::named_variant("chill", Vec::<(String, Value)>::new())],
	)
}

fn sudo_as(controller: &Stash, call: Value) -> Value {
	Value::unnamed_variant(
		"Sudo",
		[Value::named_variant(
			"sudo_as",
			[
				("who", Value::unnamed_variant("Id", [Value::from_bytes(controller)])),
				("call", call),
			],
		)],
	)
}

/// The full call: sudo(utility.batch(items)).
fn wave_call(controllers: &[Stash]) -> subxt::tx::DynamicPayload {
	let items: Vec<Value> = controllers.iter().map(|c| sudo_as(c, chill())).collect();
	let batch = Value::unnamed_variant(
		"Utility",
		[Value::named_variant("batch", [("calls", Value::unnamed_composite(items))])],
	);
	dynamic::tx("Sudo", "sudo", vec![("call", batch)])
}

fn last32(key: &[u8]) -> Result<Stash> {
	key.get(key.len().saturating_sub(ACCOUNT_LEN)..)
		.and_then(|s| s.try_into().ok())
		.ok_or_else(|| anyhow!("storage key shorter than an account"))
}

async fn intentions(api: &Client, at: H256) -> Result<BTreeSet<Stash>> {
	let mut out = BTreeSet::new();
	let mut it = api.storage().at(at).iter(dynamic::storage("Staking", "Validators", ())).await?;
	while let Some(kv) = it.next().await {
		out.insert(last32(&kv?.key_bytes)?);
	}
	Ok(out)
}

async fn is_validator(api: &Client, at: H256, stash: &Stash) -> Result<bool> {
	let addr = dynamic::storage("Staking", "Validators", vec![Value::from_bytes(stash)]);
	Ok(api.storage().at(at).fetch(&addr).await?.is_some())
}

async fn controller_of(api: &Client, at: H256, stash: &Stash) -> Result<Stash> {
	let addr = dynamic::storage("Staking", "Bonded", vec![Value::from_bytes(stash)]);
	let v = api
		.storage()
		.at(at)
		.fetch(&addr)
		.await?
		.ok_or_else(|| anyhow!("{} is not bonded", hex32(stash)))?;
	v.encoded().try_into().map_err(|_| anyhow!("Bonded value is not an account"))
}

async fn build(api: &Client, census: Census) -> Result<Plan> {
	let at = api.backend().latest_finalized_block_ref().await?.hash();
	let targets = wave::targets(&intentions(api, at).await?, &census)?;
	if targets.is_empty() {
		bail!("every intention is in U_now: nothing to chill");
	}
	let mut items = Vec::new();
	let mut controllers = Vec::new();
	for s in &targets {
		let c = controller_of(api, at, s).await?;
		controllers.push(c);
		items.push(Item { stash: hex32(s), controller: hex32(&c) });
	}
	let call = api.tx().call_data(&wave_call(&controllers))?;
	Ok(Plan {
		block: format!("{at:?}"),
		u_now: census.u_now,
		items,
		call_hash: format!("0x{}", hex::encode(blake2_256(&call))),
		call_data: format!("0x{}", hex::encode(&call)),
	})
}

#[derive(serde::Serialize)]
struct Readback {
	block: String,
	extrinsic_index: Option<u32>,
	call_matches_plan: bool,
	batch_interrupted: bool,
	items: Vec<wave::ItemReport>,
	resubmit: Vec<String>,
	u_now_still_validators: bool,
}

/// SudoAsDone { sudo_result: DispatchResult }: true iff that result is the `Ok` variant.
fn sudo_result_is_ok(fields: &subxt::ext::scale_value::Composite<u32>) -> bool {
	use subxt::ext::scale_value::ValueDef;
	fields
		.values()
		.next()
		.is_some_and(|v| matches!(&v.value, ValueDef::Variant(var) if var.name == "Ok"))
}

async fn readback(api: &Client, plan: Plan, block: H256) -> Result<Readback> {
	let call = hex::decode(plan.call_data.trim_start_matches("0x"))?;
	let blk = api.blocks().at(block).await?;
	let exts = blk.extrinsics().await?;
	let mut found = None;
	for ext in exts.iter() {
		if ext.call_bytes() == call.as_slice() {
			found = Some(ext);
			break;
		}
	}
	let (mut sudo_results, mut interrupted, mut index) = (Vec::new(), false, None);
	if let Some(ext) = &found {
		index = Some(ext.index());
		for ev in ext.events().await?.iter() {
			let ev = ev?;
			match (ev.pallet_name(), ev.variant_name()) {
				("Sudo", "SudoAsDone") => {
					sudo_results.push(sudo_result_is_ok(&ev.field_values()?));
				},
				("Utility", "BatchInterrupted") => interrupted = true,
				_ => {},
			}
		}
	}
	let mut still = Vec::new();
	for it in &plan.items {
		still.push(is_validator(api, block, &parse32(&it.stash)?).await?);
	}
	let items = wave::judge(&plan.items, &sudo_results, &still);
	let mut u_ok = true;
	for s in &plan.u_now {
		u_ok &= is_validator(api, block, &parse32(s)?).await?;
	}
	Ok(Readback {
		block: format!("{block:?}"),
		extrinsic_index: index,
		call_matches_plan: found.is_some(),
		batch_interrupted: interrupted,
		resubmit: items
			.iter()
			.filter(|r| r.outcome == wave::Outcome::Resubmit)
			.map(|r| r.stash.clone())
			.collect(),
		items,
		u_now_still_validators: u_ok,
	})
}

#[tokio::main]
async fn main() -> Result<()> {
	let args = Args::parse();
	let api = Client::from_url(&args.rpc)
		.await
		.with_context(|| format!("connect {}", args.rpc))?;
	match args.cmd {
		Cmd::Build { census, out } => {
			let census: Census =
				serde_json::from_slice(&std::fs::read(&census).context("read census")?)?;
			let plan = build(&api, census).await?;
			eprintln!(
				"wave of {} chills at {}; call hash {}",
				plan.items.len(),
				plan.block,
				plan.call_hash
			);
			std::fs::write(&out, serde_json::to_vec_pretty(&plan)?)?;
		},
		Cmd::Readback { plan, block, out } => {
			let plan: Plan = serde_json::from_slice(&std::fs::read(&plan).context("read plan")?)?;
			let r = readback(&api, plan, block).await?;
			eprintln!(
				"extrinsic found: {}; {} chilled, {} to resubmit; U_now all still validators: {}",
				r.call_matches_plan,
				r.items.len() - r.resubmit.len(),
				r.resubmit.len(),
				r.u_now_still_validators
			);
			std::fs::write(&out, serde_json::to_vec_pretty(&r)?)?;
		},
	}
	Ok(())
}
