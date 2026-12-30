//! Removes the 2024 billing state of DdcPayouts (owner ruling D8) and sets its storage version to 8.
//!
//! Mainnet's DdcPayouts never wrote a storage version (reads as 0). Its legacy items are removed by raw
//! prefix, without decoding: their value layouts are the old pallet's, not the current one's. No
//! multi-block migration runs.

use polkadot_sdk::frame_support::storage::{storage_prefix, unhashed};
use polkadot_sdk::frame_support::traits::{
	GetStorageVersion, OnRuntimeUpgrade, PalletInfoAccess, StorageVersion,
};
use polkadot_sdk::sp_std::marker::PhantomData;

use super::*;

const LOG_TARGET: &str = "runtime::legacy-billing";

/// The storage items of the 2024 billing pipeline. `AuthorisedCaller` is a value, the others are maps.
pub const LEGACY_ITEMS: [&[u8]; 4] =
	[b"ActiveBillingReports", b"AuthorisedCaller", b"DebtorCustomers", b"OwingProviders"];
const FROM_VERSION: u16 = 0;
const TO_VERSION: u16 = 8;

fn legacy_prefix(item: &[u8]) -> [u8; 32] {
	storage_prefix(<DdcPayouts as PalletInfoAccess>::name().as_bytes(), item)
}

/// Number of storage keys under `prefix` (a value's own key included).
pub fn keys_under(prefix: &[u8]) -> u32 {
	let mut count = 0u32;
	let mut key = prefix.to_vec();
	if unhashed::exists(prefix) {
		count += 1;
	}
	while let Some(next) = polkadot_sdk::sp_io::storage::next_key(&key) {
		if !next.starts_with(prefix) {
			break;
		}
		count += 1;
		key = next;
	}
	count
}

pub struct PruneLegacyBilling<P>(PhantomData<P>);

impl<P: GetStorageVersion<InCodeStorageVersion = StorageVersion> + PalletInfoAccess>
	OnRuntimeUpgrade for PruneLegacyBilling<P>
{
	fn on_runtime_upgrade() -> Weight {
		let db = <Runtime as frame_system::Config>::DbWeight::get();
		let on_chain = P::on_chain_storage_version();
		let in_code = P::in_code_storage_version();
		if on_chain != FROM_VERSION || in_code != TO_VERSION {
			log::info!(
				target: LOG_TARGET,
				"DdcPayouts storage version {:?} (code {:?}); legacy billing left as is",
				on_chain,
				in_code
			);
			return db.reads(1);
		}

		let mut removed = 0u64;
		let mut reads = 1u64;
		for item in LEGACY_ITEMS {
			let result = unhashed::clear_prefix(&legacy_prefix(item), None, None);
			removed = removed.saturating_add(result.unique as u64);
			reads = reads.saturating_add(result.loops as u64);
		}
		StorageVersion::new(TO_VERSION).put::<P>();
		log::info!(
			target: LOG_TARGET,
			"removed {} legacy billing keys; DdcPayouts storage version set to {}",
			removed,
			TO_VERSION
		);
		db.reads_writes(reads, removed.saturating_add(1))
	}

	#[cfg(feature = "try-runtime")]
	fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::DispatchError> {
		let active = P::on_chain_storage_version() == FROM_VERSION;
		let counts: Vec<u32> =
			LEGACY_ITEMS.iter().map(|item| keys_under(&legacy_prefix(item))).collect();
		log::info!(target: LOG_TARGET, "legacy billing keys before: {:?}", counts);
		Ok((active, counts).encode())
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(state: Vec<u8>) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
		use polkadot_sdk::frame_support::ensure;

		let (active, _counts): (bool, Vec<u32>) =
			Decode::decode(&mut &state[..]).map_err(|_| "pre_upgrade state does not decode")?;
		if !active {
			return Ok(());
		}
		for item in LEGACY_ITEMS {
			ensure!(keys_under(&legacy_prefix(item)) == 0, "a legacy billing item still has keys");
		}
		ensure!(P::on_chain_storage_version() == TO_VERSION, "DdcPayouts storage version is not 8");
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use polkadot_sdk::sp_io::TestExternalities;

	use super::*;

	const ENTRIES_PER_MAP: u8 = 3;
	// Written out independently of LEGACY_ITEMS, so a name dropped from the code is caught.
	const EXPECTED_REMOVED: [&[u8]; 4] =
		[b"ActiveBillingReports", b"AuthorisedCaller", b"DebtorCustomers", b"OwingProviders"];
	const OTHER_ITEM: &[u8] = b"PayoutReceipts";

	// The prefix the chain stores the items under, written out independently of the code under test.
	fn expected_prefix(item: &[u8]) -> [u8; 32] {
		storage_prefix(b"DdcPayouts", item)
	}

	fn map_key(item: &[u8], i: u8) -> Vec<u8> {
		let mut k = expected_prefix(item).to_vec();
		k.extend_from_slice(&[i; 40]);
		k
	}

	fn other_key() -> Vec<u8> {
		let mut k = expected_prefix(OTHER_ITEM).to_vec();
		k.extend_from_slice(&[7; 40]);
		k
	}

	fn other_pallet_key() -> Vec<u8> {
		let mut k = storage_prefix(b"DdcCustomers", b"DebtorCustomers").to_vec();
		k.extend_from_slice(&[9; 40]);
		k
	}

	/// The legacy state as Mainnet's DdcPayouts stores it: no storage version, legacy items present.
	fn legacy_state() -> TestExternalities {
		let mut ext = TestExternalities::new_empty();
		ext.execute_with(|| {
			for item in EXPECTED_REMOVED {
				if item == &b"AuthorisedCaller"[..] {
					unhashed::put_raw(&expected_prefix(item), &[1; 32]);
				} else {
					for i in 0..ENTRIES_PER_MAP {
						unhashed::put_raw(&map_key(item, i), &[i; 64]);
					}
				}
			}
			unhashed::put_raw(&other_key(), b"keep");
			unhashed::put_raw(&other_pallet_key(), b"keep");
		});
		ext
	}

	fn root() -> Vec<u8> {
		polkadot_sdk::sp_io::storage::root(Default::default())
	}

	#[test]
	fn the_four_legacy_items_are_removed_and_the_version_becomes_eight() {
		legacy_state().execute_with(|| {
			assert_eq!(
				keys_under(&expected_prefix(b"ActiveBillingReports")),
				ENTRIES_PER_MAP as u32
			);
			assert_eq!(keys_under(&expected_prefix(b"AuthorisedCaller")), 1);

			PruneLegacyBilling::<DdcPayouts>::on_runtime_upgrade();

			for item in EXPECTED_REMOVED {
				assert_eq!(
					keys_under(&expected_prefix(item)),
					0,
					"{}",
					String::from_utf8_lossy(item)
				);
			}
			assert_eq!(DdcPayouts::on_chain_storage_version(), StorageVersion::new(8));
		});
	}

	#[test]
	fn other_ddc_payouts_items_and_other_pallets_are_kept() {
		legacy_state().execute_with(|| {
			PruneLegacyBilling::<DdcPayouts>::on_runtime_upgrade();
			assert_eq!(unhashed::get_raw(&other_key()), Some(b"keep".to_vec()));
			assert_eq!(unhashed::get_raw(&other_pallet_key()), Some(b"keep".to_vec()));
		});
	}

	#[test]
	fn a_second_run_changes_nothing() {
		legacy_state().execute_with(|| {
			PruneLegacyBilling::<DdcPayouts>::on_runtime_upgrade();
			let after_first = root();
			PruneLegacyBilling::<DdcPayouts>::on_runtime_upgrade();
			assert_eq!(root(), after_first);
		});
	}

	#[test]
	fn it_does_nothing_from_other_on_chain_versions() {
		for version in [1u16, 5, 7, 8] {
			legacy_state().execute_with(|| {
				StorageVersion::new(version).put::<DdcPayouts>();
				let before = root();
				PruneLegacyBilling::<DdcPayouts>::on_runtime_upgrade();
				assert_eq!(root(), before, "version {version}");
			});
		}
	}

	#[cfg(feature = "try-runtime")]
	#[test]
	fn the_try_runtime_checks_pass_on_the_first_and_second_run() {
		legacy_state().execute_with(|| {
			for _ in 0..2 {
				let state = PruneLegacyBilling::<DdcPayouts>::pre_upgrade().unwrap();
				PruneLegacyBilling::<DdcPayouts>::on_runtime_upgrade();
				PruneLegacyBilling::<DdcPayouts>::post_upgrade(state).unwrap();
			}
		});
	}
}
