//! Reads, at one finalized block, the validator intentions and each one's authority-discovery key.

use std::hash::Hasher;

use anyhow::{anyhow, bail, Context, Result};
use jsonrpsee::core::client::ClientT;
use jsonrpsee::rpc_params;
use jsonrpsee::ws_client::{WsClient, WsClientBuilder};
use twox_hash::XxHash64;

const KEYS_PAGE: u32 = 512;
const ACCOUNT_LEN: usize = 32;
const KEY_LEN: usize = 32;
/// Session keys are (grandpa, babe, im_online, authority_discovery[, ddc_verification]), 32 bytes each.
const AUDI_INDEX: usize = 3;
const SESSION_KEYS_FOUR: usize = 4 * KEY_LEN;
const SESSION_KEYS_FIVE: usize = 5 * KEY_LEN;
const TWOX64_LEN: usize = 8;

pub type AccountId = [u8; ACCOUNT_LEN];
pub type AuthorityKey = [u8; KEY_LEN];

pub struct Authority {
	pub stash: AccountId,
	pub audi: Option<AuthorityKey>,
}

pub struct Snapshot {
	pub genesis: [u8; 32],
	pub session: u32,
	pub authorities: Vec<Authority>,
}

fn xxh64(data: &[u8], seed: u64) -> [u8; 8] {
	let mut h = XxHash64::with_seed(seed);
	h.write(data);
	h.finish().to_le_bytes()
}

pub fn twox_128(data: &[u8]) -> [u8; 16] {
	let mut out = [0u8; 16];
	out[..8].copy_from_slice(&xxh64(data, 0));
	out[8..].copy_from_slice(&xxh64(data, 1));
	out
}

pub fn prefix(pallet: &str, item: &str) -> Vec<u8> {
	[twox_128(pallet.as_bytes()), twox_128(item.as_bytes())].concat()
}

/// A `Twox64Concat` map key for an account.
pub fn map_key(pallet: &str, item: &str, account: &AccountId) -> Vec<u8> {
	[prefix(pallet, item), xxh64(account, 0).to_vec(), account.to_vec()].concat()
}

/// The authority-discovery key from encoded session keys of either layout.
pub fn audi_of(session_keys: &[u8]) -> Result<AuthorityKey> {
	if session_keys.len() != SESSION_KEYS_FOUR && session_keys.len() != SESSION_KEYS_FIVE {
		bail!("session keys of {} bytes", session_keys.len());
	}
	let start = AUDI_INDEX * KEY_LEN;
	Ok(session_keys[start..start + KEY_LEN].try_into().expect("32-byte slice"))
}

/// The stash from a `Staking::Validators` storage key.
pub fn stash_of(key: &[u8], prefix_len: usize) -> Result<AccountId> {
	let start = prefix_len + TWOX64_LEN;
	key.get(start..start + ACCOUNT_LEN)
		.filter(|_| key.len() == start + ACCOUNT_LEN)
		.and_then(|s| s.try_into().ok())
		.ok_or_else(|| anyhow!("unexpected Staking::Validators key length {}", key.len()))
}

fn unhex(s: &str) -> Result<Vec<u8>> {
	hex::decode(s.trim_start_matches("0x")).context("hex")
}

fn hex0x(b: &[u8]) -> String {
	format!("0x{}", hex::encode(b))
}

async fn storage(client: &WsClient, key: &[u8], at: &str) -> Result<Option<Vec<u8>>> {
	let v: Option<String> = client.request("state_getStorage", rpc_params![hex0x(key), at]).await?;
	v.map(|s| unhex(&s)).transpose()
}

pub async fn read(uri: &str) -> Result<Snapshot> {
	let client = WsClientBuilder::default()
		.build(uri)
		.await
		.with_context(|| format!("connect {uri}"))?;
	let genesis: String = client.request("chain_getBlockHash", rpc_params![0u32]).await?;
	let genesis: [u8; 32] = unhex(&genesis)?
		.try_into()
		.map_err(|_| anyhow!("genesis hash is not 32 bytes"))?;
	let at: String = client.request("chain_getFinalizedHead", rpc_params![]).await?;

	// A value query: absent until the first rotation means session 0.
	let session = match storage(&client, &prefix("Session", "CurrentIndex"), &at).await? {
		None => 0,
		Some(b) => u32::from_le_bytes(
			b.as_slice()
				.try_into()
				.map_err(|_| anyhow!("Session::CurrentIndex of {} bytes", b.len()))?,
		),
	};

	let validators = prefix("Staking", "Validators");
	let mut stashes = Vec::new();
	let mut start: Option<String> = None;
	loop {
		let page: Vec<String> = client
			.request(
				"state_getKeysPaged",
				rpc_params![hex0x(&validators), KEYS_PAGE, start.clone(), &at],
			)
			.await?;
		for k in &page {
			let key = unhex(k)?;
			if !key.starts_with(&validators) {
				bail!("state_getKeysPaged returned a key outside Staking::Validators");
			}
			stashes.push(stash_of(&key, validators.len())?);
		}
		if page.len() < KEYS_PAGE as usize {
			break;
		}
		start = page.last().cloned();
	}

	let mut authorities = Vec::with_capacity(stashes.len());
	for stash in stashes {
		let audi = match storage(&client, &map_key("Session", "NextKeys", &stash), &at).await? {
			Some(keys) => Some(audi_of(&keys).with_context(|| hex0x(&stash))?),
			None => None,
		};
		authorities.push(Authority { stash, audi });
	}
	Ok(Snapshot { genesis, session, authorities })
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn storage_prefixes_match_the_well_known_values() {
		assert_eq!(
			hex::encode(prefix("System", "Account")),
			"26aa394eea5630e07c48ae0c9558cef7b99d880ec681799c0cf30e8886371da9"
		);
		assert_eq!(hex::encode(twox_128(b"Staking")), "5f3e4907f716ac89b6347d15ececedca");
		assert_eq!(hex::encode(twox_128(b"Session")), "cec5070d609dd3497f72bde07fc96ba0");
	}

	#[test]
	fn audi_is_the_fourth_key_in_either_layout() {
		let four: Vec<u8> = (0..4u8).flat_map(|i| [i; 32]).collect();
		let five: Vec<u8> = (0..5u8).flat_map(|i| [i; 32]).collect();
		assert_eq!(audi_of(&four).unwrap(), [3u8; 32]);
		assert_eq!(audi_of(&five).unwrap(), [3u8; 32]);
		assert!(audi_of(&five[..100]).is_err());
	}

	#[test]
	fn the_stash_is_read_back_from_its_validators_key() {
		let stash = [7u8; 32];
		let key = map_key("Staking", "Validators", &stash);
		assert_eq!(stash_of(&key, 32).unwrap(), stash);
		assert!(stash_of(&key[..key.len() - 1], 32).is_err());
	}
}
