//! The pure parts of the customer move (designer r22): the legacy ledger decode, the per-customer plan, and the
//! state each customer is in given what finalized blocks show.

use anyhow::{bail, Result};
use parity_scale_codec::{Compact, Decode};
use serde::{Deserialize, Serialize};

/// The legacy `DdcCustomers::Ledger` value (v7.3.16 `AccountsLedger`): owner, compact total, compact active,
/// unlocking chunks of (compact value, compact block). Only owner and total are kept.
pub fn decode_ledger(raw: &[u8]) -> Result<([u8; 32], u128)> {
	let mut input = raw;
	let owner = <[u8; 32]>::decode(&mut input)?;
	let total = Compact::<u128>::decode(&mut input)?.0;
	let _active = Compact::<u128>::decode(&mut input)?.0;
	let chunks = Compact::<u32>::decode(&mut input)?.0;
	for _ in 0..chunks {
		let _value = Compact::<u128>::decode(&mut input)?;
		let _block = Compact::<u32>::decode(&mut input)?;
	}
	if !input.is_empty() {
		bail!("{} bytes left after the legacy ledger", input.len());
	}
	Ok((owner, total))
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Customer {
	pub account: String,
	/// Legacy total T_c (planck).
	pub t: u128,
	/// Free balance f_c at the snapshot.
	pub f: u128,
	/// Contract balance at the snapshot (`get_balance` total), if an entry exists.
	pub prior_contract: Option<u128>,
	/// Storage deposit limit S_c: the new-entry deposit if there is no entry yet, else 0.
	pub s: u128,
	/// M_c = max(0, keep − f_c), keep = the free balance c must hold after the deposit (r22: ED).
	pub m: u128,
	/// V_c = T_c − S_c − M_c (0 when T_c does not cover S_c + M_c).
	pub v: u128,
	/// V_c below the contract's minimum: only the transfer is made.
	pub dust: bool,
	/// The part of c's lock that free balance must still cover beyond ED: (frozen − reserved − ED)⁺.
	#[serde(default)]
	pub lock_excess: u128,
	/// Dust only because of that lock: T_c stays with c as locked free balance ("released (balance locked)").
	#[serde(default)]
	pub locked: bool,
}

/// The free balance c must keep after the deposit: `base` = k·ED, plus `lock_excess` = (frozen − reserved − ED)⁺.
#[derive(Clone, Copy)]
pub struct Keep {
	pub base: u128,
	pub lock_excess: u128,
}

/// pallet-contracts 45.0.1 `check_limit` lets c pay V + S only if, afterwards, free ≥ max(frozen − reserved, ED) + ED
/// (`reducible_balance(Preserve, Polite)` less the min balance), so a lock above ED raises what c must keep.
pub fn plan(
	account: String,
	t: u128,
	f: u128,
	prior_contract: Option<u128>,
	new_entry_deposit: u128,
	keep: Keep,
	contract_min: u128,
) -> Customer {
	let Keep { base: keep, lock_excess } = keep;
	let s = if prior_contract.is_some() { 0 } else { new_entry_deposit };
	let value = |keep: u128| t.saturating_sub(s).saturating_sub(keep.saturating_sub(f));
	let m = (keep + lock_excess).saturating_sub(f);
	let v = value(keep + lock_excess);
	let dust = v < contract_min;
	let locked = dust && value(keep) >= contract_min;
	Customer { account, t, f, prior_contract, s, m, v, dust, lock_excess, locked }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum State {
	/// No finalized transfer yet.
	Pending,
	/// Dust: the transfer is finalized, nothing else is owed. Or a deposit failed twice and T stays free with c.
	Released,
	/// The transfer and a deposit are finalized and the contract balance rose by V_c.
	Deposited,
	/// The transfer is finalized and the only deposit attempt failed: one deposit-only retry is allowed.
	TransferredDepositFailed,
	/// Something that must not happen (a second transfer, a deposit without a transfer, a wrong amount).
	Anomaly(String),
}

/// What finalized blocks show for one customer.
#[derive(Default, Serialize, Deserialize, Clone, Debug)]
pub struct Seen {
	/// Amounts of the finalized transfers pallet → c made by this tool's calls.
	pub transfers: Vec<u128>,
	/// Outcome of each finalized deposit attempt, in order.
	pub deposits: Vec<bool>,
	/// Finalized calls whose transfer element failed.
	pub transfer_failures: u32,
}

pub fn classify(c: &Customer, seen: &Seen, contract_now: Option<u128>) -> State {
	if seen.transfer_failures > 0 {
		return State::Anomaly(format!("{} transfer element(s) failed", seen.transfer_failures));
	}
	match seen.transfers.as_slice() {
		[] if !seen.deposits.is_empty() => State::Anomaly("a deposit without a transfer".into()),
		[] => State::Pending,
		[t] if *t != c.t => State::Anomaly(format!("transferred {t}, expected {}", c.t)),
		[_] if c.dust => {
			if seen.deposits.is_empty() {
				State::Released
			} else {
				State::Anomaly("a deposit for a dust customer".into())
			}
		},
		[_] => {
			let rose = contract_now.unwrap_or(0).saturating_sub(c.prior_contract.unwrap_or(0));
			match (seen.deposits.iter().filter(|ok| **ok).count(), seen.deposits.len()) {
				(1, _) if rose == c.v => State::Deposited,
				(1, _) => State::Anomaly(format!(
					"a deposit succeeded but the contract balance rose by {rose}, not {}",
					c.v
				)),
				(0, 0) => State::Anomaly("a non-dust transfer without its deposit element".into()),
				(0, 1) => State::TransferredDepositFailed,
				(0, _) => State::Released,
				_ => State::Anomaly("more than one successful deposit".into()),
			}
		},
		_ => State::Anomaly(format!("{} transfers", seen.transfers.len())),
	}
}

#[cfg(test)]
mod tests {
	use parity_scale_codec::Encode;

	use super::*;

	const CERE: u128 = 10_000_000_000;

	fn ledger(owner: [u8; 32], total: u128, active: u128, chunks: &[(u128, u32)]) -> Vec<u8> {
		let mut v = owner.to_vec();
		Compact(total).encode_to(&mut v);
		Compact(active).encode_to(&mut v);
		Compact(chunks.len() as u32).encode_to(&mut v);
		for (val, b) in chunks {
			Compact(*val).encode_to(&mut v);
			Compact(*b).encode_to(&mut v);
		}
		v
	}

	#[test]
	fn the_legacy_ledger_decodes_by_consumed_bytes() {
		let raw = ledger([3; 32], 10 * CERE, 7 * CERE, &[(3 * CERE, 100)]);
		assert_eq!(decode_ledger(&raw).unwrap(), ([3; 32], 10 * CERE));
		let mut extra = raw.clone();
		extra.push(0);
		assert!(decode_ledger(&extra).is_err());
		assert!(decode_ledger(&raw[..raw.len() - 1]).is_err());
	}

	#[test]
	fn the_plan_follows_the_r22_arithmetic() {
		// New customer with enough free balance: V = T - S.
		let c = plan(
			"a".into(),
			10 * CERE,
			2 * CERE,
			None,
			42 * CERE / 10,
			Keep { base: CERE, lock_excess: 0 },
			CERE,
		);
		assert_eq!((c.s, c.m, c.v, c.dust), (42 * CERE / 10, 0, 58 * CERE / 10, false));
		// Existing entry: no storage deposit.
		let c = plan(
			"b".into(),
			3 * CERE,
			2 * CERE,
			Some(5 * CERE),
			42 * CERE / 10,
			Keep { base: CERE, lock_excess: 0 },
			CERE,
		);
		assert_eq!((c.s, c.v, c.dust), (0, 3 * CERE, false));
		// Free below ED: M tops it up out of T.
		let c = plan(
			"c".into(),
			10 * CERE,
			CERE / 4,
			None,
			42 * CERE / 10,
			Keep { base: CERE, lock_excess: 0 },
			CERE,
		);
		assert_eq!((c.m, c.v), (3 * CERE / 4, 10 * CERE - 42 * CERE / 10 - 3 * CERE / 4));
		// T below S + 1 CERE: dust.
		let c = plan(
			"d".into(),
			5 * CERE,
			2 * CERE,
			None,
			42 * CERE / 10,
			Keep { base: CERE, lock_excess: 0 },
			CERE,
		);
		assert!(c.dust);
		let c = plan(
			"e".into(),
			CERE,
			0,
			None,
			42 * CERE / 10,
			Keep { base: CERE, lock_excess: 0 },
			CERE,
		);
		assert!(c.dust && c.v == 0);
	}

	#[test]
	fn a_lock_above_free_balance_releases_the_customer_instead_of_a_deposit() {
		// A staker: free 8,245 CERE, a lock beyond free + T. No V can be paid out of its free balance.
		let excess = 8_400 * CERE;
		let c = plan(
			"l".into(),
			10 * CERE,
			8_245 * CERE,
			None,
			42 * CERE / 10,
			Keep { base: 2 * CERE, lock_excess: excess },
			CERE,
		);
		assert_eq!((c.v, c.dust, c.locked), (0, true, true));
		assert_eq!(
			classify(&c, &Seen { transfers: vec![c.t], ..Default::default() }, None),
			State::Released
		);
		// A lock that free balance already covers leaves V exactly as without it.
		let free = plan(
			"f".into(),
			10 * CERE,
			8_245 * CERE,
			None,
			42 * CERE / 10,
			Keep { base: 2 * CERE, lock_excess: 0 },
			CERE,
		);
		let covered = plan(
			"f".into(),
			10 * CERE,
			8_245 * CERE,
			None,
			42 * CERE / 10,
			Keep { base: 2 * CERE, lock_excess: 8_000 * CERE },
			CERE,
		);
		assert_eq!((covered.v, covered.dust, covered.locked), (free.v, false, false));
		// A lock that eats part of T: a smaller deposit, still above the minimum.
		let part = plan(
			"p".into(),
			10 * CERE,
			3 * CERE,
			None,
			42 * CERE / 10,
			Keep { base: 2 * CERE, lock_excess: 2 * CERE },
			CERE,
		);
		assert_eq!((part.m, part.v, part.dust), (CERE, 10 * CERE - 42 * CERE / 10 - CERE, false));
		// Plain dust is not "locked".
		let d = plan(
			"d".into(),
			5 * CERE,
			2 * CERE,
			None,
			42 * CERE / 10,
			Keep { base: 2 * CERE, lock_excess: excess },
			CERE,
		);
		assert!(d.dust && !d.locked);
	}

	fn non_dust() -> Customer {
		plan(
			"x".into(),
			10 * CERE,
			2 * CERE,
			None,
			4 * CERE,
			Keep { base: CERE, lock_excess: 0 },
			CERE,
		)
	}

	#[test]
	fn a_customer_moves_through_the_states_from_finalized_evidence() {
		let c = non_dust();
		assert_eq!(classify(&c, &Seen::default(), None), State::Pending);
		let ok = Seen { transfers: vec![c.t], deposits: vec![true], ..Default::default() };
		assert_eq!(classify(&c, &ok, Some(c.v)), State::Deposited);
		let failed = Seen { transfers: vec![c.t], deposits: vec![false], ..Default::default() };
		assert_eq!(classify(&c, &failed, None), State::TransferredDepositFailed);
		let failed_twice =
			Seen { transfers: vec![c.t], deposits: vec![false, false], ..Default::default() };
		assert_eq!(classify(&c, &failed_twice, None), State::Released);
		let retried =
			Seen { transfers: vec![c.t], deposits: vec![false, true], ..Default::default() };
		assert_eq!(classify(&c, &retried, Some(c.v)), State::Deposited);
	}

	#[test]
	fn anything_that_must_not_happen_is_an_anomaly() {
		let c = non_dust();
		let double = Seen { transfers: vec![c.t, c.t], deposits: vec![true], ..Default::default() };
		assert!(matches!(classify(&c, &double, Some(c.v)), State::Anomaly(_)));
		let wrong_amount = Seen { transfers: vec![c.t - 1], ..Default::default() };
		assert!(matches!(classify(&c, &wrong_amount, None), State::Anomaly(_)));
		let wrong_rise = Seen { transfers: vec![c.t], deposits: vec![true], ..Default::default() };
		assert!(matches!(classify(&c, &wrong_rise, Some(c.v - 1)), State::Anomaly(_)));
		let failed_transfer = Seen { transfers: vec![], deposits: vec![], transfer_failures: 1 };
		assert!(matches!(classify(&c, &failed_transfer, None), State::Anomaly(_)));
		let d =
			plan("d".into(), CERE, 0, None, 4 * CERE, Keep { base: CERE, lock_excess: 0 }, CERE);
		assert_eq!(
			classify(&d, &Seen { transfers: vec![d.t], ..Default::default() }, None),
			State::Released
		);
	}
}
