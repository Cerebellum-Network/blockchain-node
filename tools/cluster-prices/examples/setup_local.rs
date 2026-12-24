//! LOCAL TEST NETS ONLY: creates a cluster (//Alice as manager; params from the chain's type defaults with the
//! erasure-coding minimums) and funds //T5Fresh, so T-10 can be rehearsed.
//!
//! cargo run --release --example setup_local -- ws://127.0.0.1:<port> 0x<cluster id, 20 bytes>

use anyhow::{anyhow, Result};
use subxt::dynamic::{self, Value};
use subxt::ext::scale_value::{Composite, ValueDef};
use subxt::utils::AccountId32;
use subxt::{OnlineClient, PolkadotConfig};
use subxt_signer::{
	sr25519::{dev, Keypair},
	SecretUri,
};

#[path = "../src/defaults.rs"]
mod defaults;

async fn constant(api: &OnlineClient<PolkadotConfig>, name: &str) -> Result<u128> {
	let v = api.constants().at(&dynamic::constant("DdcClusters", name))?.to_value()?;
	v.as_u128().ok_or_else(|| anyhow!("{name} is not an integer"))
}

fn set(v: &mut Value, field: &str, to: Value) -> Result<()> {
	match &mut v.value {
		ValueDef::Composite(Composite::Named(fs)) => {
			let slot = fs
				.iter_mut()
				.find(|(n, _)| n == field)
				.ok_or_else(|| anyhow!("no field {field}"))?;
			slot.1 = to;
			Ok(())
		},
		_ => Err(anyhow!("not a named struct")),
	}
}

#[tokio::main]
async fn main() -> Result<()> {
	let mut a = std::env::args().skip(1);
	let rpc = a.next().ok_or_else(|| anyhow!("rpc"))?;
	let cid: [u8; 20] =
		hex::decode(a.next().ok_or_else(|| anyhow!("cluster id"))?.trim_start_matches("0x"))?
			.try_into()
			.map_err(|_| anyhow!("cluster id is not 20 bytes"))?;
	let api = OnlineClient::<PolkadotConfig>::from_url(&rpc).await?;
	let md = api.metadata();
	let call = md
		.pallet_by_name("DdcClusters")
		.and_then(|p| p.call_variant_by_name("create_cluster"))
		.ok_or_else(|| anyhow!("no DdcClusters::create_cluster"))?;
	let ty =
		|name: &str| call.fields.iter().find(|f| f.name.as_deref() == Some(name)).map(|f| f.ty.id);
	let mut cluster_params = defaults::default_of(
		md.types(),
		ty("cluster_params").ok_or_else(|| anyhow!("cluster_params"))?,
	)?;
	set(
		&mut cluster_params,
		"erasure_coding_required",
		Value::u128(constant(&api, "MinErasureCodingRequiredLimit").await?),
	)?;
	set(
		&mut cluster_params,
		"erasure_coding_total",
		Value::u128(constant(&api, "MinErasureCodingTotalLimit").await?),
	)?;
	set(
		&mut cluster_params,
		"replication_total",
		Value::u128(constant(&api, "MinReplicationTotalLimit").await?),
	)?;
	// Non-default values, so a params blob rebuilt from defaults differs from the live one in more than one field.
	let mut protocol = defaults::default_of(
		md.types(),
		ty("initial_protocol_params").ok_or_else(|| anyhow!("protocol params"))?,
	)?;
	set(&mut protocol, "storage_bond_size", Value::u128(100 * 10u128.pow(10)))?;
	set(&mut protocol, "storage_chill_delay", Value::u128(10))?;
	let alice = dev::alice();
	let tx = dynamic::tx(
		"DdcClusters",
		"create_cluster",
		vec![
			("cluster_id", Value::from_bytes(cid)),
			("cluster_reserve_id", Value::from_bytes(alice.public_key().0)),
			("cluster_params", cluster_params),
			("initial_protocol_params", protocol),
		],
	);
	api.tx()
		.sign_and_submit_then_watch_default(&tx, &alice)
		.await?
		.wait_for_finalized_success()
		.await?;
	let fresh = Keypair::from_uri(&"//T5Fresh".parse::<SecretUri>()?)?;
	let fund = dynamic::tx(
		"Balances",
		"transfer_keep_alive",
		vec![
			("dest", Value::unnamed_variant("Id", [Value::from_bytes(fresh.public_key().0)])),
			("value", Value::u128(1_000 * 10u128.pow(10))),
		],
	);
	api.tx()
		.sign_and_submit_then_watch_default(&fund, &alice)
		.await?
		.wait_for_finalized_success()
		.await?;
	println!(
		"cluster {} created; //T5Fresh = 0x{}",
		hex::encode(cid),
		hex::encode(AccountId32::from(fresh.public_key()).0)
	);
	Ok(())
}
