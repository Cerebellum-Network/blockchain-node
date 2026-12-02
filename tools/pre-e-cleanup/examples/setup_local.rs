//! LOCAL TEST NETS ONLY: creates one of each T-4 target on a dev chain with dev keys (//Alice is sudo and a
//! TechComm member) and writes a targets file in the t4_targets.json schema, so the tool can be rehearsed.
//!
//! cargo run --release --example setup_local -- ws://127.0.0.1:<port> <out targets.json> <out agendas.txt>

use anyhow::{anyhow, Result};
use serde_json::json;
use subxt::dynamic::{self, Value};
use subxt::utils::AccountId32;
use subxt::{OnlineClient, PolkadotConfig};
use subxt_signer::sr25519::{dev, Keypair};
use subxt_signer::SecretUri;

type Client = OnlineClient<PolkadotConfig>;

fn call(pallet: &str, name: &str, fields: Vec<(&str, Value)>) -> Value {
	Value::unnamed_variant(pallet, [Value::named_variant(name, fields)])
}

fn hex0x(b: &[u8]) -> String {
	format!("0x{}", hex::encode(b))
}

fn blake2_256(d: &[u8]) -> [u8; 32] {
	use blake2::digest::consts::U32;
	use blake2::{Blake2b, Digest};
	Blake2b::<U32>::digest(d).into()
}

/// Submits and waits for finalized success; returns (block number, extrinsic index).
async fn submit(api: &Client, tx: subxt::tx::DynamicPayload, who: &Keypair) -> Result<(u32, u32)> {
	let p = api.tx().sign_and_submit_then_watch_default(&tx, who).await?;
	let in_block = p.wait_for_finalized().await?;
	let events = in_block.wait_for_success().await?;
	let idx = events.extrinsic_index();
	let n = api.blocks().at(in_block.block_hash()).await?.number();
	Ok((n, idx))
}

async fn reserved(api: &Client, who: &AccountId32) -> Result<u128> {
	let v = api
		.storage()
		.at_latest()
		.await?
		.fetch(&dynamic::storage("System", "Account", vec![Value::from_bytes(who.0)]))
		.await?
		.ok_or_else(|| anyhow!("no account"))?
		.to_value()?;
	let s = format!("{v:?}");
	// The reserved field as the decoded value prints it: `"reserved", Value { value: Primitive(U128(n))`.
	let after = s.split("\"reserved\"").nth(1).ok_or_else(|| anyhow!("no reserved"))?;
	let num: String = after
		.split("U128(")
		.nth(1)
		.ok_or_else(|| anyhow!("no U128"))?
		.chars()
		.take_while(|c| c.is_ascii_digit())
		.collect();
	Ok(num.parse()?)
}

async fn best(api: &Client) -> Result<u32> {
	Ok(api.blocks().at_latest().await?.number())
}

#[tokio::main]
async fn main() -> Result<()> {
	let mut a = std::env::args().skip(1);
	let rpc = a.next().ok_or_else(|| anyhow!("rpc"))?;
	let out = a.next().ok_or_else(|| anyhow!("out"))?;
	let agendas_out = a.next().ok_or_else(|| anyhow!("agendas out"))?;
	let api = Client::from_url(&rpc).await?;
	let (alice, bob, charlie, dave, eve, ferdie) =
		(dev::alice(), dev::bob(), dev::charlie(), dev::dave(), dev::eve(), dev::ferdie());
	let alice_stash = Keypair::from_uri(&"//Alice//stash".parse::<SecretUri>()?)?;
	// //Charlie has no genesis balance on the local spec; its stash does.
	let charlie_stash = Keypair::from_uri(&"//Charlie//stash".parse::<SecretUri>()?)?;
	let acc = |k: &Keypair| AccountId32::from(k.public_key());
	let sudo = |c: Value| dynamic::tx("Sudo", "sudo", vec![("call", c)]);
	let remark = |b: &[u8]| call("System", "remark", vec![("remark", Value::from_bytes(b))]);

	// Preimage A (bob) backs the referendum, preimage B (dave) stands alone.
	let pa = api.tx().call_data(&dynamic::tx(
		"System",
		"remark",
		vec![("remark", Value::from_bytes(b"t4 referendum"))],
	))?;
	let pb = api.tx().call_data(&dynamic::tx(
		"System",
		"remark",
		vec![("remark", Value::from_bytes(b"t4 standalone"))],
	))?;
	let r0 = reserved(&api, &acc(&bob)).await?;
	submit(
		&api,
		dynamic::tx("Preimage", "note_preimage", vec![("bytes", Value::from_bytes(&pa))]),
		&bob,
	)
	.await?;
	let ticket_a = reserved(&api, &acc(&bob)).await? - r0;
	let r0 = reserved(&api, &acc(&dave)).await?;
	submit(
		&api,
		dynamic::tx("Preimage", "note_preimage", vec![("bytes", Value::from_bytes(&pb))]),
		&dave,
	)
	.await?;
	let ticket_b = reserved(&api, &acc(&dave)).await? - r0;

	// Referendum on the root track, proposal by Lookup, decision deposit by charlie.
	let count = api
		.storage()
		.at_latest()
		.await?
		.fetch(&dynamic::storage("Referenda", "ReferendumCount", ()))
		.await?;
	let index = count.and_then(|v| v.to_value().ok().and_then(|v| v.as_u128())).unwrap_or(0) as u32;
	let r0 = reserved(&api, &acc(&bob)).await?;
	submit(
		&api,
		dynamic::tx(
			"Referenda",
			"submit",
			vec![
				(
					"proposal_origin",
					Value::unnamed_variant(
						"system",
						[Value::unnamed_variant("Root", Vec::<Value>::new())],
					),
				),
				(
					"proposal",
					Value::named_variant(
						"Lookup",
						[
							("hash", Value::from_bytes(blake2_256(&pa))),
							("len", Value::u128(pa.len() as u128)),
						],
					),
				),
				("enactment_moment", Value::unnamed_variant("After", [Value::u128(2)])),
			],
		),
		&bob,
	)
	.await?;
	let submission = reserved(&api, &acc(&bob)).await? - r0;
	let r0 = reserved(&api, &acc(&charlie_stash)).await?;
	submit(
		&api,
		dynamic::tx(
			"Referenda",
			"place_decision_deposit",
			vec![("index", Value::u128(index as u128))],
		),
		&charlie_stash,
	)
	.await?;
	let decision = reserved(&api, &acc(&charlie_stash)).await? - r0;
	let info = api
		.storage()
		.at_latest()
		.await?
		.fetch(&dynamic::storage(
			"Referenda",
			"ReferendumInfoFor",
			vec![Value::u128(index as u128)],
		))
		.await?
		.ok_or_else(|| anyhow!("no referendum"))?;

	// Whitelisted call.
	let wl = blake2_256(b"t4 whitelisted");
	submit(
		&api,
		sudo(call("Whitelist", "whitelist_call", vec![("call_hash", Value::from_bytes(wl))])),
		&alice,
	)
	.await?;

	// Two scheduler agendas far enough ahead.
	let now = best(&api).await?;
	let (w1, w2) = (now + 2_000, now + 3_000);
	// W1's task is larger than an inline Bounded (128 bytes), so the scheduler notes and requests its preimage:
	// a requested preimage with a live referrer, like Mainnet's 0x645d.
	let big = [7u8; 200];
	let big_call = api.tx().call_data(&dynamic::tx(
		"System",
		"remark",
		vec![("remark", Value::from_bytes(big))],
	))?;
	for (w, body) in [(w1, &big[..]), (w2, &b"t4 agenda"[..])] {
		submit(
			&api,
			sudo(call(
				"Scheduler",
				"schedule",
				vec![
					("when", Value::u128(w as u128)),
					("maybe_periodic", Value::unnamed_variant("None", Vec::<Value>::new())),
					("priority", Value::u128(0)),
					("call", remark(body)),
				],
			)),
			&alice,
		)
		.await?;
	}
	std::fs::write(&agendas_out, format!("{w1} {w2}\n"))?;

	// TechComm proposal with threshold 3, then two nays so it can be closed as disapproved.
	let prop_value = remark(b"t4 techcomm");
	let prop = api.tx().call_data(&dynamic::tx(
		"System",
		"remark",
		vec![("remark", Value::from_bytes(b"t4 techcomm"))],
	))?;
	let pcount = api
		.storage()
		.at_latest()
		.await?
		.fetch(&dynamic::storage("TechComm", "ProposalCount", ()))
		.await?;
	let pindex =
		pcount.and_then(|v| v.to_value().ok().and_then(|v| v.as_u128())).unwrap_or(0) as u32;
	submit(
		&api,
		dynamic::tx(
			"TechComm",
			"propose",
			vec![
				("threshold", Value::u128(3)),
				("proposal", prop_value),
				("length_bound", Value::u128(prop.len() as u128)),
			],
		),
		&alice,
	)
	.await?;
	let phash = blake2_256(&prop);
	for k in [&bob, &alice_stash] {
		submit(
			&api,
			dynamic::tx(
				"TechComm",
				"vote",
				vec![
					("proposal", Value::from_bytes(phash)),
					("index", Value::u128(pindex as u128)),
					("approve", Value::bool(false)),
				],
			),
			k,
		)
		.await?;
	}

	// Two multisigs (threshold 2): one by dave with eve+ferdie, one by bob with charlie+ferdie.
	let mut multisigs = Vec::new();
	for (dep, others, tag) in [
		(&dave, [&eve, &ferdie], b"t4 ms one".as_slice()),
		(&bob, [&charlie, &ferdie], b"t4 ms two".as_slice()),
	] {
		let mut others: Vec<AccountId32> = others.iter().map(|k| acc(k)).collect();
		others.sort();
		let h = blake2_256(tag);
		let r0 = reserved(&api, &acc(dep)).await?;
		let (height, ext) = submit(
			&api,
			dynamic::tx(
				"Multisig",
				"approve_as_multi",
				vec![
					("threshold", Value::u128(2)),
					(
						"other_signatories",
						Value::unnamed_composite(others.iter().map(|o| Value::from_bytes(o.0))),
					),
					("maybe_timepoint", Value::unnamed_variant("None", Vec::<Value>::new())),
					("call_hash", Value::from_bytes(h)),
					(
						"max_weight",
						Value::named_composite([
							("ref_time", Value::u128(0)),
							("proof_size", Value::u128(0)),
						]),
					),
				],
			),
			dep,
		)
		.await?;
		let deposit = reserved(&api, &acc(dep)).await? - r0;
		// multi_account_id: blake2_256(b"modlpy/utilisuba" ++ SCALE(sorted signatories) ++ threshold u16 LE).
		let mut all: Vec<AccountId32> = others.clone();
		all.push(acc(dep));
		all.sort();
		let mut pre = b"modlpy/utilisuba".to_vec();
		pre.push((all.len() as u8) << 2);
		for s in &all {
			pre.extend_from_slice(&s.0);
		}
		pre.extend_from_slice(&2u16.to_le_bytes());
		let multi = AccountId32(blake2_256(&pre));
		multisigs.push(json!({
			"multisigAccount": multi.to_string(),
			"callHash": hex0x(&h),
			"depositor": acc(dep).to_string(),
			"deposit": deposit,
			"cancel": {
				"threshold": 2,
				"otherSignatories": others.iter().map(|o| o.to_string()).collect::<Vec<_>>(),
				"timepoint": {"height": height, "index": ext},
				"callHash": hex0x(&h),
				"encodedCall_spec73158": ""
			}
		}));
	}

	// The vault: a fresh account holding a free balance, swept by act g.
	let vault = Keypair::from_uri(&"//T4Vault".parse::<SecretUri>()?)?;
	let amount: u128 = 10_008 * 10u128.pow(7);
	submit(
		&api,
		dynamic::tx(
			"Balances",
			"transfer_keep_alive",
			vec![
				("dest", Value::unnamed_variant("Id", [Value::from_bytes(acc(&vault).0)])),
				("value", Value::u128(amount)),
			],
		),
		&alice,
	)
	.await?;
	let mut treasury = [0u8; 32];
	treasury[..12].copy_from_slice(b"modlpy/trsry");

	let t = json!({
		"referendum51": {
			"index": index,
			"submissionDeposit": {"who": acc(&bob).to_string(), "amount": submission},
			"decisionDeposit": {"who": acc(&charlie_stash).to_string(), "amount": decision},
			"raw": hex0x(info.encoded())
		},
		"whitelist": {"whitelistedCallHashes": [hex0x(&wl)]},
		"preimages": [
			{"hash": hex0x(&blake2_256(&pa)), "json": {"unrequested": {"ticket": [acc(&bob).to_string(), ticket_a], "len": pa.len()}}},
			{"hash": hex0x(&blake2_256(&pb)), "json": {"unrequested": {"ticket": [acc(&dave).to_string(), ticket_b], "len": pb.len()}}},
			{"hash": hex0x(&wl)},
			{"hash": hex0x(&blake2_256(&big_call))}
		],
		"techComm": {"proposals": [{"hash": hex0x(&phash), "call": {"data": hex0x(&prop)}, "voting": {"index": pindex}}]},
		"accounts": {
			"payoutsVault": {"hex": hex0x(&acc(&vault).0), "account": {"data": {"free": amount}}},
			"treasury": {"hex": hex0x(&treasury)}
		},
		"multisigs": multisigs
	});
	std::fs::write(&out, serde_json::to_vec_pretty(&t)?)?;
	println!(
		"wrote {out}; preimages {} {}; agendas {w1} {w2}",
		hex0x(&blake2_256(&pa)),
		hex0x(&blake2_256(&pb))
	);
	Ok(())
}
