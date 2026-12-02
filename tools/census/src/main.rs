//! Census of the client each validator intention runs, read-only.
//!
//! At the finalized block: each stash in `Staking::Validators`, its authority-discovery key from
//! `Session::NextKeys`, the peer its signed DHT record names, and that peer's identify agent. Writes, per
//! session, (stash, peer id, agent, parsed token, time) per stash, EXPECTED, and `u_now`: the stashes whose
//! token equals EXPECTED, the token of our reference node running the published release. Submits nothing;
//! never dials a denied IP.

mod chain;
mod net;
mod record;
mod version;

use std::collections::HashSet;
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context, Result};
use clap::Parser;
use libp2p::Multiaddr;
use serde::Serialize;

/// Never contacted (owner's exclusion).
const ALWAYS_DENIED: &[&str] = &["49.12.35.203"];

#[derive(Parser)]
struct Args {
	/// RPC endpoint (ws:// or wss://) to read the validator set and session keys from.
	#[arg(long)]
	rpc: String,
	/// Kademlia entry points, each ending in /p2p/<peer id>.
	#[arg(long = "bootnode", required = true)]
	bootnodes: Vec<Multiaddr>,
	/// Our node running the published release image, ending in /p2p/<peer id>: its identify agent sets
	/// EXPECTED.
	#[arg(long)]
	reference: Multiaddr,
	/// release-record.json of the published release.
	#[arg(long)]
	release_record: PathBuf,
	/// The chain spec's protocol id, to also speak the legacy /<id>/kad protocol.
	#[arg(long)]
	protocol_id: Option<String>,
	/// Additional IPs never to contact.
	#[arg(long = "deny-ip")]
	deny_ips: Vec<IpAddr>,
	#[arg(long, default_value_t = 60)]
	lookup_timeout_secs: u64,
	#[arg(long, default_value_t = 30)]
	identify_timeout_secs: u64,
	/// Directory for the per-session output file census-<session>.json.
	#[arg(long, default_value = ".")]
	out_dir: PathBuf,
}

#[derive(Serialize, PartialEq, Debug)]
struct Row {
	stash: String,
	peer_id: Option<String>,
	agent: Option<String>,
	token: Option<String>,
	time: u64,
}

#[derive(Serialize)]
struct Output {
	expected: Option<String>,
	rows: Vec<Row>,
	u_now: Vec<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
	let args = Args::parse();
	let record: version::ReleaseRecord = serde_json::from_slice(
		&std::fs::read(&args.release_record)
			.with_context(|| format!("read {}", args.release_record.display()))?,
	)?;
	version::required(&record)?;
	let snap = chain::read(&args.rpc).await?;
	let mut denied: HashSet<IpAddr> =
		ALWAYS_DENIED.iter().map(|s| s.parse().expect("valid IP")).collect();
	denied.extend(args.deny_ips.iter().copied());
	let cfg = net::Config {
		bootnodes: args.bootnodes.clone(),
		protocols: net::kad_protocols(&snap.genesis, args.protocol_id.as_deref())?,
		denied,
		lookup_timeout: Duration::from_secs(args.lookup_timeout_secs),
		identify_timeout: Duration::from_secs(args.identify_timeout_secs),
	};
	let keys: Vec<_> = snap.authorities.iter().filter_map(|a| a.audi).collect();
	let found = net::crawl(&cfg, &keys, &args.reference).await?;
	let expected = version::expected(found.reference_agent.as_deref(), &record);
	let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();

	let rows: Vec<Row> = snap
		.authorities
		.iter()
		.map(|a| {
			let peer = a.audi.and_then(|k| found.peers.get(&k).copied());
			let agent = peer.and_then(|p| found.agents.get(&p).cloned());
			Row {
				stash: format!("0x{}", hex::encode(a.stash)),
				peer_id: peer.map(|p| p.to_string()),
				token: agent.as_deref().and_then(version::token).map(Into::into),
				agent,
				time,
			}
		})
		.collect();
	let u: Vec<String> = match &expected {
		Ok(e) => rows
			.iter()
			.filter(|r| version::on_release(r.agent.as_deref(), e))
			.map(|r| r.stash.clone())
			.collect(),
		Err(_) => Vec::new(),
	};
	let resolved = rows.iter().filter(|r| r.peer_id.is_some()).count();
	let identified = rows.iter().filter(|r| r.agent.is_some()).count();
	eprintln!(
		"session {}: {} intentions, {} resolved, {} identified, {} on the release client",
		snap.session,
		rows.len(),
		resolved,
		identified,
		u.len()
	);

	let path = args.out_dir.join(format!("census-{}.json", snap.session));
	let out = Output { expected: expected.as_ref().ok().cloned(), rows, u_now: u };
	std::fs::write(&path, serde_json::to_vec_pretty(&out)?)
		.with_context(|| format!("write {}", path.display()))?;
	eprintln!("wrote {}", path.display());
	expected
		.map(|e| eprintln!("EXPECTED {e:?}"))
		.map_err(|e| anyhow!("no EXPECTED, u_now left empty: {e}"))
}
