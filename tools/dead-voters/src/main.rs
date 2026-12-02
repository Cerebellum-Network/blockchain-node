//! S_dead: the GRANDPA voters missing from the prevotes of every one of the last N closed rounds, as seen by
//! EVERY polled node, mapped to their stashes, minus the stashes the census saw live on release R.
//!
//! Read-only: polls `grandpa_roundState` on two or more of our nodes and reads `Session::KeyOwner` at the
//! finalized head. Block authorship is not used. A round counts only once closed, i.e. once a later round is
//! that node's best, so a slow voter in the round in progress is not counted as missing.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hasher;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use blake2::{Blake2b512, Digest};
use clap::Parser;
use jsonrpsee::core::client::ClientT;
use jsonrpsee::rpc_params;
use jsonrpsee::ws_client::{WsClient, WsClientBuilder};
use serde::{Deserialize, Serialize};
use twox_hash::XxHash64;

const MIN_ROUNDS: usize = 5;
const DISAGREEMENT_LIMIT: f64 = 0.10;
const KEY_LEN: usize = 32;
const SS58_PREFIX: &[u8] = b"SS58PRE";
const SS58_CHECKSUM_LEN: usize = 2;
const SS58_ONE_BYTE_PREFIX_MAX: u8 = 63;
const GRANDPA_KEY_TYPE: &[u8; 4] = b"gran";
/// SCALE compact encoding of 32, the length of the grandpa key in the KeyOwner map key.
const COMPACT_32: u8 = 32 << 2;

#[derive(Parser)]
struct Args {
	/// Our nodes' RPC endpoints (ws://), at least two.
	#[arg(long = "rpc", required = true, num_args = 1)]
	rpcs: Vec<String>,
	/// census-<session>.json from the census tool; its u_now stashes are never in S_dead.
	#[arg(long)]
	census: PathBuf,
	/// Closed rounds every node must have seen.
	#[arg(long, default_value_t = MIN_ROUNDS)]
	rounds: usize,
	#[arg(long, default_value_t = 2)]
	poll_secs: u64,
	/// Give up (and report the rounds seen) after this long.
	#[arg(long, default_value_t = 900)]
	max_secs: u64,
	#[arg(long)]
	out: PathBuf,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Votes {
	missing: BTreeSet<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RoundState {
	round: u32,
	prevotes: Votes,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RoundStates {
	set_id: u32,
	best: RoundState,
	background: Vec<RoundState>,
}

#[derive(Deserialize)]
struct Census {
	u_now: Vec<String>,
}

/// One node's view: per (set id, round), the prevote-missing set last seen, and its best round per set.
#[derive(Default)]
struct NodeView {
	missing: BTreeMap<(u32, u32), BTreeSet<String>>,
	best: BTreeMap<u32, u32>,
}

impl NodeView {
	fn observe(&mut self, s: RoundStates) {
		let best = self.best.entry(s.set_id).or_default();
		*best = (*best).max(s.best.round);
		for r in s.background.into_iter().chain(std::iter::once(s.best)) {
			self.missing.insert((s.set_id, r.round), r.prevotes.missing);
		}
	}

	/// Closed rounds of `set`, newest first: rounds below this node's best round.
	fn closed(&self, set: u32) -> Vec<(u32, &BTreeSet<String>)> {
		let best = self.best.get(&set).copied().unwrap_or_default();
		self.missing
			.range((set, 0)..(set, best))
			.rev()
			.map(|((_, round), m)| (*round, m))
			.collect()
	}

	/// Missing from every one of the newest `n` closed rounds; `None` if fewer than `n` are closed.
	fn dead(&self, set: u32, n: usize) -> Option<BTreeSet<String>> {
		let closed = self.closed(set);
		if closed.len() < n {
			return None;
		}
		let mut it = closed.into_iter().take(n).map(|(_, m)| m.clone());
		let first = it.next()?;
		Some(it.fold(first, |acc, m| acc.intersection(&m).cloned().collect()))
	}
}

/// |A Δ B| / |A ∪ B|, 0 when both are empty.
fn disagreement(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
	let union = a.union(b).count();
	if union == 0 {
		return 0.0;
	}
	a.symmetric_difference(b).count() as f64 / union as f64
}

fn ss58_decode(s: &str) -> Result<[u8; KEY_LEN]> {
	let raw = bs58::decode(s).into_vec()?;
	let prefix_len = match raw.first() {
		Some(b) if *b <= SS58_ONE_BYTE_PREFIX_MAX => 1,
		Some(_) => 2,
		None => bail!("empty ss58"),
	};
	if raw.len() != prefix_len + KEY_LEN + SS58_CHECKSUM_LEN {
		bail!("ss58 {s} is {} bytes", raw.len());
	}
	let body = &raw[..prefix_len + KEY_LEN];
	let hash = Blake2b512::new().chain_update(SS58_PREFIX).chain_update(body).finalize();
	if hash[..SS58_CHECKSUM_LEN] != raw[prefix_len + KEY_LEN..] {
		bail!("ss58 {s} has a bad checksum");
	}
	Ok(body[prefix_len..].try_into().expect("32 bytes"))
}

fn xxh64(data: &[u8], seed: u64) -> [u8; 8] {
	let mut h = XxHash64::with_seed(seed);
	h.write(data);
	h.finish().to_le_bytes()
}

fn twox_128(data: &[u8]) -> Vec<u8> {
	[xxh64(data, 0), xxh64(data, 1)].concat()
}

/// `Session::KeyOwner((b"gran", key))`: a Twox64Concat map over the SCALE-encoded (KeyTypeId, Vec<u8>).
fn key_owner_key(grandpa: &[u8; KEY_LEN]) -> Vec<u8> {
	let enc = [GRANDPA_KEY_TYPE.as_slice(), &[COMPACT_32], grandpa].concat();
	[twox_128(b"Session"), twox_128(b"KeyOwner"), xxh64(&enc, 0).to_vec(), enc].concat()
}

async fn stash_of(client: &WsClient, at: &str, key: &str) -> Result<Option<String>> {
	let k = ss58_decode(key)?;
	let v: Option<String> = client
		.request(
			"state_getStorage",
			rpc_params![format!("0x{}", hex::encode(key_owner_key(&k))), at],
		)
		.await?;
	Ok(v.map(|v| v.to_lowercase()))
}

#[derive(Serialize)]
struct Output {
	set_id: u32,
	rounds_required: usize,
	closed_rounds_per_node: Vec<Vec<u32>>,
	complete: bool,
	dead_keys_per_node: Vec<Option<BTreeSet<String>>>,
	disagreement: f64,
	disagreement_flag: bool,
	dead_keys: BTreeSet<String>,
	unmapped_keys: Vec<String>,
	excluded_live_on_r: Vec<String>,
	s_dead: Vec<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
	let args = Args::parse();
	if args.rpcs.len() < 2 {
		bail!("at least two --rpc nodes are required");
	}
	if args.rounds < MIN_ROUNDS {
		bail!("--rounds must be at least {MIN_ROUNDS}");
	}
	let census: Census =
		serde_json::from_slice(&std::fs::read(&args.census).context("read census")?)?;
	let live: BTreeSet<String> = census.u_now.iter().map(|s| s.to_lowercase()).collect();

	let mut clients = Vec::new();
	for uri in &args.rpcs {
		clients.push(
			WsClientBuilder::default()
				.build(uri)
				.await
				.with_context(|| format!("connect {uri}"))?,
		);
	}
	let mut views: Vec<NodeView> = clients.iter().map(|_| NodeView::default()).collect();
	let deadline = tokio::time::Instant::now() + Duration::from_secs(args.max_secs);
	let set = loop {
		for (c, v) in clients.iter().zip(views.iter_mut()) {
			let s: RoundStates = c.request("grandpa_roundState", rpc_params![]).await?;
			v.observe(s);
		}
		let set = views
			.iter()
			.filter_map(|v| v.best.keys().max().copied())
			.max()
			.unwrap_or_default();
		let done = views.iter().all(|v| v.dead(set, args.rounds).is_some());
		if done || tokio::time::Instant::now() >= deadline {
			break set;
		}
		tokio::time::sleep(Duration::from_secs(args.poll_secs)).await;
	};

	let per_node: Vec<Option<BTreeSet<String>>> =
		views.iter().map(|v| v.dead(set, args.rounds)).collect();
	let complete = per_node.iter().all(Option::is_some);
	let mut dead_keys = BTreeSet::new();
	let mut worst = 0.0f64;
	if complete {
		let sets: Vec<&BTreeSet<String>> = per_node.iter().flatten().collect();
		dead_keys = sets[1..]
			.iter()
			.fold(sets[0].clone(), |acc, s| acc.intersection(s).cloned().collect());
		for i in 0..sets.len() {
			for j in i + 1..sets.len() {
				worst = worst.max(disagreement(sets[i], sets[j]));
			}
		}
	}

	let at: String = clients[0].request("chain_getFinalizedHead", rpc_params![]).await?;
	let (mut s_dead, mut excluded, mut unmapped) = (Vec::new(), Vec::new(), Vec::new());
	for key in &dead_keys {
		match stash_of(&clients[0], &at, key).await? {
			Some(stash) if live.contains(&stash) => excluded.push(stash),
			Some(stash) => s_dead.push(stash),
			None => unmapped.push(key.clone()),
		}
	}

	let out = Output {
		set_id: set,
		rounds_required: args.rounds,
		closed_rounds_per_node: views
			.iter()
			.map(|v| v.closed(set).into_iter().take(args.rounds).map(|(r, _)| r).collect())
			.collect(),
		complete,
		dead_keys_per_node: per_node,
		disagreement: worst,
		disagreement_flag: worst > DISAGREEMENT_LIMIT,
		dead_keys,
		unmapped_keys: unmapped,
		excluded_live_on_r: excluded,
		s_dead,
	};
	std::fs::write(&args.out, serde_json::to_vec_pretty(&out)?)?;
	eprintln!(
		"set {}: complete={} S_dead={} excluded(live on R)={} unmapped={} disagreement={:.2}{}",
		out.set_id,
		out.complete,
		out.s_dead.len(),
		out.excluded_live_on_r.len(),
		out.unmapped_keys.len(),
		out.disagreement,
		if out.disagreement_flag { " FLAG" } else { "" }
	);
	if !out.complete {
		return Err(anyhow!("fewer than {} closed rounds on some node: no S_dead", args.rounds));
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn rs(set: u32, best: u32, best_missing: &[&str], bg: &[(u32, &[&str])]) -> RoundStates {
		let set_of = |m: &[&str]| Votes { missing: m.iter().map(|s| s.to_string()).collect() };
		RoundStates {
			set_id: set,
			best: RoundState { round: best, prevotes: set_of(best_missing) },
			background: bg
				.iter()
				.map(|(r, m)| RoundState { round: *r, prevotes: set_of(m) })
				.collect(),
		}
	}

	fn set(v: &[&str]) -> BTreeSet<String> {
		v.iter().map(|s| s.to_string()).collect()
	}

	#[test]
	fn a_voter_missing_in_every_closed_round_is_dead_and_a_sometimes_missing_one_is_not() {
		let mut v = NodeView::default();
		for r in 1..=6u32 {
			let missing: &[&str] = if r % 2 == 0 { &["X", "Y"] } else { &["X"] };
			v.observe(rs(0, r, missing, &[]));
		}
		v.observe(rs(0, 7, &["X", "Y", "Z"], &[]));
		assert_eq!(v.dead(0, 5), Some(set(&["X"])));
	}

	#[test]
	fn the_round_in_progress_is_not_counted() {
		let mut v = NodeView::default();
		for r in 1..=5u32 {
			v.observe(rs(0, r, &["X"], &[]));
		}
		assert_eq!(v.dead(0, 5), None);
		v.observe(rs(0, 6, &["X", "Z"], &[]));
		assert_eq!(v.dead(0, 5), Some(set(&["X"])));
	}

	#[test]
	fn background_rounds_are_closed_rounds() {
		let mut v = NodeView::default();
		let bg: Vec<(u32, &[&str])> = (1..=5u32).map(|r| (r, &["X"][..])).collect();
		v.observe(rs(0, 6, &[], &bg));
		assert_eq!(v.dead(0, 5), Some(set(&["X"])));
	}

	#[test]
	fn rounds_of_an_older_set_do_not_count() {
		let mut v = NodeView::default();
		for r in 1..=6u32 {
			v.observe(rs(0, r, &["X"], &[]));
		}
		v.observe(rs(1, 2, &[], &[(1, &["X"])]));
		assert_eq!(v.dead(1, 5), None);
		assert_eq!(v.dead(0, 5), Some(set(&["X"])));
	}

	#[test]
	fn disagreement_above_ten_percent_is_flagged() {
		let a = set(&["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"]);
		let mut b = a.clone();
		assert_eq!(disagreement(&a, &b), 0.0);
		b.insert("K".into());
		assert!(disagreement(&a, &b) <= DISAGREEMENT_LIMIT);
		b.insert("L".into());
		assert!(disagreement(&a, &b) > DISAGREEMENT_LIMIT);
		assert_eq!(disagreement(&set(&[]), &set(&[])), 0.0);
	}

	#[test]
	fn ss58_decodes_a_known_key_and_rejects_a_bad_checksum() {
		assert_eq!(
			hex::encode(ss58_decode("5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY").unwrap()),
			"d43593c715fdd31c61141abd04a99fd6822c8558854ccde39a5684e7a56da27d"
		);
		assert!(ss58_decode("5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQZ").is_err());
	}

	#[test]
	fn the_key_owner_key_is_session_key_owner_over_the_encoded_pair() {
		let k = key_owner_key(&[1u8; 32]);
		assert_eq!(
			hex::encode(&k[..32]),
			"cec5070d609dd3497f72bde07fc96ba0726380404683fc89e8233450c8aa1950"
		);
		assert_eq!(&k[40..44], b"gran");
		assert_eq!(k[44], 0x80);
		assert_eq!(k.len(), 32 + 8 + 4 + 1 + 32);
	}
}
