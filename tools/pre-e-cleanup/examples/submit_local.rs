//! LOCAL TEST NETS ONLY: signs an act file's exact call bytes with the //Alice dev key (the local spec's sudo key),
//! waits for finalization and prints the block hash. The tool itself never signs or submits.
//!
//! cargo run --release --example submit_local -- ws://127.0.0.1:<port> act-x.json

use anyhow::{anyhow, Result};
use subxt::ext::subxt_core::{self, tx::payload::Payload};
use subxt::{Metadata, OnlineClient, PolkadotConfig};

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
	let plan: serde_json::Value =
		serde_json::from_slice(&std::fs::read(args.next().ok_or_else(|| anyhow!("plan"))?)?)?;
	let call = hex::decode(
		plan["call_data"]
			.as_str()
			.ok_or_else(|| anyhow!("call_data"))?
			.trim_start_matches("0x"),
	)?;
	let api = OnlineClient::<PolkadotConfig>::from_url(&rpc).await?;
	let alice = subxt_signer::sr25519::dev::alice();
	let tx = api.tx().sign_and_submit_then_watch_default(&RawCall(call), &alice).await?;
	let in_block = tx.wait_for_finalized().await?;
	in_block.wait_for_success().await?;
	println!("{:?}", in_block.block_hash());
	Ok(())
}
