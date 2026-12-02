//! NORMAL mode (r7, kept by r49 for watching): voters missing from the prevotes of every one of the last N
//! closed rounds. A round counts once closed, i.e. once a later round is that node's best.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

pub const MIN_ROUNDS: usize = 5;
pub const DISAGREEMENT_LIMIT: f64 = 0.10;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Votes {
	pub current_weight: u32,
	pub missing: BTreeSet<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundState {
	pub round: u32,
	pub total_weight: u32,
	pub threshold_weight: u32,
	pub prevotes: Votes,
	pub precommits: Votes,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundStates {
	pub set_id: u32,
	pub best: RoundState,
	pub background: Vec<RoundState>,
}

/// One node's view: per (set id, round), the prevote-missing set last seen, and its best round per set.
#[derive(Default)]
pub struct NodeView {
	pub missing: BTreeMap<(u32, u32), BTreeSet<String>>,
	pub best: BTreeMap<u32, u32>,
}

impl NodeView {
	pub fn observe(&mut self, s: RoundStates) {
		let best = self.best.entry(s.set_id).or_default();
		*best = (*best).max(s.best.round);
		for r in s.background.into_iter().chain(std::iter::once(s.best)) {
			self.missing.insert((s.set_id, r.round), r.prevotes.missing);
		}
	}

	/// Closed rounds of `set`, newest first: rounds below this node's best round.
	pub fn closed(&self, set: u32) -> Vec<(u32, &BTreeSet<String>)> {
		let best = self.best.get(&set).copied().unwrap_or_default();
		self.missing
			.range((set, 0)..(set, best))
			.rev()
			.map(|((_, round), m)| (*round, m))
			.collect()
	}

	/// Missing from every one of the newest `n` closed rounds; `None` if fewer than `n` are closed.
	pub fn dead(&self, set: u32, n: usize) -> Option<BTreeSet<String>> {
		let closed = self.closed(set);
		if closed.len() < n {
			return None;
		}
		let mut it = closed.into_iter().take(n).map(|(_, m)| m.clone());
		let first = it.next()?;
		Some(it.fold(first, |acc, m| acc.intersection(&m).cloned().collect()))
	}
}

/// |A Δ B| / |A ∪ B|, 0 when both are empty.
pub fn disagreement(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
	let union = a.union(b).count();
	if union == 0 {
		return 0.0;
	}
	a.symmetric_difference(b).count() as f64 / union as f64
}

#[cfg(test)]
mod tests {
	use super::*;

	fn rs(set: u32, best: u32, best_missing: &[&str], bg: &[(u32, &[&str])]) -> RoundStates {
		let set_of = |m: &[&str]| Votes {
			current_weight: 0,
			missing: m.iter().map(|s| s.to_string()).collect(),
		};
		RoundStates {
			set_id: set,
			best: RoundState {
				round: best,
				total_weight: 4,
				threshold_weight: 3,
				prevotes: set_of(best_missing),
				precommits: set_of(&[]),
			},
			background: bg
				.iter()
				.map(|(r, m)| RoundState {
					round: *r,
					total_weight: 4,
					threshold_weight: 3,
					prevotes: set_of(m),
					precommits: set_of(&[]),
				})
				.collect(),
		}
	}

	fn set(v: &[&str]) -> BTreeSet<String> {
		v.iter().map(|s| s.to_string()).collect()
	}

	#[test]
	fn a_voter_missing_in_every_closed_round_is_dead_and_a_sometimes_missing_one_is_not() {
		let mut v = NodeView::default();
		for r in 1..=6u32 {
			let missing: &[&str] = if r % 2 == 0 { &["X", "Y"] } else { &["X"] };
			v.observe(rs(0, r, missing, &[]));
		}
		v.observe(rs(0, 7, &["X", "Y", "Z"], &[]));
		assert_eq!(v.dead(0, 5), Some(set(&["X"])));
	}

	#[test]
	fn the_round_in_progress_is_not_counted() {
		let mut v = NodeView::default();
		for r in 1..=5u32 {
			v.observe(rs(0, r, &["X"], &[]));
		}
		assert_eq!(v.dead(0, 5), None);
		v.observe(rs(0, 6, &["X", "Z"], &[]));
		assert_eq!(v.dead(0, 5), Some(set(&["X"])));
	}

	#[test]
	fn background_rounds_are_closed_rounds() {
		let mut v = NodeView::default();
		let bg: Vec<(u32, &[&str])> = (1..=5u32).map(|r| (r, &["X"][..])).collect();
		v.observe(rs(0, 6, &[], &bg));
		assert_eq!(v.dead(0, 5), Some(set(&["X"])));
	}

	#[test]
	fn rounds_of_an_older_set_do_not_count() {
		let mut v = NodeView::default();
		for r in 1..=6u32 {
			v.observe(rs(0, r, &["X"], &[]));
		}
		v.observe(rs(1, 2, &[], &[(1, &["X"])]));
		assert_eq!(v.dead(1, 5), None);
		assert_eq!(v.dead(0, 5), Some(set(&["X"])));
	}

	#[test]
	fn disagreement_above_ten_percent_is_flagged() {
		let a = set(&["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"]);
		let mut b = a.clone();
		assert_eq!(disagreement(&a, &b), 0.0);
		b.insert("K".into());
		assert!(disagreement(&a, &b) <= DISAGREEMENT_LIMIT);
		b.insert("L".into());
		assert!(disagreement(&a, &b) > DISAGREEMENT_LIMIT);
		assert_eq!(disagreement(&set(&[]), &set(&[])), 0.0);
	}
}
