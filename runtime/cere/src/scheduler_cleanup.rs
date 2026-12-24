//! Removes Mainnet's stale Scheduler agendas at blocks #19,376,163, #13,896,000 and #14,227,200.
//!
//! The calls at #19,376,163 were encoded against Mainnet's pallet indices; after the index change they would
//! decode as different calls. #13,896,000 and #14,227,200 hold the enactments of Democracy referenda 56 and
//! 57, whose preimages are gone, so they can never run. Each agenda is removed without decoding it, and so
//! is any `Lookup` entry (a named task's address) that points into it, which would otherwise block re-using
//! that task name. No other agenda is touched.

use polkadot_sdk::frame_support::traits::OnRuntimeUpgrade;
use polkadot_sdk::pallet_scheduler::{Agenda, Lookup};
use polkadot_sdk::sp_std::vec::Vec;

use super::*;

const LOG_TARGET: &str = "runtime::scheduler-cleanup";

/// The stale agenda blocks on Mainnet.
pub const STALE_AGENDA_BLOCKS: [BlockNumber; 3] = [19_376_163, 13_896_000, 14_227_200];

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
		let (mut reads, mut writes) = (0u64, 0u64);
		for block in STALE_AGENDA_BLOCKS {
			reads += 1;
			if !Agenda::<Runtime>::contains_key(block) {
				log::info!(target: LOG_TARGET, "no agenda at block {}; nothing removed", block);
				continue;
			}
			Agenda::<Runtime>::remove(block);
			let names = lookups_into(block);
			for name in &names {
				Lookup::<Runtime>::remove(name);
			}
			log::info!(
				target: LOG_TARGET,
				"removed the agenda at block {} and {} lookup entries pointing into it",
				block,
				names.len()
			);
			reads += Lookup::<Runtime>::iter_keys().count() as u64 + names.len() as u64;
			writes += (names.len() as u64).saturating_add(1);
		}
		db.reads_writes(reads, writes)
	}

	#[cfg(feature = "try-runtime")]
	fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::DispatchError> {
		let present = STALE_AGENDA_BLOCKS
			.iter()
			.filter(|b| Agenda::<Runtime>::contains_key(**b))
			.count() as u32;
		let other_agendas = Agenda::<Runtime>::iter_keys()
			.filter(|b| !STALE_AGENDA_BLOCKS.contains(b))
			.count() as u32;
		log::info!(target: LOG_TARGET, "pre_upgrade: {} stale agendas present", present);
		Ok((present, other_agendas).encode())
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(state: Vec<u8>) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
		use polkadot_sdk::frame_support::ensure;

		let (present, other_agendas): (u32, u32) =
			Decode::decode(&mut &state[..]).map_err(|_| "pre_upgrade state does not decode")?;
		for block in STALE_AGENDA_BLOCKS {
			ensure!(!Agenda::<Runtime>::contains_key(block), "a stale agenda is still present");
			ensure!(lookups_into(block).is_empty(), "a lookup still points into a stale agenda");
		}
		ensure!(
			Agenda::<Runtime>::iter_keys().count() as u32 == other_agendas,
			"the number of other agendas changed"
		);
		log::info!(
			target: LOG_TARGET,
			"post_upgrade: {} stale agendas removed, {} other agendas kept",
			present,
			other_agendas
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
	const MAINNET_STALE_BLOCKS: [BlockNumber; 3] = [19_376_163, 13_896_000, 14_227_200];
	const OTHER_BLOCK: BlockNumber = 30_000_000;
	const STALE_NAME: [u8; 32] = [1; 32];
	const OTHER_NAME: [u8; 32] = [2; 32];
	// Bytes that do not decode as an agenda: removal must not need to decode them.
	const UNDECODABLE: &[u8] = &[0xff, 0xff, 0xff, 0xff, 0x01];

	fn agenda(block: BlockNumber) -> Option<Vec<u8>> {
		unhashed::get_raw(&Agenda::<Runtime>::hashed_key_for(block))
	}

	fn state() -> TestExternalities {
		let mut ext = TestExternalities::new_empty();
		ext.execute_with(|| {
			for block in MAINNET_STALE_BLOCKS.into_iter().chain([OTHER_BLOCK]) {
				unhashed::put_raw(&Agenda::<Runtime>::hashed_key_for(block), UNDECODABLE);
			}
			Lookup::<Runtime>::insert(STALE_NAME, (MAINNET_STALE_BLOCKS[0], 0u32));
			Lookup::<Runtime>::insert(OTHER_NAME, (OTHER_BLOCK, 0u32));
		});
		ext
	}

	fn root() -> Vec<u8> {
		polkadot_sdk::sp_io::storage::root(Default::default())
	}

	#[test]
	fn the_stale_agendas_and_their_lookup_are_removed_without_decoding() {
		state().execute_with(|| {
			RemoveStaleAgenda::on_runtime_upgrade();
			for block in MAINNET_STALE_BLOCKS {
				assert!(agenda(block).is_none());
			}
			assert!(Lookup::<Runtime>::get(STALE_NAME).is_none());
		});
	}

	#[test]
	fn other_agendas_and_lookups_are_kept() {
		state().execute_with(|| {
			RemoveStaleAgenda::on_runtime_upgrade();
			assert_eq!(agenda(OTHER_BLOCK), Some(UNDECODABLE.to_vec()));
			assert_eq!(Lookup::<Runtime>::get(OTHER_NAME), Some((OTHER_BLOCK, 0)));
		});
	}

	#[test]
	fn removes_the_agendas_that_are_present_when_one_is_missing() {
		state().execute_with(|| {
			unhashed::kill(&Agenda::<Runtime>::hashed_key_for(MAINNET_STALE_BLOCKS[1]));
			RemoveStaleAgenda::on_runtime_upgrade();
			for block in MAINNET_STALE_BLOCKS {
				assert!(agenda(block).is_none());
			}
			assert_eq!(agenda(OTHER_BLOCK), Some(UNDECODABLE.to_vec()));
		});
	}

	#[test]
	fn without_the_stale_agendas_nothing_changes() {
		state().execute_with(|| {
			for block in MAINNET_STALE_BLOCKS {
				unhashed::kill(&Agenda::<Runtime>::hashed_key_for(block));
			}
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
