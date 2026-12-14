//! Checks a signed authority-discovery record the way sc-authority-discovery does: the record is signed by
//! the authority-discovery key, every address names the same peer, and, when present, the peer signature
//! is by that peer's network key.

use anyhow::{anyhow, bail, Result};
use libp2p::{identity::PublicKey, multiaddr::Protocol, Multiaddr, PeerId};
use prost::Message;

use crate::chain::AuthorityKey;

/// sp_core's sr25519 signing context.
const SR25519_CONTEXT: &[u8] = b"substrate";
const SR25519_SIGNATURE_LEN: usize = 64;

#[derive(Clone, PartialEq, Message)]
pub struct AuthorityRecord {
	#[prost(bytes = "vec", repeated, tag = "1")]
	pub addresses: Vec<Vec<u8>>,
	#[prost(message, optional, tag = "2")]
	pub creation_time: Option<TimestampInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct PeerSignature {
	#[prost(bytes = "vec", tag = "1")]
	pub signature: Vec<u8>,
	#[prost(bytes = "vec", tag = "2")]
	pub public_key: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct TimestampInfo {
	#[prost(bytes = "vec", tag = "1")]
	pub timestamp: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SignedAuthorityRecord {
	#[prost(bytes = "vec", tag = "1")]
	pub record: Vec<u8>,
	#[prost(bytes = "vec", tag = "2")]
	pub auth_signature: Vec<u8>,
	#[prost(message, optional, tag = "3")]
	pub peer_signature: Option<PeerSignature>,
}

/// A record that passed every check. The addresses are only used to dial, never written out.
pub struct Verified {
	pub peer: PeerId,
	pub addresses: Vec<Multiaddr>,
	/// Nanoseconds since UNIX_EPOCH; 0 when the record carries none.
	pub creation_time: u128,
}

fn peer_of(addr: &Multiaddr) -> Option<PeerId> {
	match addr.iter().last() {
		Some(Protocol::P2p(peer)) => Some(peer),
		_ => None,
	}
}

pub fn verify(value: &[u8], audi: &AuthorityKey) -> Result<Verified> {
	let signed = SignedAuthorityRecord::decode(value)?;

	let sig = signed
		.auth_signature
		.get(..SR25519_SIGNATURE_LEN)
		.ok_or_else(|| anyhow!("authority signature too short"))?;
	let sig =
		schnorrkel::Signature::from_bytes(sig).map_err(|e| anyhow!("authority signature: {e}"))?;
	let key = schnorrkel::PublicKey::from_bytes(audi).map_err(|e| anyhow!("authority key: {e}"))?;
	key.verify_simple(SR25519_CONTEXT, &signed.record, &sig)
		.map_err(|_| anyhow!("not signed by the authority-discovery key"))?;

	let record = AuthorityRecord::decode(signed.record.as_slice())?;
	let addresses = record
		.addresses
		.into_iter()
		.map(Multiaddr::try_from)
		.collect::<std::result::Result<Vec<_>, _>>()?;
	let addresses: Vec<Multiaddr> =
		addresses.into_iter().filter(|a| peer_of(a).is_some()).collect();
	let peer = peer_of(addresses.first().ok_or_else(|| anyhow!("no address names a peer"))?)
		.expect("filtered to addresses with a peer");
	if addresses.iter().any(|a| peer_of(a) != Some(peer)) {
		bail!("addresses name different peers");
	}

	if let Some(ps) = signed.peer_signature {
		let pk = PublicKey::try_decode_protobuf(&ps.public_key)?;
		if pk.to_peer_id() != peer || !pk.verify(&signed.record, &ps.signature) {
			bail!("peer signature does not match the peer");
		}
	}

	let creation_time = record
		.creation_time
		.and_then(|t| {
			t.timestamp
				.get(..16)
				.map(|b| u128::from_le_bytes(b.try_into().expect("16 bytes")))
		})
		.unwrap_or_default();
	Ok(Verified { peer, addresses, creation_time })
}

#[cfg(test)]
pub mod tests {
	use libp2p::identity::Keypair;
	use schnorrkel::{ExpansionMode, MiniSecretKey};

	use super::*;

	pub fn authority(seed: u8) -> schnorrkel::Keypair {
		MiniSecretKey::from_bytes(&[seed; 32])
			.unwrap()
			.expand_to_keypair(ExpansionMode::Ed25519)
	}

	pub fn signed(
		auth: &schnorrkel::Keypair,
		net: &Keypair,
		addr_peer: PeerId,
		with_peer_sig: bool,
	) -> Vec<u8> {
		let addr: Multiaddr = format!("/ip4/127.0.0.1/tcp/30333/p2p/{addr_peer}").parse().unwrap();
		let record = AuthorityRecord {
			addresses: vec![addr.to_vec()],
			creation_time: Some(TimestampInfo { timestamp: 42u128.to_le_bytes().to_vec() }),
		}
		.encode_to_vec();
		let auth_signature = auth.sign_simple(SR25519_CONTEXT, &record).to_bytes().to_vec();
		let peer_signature = with_peer_sig.then(|| PeerSignature {
			signature: net.sign(&record).unwrap(),
			public_key: net.public().encode_protobuf(),
		});
		SignedAuthorityRecord { record, auth_signature, peer_signature }.encode_to_vec()
	}

	#[test]
	fn a_record_signed_by_the_authority_and_its_peer_verifies() {
		let (auth, net) = (authority(1), Keypair::generate_ed25519());
		let v =
			verify(&signed(&auth, &net, net.public().to_peer_id(), true), &auth.public.to_bytes())
				.unwrap();
		assert_eq!(v.peer, net.public().to_peer_id());
		assert_eq!(v.creation_time, 42);
	}

	#[test]
	fn a_record_without_a_peer_signature_is_accepted() {
		let (auth, net) = (authority(1), Keypair::generate_ed25519());
		assert!(verify(
			&signed(&auth, &net, net.public().to_peer_id(), false),
			&auth.public.to_bytes()
		)
		.is_ok());
	}

	#[test]
	fn a_record_signed_by_another_authority_is_rejected() {
		let (auth, net) = (authority(1), Keypair::generate_ed25519());
		let value = signed(&auth, &net, net.public().to_peer_id(), true);
		assert!(verify(&value, &authority(2).public.to_bytes()).is_err());
	}

	#[test]
	fn a_peer_signature_from_another_peer_is_rejected() {
		let (auth, net) = (authority(1), Keypair::generate_ed25519());
		let other = Keypair::generate_ed25519().public().to_peer_id();
		assert!(verify(&signed(&auth, &net, other, true), &auth.public.to_bytes()).is_err());
	}

	#[test]
	fn a_tampered_record_is_rejected() {
		let (auth, net) = (authority(1), Keypair::generate_ed25519());
		let mut s = SignedAuthorityRecord::decode(
			signed(&auth, &net, net.public().to_peer_id(), true).as_slice(),
		)
		.unwrap();
		let last = s.record.len() - 1;
		s.record[last] ^= 1;
		assert!(verify(&s.encode_to_vec(), &auth.public.to_bytes()).is_err());
	}
}
