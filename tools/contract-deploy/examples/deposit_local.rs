//! LOCAL TEST NETS ONLY: //T5Fresh deposits into the contract (`DdcBalancesDepositor::deposit`), printing the
//! inclusion block and the contract's events.
//!
//! cargo run --release --example deposit_local -- ws://127.0.0.1:<port> 0x<contract> <value>

use anyhow::{anyhow, Result};
use blake2::digest::consts::U32;
use blake2::{Blake2b, Digest};
use subxt::dynamic::{self, Value};
use subxt::{OnlineClient, PolkadotConfig};
use subxt_signer::{sr25519::Keypair, SecretUri};

#[tokio::main]
async fn main() -> Result<()> {
	let mut a = std::env::args().skip(1);
	let rpc = a.next().ok_or_else(|| anyhow!("rpc"))?;
	let contract =
		hex::decode(a.next().ok_or_else(|| anyhow!("contract"))?.trim_start_matches("0x"))?;
	let value: u128 = a.next().ok_or_else(|| anyhow!("value"))?.parse()?;
	let selector = &Blake2b::<U32>::digest(b"DdcBalancesDepositor::deposit")[..4];
	let api = OnlineClient::<PolkadotConfig>::from_url(&rpc).await?;
	let fresh = Keypair::from_uri(&"//T5Fresh".parse::<SecretUri>()?)?;
	let tx = dynamic::tx(
		"Contracts",
		"call",
		vec![
			("dest", Value::unnamed_variant("Id", [Value::from_bytes(&contract)])),
			("value", Value::u128(value)),
			(
				"gas_limit",
				Value::named_composite([
					("ref_time", Value::u128(50_000_000_000)),
					("proof_size", Value::u128(1_000_000)),
				]),
			),
			("storage_deposit_limit", Value::unnamed_variant("None", Vec::<Value>::new())),
			("data", Value::from_bytes(selector)),
		],
	);
	let in_block = api
		.tx()
		.sign_and_submit_then_watch_default(&tx, &fresh)
		.await?
		.wait_for_finalized()
		.await?;
	let events = in_block.wait_for_success().await?;
	for ev in events.iter() {
		let ev = ev?;
		eprintln!("  event {}::{}", ev.pallet_name(), ev.variant_name());
	}
	println!("{:?}", in_block.block_hash());
	Ok(())
}
