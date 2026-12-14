//! The version-match rule: a stash is on release R iff the token parsed from its identify agent equals, as
//! a whole string, the token parsed the same way from our reference node running the published R image.

use anyhow::{anyhow, bail, Result};
use serde::Deserialize;

const NODE_NAME_START: &str = " (";
const IMPL_SEPARATOR: char = '/';
const VERSION_MARK: char = 'v';
const SHA_PREFIX_LEN: usize = 11;
const RECORD_VERSION_PREFIX: &str = "cere ";

/// The fields of release-record.json this rule needs.
#[derive(Deserialize)]
pub struct ReleaseRecord {
	pub sha: String,
	/// `cere <version>-<sha11>`, as `cere --version` prints it.
	pub version: String,
}

/// The agent up to the first " (", without a leading "<impl>/" or "<impl>/v". `None` if nothing is left.
pub fn token(agent: &str) -> Option<&str> {
	let head = agent.split_once(NODE_NAME_START).map_or(agent, |(h, _)| h);
	let rest = head.split_once(IMPL_SEPARATOR).map_or(head, |(_, r)| r);
	let rest = rest.strip_prefix(VERSION_MARK).unwrap_or(rest);
	(!rest.is_empty()).then_some(rest)
}

/// "<version>-<sha11>" from the release record, checked against its own sha.
pub fn required(record: &ReleaseRecord) -> Result<String> {
	let sha11 = record
		.sha
		.get(..SHA_PREFIX_LEN)
		.ok_or_else(|| anyhow!("release record sha shorter than {SHA_PREFIX_LEN}"))?;
	let required = record.version.strip_prefix(RECORD_VERSION_PREFIX).ok_or_else(|| {
		anyhow!("release record version does not start with {RECORD_VERSION_PREFIX:?}")
	})?;
	if !required.ends_with(&format!("-{sha11}")) {
		bail!("release record version {:?} does not end in its sha {sha11}", record.version);
	}
	Ok(required.to_owned())
}

/// EXPECTED: the reference node's token, which must contain the release record's "<version>-<sha11>".
pub fn expected(reference_agent: Option<&str>, record: &ReleaseRecord) -> Result<String> {
	let agent = reference_agent.ok_or_else(|| anyhow!("the reference node did not identify"))?;
	let token = token(agent)
		.ok_or_else(|| anyhow!("the reference agent {agent:?} has no version token"))?;
	let required = required(record)?;
	if !token.contains(&required) {
		bail!("the reference node's token {token:?} does not contain {required:?}: it is not running R");
	}
	Ok(token.to_owned())
}

pub fn on_release(agent: Option<&str>, expected: &str) -> bool {
	agent.and_then(token) == Some(expected)
}

#[cfg(test)]
mod tests {
	use super::*;

	const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
	const SHA11: &str = "0123456789a";
	const OTHER11: &str = "fedcba98765";

	fn record() -> ReleaseRecord {
		ReleaseRecord { sha: SHA.into(), version: format!("cere 8.8.0-{SHA11}") }
	}

	fn expected_from(reference: &str) -> String {
		expected(Some(reference), &record()).unwrap()
	}

	#[test]
	fn the_token_drops_the_node_name_and_the_impl_prefix() {
		assert_eq!(token("Cere Node/v8.8.0-abc (node-1)"), Some("8.8.0-abc"));
		assert_eq!(token("Cere Node/v8.8.0-abc (node-1) (litep2p)"), Some("8.8.0-abc"));
		assert_eq!(token("Cere Node/8.8.0-abc (n)"), Some("8.8.0-abc"));
		assert_eq!(token("8.8.0-abc"), Some("8.8.0-abc"));
	}

	#[test]
	fn a_node_on_the_reference_token_is_on_release() {
		let e = expected_from(&format!("Cere Node/v8.8.0-{SHA11} (rpc-1) (litep2p)"));
		assert!(on_release(Some(&format!("Cere Node/v8.8.0-{SHA11} (validator-3)")), &e));
	}

	#[test]
	fn a_reference_suffix_becomes_part_of_the_expected_token() {
		let e = expected_from(&format!("Cere Node/v8.8.0-{SHA11}-x86_64-linux-gnu (rpc-1)"));
		assert!(on_release(Some(&format!("Cere Node/v8.8.0-{SHA11}-x86_64-linux-gnu (v)")), &e));
		assert!(!on_release(Some(&format!("Cere Node/v8.8.0-{SHA11} (v)")), &e));
	}

	#[test]
	fn every_negative_control_is_not_on_release() {
		let e = expected_from(&format!("Cere Node/v8.8.0-{SHA11} (rpc-1)"));
		for agent in [
			"Cere Node/v8.0.1-unknown (census-alice) (litep2p)".to_string(),
			"Cere Node/v8.8.0-unknown (n)".to_string(),
			format!("Cere Node/v8.8.0-{OTHER11} (n)"),
			"Cere Node/v8.8.0 (n)".to_string(),
			format!("Cere Node/v8.8.0-{SHA11}-extra (n)"),
			format!("Cere Node/v18.8.0-{SHA11} (n)"),
			format!("Cere Node/v8.8.0-{SHA11}0 (n)"),
			"Cere Node/v8.1.0-rc1-0123456789a (n)".to_string(),
			String::new(),
			" (n)".to_string(),
			"Cere Node/ (n)".to_string(),
		] {
			assert!(!on_release(Some(&agent), &e), "{agent:?} must not be on release");
		}
		assert!(!on_release(None, &e));
	}

	#[test]
	fn a_reference_not_running_the_release_is_refused() {
		assert!(expected(Some("Cere Node/v8.0.1-unknown (rpc-1)"), &record()).is_err());
		assert!(expected(Some(&format!("Cere Node/v8.8.0-{OTHER11} (rpc-1)")), &record()).is_err());
		assert!(expected(None, &record()).is_err());
	}

	#[test]
	fn a_release_record_whose_version_does_not_end_in_its_sha_is_refused() {
		let bad = ReleaseRecord { sha: SHA.into(), version: format!("cere 8.8.0-{OTHER11}") };
		assert!(required(&bad).is_err());
		assert_eq!(required(&record()).unwrap(), format!("8.8.0-{SHA11}"));
	}
}
