//! Adds the `ddc_verification` key to every validator's session keys: four-field
//! `OldSessionKeys` become five-field `SessionKeys`.
//!
//! It translates entry by entry: a `NextKeys` entry is translated when its encoded value is four
//! keys long and left as it is when it already holds five, and `QueuedKeys` is translated only when
//! all of it is in the four-key layout. So it is safe on any mix of the two layouts, and a second
//! run changes nothing.

use codec::{Compact, Decode};
use polkadot_sdk::frame_support::storage::unhashed;
use polkadot_sdk::frame_support::traits::{Get, OnRuntimeUpgrade};
use polkadot_sdk::pallet_session::QueuedKeys;
#[cfg(any(feature = "try-runtime", test))]
use polkadot_sdk::sp_core::crypto::ByteArray;
use polkadot_sdk::sp_std::marker::PhantomData;

use super::*;

const LOG_TARGET: &str = "runtime::session-keys";

const PUBLIC_KEY_LEN: usize = 32;
const VALIDATOR_ID_LEN: usize = 32;
const OLD_SESSION_KEY_COUNT: usize = 4;
const OLD_QUEUED_ENTRY_LEN: usize = VALIDATOR_ID_LEN + OLD_SESSION_KEY_COUNT * PUBLIC_KEY_LEN;
const DUMMY_KEY_PREFIX: &[u8; 4] = b"cer!";

/// `(stash, ddc_verification public key)` for the stashes whose operators hold the matching
/// secret in their keystore before the upgrade. Every other stash gets the dummy key
/// `cer!` ‖ stash[4..32].
pub const DDC_VERIFICATION_KEY_MAP: &[([u8; 32], [u8; 32])] = &[];

const _: () = assert!(key_map_is_valid(DDC_VERIFICATION_KEY_MAP));

/// No stash appears twice and no public key is given to two stashes.
pub const fn key_map_is_valid(map: &[([u8; 32], [u8; 32])]) -> bool {
	let mut i = 0;
	while i < map.len() {
		let mut j = i + 1;
		while j < map.len() {
			if bytes_eq(&map[i].0, &map[j].0) || bytes_eq(&map[i].1, &map[j].1) {
				return false;
			}
			j += 1;
		}
		i += 1;
	}
	true
}

const fn bytes_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
	let mut k = 0;
	while k < 32 {
		if a[k] != b[k] {
			return false;
		}
		k += 1;
	}
	true
}

pub struct DdcVerificationKeyMap;
impl Get<&'static [([u8; 32], [u8; 32])]> for DdcVerificationKeyMap {
	fn get() -> &'static [([u8; 32], [u8; 32])] {
		DDC_VERIFICATION_KEY_MAP
	}
}

pub fn dummy_ddc_verification_key(stash: &AccountId) -> [u8; 32] {
	let mut key = [0u8; 32];
	key.copy_from_slice(stash.as_ref());
	key[0..DUMMY_KEY_PREFIX.len()].copy_from_slice(DUMMY_KEY_PREFIX);
	key
}

pub fn ddc_verification_key(map: &[([u8; 32], [u8; 32])], stash: &AccountId) -> [u8; 32] {
	let raw: &[u8] = stash.as_ref();
	map.iter()
		.find(|(mapped, _)| mapped.as_slice() == raw)
		.map(|(_, key)| *key)
		.unwrap_or_else(|| dummy_ddc_verification_key(stash))
}

pub fn transform_session_keys(
	map: &[([u8; 32], [u8; 32])],
	stash: AccountId,
	old: OldSessionKeys,
) -> SessionKeys {
	let key = ddc_verification_key(map, &stash);
	SessionKeys {
		grandpa: old.grandpa,
		babe: old.babe,
		im_online: old.im_online,
		authority_discovery: old.authority_discovery,
		ddc_verification: polkadot_sdk::sp_core::sr25519::Public::from_raw(key).into(),
	}
}

/// True only if `QueuedKeys` holds at least one entry and every entry is a validator id followed
/// by exactly four 32-byte keys.
pub fn queued_keys_have_old_layout() -> bool {
	let Some(raw) = unhashed::get_raw(&QueuedKeys::<Runtime>::hashed_key()) else {
		return false;
	};
	let mut input = &raw[..];
	let Ok(Compact(count)) = Compact::<u32>::decode(&mut input) else {
		return false;
	};
	count > 0 && input.len() == count as usize * OLD_QUEUED_ENTRY_LEN
}

pub struct UpgradeSessionKeys<M>(PhantomData<M>);

/// The `NextKeys` entries whose encoded value is exactly four keys, decoded.
fn four_key_next_keys() -> (u64, Vec<(AccountId, OldSessionKeys)>) {
	let mut reads = 0u64;
	let mut found = Vec::new();
	for stash in polkadot_sdk::pallet_session::NextKeys::<Runtime>::iter_keys() {
		reads += 1;
		let Some(raw) = unhashed::get_raw(
			&polkadot_sdk::pallet_session::NextKeys::<Runtime>::hashed_key_for(&stash),
		) else {
			continue;
		};
		if raw.len() != OLD_SESSION_KEY_COUNT * PUBLIC_KEY_LEN {
			continue;
		}
		if let Ok(old) = OldSessionKeys::decode(&mut &raw[..]) {
			found.push((stash, old));
		}
	}
	(reads, found)
}

impl<M: Get<&'static [([u8; 32], [u8; 32])]>> OnRuntimeUpgrade for UpgradeSessionKeys<M> {
	fn on_runtime_upgrade() -> Weight {
		use polkadot_sdk::pallet_session::{KeyOwner, NextKeys};

		let map = M::get();
		let (mut reads, pending) = four_key_next_keys();
		let mut writes: u64 = 0;
		let translated = pending.len();
		for (stash, old) in pending {
			let key = ddc_verification_key(map, &stash);
			NextKeys::<Runtime>::insert(&stash, transform_session_keys(map, stash.clone(), old));
			KeyOwner::<Runtime>::insert(
				(ddc_primitives::DAC_VERIFICATION_KEY_TYPE, key.to_vec()),
				stash,
			);
			writes += 2;
		}

		reads += 1;
		if queued_keys_have_old_layout() {
			if let Some(raw) = unhashed::get_raw(&QueuedKeys::<Runtime>::hashed_key()) {
				if let Ok(old) = Vec::<(AccountId, OldSessionKeys)>::decode(&mut &raw[..]) {
					let new: Vec<(AccountId, SessionKeys)> = old
						.into_iter()
						.map(|(stash, keys)| {
							(stash.clone(), transform_session_keys(map, stash, keys))
						})
						.collect();
					QueuedKeys::<Runtime>::put(new);
					writes += 1;
				}
			}
		}

		if writes == 0 {
			log::info!(
				target: LOG_TARGET,
				"no session keys in the four-key layout; session keys left unchanged"
			);
		} else {
			log::info!(
				target: LOG_TARGET,
				"session keys upgraded to five keys: {} NextKeys entries, QueuedKeys {}",
				translated,
				if writes > 2 * translated as u64 { "translated" } else { "unchanged" }
			);
		}
		<Runtime as frame_system::Config>::DbWeight::get().reads_writes(reads, writes)
	}

	#[cfg(feature = "try-runtime")]
	fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::DispatchError> {
		use polkadot_sdk::pallet_session::NextKeys;
		let before: Vec<(AccountId, Vec<u8>)> = NextKeys::<Runtime>::iter_keys()
			.map(|stash| {
				let raw = unhashed::get_raw(&NextKeys::<Runtime>::hashed_key_for(&stash))
					.ok_or("a NextKeys entry has no value")?;
				Ok((stash, raw))
			})
			.collect::<Result<_, &'static str>>()?;
		Ok(before.encode())
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(state: Vec<u8>) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
		use polkadot_sdk::frame_support::ensure;
		use polkadot_sdk::pallet_session::{KeyOwner, NextKeys};

		let before: Vec<(AccountId, Vec<u8>)> =
			Decode::decode(&mut &state[..]).map_err(|_| "pre_upgrade state does not decode")?;
		let map = M::get();

		ensure!(
			NextKeys::<Runtime>::iter_keys().count() == before.len(),
			"NextKeys entry count changed"
		);
		for (stash, raw) in &before {
			let new = NextKeys::<Runtime>::get(stash)
				.ok_or("a NextKeys entry does not decode as five keys")?;
			if raw.len() == OLD_SESSION_KEY_COUNT * PUBLIC_KEY_LEN {
				let old = OldSessionKeys::decode(&mut &raw[..])
					.map_err(|_| "a four-key NextKeys entry does not decode")?;
				ensure!(new.grandpa == old.grandpa, "a grandpa key changed");
				ensure!(new.babe == old.babe, "a babe key changed");
				ensure!(new.im_online == old.im_online, "an im_online key changed");
				ensure!(
					new.authority_discovery == old.authority_discovery,
					"an authority_discovery key changed"
				);
				let expected = ddc_verification_key(map, stash);
				ensure!(
					new.ddc_verification.as_slice() == expected.as_slice(),
					"a ddc_verification key is not the mapped or dummy key"
				);
				ensure!(
					KeyOwner::<Runtime>::get((
						ddc_primitives::DAC_VERIFICATION_KEY_TYPE,
						expected.to_vec()
					)) == Some(stash.clone()),
					"a ddc_verification key is not owned by its stash"
				);
			} else {
				ensure!(
					unhashed::get_raw(&NextKeys::<Runtime>::hashed_key_for(stash)).as_ref()
						== Some(raw),
					"a five-key NextKeys entry changed"
				);
			}
		}

		ensure!(!Session::queued_keys().is_empty(), "QueuedKeys does not decode as five keys");
		ensure!(
			four_key_next_keys().1.is_empty() && !queued_keys_have_old_layout(),
			"a second run would not be a no-op"
		);
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use polkadot_sdk::frame_support::traits::OnRuntimeUpgrade;
	use polkadot_sdk::pallet_session::{KeyOwner, NextKeys};
	use polkadot_sdk::sp_core::crypto::KeyTypeId;
	use polkadot_sdk::sp_io::TestExternalities;
	use polkadot_sdk::sp_runtime::RuntimeAppPublic;

	use super::*;

	const STASH_COUNT: u8 = 3;
	const MAPPED_KEY: [u8; 32] = [0xAB; 32];

	struct OneMappedStash;
	impl Get<&'static [([u8; 32], [u8; 32])]> for OneMappedStash {
		fn get() -> &'static [([u8; 32], [u8; 32])] {
			&[([1u8; 32], MAPPED_KEY)]
		}
	}

	fn stash(i: u8) -> AccountId {
		AccountId::from([i; 32])
	}

	fn old_keys(i: u8) -> OldSessionKeys {
		OldSessionKeys {
			grandpa: polkadot_sdk::sp_core::ed25519::Public::from_raw([i.wrapping_add(10); 32])
				.into(),
			babe: polkadot_sdk::sp_core::sr25519::Public::from_raw([i.wrapping_add(20); 32]).into(),
			im_online: polkadot_sdk::sp_core::sr25519::Public::from_raw([i.wrapping_add(30); 32])
				.into(),
			authority_discovery: polkadot_sdk::sp_core::sr25519::Public::from_raw(
				[i.wrapping_add(40); 32],
			)
			.into(),
		}
	}

	fn old_key_ids() -> [KeyTypeId; 4] {
		[
			<GrandpaId as RuntimeAppPublic>::ID,
			<polkadot_sdk::sp_consensus_babe::AuthorityId as RuntimeAppPublic>::ID,
			<ImOnlineId as RuntimeAppPublic>::ID,
			<AuthorityDiscoveryId as RuntimeAppPublic>::ID,
		]
	}

	/// Stores four-key session state for stashes 1..=STASH_COUNT the way the Mainnet runtime does.
	fn four_key_state() -> TestExternalities {
		let mut ext = TestExternalities::new_empty();
		ext.execute_with(|| {
			let mut queued = Vec::new();
			for i in 1..=STASH_COUNT {
				let keys = old_keys(i);
				unhashed::put_raw(&NextKeys::<Runtime>::hashed_key_for(stash(i)), &keys.encode());
				for id in old_key_ids() {
					KeyOwner::<Runtime>::insert((id, keys.get_raw(id).to_vec()), stash(i));
				}
				queued.push((stash(i), keys));
			}
			unhashed::put_raw(&QueuedKeys::<Runtime>::hashed_key(), &queued.encode());
		});
		ext
	}

	#[test]
	fn upgrade_adds_a_fifth_key_and_keeps_the_four_existing_keys() {
		four_key_state().execute_with(|| {
			UpgradeSessionKeys::<OneMappedStash>::on_runtime_upgrade();

			for i in 1..=STASH_COUNT {
				let new = NextKeys::<Runtime>::get(stash(i)).expect("five keys decode");
				let old = old_keys(i);
				assert_eq!(new.grandpa, old.grandpa);
				assert_eq!(new.babe, old.babe);
				assert_eq!(new.im_online, old.im_online);
				assert_eq!(new.authority_discovery, old.authority_discovery);
				for id in old_key_ids() {
					assert_eq!(
						KeyOwner::<Runtime>::get((id, old.get_raw(id).to_vec())),
						Some(stash(i))
					);
				}
			}
			assert_eq!(Session::queued_keys().len(), STASH_COUNT as usize);
		});
	}

	#[test]
	fn mapped_stash_gets_its_key_and_others_get_the_dummy() {
		four_key_state().execute_with(|| {
			UpgradeSessionKeys::<OneMappedStash>::on_runtime_upgrade();

			let mapped = NextKeys::<Runtime>::get(stash(1)).expect("five keys decode");
			assert_eq!(mapped.ddc_verification.as_slice(), MAPPED_KEY.as_slice());

			for i in 2..=STASH_COUNT {
				let keys = NextKeys::<Runtime>::get(stash(i)).expect("five keys decode");
				let dummy = ByteArray::as_slice(&keys.ddc_verification).to_vec();
				assert_eq!(&dummy[0..4], DUMMY_KEY_PREFIX);
				assert_eq!(&dummy[4..], &[i; 28]);
			}

			for (s, keys) in Session::queued_keys() {
				assert_eq!(
					keys.ddc_verification.as_slice(),
					ddc_verification_key(OneMappedStash::get(), &s).as_slice()
				);
			}
		});
	}

	#[test]
	fn every_ddc_verification_key_has_exactly_its_stash_as_owner() {
		four_key_state().execute_with(|| {
			UpgradeSessionKeys::<OneMappedStash>::on_runtime_upgrade();

			let owned: Vec<_> = KeyOwner::<Runtime>::iter()
				.filter(|((id, _), _)| *id == ddc_primitives::DAC_VERIFICATION_KEY_TYPE)
				.collect();
			assert_eq!(owned.len(), STASH_COUNT as usize);
			for i in 1..=STASH_COUNT {
				let key = ddc_verification_key(OneMappedStash::get(), &stash(i));
				assert_eq!(
					KeyOwner::<Runtime>::get((
						ddc_primitives::DAC_VERIFICATION_KEY_TYPE,
						key.to_vec()
					)),
					Some(stash(i))
				);
			}
		});
	}

	#[test]
	fn a_second_run_changes_nothing() {
		let mut ext = four_key_state();
		ext.execute_with(|| {
			UpgradeSessionKeys::<OneMappedStash>::on_runtime_upgrade();
		});
		let root_after_first =
			ext.execute_with(|| polkadot_sdk::sp_io::storage::root(Default::default()));
		ext.execute_with(|| {
			UpgradeSessionKeys::<OneMappedStash>::on_runtime_upgrade();
		});
		let root_after_second =
			ext.execute_with(|| polkadot_sdk::sp_io::storage::root(Default::default()));
		assert_eq!(root_after_first, root_after_second);
	}

	#[test]
	fn the_upgrade_leaves_five_key_storage_unchanged() {
		let mut ext = TestExternalities::new_empty();
		ext.execute_with(|| {
			let five = transform_session_keys(&[], stash(1), old_keys(1));
			unhashed::put_raw(&NextKeys::<Runtime>::hashed_key_for(stash(1)), &five.encode());
			unhashed::put_raw(
				&QueuedKeys::<Runtime>::hashed_key(),
				&vec![(stash(1), five)].encode(),
			);
		});
		let root_before =
			ext.execute_with(|| polkadot_sdk::sp_io::storage::root(Default::default()));
		ext.execute_with(|| {
			assert!(!queued_keys_have_old_layout());
			UpgradeSessionKeys::<OneMappedStash>::on_runtime_upgrade();
		});
		let root_after =
			ext.execute_with(|| polkadot_sdk::sp_io::storage::root(Default::default()));
		assert_eq!(root_before, root_after);
	}

	#[test]
	fn the_guard_refuses_empty_queued_keys() {
		TestExternalities::new_empty().execute_with(|| {
			assert!(!queued_keys_have_old_layout());
			unhashed::put_raw(
				&QueuedKeys::<Runtime>::hashed_key(),
				&Vec::<(AccountId, OldSessionKeys)>::new().encode(),
			);
			assert!(!queued_keys_have_old_layout());
		});
	}

	#[test]
	fn four_key_next_keys_do_not_decode_as_session_keys_without_the_upgrade() {
		four_key_state().execute_with(|| {
			assert_eq!(NextKeys::<Runtime>::get(stash(1)), None);
			assert!(Session::queued_keys().is_empty());
		});
	}

	#[test]
	fn the_key_map_check_rejects_a_key_given_to_two_stashes() {
		assert!(key_map_is_valid(&[([1; 32], [9; 32]), ([2; 32], [8; 32])]));
		assert!(!key_map_is_valid(&[([1; 32], [9; 32]), ([2; 32], [9; 32])]));
		assert!(!key_map_is_valid(&[([1; 32], [9; 32]), ([1; 32], [8; 32])]));
		assert!(key_map_is_valid(DDC_VERIFICATION_KEY_MAP));
	}

	fn storage_root(ext: &mut TestExternalities) -> Vec<u8> {
		ext.execute_with(|| polkadot_sdk::sp_io::storage::root(Default::default()))
	}

	const REAL_KEY: [u8; 32] = [0xCD; 32];

	/// Stash 1 already set five keys with a real ddc_verification key, stashes 2..=STASH_COUNT
	/// still hold four, and QueuedKeys holds five-key entries.
	fn mixed_state() -> TestExternalities {
		let mut ext = four_key_state();
		ext.execute_with(|| {
			let mut five = transform_session_keys(&[], stash(1), old_keys(1));
			five.ddc_verification =
				polkadot_sdk::sp_core::sr25519::Public::from_raw(REAL_KEY).into();
			unhashed::put_raw(&NextKeys::<Runtime>::hashed_key_for(stash(1)), &five.encode());
			let queued: Vec<_> = (1..=STASH_COUNT)
				.map(|i| (stash(i), transform_session_keys(&[], stash(i), old_keys(i))))
				.collect();
			unhashed::put_raw(&QueuedKeys::<Runtime>::hashed_key(), &queued.encode());
		});
		ext
	}

	#[test]
	fn the_upgrade_translates_four_key_entries_and_keeps_five_key_entries() {
		mixed_state().execute_with(|| {
			assert!(!queued_keys_have_old_layout());
			UpgradeSessionKeys::<OneMappedStash>::on_runtime_upgrade();

			let kept = NextKeys::<Runtime>::get(stash(1)).expect("five keys decode");
			assert_eq!(kept.ddc_verification.as_slice(), REAL_KEY.as_slice());
			for i in 2..=STASH_COUNT {
				let keys = NextKeys::<Runtime>::get(stash(i)).expect("five keys decode");
				let expected = ddc_verification_key(OneMappedStash::get(), &stash(i));
				assert_eq!(keys.ddc_verification.as_slice(), expected.as_slice());
				assert_eq!(keys.grandpa, old_keys(i).grandpa);
				assert_eq!(
					KeyOwner::<Runtime>::get((
						ddc_primitives::DAC_VERIFICATION_KEY_TYPE,
						expected.to_vec()
					)),
					Some(stash(i))
				);
			}
			assert_eq!(Session::queued_keys().len(), STASH_COUNT as usize);
		});
	}

	#[test]
	fn a_four_key_next_keys_entry_beside_four_key_queued_keys_is_translated() {
		let mut ext = four_key_state();
		ext.execute_with(|| {
			let five = transform_session_keys(&[], stash(2), old_keys(2));
			unhashed::put_raw(&NextKeys::<Runtime>::hashed_key_for(stash(2)), &five.encode());
			UpgradeSessionKeys::<OneMappedStash>::on_runtime_upgrade();
			for i in 1..=STASH_COUNT {
				assert!(NextKeys::<Runtime>::get(stash(i)).is_some());
			}
			assert_eq!(Session::queued_keys().len(), STASH_COUNT as usize);
		});
	}

	#[test]
	fn a_second_run_on_mixed_state_changes_nothing() {
		let mut ext = mixed_state();
		ext.execute_with(|| {
			UpgradeSessionKeys::<OneMappedStash>::on_runtime_upgrade();
		});
		let first = storage_root(&mut ext);
		ext.execute_with(|| {
			UpgradeSessionKeys::<OneMappedStash>::on_runtime_upgrade();
		});
		assert_eq!(first, storage_root(&mut ext));
	}
}
