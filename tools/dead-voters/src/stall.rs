//! STALLED mode (designer r49): a frozen round's own prevote lists name the non-voters.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

pub const MIN_WINDOW_SECS: u64 = 600;
pub const MIN_POLLS: usize = 20;
pub const MIN_FINALITY_LAG: u32 = 50;

/// One poll of one node.
#[derive(Clone, Serialize)]
pub struct Poll {
	pub time: u64,
	pub set_id: u32,
	pub round: u32,
	pub missing: BTreeSet<String>,
	pub total_weight: u32,
	pub finalized: u32,
	pub best: u32,
}

#[derive(Clone, Copy)]
pub struct StallRule {
	pub window_secs: u64,
	pub min_polls: usize,
	pub min_lag: u32,
}

impl StallRule {
	/// r49 49.1: shorter windows, fewer polls or a smaller lag are refused, never selected on.
	pub fn is_allowed(&self) -> bool {
		self.window_secs >= MIN_WINDOW_SECS
			&& self.min_polls >= MIN_POLLS
			&& self.min_lag >= MIN_FINALITY_LAG
	}
}

/// The node's trailing frozen run, if it is a stall: same set and round, same finalized head, lag above the
/// minimum at every poll, held for at least the window and the poll count.
pub fn frozen_window<'a>(polls: &'a [Poll], rule: &StallRule) -> Option<&'a [Poll]> {
	let last = polls.last()?;
	let frozen = |p: &Poll| {
		p.set_id == last.set_id
			&& p.round == last.round
			&& p.finalized == last.finalized
			&& p.best.saturating_sub(p.finalized) > rule.min_lag
	};
	let start = polls.iter().rposition(|p| !frozen(p)).map_or(0, |i| i + 1);
	let run = &polls[start..];
	let held = run.last()?.time.saturating_sub(run.first()?.time);
	(run.len() >= rule.min_polls && held >= rule.window_secs).then_some(run)
}

#[derive(Serialize, PartialEq, Debug, Clone, Copy)]
pub enum Status {
	/// Not every condition of a stall holds on enough observers.
	NotStalled,
	/// Stalled, and no voter is missing from the frozen round: C2a cannot help (e.g. an import rejection).
	StalledNoMissingVoters,
	/// Stalled with missing voters, but every one of them is excluded or unmapped.
	StalledNoSelectableVoters,
	/// Stalled with a non-empty S_dead.
	StalledSelected,
}

#[derive(Serialize, Debug, PartialEq, Clone)]
pub enum Reason {
	MissingEverywhere,
	ExcludedCensusLive,
	ExcludedAuthoredSinceE,
	ExcludedSeenPrevoting,
	Unmapped,
}

#[derive(Serialize)]
pub struct Selection {
	pub status: Status,
	pub stalled_observers: Vec<usize>,
	pub candidates: BTreeMap<String, Vec<Reason>>,
	pub s_dead: BTreeSet<String>,
	/// Each stalled observer's raw candidates: GRANDPA keys missing at every poll of its window.
	pub per_observer_candidates: Vec<BTreeSet<String>>,
	pub authorities: u32,
	pub remaining_after_removal: u32,
	pub prevoting_remaining: u32,
	pub alpha: bool,
	pub beta: bool,
	pub gamma: bool,
	pub automatic: bool,
}

/// Facts about stashes gathered outside the round state.
pub struct Evidence<'a> {
	pub stash_of: &'a BTreeMap<String, String>,
	pub census_live: &'a BTreeSet<String>,
	pub authored_since_e: &'a BTreeSet<String>,
}

/// `nodes[i]` is every poll of observer i. Selection follows r49 49.2 and 49.3.
pub fn select(nodes: &[Vec<Poll>], rule: &StallRule, ev: &Evidence) -> Selection {
	let windows: Vec<Option<&[Poll]>> = nodes.iter().map(|p| frozen_window(p, rule)).collect();
	let stalled: Vec<usize> =
		windows.iter().enumerate().filter_map(|(i, w)| w.map(|_| i)).collect();
	let need = nodes.len().min(2);
	let mut sel = Selection {
		status: Status::NotStalled,
		stalled_observers: stalled.clone(),
		candidates: BTreeMap::new(),
		s_dead: BTreeSet::new(),
		per_observer_candidates: Vec::new(),
		authorities: 0,
		remaining_after_removal: 0,
		prevoting_remaining: 0,
		alpha: false,
		beta: false,
		gamma: false,
		automatic: false,
	};
	if !rule.is_allowed() || stalled.len() < need {
		return sel;
	}
	let win: Vec<&[Poll]> = stalled.iter().map(|i| windows[*i].expect("stalled")).collect();

	let missing_everywhere = |polls: &[Poll]| -> BTreeSet<String> {
		let mut it = polls.iter().map(|p| p.missing.clone());
		let first = it.next().unwrap_or_default();
		it.fold(first, |a, m| a.intersection(&m).cloned().collect())
	};
	let any_missing: BTreeSet<String> = win
		.iter()
		.flat_map(|w| w.iter().flat_map(|p| p.missing.iter().cloned()))
		.collect();
	if any_missing.is_empty() {
		sel.status = Status::StalledNoMissingVoters;
		return sel;
	}

	// Seen prevoting: absent from `missing` at any poll of any observer during the stall (window by time).
	let (from, to) = (win.iter().map(|w| w[0].time).min().unwrap_or(0), u64::MAX);
	let seen_prevoting = |key: &str| {
		nodes
			.iter()
			.flatten()
			.any(|p| p.time >= from && p.time <= to && !p.missing.contains(key))
	};
	let judge = |keys: &BTreeSet<String>| -> (BTreeMap<String, Vec<Reason>>, BTreeSet<String>) {
		let mut reasons = BTreeMap::new();
		let mut dead = BTreeSet::new();
		for k in keys {
			let mut r = vec![Reason::MissingEverywhere];
			let stash = ev.stash_of.get(k);
			match stash {
				None => r.push(Reason::Unmapped),
				Some(s) => {
					if ev.census_live.contains(s) {
						r.push(Reason::ExcludedCensusLive);
					}
					if ev.authored_since_e.contains(s) {
						r.push(Reason::ExcludedAuthoredSinceE);
					}
				},
			}
			if seen_prevoting(k) {
				r.push(Reason::ExcludedSeenPrevoting);
			}
			if r.len() == 1 {
				dead.insert(stash.expect("mapped").clone());
			}
			reasons.insert(stash.cloned().unwrap_or_else(|| k.clone()), r);
		}
		(reasons, dead)
	};

	let per_node: Vec<BTreeSet<String>> = win.iter().map(|w| missing_everywhere(w)).collect();
	let all = per_node[1..]
		.iter()
		.fold(per_node[0].clone(), |a, s| a.intersection(s).cloned().collect());
	let (reasons, dead) = judge(&all);
	sel.per_observer_candidates = per_node.clone();
	sel.candidates = reasons;
	sel.s_dead = dead;

	let latest_missing: BTreeSet<String> = win
		.iter()
		.flat_map(|w| w.last().expect("non-empty").missing.iter().cloned())
		.collect();
	let n = win.iter().map(|w| w.last().expect("non-empty").total_weight).max().unwrap_or(0);
	let d = sel.s_dead.len() as u32;
	sel.authorities = n;
	sel.remaining_after_removal = n.saturating_sub(d);
	sel.prevoting_remaining = n.saturating_sub(latest_missing.len() as u32);
	sel.alpha = d * 2 <= n;
	sel.beta = sel.prevoting_remaining * 3 > sel.remaining_after_removal * 2;
	sel.gamma = win.len() >= 2 && sel.per_observer_candidates.windows(2).all(|w| w[0] == w[1]);
	sel.status = if sel.s_dead.is_empty() {
		Status::StalledNoSelectableVoters
	} else {
		Status::StalledSelected
	};
	sel.automatic = sel.status == Status::StalledSelected && sel.alpha && sel.beta && sel.gamma;
	sel
}

#[cfg(test)]
mod tests {
	use super::*;

	const RULE: StallRule = StallRule { window_secs: 600, min_polls: 20, min_lag: 50 };

	fn keys(v: &[&str]) -> BTreeSet<String> {
		v.iter().map(|s| s.to_string()).collect()
	}

	/// `polls` polls 30 s apart, frozen at round 7 with finalized 100 and best 200.
	fn frozen(polls: usize, missing: &[&str], total: u32) -> Vec<Poll> {
		(0..polls)
			.map(|i| Poll {
				time: 1_000 + 30 * i as u64,
				set_id: 1,
				round: 7,
				missing: keys(missing),
				total_weight: total,
				finalized: 100,
				best: 200,
			})
			.collect()
	}

	fn identity(v: &[&str]) -> BTreeMap<String, String> {
		v.iter().map(|k| (k.to_string(), format!("stash-{k}"))).collect()
	}

	fn select_with(nodes: &[Vec<Poll>], live: &[&str], authored: &[&str]) -> Selection {
		let map = identity(&["A", "B", "C", "D", "E", "F"]);
		let live: BTreeSet<String> = live.iter().map(|k| format!("stash-{k}")).collect();
		let authored: BTreeSet<String> = authored.iter().map(|k| format!("stash-{k}")).collect();
		select(
			nodes,
			&RULE,
			&Evidence { stash_of: &map, census_live: &live, authored_since_e: &authored },
		)
	}

	#[test]
	fn four_validators_two_stopped_select_exactly_those_two_automatically() {
		let n = frozen(21, &["C", "D"], 4);
		let s = select_with(&[n.clone(), n], &[], &[]);
		assert_eq!(s.status, Status::StalledSelected);
		assert_eq!(s.s_dead, keys(&["stash-C", "stash-D"]));
		assert!(s.alpha && s.beta && s.gamma && s.automatic);
	}

	#[test]
	fn six_validators_two_stopped_select_those_two() {
		let n = frozen(21, &["E", "F"], 6);
		let s = select_with(&[n.clone(), n], &[], &[]);
		assert_eq!(s.s_dead, keys(&["stash-E", "stash-F"]));
	}

	#[test]
	fn rounds_still_completing_are_never_a_stall() {
		let mut n = frozen(21, &[], 4);
		for (i, p) in n.iter_mut().enumerate() {
			p.round = i as u32;
			p.finalized = 100 + i as u32;
			p.best = p.finalized + 2;
		}
		let s = select_with(&[n.clone(), n], &[], &[]);
		assert_eq!(s.status, Status::NotStalled);
		assert!(s.s_dead.is_empty());
	}

	#[test]
	fn a_validator_restarted_inside_the_window_is_excluded_as_a_prevoter() {
		let mut n = frozen(21, &["C", "D", "E"], 6);
		for p in n.iter_mut().skip(15) {
			p.missing = keys(&["C", "D"]);
		}
		let s = select_with(&[n.clone(), n], &[], &[]);
		assert_eq!(s.s_dead, keys(&["stash-C", "stash-D"]));
		assert!(!s.candidates.contains_key("stash-E"));
	}

	#[test]
	fn a_live_validator_one_observer_cannot_hear_stays_out() {
		let a = frozen(21, &["C", "D", "B"], 6);
		let b = frozen(21, &["C", "D"], 6);
		let s = select_with(&[a, b], &[], &[]);
		assert_eq!(s.s_dead, keys(&["stash-C", "stash-D"]));
		assert!(!s.gamma && !s.automatic);
	}

	#[test]
	fn a_census_live_or_authoring_validator_is_excluded() {
		let n = frozen(21, &["C", "D"], 4);
		let s = select_with(&[n.clone(), n.clone()], &["D"], &[]);
		assert_eq!(s.s_dead, keys(&["stash-C"]));
		assert!(s.candidates["stash-D"].contains(&Reason::ExcludedCensusLive));
		let s = select_with(&[n.clone(), n], &[], &["C"]);
		assert_eq!(s.s_dead, keys(&["stash-D"]));
		assert!(s.candidates["stash-C"].contains(&Reason::ExcludedAuthoredSinceE));
	}

	#[test]
	fn a_window_shorter_than_ten_minutes_never_selects() {
		let n = frozen(40, &["C", "D"], 4);
		let short = StallRule { window_secs: 300, ..RULE };
		let map = identity(&["C", "D"]);
		let none = BTreeSet::new();
		let ev = Evidence { stash_of: &map, census_live: &none, authored_since_e: &none };
		assert_eq!(select(&[n.clone(), n.clone()], &short, &ev).status, Status::NotStalled);
		let few = frozen(19, &["C", "D"], 4);
		assert_eq!(select(&[few.clone(), few], &RULE, &ev).status, Status::NotStalled);
	}

	#[test]
	fn a_single_observer_never_allows_the_automatic_call() {
		let n = frozen(21, &["C", "D"], 4);
		let s = select_with(&[n], &[], &[]);
		assert_eq!(s.status, Status::StalledSelected);
		assert!(!s.gamma && !s.automatic);
	}

	#[test]
	fn a_stall_with_no_missing_voter_is_reported_as_such() {
		let n = frozen(21, &[], 4);
		assert_eq!(select_with(&[n.clone(), n], &[], &[]).status, Status::StalledNoMissingVoters);
	}

	#[test]
	fn removal_that_cannot_restore_a_supermajority_is_not_automatic() {
		// 6 voters, 4 missing everywhere: alpha fails (4 > 3).
		let n = frozen(21, &["C", "D", "E", "F"], 6);
		let s = select_with(&[n.clone(), n], &[], &[]);
		assert!(!s.alpha && !s.automatic);
		// 6 voters, 2 dead, 1 more missing but census-live: 3 of 4 remaining prevote, 3*3 > 4*2.
		let n = frozen(21, &["C", "D", "E"], 6);
		let s = select_with(&[n.clone(), n.clone()], &["E"], &[]);
		assert!(s.beta);
		// 6 voters, 2 dead, 2 more missing but census-live: 2 of 4 remaining prevote, 2*3 <= 4*2.
		let n = frozen(21, &["C", "D", "E", "F"], 6);
		let s = select_with(&[n.clone(), n], &["E", "F"], &[]);
		assert!(!s.beta && !s.automatic);
	}
}
