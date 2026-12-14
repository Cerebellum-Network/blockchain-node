//! LOCAL TEST NETS ONLY: signs a call file once with //Alice and submits the SAME signed bytes twice. The second
//! submission must be rejected (stale nonce): resubmitting identical bytes can never apply a call twice.
//!
//! cargo run --release --example double_submit -- ws://127.0.0.1:<port> call.json

use anyhow::{anyhow, Result};
use subxt::config::DefaultExtrinsicParamsBuilder;
use subxt::ext::subxt_core::{self, tx::payload::Payload};
use subxt::{Metadata, OnlineClient, PolkadotConfig};
use subxt_signer::sr25519::dev;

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
	let mut a = std::env::args().skip(1);
	let rpc = a.next().ok_or_else(|| anyhow!("rpc"))?;
	let f: serde_json::Value =
		serde_json::from_slice(&std::fs::read(a.next().ok_or_else(|| anyhow!("call"))?)?)?;
	let call = hex::decode(
		f["call_data"]
			.as_str()
			.ok_or_else(|| anyhow!("call_data"))?
			.trim_start_matches("0x"),
	)?;
	let api = OnlineClient::<PolkadotConfig>::from_url(&rpc).await?;
	let alice = dev::alice();
	let nonce = api.tx().account_nonce(&alice.public_key().into()).await?;
	let params = DefaultExtrinsicParamsBuilder::<PolkadotConfig>::new().nonce(nonce).build();
	let signed = api.tx().create_signed(&RawCall(call), &alice, params).await?;
	let first = signed.submit_and_watch().await?.wait_for_finalized().await?;
	first.wait_for_success().await?;
	println!("first: included in {:?}", first.block_hash());
	match signed.submit().await {
		Ok(h) => println!("SECOND ACCEPTED (unexpected): {h:?}"),
		Err(e) => println!("second rejected: {e}"),
	}
	Ok(())
}
