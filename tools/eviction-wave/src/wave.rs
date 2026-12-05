//! Which stashes a wave chills, and how each planned item is judged after inclusion. No chain access here.

use std::collections::BTreeSet;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

pub type Stash = [u8; 32];

pub fn hex32(b: &Stash) -> String {
	format!("0x{}", hex::encode(b))
}

pub fn parse32(s: &str) -> Result<Stash> {
	let v = hex::decode(s.trim_start_matches("0x"))?;
	v.try_into().map_err(|_| anyhow::anyhow!("{s} is not 32 bytes"))
}

#[derive(Deserialize)]
pub struct Census {
	pub expected: Option<String>,
	pub u_now: Vec<String>,
}

/// Every intention not in U_now, in a stable order. Refuses a census without EXPECTED or with an empty U_now:
/// either would turn the wave into "chill everyone".
pub fn targets(intentions: &BTreeSet<Stash>, census: &Census) -> Result<Vec<Stash>> {
	if census.expected.is_none() {
		bail!("the census has no EXPECTED (its reference was not on R): refusing to build a wave");
	}
	let u_now: BTreeSet<Stash> = census.u_now.iter().map(|s| parse32(s)).collect::<Result<_>>()?;
	if u_now.is_empty() {
		bail!("the census U_now is empty: refusing to chill every intention");
	}
	let out: Vec<Stash> = intentions.difference(&u_now).copied().collect();
	if out.iter().any(|s| u_now.contains(s)) {
		bail!("a U_now stash is in the wave");
	}
	Ok(out)
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Item {
	pub stash: String,
	pub controller: String,
}

#[derive(Serialize, Deserialize)]
pub struct Plan {
	pub block: String,
	pub u_now: Vec<String>,
	pub items: Vec<Item>,
	pub call_data: String,
	pub call_hash: String,
}

#[derive(Serialize, PartialEq, Debug)]
pub enum Outcome {
	/// SudoAsDone(Ok) for its item and the stash is no longer in Validators.
	Chilled,
	/// The batch did not reach or did not complete this item, or the stash is still a validator.
	Resubmit,
}

#[derive(Serialize)]
pub struct ItemReport {
	pub stash: String,
	pub sudo_as_ok: Option<bool>,
	pub still_validator: bool,
	pub outcome: Outcome,
}

/// `sudo_results[i]` is the i-th SudoAsDone of the extrinsic (`None` past the last one emitted).
pub fn judge(items: &[Item], sudo_results: &[bool], still_validator: &[bool]) -> Vec<ItemReport> {
	items
		.iter()
		.enumerate()
		.map(|(i, it)| {
			let ok = sudo_results.get(i).copied();
			let still = still_validator[i];
			let outcome =
				if ok == Some(true) && !still { Outcome::Chilled } else { Outcome::Resubmit };
			ItemReport { stash: it.stash.clone(), sudo_as_ok: ok, still_validator: still, outcome }
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn census(expected: Option<&str>, u: &[Stash]) -> Census {
		Census { expected: expected.map(Into::into), u_now: u.iter().map(hex32).collect() }
	}

	#[test]
	fn every_intention_outside_u_now_is_a_target_and_none_inside() {
		let all: BTreeSet<Stash> = [[1; 32], [2; 32], [3; 32]].into();
		let t = targets(&all, &census(Some("8.8.0-x"), &[[2; 32]])).unwrap();
		assert_eq!(t, vec![[1; 32], [3; 32]]);
	}

	#[test]
	fn a_census_without_expected_or_with_an_empty_u_now_is_refused() {
		let all: BTreeSet<Stash> = [[1; 32]].into();
		assert!(targets(&all, &census(None, &[[1; 32]])).is_err());
		assert!(targets(&all, &census(Some("8.8.0-x"), &[])).is_err());
	}

	#[test]
	fn an_item_counts_as_chilled_only_with_sudo_ok_and_the_stash_gone() {
		let items: Vec<Item> = (1..=4u8)
			.map(|i| Item { stash: hex32(&[i; 32]), controller: hex32(&[i; 32]) })
			.collect();
		let r = judge(&items, &[true, false, true], &[false, false, true, false]);
		let o: Vec<&Outcome> = r.iter().map(|r| &r.outcome).collect();
		assert_eq!(
			o,
			vec![&Outcome::Chilled, &Outcome::Resubmit, &Outcome::Resubmit, &Outcome::Resubmit]
		);
		assert_eq!(r[3].sudo_as_ok, None);
	}
}
