//! Rewrites the pallet index inside DelegatedStaking's hold reasons from Mainnet's 52 to this runtime's 53.
//!
//! A `Balances::Holds` entry records its reason as `RuntimeHoldReason`, whose first byte is the owning
//! pallet's index. DelegatedStaking is 52 on Mainnet and 53 here, where 52 is a pallet without hold reasons,
//! so an account's whole holds vector stops decoding until the byte is rewritten. Only that byte changes:
//! other reasons (Staking 9, Preimage 23, …) and every amount stay as stored.

use codec::{Compact, Decode, Encode};
use polkadot_sdk::frame_support::storage::unhashed;
use polkadot_sdk::frame_support::traits::{OnRuntimeUpgrade, PalletInfoAccess};
use polkadot_sdk::sp_std::vec::Vec;

use super::*;

const LOG_TARGET: &str = "runtime::hold-reindex";

/// DelegatedStaking's pallet index in the Mainnet runtime (v7.3.16, spec 73158).
pub const MAINNET_DELEGATED_STAKING_INDEX: u8 = 52;
/// A hold reason is the pallet index plus a one-byte unit variant for every pallet that holds funds here.
const REASON_LEN: usize = 2;
const AMOUNT_LEN: usize = 16;
const ENTRY_LEN: usize = REASON_LEN + AMOUNT_LEN;

fn current_index() -> u8 {
	<DelegatedStaking as PalletInfoAccess>::index() as u8
}

/// The value with every hold reason whose pallet byte is `from` rewritten to `to`, and whether anything
/// changed. `None` if the value is not a compact length followed by exactly that many 18-byte entries.
pub fn reindexed(raw: &[u8], from: u8, to: u8) -> Option<(Vec<u8>, bool)> {
	let mut input = raw;
	let Compact(count) = Compact::<u32>::decode(&mut input).ok()?;
	if input.len() != (count as usize).checked_mul(ENTRY_LEN)? {
		return None;
	}
	let header = raw.len() - input.len();
	let mut out = raw.to_vec();
	let mut changed = false;
	for i in 0..count as usize {
		let at = header + i * ENTRY_LEN;
		if out[at] == from {
			out[at] = to;
			changed = true;
		}
	}
	Some((out, changed))
}

fn holds_prefix() -> [u8; 32] {
	polkadot_sdk::frame_support::storage::storage_prefix(
		<Balances as PalletInfoAccess>::name().as_bytes(),
		b"Holds",
	)
}

/// Every `Balances::Holds` key and its raw value.
fn all_holds() -> Vec<(Vec<u8>, Vec<u8>)> {
	let prefix = holds_prefix();
	let mut out = Vec::new();
	let mut key = prefix.to_vec();
	while let Some(next) = polkadot_sdk::sp_io::storage::next_key(&key) {
		if !next.starts_with(&prefix) {
			break;
		}
		if let Some(value) = unhashed::get_raw(&next) {
			out.push((next.clone(), value));
		}
		key = next;
	}
	out
}

pub struct ReindexDelegatedStakingHolds;

impl OnRuntimeUpgrade for ReindexDelegatedStakingHolds {
	fn on_runtime_upgrade() -> Weight {
		let db = <Runtime as frame_system::Config>::DbWeight::get();
		let to = current_index();
		if to == MAINNET_DELEGATED_STAKING_INDEX {
			log::info!(target: LOG_TARGET, "DelegatedStaking keeps index {}; holds left as is", to);
			return db.reads(1);
		}

		let holds = all_holds();
		let reads = holds.len() as u64;
		let mut rewrites = Vec::new();
		for (key, value) in &holds {
			let Some((new, changed)) = reindexed(value, MAINNET_DELEGATED_STAKING_INDEX, to) else {
				log::error!(
					target: LOG_TARGET,
					"a Balances::Holds value is not a list of 18-byte entries; no hold was rewritten"
				);
				return db.reads(reads);
			};
			if changed {
				rewrites.push((key.clone(), new));
			}
		}
		for (key, new) in &rewrites {
			unhashed::put_raw(key, new);
		}
		log::info!(
			target: LOG_TARGET,
			"rewrote DelegatedStaking holds of {} accounts: pallet index {} -> {}",
			rewrites.len(),
			MAINNET_DELEGATED_STAKING_INDEX,
			to
		);
		db.reads_writes(reads, rewrites.len() as u64)
	}

	#[cfg(feature = "try-runtime")]
	fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::DispatchError> {
		// (key, value) of every account whose holds the migration should change.
		let affected: Vec<(Vec<u8>, Vec<u8>)> = all_holds()
			.into_iter()
			.filter(|(_, v)| {
				reindexed(v, MAINNET_DELEGATED_STAKING_INDEX, current_index())
					.is_some_and(|(_, c)| c)
			})
			.collect();
		log::info!(target: LOG_TARGET, "accounts with DelegatedStaking holds at index 52: {}", affected.len());
		Ok(affected.encode())
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(state: Vec<u8>) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
		use polkadot_sdk::frame_support::ensure;

		let affected: Vec<(Vec<u8>, Vec<u8>)> =
			Decode::decode(&mut &state[..]).map_err(|_| "pre_upgrade state does not decode")?;
		for (key, before) in affected {
			let after = unhashed::get_raw(&key).ok_or("an account's holds disappeared")?;
			let (expected, _) =
				reindexed(&before, MAINNET_DELEGATED_STAKING_INDEX, current_index())
					.ok_or("pre_upgrade value no longer parses")?;
			ensure!(after == expected, "an account's holds are not exactly the reindexed bytes");
		}
		for (_, value) in all_holds() {
			let (_, still) = reindexed(&value, MAINNET_DELEGATED_STAKING_INDEX, current_index())
				.ok_or("a holds value is not a list of 18-byte entries")?;
			ensure!(!still, "a hold with pallet index 52 remains");
		}
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use polkadot_sdk::frame_support::traits::OnRuntimeUpgrade;
	use polkadot_sdk::sp_io::TestExternalities;
	use polkadot_sdk::sp_runtime::AccountId32;

	use super::*;

	const STAKING_INDEX: u8 = 9;
	const PREIMAGE_INDEX: u8 = 23;
	const NEW_DELEGATED_STAKING_INDEX: u8 = 53;

	fn entry(pallet: u8, amount: u128) -> Vec<u8> {
		let mut e = vec![pallet, 0];
		e.extend_from_slice(&amount.to_le_bytes());
		e
	}

	fn holds_value(entries: &[(u8, u128)]) -> Vec<u8> {
		let mut v = Compact(entries.len() as u32).encode();
		for (p, a) in entries {
			v.extend(entry(*p, *a));
		}
		v
	}

	fn key(i: u8) -> Vec<u8> {
		pallet_balances::Holds::<Runtime>::hashed_key_for(AccountId32::from([i; 32]))
	}

	const DELEGATED_ONLY: u8 = 1;
	const CO_HELD: u8 = 2;
	const PREIMAGE_ONLY: u8 = 3;

	/// Mainnet-shaped holds: delegated staking alone, delegated staking next to a Staking hold, and a
	/// Preimage hold.
	fn mainnet_holds() -> TestExternalities {
		let mut ext = TestExternalities::new_empty();
		ext.execute_with(|| {
			unhashed::put_raw(
				&key(DELEGATED_ONLY),
				&holds_value(&[(MAINNET_DELEGATED_STAKING_INDEX, 1_000)]),
			);
			unhashed::put_raw(
				&key(CO_HELD),
				&holds_value(&[(STAKING_INDEX, 2_000), (MAINNET_DELEGATED_STAKING_INDEX, 3_000)]),
			);
			unhashed::put_raw(&key(PREIMAGE_ONLY), &holds_value(&[(PREIMAGE_INDEX, 4_000)]));
		});
		ext
	}

	fn root() -> Vec<u8> {
		polkadot_sdk::sp_io::storage::root(Default::default())
	}

	#[test]
	fn this_runtime_has_delegated_staking_at_53() {
		assert_eq!(current_index(), NEW_DELEGATED_STAKING_INDEX);
	}

	#[test]
	fn delegated_staking_holds_move_to_53_and_nothing_else_changes() {
		mainnet_holds().execute_with(|| {
			ReindexDelegatedStakingHolds::on_runtime_upgrade();

			assert_eq!(
				unhashed::get_raw(&key(DELEGATED_ONLY)),
				Some(holds_value(&[(NEW_DELEGATED_STAKING_INDEX, 1_000)]))
			);
			assert_eq!(
				unhashed::get_raw(&key(CO_HELD)),
				Some(holds_value(&[(STAKING_INDEX, 2_000), (NEW_DELEGATED_STAKING_INDEX, 3_000)]))
			);
			assert_eq!(
				unhashed::get_raw(&key(PREIMAGE_ONLY)),
				Some(holds_value(&[(PREIMAGE_INDEX, 4_000)]))
			);
		});
	}

	#[test]
	fn mainnet_holds_do_not_decode_before_the_rewrite_and_decode_as_delegated_staking_after() {
		mainnet_holds().execute_with(|| {
			let who = AccountId32::from([DELEGATED_ONLY; 32]);
			assert!(pallet_balances::Holds::<Runtime>::try_get(&who).is_err());

			ReindexDelegatedStakingHolds::on_runtime_upgrade();

			let holds = pallet_balances::Holds::<Runtime>::try_get(&who)
				.expect("decodes after the rewrite");
			assert_eq!(holds.len(), 1);
			assert_eq!(
				holds[0].id,
				RuntimeHoldReason::DelegatedStaking(
					pallet_delegated_staking::HoldReason::StakingDelegation
				)
			);
			assert_eq!(holds[0].amount, 1_000);
		});
	}

	#[test]
	fn a_second_run_changes_nothing() {
		mainnet_holds().execute_with(|| {
			ReindexDelegatedStakingHolds::on_runtime_upgrade();
			let after_first = root();
			ReindexDelegatedStakingHolds::on_runtime_upgrade();
			assert_eq!(root(), after_first);
		});
	}

	#[test]
	fn a_value_that_is_not_a_list_of_18_byte_entries_stops_every_rewrite() {
		mainnet_holds().execute_with(|| {
			let mut bad = holds_value(&[(MAINNET_DELEGATED_STAKING_INDEX, 5_000)]);
			bad.push(0);
			unhashed::put_raw(&key(9), &bad);
			let before = root();
			ReindexDelegatedStakingHolds::on_runtime_upgrade();
			assert_eq!(root(), before);
		});
	}

	#[cfg(feature = "try-runtime")]
	#[test]
	fn the_try_runtime_checks_pass_on_the_first_and_second_run() {
		mainnet_holds().execute_with(|| {
			for _ in 0..2 {
				let state = ReindexDelegatedStakingHolds::pre_upgrade().unwrap();
				ReindexDelegatedStakingHolds::on_runtime_upgrade();
				ReindexDelegatedStakingHolds::post_upgrade(state).unwrap();
			}
		});
	}
}
