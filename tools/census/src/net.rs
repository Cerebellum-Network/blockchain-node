//! A Kademlia client and identify: resolve authority-discovery records, dial the peers they name, and
//! read each peer's identify agent. It never listens, never answers queries, and refuses to dial a denied IP
//! (checked after DNS resolution, so a name pointing at a denied host is refused too).

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use anyhow::{anyhow, Result};
use futures::StreamExt;
use libp2p::core::transport::{DialOpts, ListenerId, TransportError, TransportEvent};
use libp2p::core::upgrade::Version;
use libp2p::kad::{self, store::MemoryStore, GetRecordOk, Mode, QueryId, QueryResult, RecordKey};
use libp2p::multiaddr::Protocol;
use libp2p::swarm::{NetworkBehaviour, SwarmEvent};
use libp2p::{identify, noise, tcp, yamux, Multiaddr, PeerId, StreamProtocol, Swarm, Transport};
use sha2::{Digest, Sha256};
use tokio::time::{sleep_until, Instant};

use crate::chain::AuthorityKey;
use crate::record::{self, Verified};

const IDENTIFY_PROTOCOL: &str = "/substrate/1.0";
const OUR_AGENT: &str = "census/0.1";
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const LOOKUP_GRACE: Duration = Duration::from_secs(5);

/// Refuses to dial or listen on any address whose IP is denied.
pub struct DenyIps<T> {
	inner: T,
	denied: HashSet<IpAddr>,
}

impl<T> DenyIps<T> {
	pub fn new(inner: T, denied: HashSet<IpAddr>) -> Self {
		Self { inner, denied }
	}

	fn is_denied(&self, addr: &Multiaddr) -> bool {
		addr.iter().any(|p| match p {
			Protocol::Ip4(ip) => self.denied.contains(&IpAddr::V4(ip)),
			Protocol::Ip6(ip) => self.denied.contains(&IpAddr::V6(ip)),
			_ => false,
		})
	}
}

impl<T: Transport + Unpin> Transport for DenyIps<T> {
	type Output = T::Output;
	type Error = T::Error;
	type ListenerUpgrade = T::ListenerUpgrade;
	type Dial = T::Dial;

	fn listen_on(
		&mut self,
		id: ListenerId,
		addr: Multiaddr,
	) -> Result<(), TransportError<Self::Error>> {
		if self.is_denied(&addr) {
			return Err(TransportError::MultiaddrNotSupported(addr));
		}
		self.inner.listen_on(id, addr)
	}

	fn remove_listener(&mut self, id: ListenerId) -> bool {
		self.inner.remove_listener(id)
	}

	fn dial(
		&mut self,
		addr: Multiaddr,
		opts: DialOpts,
	) -> Result<Self::Dial, TransportError<Self::Error>> {
		if self.is_denied(&addr) {
			return Err(TransportError::MultiaddrNotSupported(addr));
		}
		self.inner.dial(addr, opts)
	}

	fn poll(
		mut self: Pin<&mut Self>,
		cx: &mut Context<'_>,
	) -> Poll<TransportEvent<Self::ListenerUpgrade, Self::Error>> {
		Pin::new(&mut self.inner).poll(cx)
	}
}

#[derive(NetworkBehaviour)]
struct Behaviour {
	kad: kad::Behaviour<MemoryStore>,
	identify: identify::Behaviour,
}

pub fn dht_key(audi: &AuthorityKey) -> RecordKey {
	RecordKey::new(&Sha256::digest(audi).to_vec())
}

pub fn kad_protocols(genesis: &[u8; 32], protocol_id: Option<&str>) -> Result<Vec<StreamProtocol>> {
	let mut names = vec![format!("/{}/kad", hex::encode(genesis))];
	if let Some(id) = protocol_id {
		names.push(format!("/{id}/kad"));
	}
	names
		.into_iter()
		.map(|n| StreamProtocol::try_from_owned(n).map_err(|e| anyhow!("{e}")))
		.collect()
}

pub struct Config {
	pub bootnodes: Vec<Multiaddr>,
	pub protocols: Vec<StreamProtocol>,
	pub denied: HashSet<IpAddr>,
	pub lookup_timeout: Duration,
	pub identify_timeout: Duration,
}

/// For each requested authority key, the peer and its identify agent where they could be learnt.
#[derive(Default)]
pub struct Found {
	pub peers: HashMap<AuthorityKey, PeerId>,
	pub agents: HashMap<PeerId, String>,
	/// The identify agent of the reference node (ours, running the published release).
	pub reference_agent: Option<String>,
}

fn swarm(cfg: &Config) -> Result<Swarm<Behaviour>> {
	let denied = cfg.denied.clone();
	let protocols = cfg.protocols.clone();
	let lookup_timeout = cfg.lookup_timeout;
	Ok(libp2p::SwarmBuilder::with_new_identity()
		.with_tokio()
		.with_other_transport(move |key| -> Result<_, Box<dyn std::error::Error + Send + Sync>> {
			let tcp = DenyIps::new(
				tcp::tokio::Transport::new(tcp::Config::default().nodelay(true)),
				denied,
			);
			Ok(libp2p::dns::tokio::Transport::system(tcp)?
				.upgrade(Version::V1)
				.authenticate(noise::Config::new(key)?)
				.multiplex(yamux::Config::default())
				.boxed())
		})?
		.with_behaviour(move |key| {
			let peer = key.public().to_peer_id();
			let mut kc = kad::Config::new(protocols[0].clone());
			#[allow(deprecated)] // the only way to speak more than one kad protocol name in 0.54
			kc.set_protocol_names(protocols.clone());
			kc.set_query_timeout(lookup_timeout);
			let mut kad = kad::Behaviour::with_config(peer, MemoryStore::new(peer), kc);
			kad.set_mode(Some(Mode::Client));
			let identify = identify::Behaviour::new(
				identify::Config::new(IDENTIFY_PROTOCOL.into(), key.public())
					.with_agent_version(OUR_AGENT.into()),
			);
			Behaviour { kad, identify }
		})?
		.with_swarm_config(|c| c.with_idle_connection_timeout(IDLE_TIMEOUT))
		.build())
}

fn peer_of(addr: &Multiaddr) -> Result<PeerId> {
	match addr.iter().last() {
		Some(Protocol::P2p(peer)) => Ok(peer),
		_ => Err(anyhow!("address without /p2p/<peer id>: {addr}")),
	}
}

pub async fn crawl(cfg: &Config, keys: &[AuthorityKey], reference: &Multiaddr) -> Result<Found> {
	let mut swarm = swarm(cfg)?;
	let reference_peer = peer_of(reference)?;
	swarm.dial(reference.clone())?;
	for addr in &cfg.bootnodes {
		swarm.behaviour_mut().kad.add_address(&peer_of(addr)?, addr.clone());
	}

	let mut pending: HashMap<QueryId, AuthorityKey> = HashMap::new();
	for key in keys {
		pending.insert(swarm.behaviour_mut().kad.get_record(dht_key(key)), *key);
	}
	let mut best: HashMap<AuthorityKey, Verified> = HashMap::new();
	// Identify runs on every connection, including those the lookups open, so agents are kept from any phase.
	let mut agents: HashMap<PeerId, String> = HashMap::new();
	let deadline = Instant::now() + cfg.lookup_timeout + LOOKUP_GRACE;
	while !pending.is_empty() {
		let event = tokio::select! {
			e = swarm.select_next_some() => e,
			_ = sleep_until(deadline) => break,
		};
		let (id, result, step) =
			match event {
				SwarmEvent::Behaviour(BehaviourEvent::Identify(identify::Event::Received {
					peer_id,
					info,
					..
				})) => {
					agents.insert(peer_id, info.agent_version);
					continue;
				},
				SwarmEvent::Behaviour(BehaviourEvent::Kad(
					kad::Event::OutboundQueryProgressed { id, result, step, .. },
				)) => (id, result, step),
				_ => continue,
			};
		let Some(audi) = pending.get(&id).copied() else { continue };
		match result {
			QueryResult::GetRecord(Ok(GetRecordOk::FoundRecord(r))) => {
				if let Ok(v) = record::verify(&r.record.value, &audi) {
					if best.get(&audi).is_none_or(|b| v.creation_time > b.creation_time) {
						best.insert(audi, v);
					}
				}
			},
			QueryResult::GetRecord(_) => {},
			_ => continue,
		}
		if step.last {
			pending.remove(&id);
		}
	}

	let mut found = Found::default();
	for (audi, v) in &best {
		found.peers.insert(*audi, v.peer);
		if !agents.contains_key(&v.peer) {
			let opts = libp2p::swarm::dial_opts::DialOpts::peer_id(v.peer)
				.addresses(v.addresses.clone())
				.build();
			let _ = swarm.dial(opts);
		}
	}
	let mut wanted: HashSet<PeerId> = found.peers.values().copied().collect();
	wanted.insert(reference_peer);
	let deadline = Instant::now() + cfg.identify_timeout;
	while !wanted.iter().all(|p| agents.contains_key(p)) {
		let event = tokio::select! {
			e = swarm.select_next_some() => e,
			_ = sleep_until(deadline) => break,
		};
		if let SwarmEvent::Behaviour(BehaviourEvent::Identify(identify::Event::Received {
			peer_id,
			info,
			..
		})) = event
		{
			agents.insert(peer_id, info.agent_version);
		}
	}
	found.reference_agent = agents.get(&reference_peer).cloned();
	found.agents = agents.into_iter().filter(|(p, _)| wanted.contains(p)).collect();
	Ok(found)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_denied_ip_is_refused_and_others_are_not() {
		let denied: HashSet<IpAddr> = ["49.12.35.203".parse().unwrap()].into();
		let t = DenyIps::new(tcp::tokio::Transport::new(tcp::Config::default()), denied);
		assert!(t.is_denied(&"/ip4/49.12.35.203/tcp/30333".parse().unwrap()));
		assert!(!t.is_denied(&"/ip4/49.12.35.204/tcp/30333".parse().unwrap()));
		assert!(!t.is_denied(&"/dns4/example.org/tcp/30333".parse().unwrap()));
	}

	#[test]
	fn the_dht_key_is_the_sha256_of_the_authority_key() {
		assert_eq!(
			hex::encode(dht_key(&[0u8; 32]).to_vec()),
			"66687aadf862bd776c8fc18b8e9f8e20089714856ee233b3902a591d0d5f2925"
		);
	}

	#[test]
	fn the_kad_protocol_is_named_after_the_genesis_hash() {
		let p = kad_protocols(&[0xab; 32], Some("cere")).unwrap();
		assert_eq!(p[0].as_ref(), format!("/{}/kad", "ab".repeat(32)));
		assert_eq!(p[1].as_ref(), "/cere/kad");
	}
}
