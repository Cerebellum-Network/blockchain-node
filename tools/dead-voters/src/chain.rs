//! Raw RPC reads: round state, head numbers, `Session::KeyOwner`, and who authored each block since E.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hasher;

use anyhow::{anyhow, bail, Result};
use blake2::{Blake2b512, Digest};
use jsonrpsee::core::client::ClientT;
use jsonrpsee::rpc_params;
use jsonrpsee::ws_client::WsClient;
use serde::Deserialize;
use twox_hash::XxHash64;

const KEY_LEN: usize = 32;
const SS58_PREFIX: &[u8] = b"SS58PRE";
const SS58_CHECKSUM_LEN: usize = 2;
const SS58_ONE_BYTE_PREFIX_MAX: u8 = 63;
const GRANDPA_KEY_TYPE: &[u8; 4] = b"gran";
/// SCALE compact encoding of 32, the length of the grandpa key in the KeyOwner map key.
const COMPACT_32: u8 = 32 << 2;
/// DigestItem::PreRuntime and BABE's engine id.
const PRE_RUNTIME: u8 = 6;
const BABE_ENGINE: &[u8; 4] = b"BABE";

pub fn ss58_decode(s: &str) -> Result<[u8; KEY_LEN]> {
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
pub fn key_owner_key(grandpa: &[u8; KEY_LEN]) -> Vec<u8> {
	let enc = [GRANDPA_KEY_TYPE.as_slice(), &[COMPACT_32], grandpa].concat();
	[twox_128(b"Session"), twox_128(b"KeyOwner"), xxh64(&enc, 0).to_vec(), enc].concat()
}

fn hex0x(b: &[u8]) -> String {
	format!("0x{}", hex::encode(b))
}

fn unhex(s: &str) -> Result<Vec<u8>> {
	Ok(hex::decode(s.trim_start_matches("0x"))?)
}

fn decode_compact(b: &[u8]) -> Result<(usize, usize)> {
	let first = *b.first().ok_or_else(|| anyhow!("empty compact"))?;
	Ok(match first & 0b11 {
		0 => ((first >> 2) as usize, 1),
		1 => ((u16::from_le_bytes([b[0], b[1]]) >> 2) as usize, 2),
		2 => ((u32::from_le_bytes([b[0], b[1], b[2], b[3]]) >> 2) as usize, 4),
		_ => bail!("compact length too large"),
	})
}

/// The BABE pre-digest's authority index from a header's digest logs.
pub fn babe_author_index(logs: &[String]) -> Result<Option<u32>> {
	for log in logs {
		let b = unhex(log)?;
		if b.first() != Some(&PRE_RUNTIME) || b.get(1..5) != Some(BABE_ENGINE.as_slice()) {
			continue;
		}
		let (_, n) = decode_compact(&b[5..])?;
		let data = &b[5 + n..];
		// Every PreDigest variant starts with authority_index: u32 after the variant byte.
		let idx = data.get(1..5).ok_or_else(|| anyhow!("short BABE pre-digest"))?;
		return Ok(Some(u32::from_le_bytes(idx.try_into().expect("4 bytes"))));
	}
	Ok(None)
}

/// A SCALE `Vec<AccountId32>`.
pub fn decode_accounts(b: &[u8]) -> Result<Vec<String>> {
	let (len, n) = decode_compact(b)?;
	let body = &b[n..];
	if body.len() != len * KEY_LEN {
		bail!("Vec<AccountId> of {} bytes for {len} accounts", body.len());
	}
	Ok(body.chunks(KEY_LEN).map(hex0x).collect())
}

#[derive(Deserialize)]
struct Header {
	number: String,
	digest: Digest_,
}

#[derive(Deserialize)]
struct Digest_ {
	logs: Vec<String>,
}

fn number(h: &Header) -> Result<u32> {
	Ok(u32::from_str_radix(h.number.trim_start_matches("0x"), 16)?)
}

pub async fn round_state(c: &WsClient) -> Result<serde_json::Value> {
	Ok(c.request("grandpa_roundState", rpc_params![]).await?)
}

/// (finalized number, best number, finalized hash).
pub async fn heads(c: &WsClient) -> Result<(u32, u32, String)> {
	let fin: String = c.request("chain_getFinalizedHead", rpc_params![]).await?;
	let fh: Header = c.request("chain_getHeader", rpc_params![&fin]).await?;
	let bh: Header = c.request("chain_getHeader", rpc_params![]).await?;
	Ok((number(&fh)?, number(&bh)?, fin))
}

pub async fn stash_of(c: &WsClient, at: &str, key: &str) -> Result<Option<String>> {
	let k = ss58_decode(key)?;
	let v: Option<String> = c
		.request("state_getStorage", rpc_params![hex0x(&key_owner_key(&k)), at])
		.await?;
	Ok(v.map(|v| v.to_lowercase()))
}

/// Every stash that authored at least one block in [from, best]: BABE author index into Session::Validators.
pub async fn authored_since(c: &WsClient, from: u32, max_blocks: u32) -> Result<BTreeSet<String>> {
	let (_, best, _) = heads(c).await?;
	if best.saturating_sub(from) > max_blocks {
		bail!("{} blocks since E exceed --authorship-max-blocks {max_blocks}", best - from);
	}
	let validators_key = hex0x(&[twox_128(b"Session"), twox_128(b"Validators")].concat());
	let mut cache: BTreeMap<String, Vec<String>> = BTreeMap::new();
	let mut out = BTreeSet::new();
	for n in from..=best {
		let hash: Option<String> = c.request("chain_getBlockHash", rpc_params![n]).await?;
		let Some(hash) = hash else { continue };
		let h: Header = c.request("chain_getHeader", rpc_params![&hash]).await?;
		let Some(idx) = babe_author_index(&h.digest.logs)? else { continue };
		let raw: Option<String> =
			c.request("state_getStorage", rpc_params![&validators_key, &hash]).await?;
		let raw = raw.ok_or_else(|| anyhow!("Session::Validators missing at {hash}"))?;
		let vals = match cache.get(&raw) {
			Some(v) => v.clone(),
			None => {
				let v = decode_accounts(&unhex(&raw)?)?;
				cache.insert(raw.clone(), v.clone());
				v
			},
		};
		if let Some(s) = vals.get(idx as usize) {
			out.insert(s.clone());
		}
	}
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;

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

	#[test]
	fn the_babe_author_index_is_read_from_the_pre_runtime_digest() {
		// PreRuntime, "BABE", compact len 20, SecondaryPlain(2) { authority_index: 3, slot }.
		let mut log = vec![PRE_RUNTIME];
		log.extend_from_slice(BABE_ENGINE);
		log.push(20 << 2);
		log.push(2);
		log.extend_from_slice(&3u32.to_le_bytes());
		log.extend_from_slice(&[0u8; 15]);
		let seal = "0x0542414245".to_string();
		assert_eq!(babe_author_index(&[seal, hex0x(&log)]).unwrap(), Some(3));
		assert_eq!(babe_author_index(&[]).unwrap(), None);
	}

	#[test]
	fn a_vec_of_accounts_decodes_and_a_bad_length_is_refused() {
		let mut b = vec![2 << 2];
		b.extend_from_slice(&[1u8; 32]);
		b.extend_from_slice(&[2u8; 32]);
		assert_eq!(decode_accounts(&b).unwrap(), vec![hex0x(&[1; 32]), hex0x(&[2; 32])]);
		assert!(decode_accounts(&b[..40]).is_err());
	}
}
