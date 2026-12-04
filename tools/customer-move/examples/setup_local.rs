//! LOCAL TEST NETS ONLY: plants legacy DdcCustomers::Ledger values (v7.3.16 layout) by sudo set_storage, funds
//! the customers and the pallet account, and gives one customer an existing contract entry.
//! C1: new entry, non-dust. C2: existing entry (S = 0). C3: no account (M = ED). C4 and C5: dust.
//!
//! cargo run --release --example setup_local -- ws://127.0.0.1:<port> 0x<contract>

use std::hash::Hasher;

use anyhow::{anyhow, Result};
use blake2::digest::consts::U16;
use blake2::{Blake2b, Digest};
use parity_scale_codec::{Compact, Encode};
use subxt::dynamic::{self, Value};
use subxt::{OnlineClient, PolkadotConfig};
use subxt_signer::{
	sr25519::{dev, Keypair},
	SecretUri,
};
use twox_hash::XxHash64;

const CERE: u128 = 10_000_000_000;

fn xxh(d: &[u8], s: u64) -> [u8; 8] {
	let mut h = XxHash64::with_seed(s);
	h.write(d);
	h.finish().to_le_bytes()
}

async fn constant(api: &OnlineClient<PolkadotConfig>, p: &str, n: &str) -> Result<u128> {
	api.constants()
		.at(&dynamic::constant(p, n))?
		.to_value()?
		.as_u128()
		.ok_or_else(|| anyhow!("{p}::{n}"))
}

async fn send(
	api: &OnlineClient<PolkadotConfig>,
	tx: subxt::tx::DynamicPayload,
	who: &Keypair,
) -> Result<()> {
	api.tx()
		.sign_and_submit_then_watch_default(&tx, who)
		.await?
		.wait_for_finalized_success()
		.await?;
	Ok(())
}

fn transfer(to: [u8; 32], v: u128) -> subxt::tx::DynamicPayload {
	dynamic::tx(
		"Balances",
		"transfer_keep_alive",
		vec![
			("dest", Value::unnamed_variant("Id", [Value::from_bytes(to)])),
			("value", Value::u128(v)),
		],
	)
}

#[tokio::main]
async fn main() -> Result<()> {
	let mut a = std::env::args().skip(1);
	let rpc = a.next().ok_or_else(|| anyhow!("rpc"))?;
	let contract =
		hex::decode(a.next().ok_or_else(|| anyhow!("contract"))?.trim_start_matches("0x"))?;
	let api = OnlineClient::<PolkadotConfig>::from_url(&rpc).await?;
	let alice = dev::alice();
	let s = 2 * constant(&api, "Contracts", "DepositPerItem").await?
		+ 65 * constant(&api, "Contracts", "DepositPerByte").await?;
	let ed = constant(&api, "Balances", "ExistentialDeposit").await?;
	let kp = |i: u8| {
		Keypair::from_uri(&format!("//T6C{i}").parse::<SecretUri>().expect("uri")).expect("key")
	};
	let c: Vec<Keypair> = (1..=5).map(kp).collect();
	let acc = |k: &Keypair| k.public_key().0;
	// (T, funding) per customer.
	let plan = [
		(10 * CERE, 2 * CERE),
		(3 * CERE, 50 * CERE),
		(10 * CERE, 0),
		(s + CERE / 2, 2 * CERE),
		(ed.max(CERE), 0),
	];
	for (k, (_, fund)) in c.iter().zip(plan.iter()) {
		if *fund > 0 {
			send(&api, transfer(acc(k), *fund), &alice).await?;
		}
	}
	// C2 deposits 2 CERE itself, so it has an entry before the move.
	let dep =
		&Blake2b::<blake2::digest::consts::U32>::digest(b"DdcBalancesDepositor::deposit")[..4];
	send(
		&api,
		dynamic::tx(
			"Contracts",
			"call",
			vec![
				("dest", Value::unnamed_variant("Id", [Value::from_bytes(&contract)])),
				("value", Value::u128(2 * CERE)),
				(
					"gas_limit",
					Value::named_composite([
						("ref_time", Value::u128(50_000_000_000)),
						("proof_size", Value::u128(1_000_000)),
					]),
				),
				("storage_deposit_limit", Value::unnamed_variant("None", Vec::<Value>::new())),
				("data", Value::from_bytes(dep)),
			],
		),
		&c[1],
	)
	.await?;
	let prefix =
		[xxh(b"DdcCustomers", 0), xxh(b"DdcCustomers", 1), xxh(b"Ledger", 0), xxh(b"Ledger", 1)]
			.concat();
	let mut items = Vec::new();
	let mut sum = 0u128;
	for (k, (t, _)) in c.iter().zip(plan.iter()) {
		let o = acc(k);
		let key = [prefix.clone(), Blake2b::<U16>::digest(o).to_vec(), o.to_vec()].concat();
		let mut v = o.to_vec();
		Compact(*t).encode_to(&mut v);
		Compact(*t).encode_to(&mut v);
		Compact(0u32).encode_to(&mut v);
		items.push(Value::unnamed_composite([Value::from_bytes(key), Value::from_bytes(v)]));
		sum += t;
	}
	send(
		&api,
		dynamic::tx(
			"Sudo",
			"sudo",
			vec![(
				"call",
				Value::unnamed_variant(
					"System",
					[Value::named_variant(
						"set_storage",
						[("items", Value::unnamed_composite(items))],
					)],
				),
			)],
		),
		&alice,
	)
	.await?;
	let mut pallet = [0u8; 32];
	pallet[..12].copy_from_slice(b"modlaccounts");
	send(&api, transfer(pallet, sum + 100 * CERE), &alice).await?;
	for (i, k) in c.iter().enumerate() {
		println!("C{} 0x{} T {}", i + 1, hex::encode(acc(k)), plan[i].0);
	}
	println!("sum T {sum}; new-entry deposit {s}; ED {ed}");
	Ok(())
}
