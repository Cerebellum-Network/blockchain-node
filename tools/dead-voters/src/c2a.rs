//! C2a for exactly S_dead: sudo(utility.force_batch([sudo_as(controller(s), Staking::chill()) for s in S_dead,
//! Staking::force_new_era()])), encoded against the chain's live metadata. Never signed or submitted here.

use anyhow::{anyhow, Result};
use blake2::digest::consts::U32;
use blake2::{Blake2b, Digest};
use serde::Serialize;
use subxt::dynamic::{self, Value};
use subxt::{OnlineClient, PolkadotConfig};

#[derive(Serialize)]
pub struct Encoded {
	pub stashes: Vec<String>,
	pub controllers: Vec<String>,
	pub call_data: String,
	pub call_hash: String,
}

fn call(pallet: &str, name: &str, fields: Vec<(&str, Value)>) -> Value {
	Value::unnamed_variant(pallet, [Value::named_variant(name, fields)])
}

fn unhex32(s: &str) -> Result<[u8; 32]> {
	hex::decode(s.trim_start_matches("0x"))?
		.try_into()
		.map_err(|_| anyhow!("{s} is not 32 bytes"))
}

pub async fn encode(rpc: &str, stashes: &[String]) -> Result<Encoded> {
	let api = OnlineClient::<PolkadotConfig>::from_url(rpc).await?;
	let at = api.backend().latest_finalized_block_ref().await?.hash();
	let mut controllers = Vec::new();
	let mut items = Vec::new();
	for s in stashes {
		let addr = dynamic::storage("Staking", "Bonded", vec![Value::from_bytes(unhex32(s)?)]);
		let ctrl: [u8; 32] = api
			.storage()
			.at(at)
			.fetch(&addr)
			.await?
			.ok_or_else(|| anyhow!("{s} is not bonded"))?
			.encoded()
			.try_into()
			.map_err(|_| anyhow!("Bonded value is not an account"))?;
		controllers.push(format!("0x{}", hex::encode(ctrl)));
		items.push(call(
			"Sudo",
			"sudo_as",
			vec![
				("who", Value::unnamed_variant("Id", [Value::from_bytes(ctrl)])),
				("call", call("Staking", "chill", vec![])),
			],
		));
	}
	items.push(call("Staking", "force_new_era", vec![]));
	let batch = call("Utility", "force_batch", vec![("calls", Value::unnamed_composite(items))]);
	let data = api.tx().call_data(&dynamic::tx("Sudo", "sudo", vec![("call", batch)]))?;
	let hash: [u8; 32] = Blake2b::<U32>::digest(&data).into();
	Ok(Encoded {
		stashes: stashes.to_vec(),
		controllers,
		call_data: format!("0x{}", hex::encode(&data)),
		call_hash: format!("0x{}", hex::encode(hash)),
	})
}
