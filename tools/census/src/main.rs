//! Census of the client each validator intention runs, read-only.
//!
//! At the finalized block: each stash in `Staking::Validators`, its authority-discovery key from
//! `Session::NextKeys`, the peer its signed DHT record names, and that peer's identify agent. Writes, per
//! session, only (stash, peer id, agent, time) per stash, and `u_now`: the stashes whose client version (the
//! agent up to the first " (") equals `--release-client`. Submits nothing; never dials a denied IP.

mod chain;
mod net;
mod record;

use std::collections::HashSet;
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use clap::Parser;
use libp2p::Multiaddr;
use serde::Serialize;

/// Never contacted (owner's exclusion).
const ALWAYS_DENIED: &[&str] = &["49.12.35.203"];
const AGENT_SUFFIX: &str = " (";

#[derive(Parser)]
struct Args {
	/// RPC endpoint (ws:// or wss://) to read the validator set and session keys from.
	#[arg(long)]
	rpc: String,
	/// Kademlia entry points, each ending in /p2p/<peer id>.
	#[arg(long = "bootnode", required = true)]
	bootnodes: Vec<Multiaddr>,
	/// The client version of release R, as identify reports it before " (<node name>)".
	#[arg(long)]
	release_client: String,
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
	time: u64,
}

#[derive(Serialize)]
struct Output {
	rows: Vec<Row>,
	u_now: Vec<String>,
}

fn client_version(agent: &str) -> &str {
	agent.split_once(AGENT_SUFFIX).map_or(agent, |(v, _)| v)
}

fn u_now(rows: &[Row], release_client: &str) -> Vec<String> {
	rows.iter()
		.filter(|r| r.agent.as_deref().map(client_version) == Some(release_client))
		.map(|r| r.stash.clone())
		.collect()
}

#[tokio::main]
async fn main() -> Result<()> {
	let args = Args::parse();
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
	let found = net::crawl(&cfg, &keys).await?;
	let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();

	let rows: Vec<Row> = snap
		.authorities
		.iter()
		.map(|a| {
			let peer = a.audi.and_then(|k| found.peers.get(&k).copied());
			Row {
				stash: format!("0x{}", hex::encode(a.stash)),
				peer_id: peer.map(|p| p.to_string()),
				agent: peer.and_then(|p| found.agents.get(&p).cloned()),
				time,
			}
		})
		.collect();
	let u = u_now(&rows, &args.release_client);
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
	std::fs::write(&path, serde_json::to_vec_pretty(&Output { rows, u_now: u })?)
		.with_context(|| format!("write {}", path.display()))?;
	eprintln!("wrote {}", path.display());
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn row(stash: &str, agent: Option<&str>) -> Row {
		Row { stash: stash.into(), peer_id: None, agent: agent.map(Into::into), time: 0 }
	}

	#[test]
	fn the_client_version_is_the_agent_before_the_node_name() {
		assert_eq!(client_version("Cere Node/v8.7.0-abc (node-1)"), "Cere Node/v8.7.0-abc");
		assert_eq!(
			client_version("Cere Node/v8.7.0-abc (node-1) (litep2p)"),
			"Cere Node/v8.7.0-abc"
		);
		assert_eq!(client_version("bare"), "bare");
	}

	#[test]
	fn only_stashes_on_the_release_client_are_in_u_now() {
		let rows = [
			row("new", Some("Cere Node/v8.7.0-abc (a)")),
			row("old", Some("Cere Node/v8.6.0-def (b)")),
			row("prefix", Some("Cere Node/v8.7.0-abcd (c)")),
			row("unresolved", None),
		];
		assert_eq!(u_now(&rows, "Cere Node/v8.7.0-abc"), vec!["new".to_string()]);
	}
}
