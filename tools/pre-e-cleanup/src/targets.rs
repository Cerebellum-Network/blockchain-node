//! The fields T-4 reads from the archaeologist's t4_targets.json (r50). Everything here is re-checked on chain.

use anyhow::{anyhow, bail, Result};
use blake2::{Blake2b512, Digest};
use serde::Deserialize;

/// The spec the targets file's encodings were made under.
pub const FILE_SPEC: u32 = 73158;
const SS58_PREFIX: &[u8] = b"SS58PRE";
const SS58_CHECKSUM_LEN: usize = 2;
const SS58_ONE_BYTE_PREFIX_MAX: u8 = 63;

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Referendum {
	pub index: u32,
	pub raw: String,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Whitelist {
	pub whitelisted_call_hashes: Vec<String>,
}

#[derive(Deserialize, Clone)]
pub struct Preimage {
	pub hash: String,
}

#[derive(Deserialize, Clone)]
pub struct ProposalCall {
	pub data: String,
}

#[derive(Deserialize, Clone)]
pub struct Voting {
	pub index: u32,
}

#[derive(Deserialize, Clone)]
pub struct Proposal {
	pub hash: String,
	pub call: ProposalCall,
	pub voting: Voting,
}

#[derive(Deserialize, Clone)]
pub struct TechComm {
	pub proposals: Vec<Proposal>,
}

#[derive(Deserialize, Clone)]
pub struct AccountData {
	pub free: u128,
}

#[derive(Deserialize, Clone)]
pub struct AccountInfo {
	pub data: AccountData,
}

#[derive(Deserialize, Clone)]
pub struct Account {
	pub hex: String,
	pub account: AccountInfo,
}

#[derive(Deserialize, Clone)]
pub struct TreasuryAccount {
	pub hex: String,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Accounts {
	pub payouts_vault: Account,
	pub treasury: TreasuryAccount,
}

#[derive(Deserialize, Clone)]
pub struct Timepoint {
	pub height: u32,
	pub index: u32,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Cancel {
	pub threshold: u16,
	pub other_signatories: Vec<String>,
	pub timepoint: Timepoint,
	pub call_hash: String,
	#[serde(rename = "encodedCall_spec73158")]
	pub encoded_call_spec73158: String,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Multisig {
	pub multisig_account: String,
	pub call_hash: String,
	pub depositor: String,
	pub cancel: Cancel,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Targets {
	pub referendum51: Referendum,
	pub whitelist: Whitelist,
	pub preimages: Vec<Preimage>,
	pub tech_comm: TechComm,
	pub accounts: Accounts,
	pub multisigs: Vec<Multisig>,
}

impl Targets {
	pub fn tech_comm_proposal(&self) -> Result<&Proposal> {
		match self.tech_comm.proposals.as_slice() {
			[p] => Ok(p),
			ps => bail!("expected exactly one TechComm proposal, the file has {}", ps.len()),
		}
	}
}

pub fn ss58(s: &str) -> Result<[u8; 32]> {
	let raw = bs58::decode(s).into_vec()?;
	let prefix_len = match raw.first() {
		Some(b) if *b <= SS58_ONE_BYTE_PREFIX_MAX => 1,
		Some(_) => 2,
		None => bail!("empty ss58"),
	};
	if raw.len() != prefix_len + 32 + SS58_CHECKSUM_LEN {
		bail!("ss58 {s} is {} bytes", raw.len());
	}
	let body = &raw[..prefix_len + 32];
	let hash = Blake2b512::new().chain_update(SS58_PREFIX).chain_update(body).finalize();
	if hash[..SS58_CHECKSUM_LEN] != raw[prefix_len + 32..] {
		bail!("ss58 {s} has a bad checksum");
	}
	Ok(body[prefix_len..].try_into().expect("32 bytes"))
}

pub fn hex32(s: &str) -> Result<[u8; 32]> {
	hex::decode(s.trim_start_matches("0x"))?
		.try_into()
		.map_err(|_| anyhow!("{s} is not 32 bytes"))
}

pub fn h256(s: &str) -> Result<[u8; 32]> {
	hex32(s)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn ss58_with_cere_prefix_decodes_to_the_file_hex() {
		// The payouts vault as the targets file records it, in both forms.
		assert_eq!(
			hex::encode(ss58("6Rz7GYaZL8cMVyznBcudVKrdDqxyscHkZitw9LCjn6jN9X3H").unwrap()),
			"6d6f646c7061796f7574735f0000000000000000000000000000000000000000"
		);
		assert!(ss58("6Rz7GYaZL8cMVyznBcudVKrdDqxyscHkZitw9LCjn6jN9X3J").is_err());
	}

	#[test]
	fn the_mainnet_targets_file_parses_and_its_tickets_resolve() {
		let path = std::env::var("T4_TARGETS").unwrap_or_default();
		if path.is_empty() {
			return;
		}
		let t: Targets = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
		assert_eq!(t.multisigs.len(), 30);
		assert_eq!(t.preimages.len(), 6);
		assert_eq!(t.tech_comm_proposal().unwrap().voting.index, 24);
	}
}
