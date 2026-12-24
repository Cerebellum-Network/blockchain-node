//! LOCAL TEST NETS ONLY: signs an act file's exact call bytes with a dev key (default //Alice), waits for
//! finalization and prints the block hash. The tool itself never signs or submits.
//!
//! cargo run --release --example submit_local -- ws://127.0.0.1:<port> act.json [//Dave]

use anyhow::{anyhow, Result};
use subxt::ext::subxt_core::{self, tx::payload::Payload};
use subxt::{Metadata, OnlineClient, PolkadotConfig};
use subxt_signer::{sr25519::Keypair, SecretUri};

struct RawCall(Vec<u8>);

impl Payload for RawCall {
	fn encode_call_data_to(
		&self,
		_: &Metadata,
		out: &mut Vec<u8>,
	) -> Result<(), subxt_core::Error> {
		out.extend_from_slice(&self.0);
		Ok(())
	}
}

#[tokio::main]
async fn main() -> Result<()> {
	let mut args = std::env::args().skip(1);
	let rpc = args.next().ok_or_else(|| anyhow!("rpc"))?;
	let act: serde_json::Value =
		serde_json::from_slice(&std::fs::read(args.next().ok_or_else(|| anyhow!("act"))?)?)?;
	let signer =
		Keypair::from_uri(&args.next().unwrap_or_else(|| "//Alice".into()).parse::<SecretUri>()?)?;
	let call = hex::decode(
		act["call_data"]
			.as_str()
			.ok_or_else(|| anyhow!("call_data"))?
			.trim_start_matches("0x"),
	)?;
	let api = OnlineClient::<PolkadotConfig>::from_url(&rpc).await?;
	let tx = api.tx().sign_and_submit_then_watch_default(&RawCall(call), &signer).await?;
	let in_block = tx.wait_for_finalized().await?;
	let events = in_block.wait_for_success().await?;
	for ev in events.iter() {
		let ev = ev?;
		eprintln!("  event {}::{}", ev.pallet_name(), ev.variant_name());
	}
	println!("{:?}", in_block.block_hash());
	Ok(())
}
