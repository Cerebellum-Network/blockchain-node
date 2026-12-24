//! S_dead from `grandpa_roundState` on our nodes, read-only, in two modes selected by observation:
//! - NORMAL (rounds completing, r7): voters missing from the prevotes of every one of the last N closed rounds
//!   on every observer, minus census-live stashes. For watching, not for C2a.
//! - STALLED (r49): when the round, set and finalized head are frozen with a lag above 50 for at least 10
//!   minutes on at least two observers, the frozen round's prevote lists name the non-voters. Exclusions:
//!   census-live, authored since E, seen prevoting. C2a is automatic only if α, β and γ hold; otherwise the
//!   output directory is the human-decision pack. Nothing is ever signed or submitted.

mod c2a;
mod chain;
mod normal;
mod stall;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, ValueEnum};
use jsonrpsee::ws_client::{WsClient, WsClientBuilder};
use serde::{Deserialize, Serialize};

use normal::{NodeView, RoundStates, DISAGREEMENT_LIMIT, MIN_ROUNDS};
use stall::{Evidence, Poll, Selection, StallRule, Status};

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Mode {
	/// NORMAL until it is complete while rounds still advance; STALLED if a stall is observed.
	Auto,
	Normal,
	Stalled,
}

#[derive(Parser)]
struct Args {
	/// Our nodes' RPC endpoints (ws://), ideally on different hosts/providers.
	#[arg(long = "rpc", required = true, num_args = 1)]
	rpcs: Vec<String>,
	/// census-<session>.json files; a stash in u_now of a census taken inside the stall window is excluded.
	#[arg(long = "census", num_args = 1)]
	censuses: Vec<PathBuf>,
	#[arg(long, value_enum, default_value_t = Mode::Auto)]
	mode: Mode,
	/// First block of the upgraded runtime (E): authorship since then excludes a stash.
	#[arg(long)]
	e_block: Option<u32>,
	#[arg(long, default_value_t = 50_000)]
	authorship_max_blocks: u32,
	#[arg(long, default_value_t = MIN_ROUNDS)]
	rounds: usize,
	#[arg(long, default_value_t = 30)]
	poll_secs: u64,
	#[arg(long, default_value_t = 3_600)]
	max_secs: u64,
	#[arg(long, default_value_t = stall::MIN_WINDOW_SECS)]
	stall_window_secs: u64,
	#[arg(long, default_value_t = stall::MIN_POLLS)]
	stall_min_polls: usize,
	#[arg(long, default_value_t = stall::MIN_FINALITY_LAG)]
	stall_min_lag: u32,
	/// Output directory: report.json, the raw round-state dumps, the evidence tables and the encoded C2a.
	#[arg(long)]
	out_dir: PathBuf,
}

#[derive(Deserialize)]
struct CensusRow {
	stash: String,
	time: u64,
}

#[derive(Deserialize)]
struct Census {
	rows: Vec<CensusRow>,
	u_now: Vec<String>,
}

#[derive(Serialize)]
struct NormalReport {
	complete: bool,
	set_id: u32,
	closed_rounds_per_node: Vec<Vec<u32>>,
	dead_keys_per_node: Vec<Option<BTreeSet<String>>>,
	disagreement: f64,
	disagreement_flag: bool,
	excluded_live_on_r: Vec<String>,
	unmapped_keys: Vec<String>,
	s_dead: Vec<String>,
}

#[derive(Serialize)]
struct Report {
	mode: &'static str,
	normal: Option<NormalReport>,
	stalled: Option<Selection>,
	c2a: Option<c2a::Encoded>,
}

fn now() -> u64 {
	SystemTime::now().duration_since(UNIX_EPOCH).expect("after 1970").as_secs()
}

fn write_json(path: &Path, v: &impl Serialize) -> Result<()> {
	std::fs::write(path, serde_json::to_vec_pretty(v)?)
		.with_context(|| format!("write {}", path.display()))
}

fn load_census(paths: &[PathBuf]) -> Result<Vec<Census>> {
	paths
		.iter()
		.map(|p| {
			Ok(serde_json::from_slice(
				&std::fs::read(p).with_context(|| format!("read {}", p.display()))?,
			)?)
		})
		.collect()
}

/// Stashes in u_now of every census whose rows were taken at or after `since`.
fn census_live_since(cs: &[Census], since: u64) -> BTreeSet<String> {
	cs.iter()
		.filter(|c| c.rows.iter().map(|r| r.time).max().is_some_and(|t| t >= since))
		.flat_map(|c| c.u_now.iter().map(|s| s.to_lowercase()))
		.collect()
}

async fn map_keys(
	c: &WsClient,
	at: &str,
	keys: &BTreeSet<String>,
) -> Result<BTreeMap<String, String>> {
	let mut out = BTreeMap::new();
	for k in keys {
		if let Some(s) = chain::stash_of(c, at, k).await? {
			out.insert(k.clone(), s);
		}
	}
	Ok(out)
}

fn is_frozen_now(polls: &[Poll]) -> bool {
	match polls {
		[.., a, b] => a.round == b.round && a.set_id == b.set_id,
		_ => false,
	}
}

async fn normal_report(
	clients: &[WsClient],
	views: &[NodeView],
	rounds: usize,
	live: &BTreeSet<String>,
) -> Result<NormalReport> {
	let set = views
		.iter()
		.filter_map(|v| v.best.keys().max().copied())
		.max()
		.unwrap_or_default();
	let per_node: Vec<Option<BTreeSet<String>>> =
		views.iter().map(|v| v.dead(set, rounds)).collect();
	let complete = per_node.len() >= 2 && per_node.iter().all(Option::is_some);
	let (mut keys, mut worst) = (BTreeSet::new(), 0.0f64);
	if complete {
		let sets: Vec<&BTreeSet<String>> = per_node.iter().flatten().collect();
		keys = sets[1..]
			.iter()
			.fold(sets[0].clone(), |a, s| a.intersection(s).cloned().collect());
		for i in 0..sets.len() {
			for j in i + 1..sets.len() {
				worst = worst.max(normal::disagreement(sets[i], sets[j]));
			}
		}
	}
	let (_, _, at) = chain::heads(&clients[0]).await?;
	let map = map_keys(&clients[0], &at, &keys).await?;
	let (mut s_dead, mut excluded) = (Vec::new(), Vec::new());
	for s in map.values() {
		if live.contains(s) {
			excluded.push(s.clone())
		} else {
			s_dead.push(s.clone())
		}
	}
	Ok(NormalReport {
		complete,
		set_id: set,
		closed_rounds_per_node: views
			.iter()
			.map(|v| v.closed(set).into_iter().take(rounds).map(|(r, _)| r).collect())
			.collect(),
		dead_keys_per_node: per_node,
		disagreement: worst,
		disagreement_flag: worst > DISAGREEMENT_LIMIT,
		unmapped_keys: keys.iter().filter(|k| !map.contains_key(*k)).cloned().collect(),
		excluded_live_on_r: excluded,
		s_dead,
	})
}

#[tokio::main]
async fn main() -> Result<()> {
	let args = Args::parse();
	let rule = StallRule {
		window_secs: args.stall_window_secs,
		min_polls: args.stall_min_polls,
		min_lag: args.stall_min_lag,
	};
	if args.mode != Mode::Normal && !rule.is_allowed() {
		bail!(
			"refusing to select: the stall rule needs >= {} s, >= {} polls and a lag > {} (r49 49.1)",
			stall::MIN_WINDOW_SECS,
			stall::MIN_POLLS,
			stall::MIN_FINALITY_LAG
		);
	}
	if args.mode != Mode::Normal && args.e_block.is_none() {
		bail!("--e-block is required to apply the authored-since-E exclusion");
	}
	if args.mode == Mode::Normal && args.rpcs.len() < 2 {
		bail!("NORMAL mode needs at least two --rpc observers");
	}
	if args.rounds < MIN_ROUNDS {
		bail!("--rounds must be at least {MIN_ROUNDS}");
	}
	let censuses = load_census(&args.censuses)?;
	let dumps = args.out_dir.join("round-states");
	std::fs::create_dir_all(&dumps)?;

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
	let mut polls: Vec<Vec<Poll>> = clients.iter().map(|_| Vec::new()).collect();
	let deadline = tokio::time::Instant::now() + Duration::from_secs(args.max_secs);
	let mut n = 0usize;
	let stalled = loop {
		let t = now();
		for (i, c) in clients.iter().enumerate() {
			let raw = chain::round_state(c).await?;
			write_json(&dumps.join(format!("node{i}-poll{n:05}.json")), &raw)?;
			let rs: RoundStates = serde_json::from_value(raw)?;
			let (finalized, best, _) = chain::heads(c).await?;
			polls[i].push(Poll {
				time: t,
				set_id: rs.set_id,
				round: rs.best.round,
				prevote_missing: rs.best.prevotes.missing.clone(),
				precommit_missing: rs.best.precommits.missing.clone(),
				prevote_weight: rs.best.prevotes.current_weight,
				threshold: rs.best.threshold_weight,
				total_weight: rs.best.total_weight,
				finalized,
				best,
			});
			views[i].observe(rs);
		}
		n += 1;
		let need = clients.len().min(2);
		let stalled_now =
			polls.iter().filter(|p| stall::frozen_window(p, &rule).is_some()).count() >= need;
		if args.mode != Mode::Normal && stalled_now {
			break true;
		}
		if args.mode != Mode::Stalled {
			let set = views
				.iter()
				.filter_map(|v| v.best.keys().max().copied())
				.max()
				.unwrap_or_default();
			let complete =
				clients.len() >= 2 && views.iter().all(|v| v.dead(set, args.rounds).is_some());
			let advancing = !polls.iter().any(|p| is_frozen_now(p));
			if complete && (args.mode == Mode::Normal || advancing) {
				break false;
			}
		}
		if tokio::time::Instant::now() >= deadline {
			break false;
		}
		tokio::time::sleep(Duration::from_secs(args.poll_secs)).await;
	};

	let mut report = Report { mode: "normal", normal: None, stalled: None, c2a: None };
	if stalled {
		report.mode = "stalled";
		let window_start = polls
			.iter()
			.filter_map(|p| stall::frozen_window(p, &rule).map(|w| w[0].time))
			.min()
			.expect("stalled");
		let (_, _, at) = chain::heads(&clients[0]).await?;
		let keys: BTreeSet<String> = polls
			.iter()
			.flatten()
			.flat_map(|p| p.prevote_missing.iter().chain(p.precommit_missing.iter()).cloned())
			.collect();
		let stash_of = map_keys(&clients[0], &at, &keys).await?;
		let live = census_live_since(&censuses, window_start);
		let e = args.e_block.expect("checked");
		let authored = chain::authored_since(&clients[0], e, args.authorship_max_blocks).await?;
		let ev = Evidence { stash_of: &stash_of, census_live: &live, authored_since_e: &authored };
		let sel = stall::select(&polls, &rule, &ev);

		let authorities: BTreeSet<String> =
			stash_of.values().cloned().chain(authored.iter().cloned()).collect();
		let authorship: BTreeMap<&String, bool> =
			authorities.iter().map(|s| (s, authored.contains(s))).collect();
		write_json(&args.out_dir.join("authorship-since-e.json"), &(e, authorship))?;
		let census_table: Vec<(&String, u64)> = censuses
			.iter()
			.flat_map(|c| c.rows.iter().map(|r| (&r.stash, r.time)))
			.collect();
		write_json(&args.out_dir.join("census-table.json"), &(census_table, &live))?;
		write_json(&args.out_dir.join("key-to-stash.json"), &stash_of)?;
		if sel.status == Status::StalledSelected {
			let list: Vec<String> = sel.s_dead.iter().cloned().collect();
			report.c2a = Some(c2a::encode(&args.rpcs[0], &list).await?);
		}
		report.stalled = Some(sel);
	} else {
		let live = census_live_since(&censuses, 0);
		report.normal = Some(normal_report(&clients, &views, args.rounds, &live).await?);
	}
	write_json(&args.out_dir.join("report.json"), &report)?;

	match (&report.normal, &report.stalled) {
		(_, Some(s)) => eprintln!(
			"STALLED: status {:?}, S_dead {}, alpha {} beta {} gamma {}, automatic {}{}",
			s.status,
			s.s_dead.len(),
			s.alpha,
			s.beta,
			s.gamma,
			s.automatic,
			if s.automatic || s.status != Status::StalledSelected {
				""
			} else {
				" -> HUMAN DECISION (pack)"
			}
		),
		(Some(r), None) => {
			eprintln!(
				"NORMAL: complete {}, S_dead {}, excluded {}, disagreement {:.2}{}",
				r.complete,
				r.s_dead.len(),
				r.excluded_live_on_r.len(),
				r.disagreement,
				if r.disagreement_flag { " FLAG" } else { "" }
			);
			if !r.complete {
				return Err(anyhow!("neither a complete NORMAL result nor a declared stall"));
			}
		},
		(None, None) => unreachable!(),
	}
	Ok(())
}
