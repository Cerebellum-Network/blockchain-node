//! Removes Mainnet's stale Scheduler agenda at block #19,376,163.
//!
//! Its calls were encoded against Mainnet's pallet indices; after the index change they would decode as
//! different calls. The agenda is removed without decoding it, and so is any `Lookup` entry (a named
//! task's address) that points into it, which would otherwise block re-using that task name. No other
//! agenda is touched.

use polkadot_sdk::frame_support::traits::OnRuntimeUpgrade;
use polkadot_sdk::pallet_scheduler::{Agenda, Lookup};
use polkadot_sdk::sp_std::vec::Vec;

use super::*;

const LOG_TARGET: &str = "runtime::scheduler-cleanup";

/// The agenda block on Mainnet whose calls predate the pallet-index change.
pub const STALE_AGENDA_BLOCK: BlockNumber = 19_376_163;

/// Names of the tasks whose address points into `block`.
fn lookups_into(block: BlockNumber) -> Vec<[u8; 32]> {
	Lookup::<Runtime>::iter()
		.filter(|(_, (b, _))| *b == block)
		.map(|(name, _)| name)
		.collect()
}

pub struct RemoveStaleAgenda;

impl OnRuntimeUpgrade for RemoveStaleAgenda {
	fn on_runtime_upgrade() -> Weight {
		let db = <Runtime as frame_system::Config>::DbWeight::get();
		if !Agenda::<Runtime>::contains_key(STALE_AGENDA_BLOCK) {
			log::info!(target: LOG_TARGET, "no agenda at block {}; nothing removed", STALE_AGENDA_BLOCK);
			return db.reads(1);
		}
		Agenda::<Runtime>::remove(STALE_AGENDA_BLOCK);
		let names = lookups_into(STALE_AGENDA_BLOCK);
		for name in &names {
			Lookup::<Runtime>::remove(name);
		}
		log::info!(
			target: LOG_TARGET,
			"removed the agenda at block {} and {} lookup entries pointing into it",
			STALE_AGENDA_BLOCK,
			names.len()
		);
		let lookups = Lookup::<Runtime>::iter_keys().count() as u64 + names.len() as u64;
		db.reads_writes(lookups.saturating_add(1), (names.len() as u64).saturating_add(1))
	}

	#[cfg(feature = "try-runtime")]
	fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::DispatchError> {
		let present = Agenda::<Runtime>::contains_key(STALE_AGENDA_BLOCK);
		let other_agendas =
			Agenda::<Runtime>::iter_keys().filter(|b| *b != STALE_AGENDA_BLOCK).count() as u32;
		Ok((present, other_agendas).encode())
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(state: Vec<u8>) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
		use polkadot_sdk::frame_support::ensure;

		let (_present, other_agendas): (bool, u32) =
			Decode::decode(&mut &state[..]).map_err(|_| "pre_upgrade state does not decode")?;
		ensure!(
			!Agenda::<Runtime>::contains_key(STALE_AGENDA_BLOCK),
			"the stale agenda is still present"
		);
		ensure!(
			lookups_into(STALE_AGENDA_BLOCK).is_empty(),
			"a lookup still points into the stale agenda"
		);
		ensure!(
			Agenda::<Runtime>::iter_keys().count() as u32 == other_agendas,
			"the number of other agendas changed"
		);
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use polkadot_sdk::frame_support::storage::unhashed;
	use polkadot_sdk::sp_io::TestExternalities;

	use super::*;

	// Written out independently of the code under test, so a wrong block constant is caught.
	const MAINNET_STALE_BLOCK: BlockNumber = 19_376_163;
	const OTHER_BLOCK: BlockNumber = 30_000_000;
	const STALE_NAME: [u8; 32] = [1; 32];
	const OTHER_NAME: [u8; 32] = [2; 32];
	// Bytes that do not decode as an agenda: removal must not need to decode them.
	const UNDECODABLE: &[u8] = &[0xff, 0xff, 0xff, 0xff, 0x01];

	fn state() -> TestExternalities {
		let mut ext = TestExternalities::new_empty();
		ext.execute_with(|| {
			unhashed::put_raw(&Agenda::<Runtime>::hashed_key_for(MAINNET_STALE_BLOCK), UNDECODABLE);
			unhashed::put_raw(&Agenda::<Runtime>::hashed_key_for(OTHER_BLOCK), UNDECODABLE);
			Lookup::<Runtime>::insert(STALE_NAME, (MAINNET_STALE_BLOCK, 0u32));
			Lookup::<Runtime>::insert(OTHER_NAME, (OTHER_BLOCK, 0u32));
		});
		ext
	}

	fn root() -> Vec<u8> {
		polkadot_sdk::sp_io::storage::root(Default::default())
	}

	#[test]
	fn the_stale_agenda_and_its_lookup_are_removed_without_decoding() {
		state().execute_with(|| {
			RemoveStaleAgenda::on_runtime_upgrade();
			assert!(unhashed::get_raw(&Agenda::<Runtime>::hashed_key_for(MAINNET_STALE_BLOCK))
				.is_none());
			assert!(Lookup::<Runtime>::get(STALE_NAME).is_none());
		});
	}

	#[test]
	fn other_agendas_and_lookups_are_kept() {
		state().execute_with(|| {
			RemoveStaleAgenda::on_runtime_upgrade();
			assert_eq!(
				unhashed::get_raw(&Agenda::<Runtime>::hashed_key_for(OTHER_BLOCK)),
				Some(UNDECODABLE.to_vec())
			);
			assert_eq!(Lookup::<Runtime>::get(OTHER_NAME), Some((OTHER_BLOCK, 0)));
		});
	}

	#[test]
	fn without_the_stale_agenda_nothing_changes() {
		state().execute_with(|| {
			unhashed::kill(&Agenda::<Runtime>::hashed_key_for(MAINNET_STALE_BLOCK));
			let before = root();
			RemoveStaleAgenda::on_runtime_upgrade();
			assert_eq!(root(), before);
		});
	}

	#[test]
	fn a_second_run_changes_nothing() {
		state().execute_with(|| {
			RemoveStaleAgenda::on_runtime_upgrade();
			let after_first = root();
			RemoveStaleAgenda::on_runtime_upgrade();
			assert_eq!(root(), after_first);
		});
	}

	#[cfg(feature = "try-runtime")]
	#[test]
	fn the_try_runtime_checks_pass_on_the_first_and_second_run() {
		state().execute_with(|| {
			for _ in 0..2 {
				let state = RemoveStaleAgenda::pre_upgrade().unwrap();
				RemoveStaleAgenda::on_runtime_upgrade();
				RemoveStaleAgenda::post_upgrade(state).unwrap();
			}
		});
	}
}
