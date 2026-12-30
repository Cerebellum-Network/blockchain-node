#![allow(clippy::unnecessary_unwrap)]
#![allow(clippy::collapsible_else_if)]

use hex_literal::hex;
use log::{info, warn};
use polkadot_sdk::frame_support::{storage_alias, traits::OnRuntimeUpgrade};

use super::*;

const LOG_TARGET: &str = "ddc-customers";
pub const PALLET_MIGRATIONS_ID: &[u8; 20] = b"pallet-ddc-customers";

pub mod v0 {
	use polkadot_sdk::frame_support::pallet_prelude::*;

	use super::*;

	#[derive(PartialEq, Eq, Clone, Encode, Decode, RuntimeDebug, TypeInfo)]
	pub struct Bucket<AccountId> {
		pub bucket_id: BucketId,
		pub owner_id: AccountId,
		pub cluster_id: ClusterId,
		pub is_public: bool,
	}

	#[storage_alias]
	pub type BucketsCount<T: Config> = StorageValue<crate::Pallet<T>, BucketId, ValueQuery>;

	#[storage_alias]
	pub type Buckets<T: Config> = StorageMap<
		crate::Pallet<T>,
		Twox64Concat,
		BucketId,
		Bucket<<T as polkadot_sdk::frame_system::Config>::AccountId>,
		OptionQuery,
	>;
}

pub mod v1 {
	use polkadot_sdk::frame_support::pallet_prelude::*;

	use super::*;

	#[storage_alias]
	pub type BucketsCount<T: Config> = StorageValue<crate::Pallet<T>, BucketId, ValueQuery>;

	#[storage_alias]
	pub type Buckets<T: Config> = StorageMap<
		crate::Pallet<T>,
		Twox64Concat,
		BucketId,
		Bucket<<T as polkadot_sdk::frame_system::Config>::AccountId>,
		OptionQuery,
	>;

	#[derive(PartialEq, Eq, Clone, Encode, Decode, RuntimeDebug, TypeInfo)]
	pub struct Bucket<AccountId> {
		pub bucket_id: BucketId,
		pub owner_id: AccountId,
		pub cluster_id: ClusterId,
		pub is_public: bool,
		pub is_removed: bool, // new field
	}

	// Migrate to removable buckets
	pub fn migrate_to_v1<T: Config>() -> Weight {
		let on_chain_version = Pallet::<T>::on_chain_storage_version();
		let current_version = Pallet::<T>::in_code_storage_version();

		info!(
			target: LOG_TARGET,
			"Running v1 migration with current storage version {:?} / onchain {:?}",
			current_version,
			on_chain_version
		);

		if on_chain_version == 0 && current_version >= 1 {
			let count = v0::BucketsCount::<T>::get();
			info!(
				target: LOG_TARGET,
				" >>> Updating DDC Customers storage. Migrating {} buckets...", count
			);

			v1::Buckets::<T>::translate::<v0::Bucket<T::AccountId>, _>(
				|bucket_id: BucketId, bucket: v0::Bucket<T::AccountId>| {
					info!(target: LOG_TARGET, "     Migrating bucket for bucket ID {:?}...", bucket_id);

					Some(v1::Bucket {
						bucket_id: bucket.bucket_id,
						owner_id: bucket.owner_id,
						cluster_id: bucket.cluster_id,
						is_public: bucket.is_public,
						is_removed: false,
					})
				},
			);

			// Update storage version.
			StorageVersion::new(1).put::<Pallet<T>>();
			let count = v0::BucketsCount::<T>::get();
			info!(
				target: LOG_TARGET,
				" <<< DDC Customers storage updated! Migrated {} buckets ✅", count
			);

			T::DbWeight::get().reads_writes(count + 2, count + 1)
		} else {
			info!(target: LOG_TARGET, " >>> Unused migration!");
			T::DbWeight::get().reads(1)
		}
	}

	pub struct MigrateToV1<T>(polkadot_sdk::sp_std::marker::PhantomData<T>);
	impl<T: Config> OnRuntimeUpgrade for MigrateToV1<T> {
		fn on_runtime_upgrade() -> Weight {
			migrate_to_v1::<T>()
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, DispatchError> {
			let prev_bucket_id = v0::BucketsCount::<T>::get();
			let prev_count = v0::Buckets::<T>::iter().count();

			Ok((prev_bucket_id, prev_count as u64).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(prev_state: Vec<u8>) -> Result<(), DispatchError> {
			let (prev_bucket_id, prev_count): (u64, u64) = Decode::decode(&mut &prev_state[..])
				.expect("pre_upgrade provides a valid state; qed");

			let post_bucket_id = BucketsCount::<T>::get();
			ensure!(
				prev_bucket_id == post_bucket_id,
				"the last bucket ID before and after the migration should be the same"
			);

			let post_count = BucketsCount::<T>::get();
			ensure!(
				prev_count == post_count,
				"the bucket count before and after the migration should be the same"
			);

			let current_version = Pallet::<T>::in_code_storage_version();
			let on_chain_version = Pallet::<T>::on_chain_storage_version();

			polkadot_sdk::frame_support::ensure!(
				current_version == 1,
				"must_upgrade to 1st version"
			);
			ensure!(
				current_version == on_chain_version,
				"after migration, the current_version and on_chain_version should be the same"
			);

			v1::Buckets::<T>::iter().try_for_each(|(_id, bucket)| -> Result<(), &'static str> {
				ensure!(
					!bucket.is_removed,
					"At this point all the bucket should have is_removed set to false"
				);
				Ok(())
			})?;
			Ok(())
		}
	}
}

pub mod v2 {

	use polkadot_sdk::frame_support::pallet_prelude::*;

	use super::*;

	#[derive(
		PartialEq,
		Eq,
		Encode,
		Decode,
		DecodeWithMemTracking,
		Debug,
		TypeInfo,
		Default,
		Clone,
		PartialOrd,
		Ord,
	)]
	pub struct BucketUsage {
		pub transferred_bytes: u64,
		pub stored_bytes: i64,
		pub number_of_puts: u64,
		pub number_of_gets: u64,
	}

	#[derive(PartialEq, Eq, Clone, Encode, Decode, RuntimeDebug, TypeInfo)]
	#[scale_info(skip_type_params(T))]
	pub struct Bucket<AccountId> {
		pub bucket_id: BucketId,
		pub owner_id: AccountId,
		pub cluster_id: ClusterId,
		pub is_public: bool,
		pub is_removed: bool,
		pub total_customers_usage: Option<BucketUsage>, // new field
	}

	#[storage_alias]
	pub type BucketsCount<T: Config> = StorageValue<crate::Pallet<T>, BucketId, ValueQuery>;

	#[storage_alias]
	pub type Buckets<T: Config> = StorageMap<
		crate::Pallet<T>,
		Twox64Concat,
		BucketId,
		Bucket<<T as polkadot_sdk::frame_system::Config>::AccountId>,
		OptionQuery,
	>;

	// New migration to add total_customers_usage field
	pub fn migrate_to_v2<T: Config>() -> Weight {
		let on_chain_version = Pallet::<T>::on_chain_storage_version();
		let current_version = Pallet::<T>::in_code_storage_version();

		info!(
			target: LOG_TARGET,
			"Running v2 migration with current storage version {:?} / onchain {:?}",
			current_version,
			on_chain_version
		);

		if on_chain_version == 1 && current_version >= 2 {
			let count = v1::BucketsCount::<T>::get();
			info!(
				target: LOG_TARGET,
				" >>> Updating DDC Customers storage to v2. Migrating {} buckets...", count
			);

			v2::Buckets::<T>::translate::<v1::Bucket<T::AccountId>, _>(
				|bucket_id: BucketId, bucket: v1::Bucket<T::AccountId>| {
					info!(target: LOG_TARGET, "Migrating bucket for bucket ID {:?}...", bucket_id);

					Some(v2::Bucket {
						bucket_id: bucket.bucket_id,
						owner_id: bucket.owner_id,
						cluster_id: bucket.cluster_id,
						is_public: bucket.is_public,
						is_removed: bucket.is_removed,
						total_customers_usage: None,
					})
				},
			);

			// Update storage version.
			StorageVersion::new(2).put::<Pallet<T>>();
			let count = v2::BucketsCount::<T>::get();
			info!(
				target: LOG_TARGET,
				"<<< DDC Customers storage updated to v2! Migrated {} buckets ✅", count
			);

			T::DbWeight::get().reads_writes(count + 2, count + 1)
		} else {
			info!(target: LOG_TARGET, " >>> Unused migration to v2!");
			T::DbWeight::get().reads(1)
		}
	}

	pub struct MigrateToV2<T>(polkadot_sdk::sp_std::marker::PhantomData<T>);
	impl<T: Config> OnRuntimeUpgrade for MigrateToV2<T> {
		fn on_runtime_upgrade() -> Weight {
			migrate_to_v2::<T>()
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, DispatchError> {
			let prev_bucket_id = v1::BucketsCount::<T>::get();
			let prev_count = v1::Buckets::<T>::iter().count();

			Ok((prev_bucket_id, prev_count as u64).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(prev_state: Vec<u8>) -> Result<(), DispatchError> {
			let (prev_bucket_id, prev_count): (u64, u64) = Decode::decode(&mut &prev_state[..])
				.expect("pre_upgrade provides a valid state; qed");

			let post_bucket_id = v2::BucketsCount::<T>::get();
			ensure!(
				prev_bucket_id == post_bucket_id,
				"the last bucket ID before and after the migration should be the same"
			);

			let post_count = v2::Buckets::<T>::iter().count() as u64;
			ensure!(
				prev_count == post_count,
				"the bucket count before and after the migration should be the same"
			);

			let current_version = Pallet::<T>::in_code_storage_version();
			let on_chain_version = Pallet::<T>::on_chain_storage_version();

			polkadot_sdk::frame_support::ensure!(
				current_version == 2,
				"must_upgrade to 2nd version"
			);
			ensure!(
				current_version == on_chain_version,
				"after migration, the current_version and on_chain_version should be the same"
			);

			v2::Buckets::<T>::iter().try_for_each(|(_id, bucket)| -> Result<(), &'static str> {
				ensure!(
					bucket.total_customers_usage.is_none(),
					"At this point all the bucket should have total_customers_usage set to None"
				);
				Ok(())
			})?;

			Ok(())
		}
	}
}

pub mod v3 {
	use polkadot_sdk::frame_support::pallet_prelude::*;

	use super::*;

	#[storage_alias]
	pub type Buckets<T: Config> = StorageMap<
		crate::Pallet<T>,
		Twox64Concat,
		BucketId,
		Bucket<<T as polkadot_sdk::frame_system::Config>::AccountId>,
		OptionQuery,
	>;

	#[derive(PartialEq, Eq, Clone, Encode, Decode, RuntimeDebug, TypeInfo)]
	#[scale_info(skip_type_params(T))]
	pub struct Bucket<AccountId> {
		pub bucket_id: BucketId,
		pub owner_id: AccountId,
		pub cluster_id: ClusterId,
		pub is_public: bool,
		pub is_removed: bool,
	}

	// New migration to remove total_customers_usage field
	pub fn migrate_to_v3<T: Config>() -> Weight {
		let on_chain_version = Pallet::<T>::on_chain_storage_version();
		let current_version = Pallet::<T>::in_code_storage_version();

		info!(
			target: LOG_TARGET,
			"Running v3 migration with current storage version {:?} / onchain {:?}",
			current_version,
			on_chain_version
		);

		if on_chain_version == 2 && current_version >= 3 {
			let count = BucketsCount::<T>::get();
			info!(
				target: LOG_TARGET,
				" >>> Updating DDC Customers storage to v3. Migrating {} buckets...", count
			);

			v3::Buckets::<T>::translate::<v2::Bucket<T::AccountId>, _>(
				|bucket_id: BucketId, bucket: v2::Bucket<T::AccountId>| {
					info!(target: LOG_TARGET, "Migrating bucket for bucket ID {:?}...", bucket_id);

					Some(v3::Bucket {
						bucket_id: bucket.bucket_id,
						owner_id: bucket.owner_id,
						cluster_id: bucket.cluster_id,
						is_public: bucket.is_public,
						is_removed: bucket.is_removed,
					})
				},
			);

			// Update storage version.
			StorageVersion::new(3).put::<Pallet<T>>();
			let count = BucketsCount::<T>::get();
			info!(
				target: LOG_TARGET,
				" <<< DDC Customers storage updated to v3! Migrated {} buckets ✅", count
			);

			T::DbWeight::get().reads_writes(count + 2, count + 1)
		} else {
			info!(target: LOG_TARGET, " >>> Unused migration to v3!");
			T::DbWeight::get().reads(1)
		}
	}

	pub struct MigrateToV3<T>(polkadot_sdk::sp_std::marker::PhantomData<T>);
	impl<T: Config> OnRuntimeUpgrade for MigrateToV3<T> {
		fn on_runtime_upgrade() -> Weight {
			migrate_to_v3::<T>()
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, DispatchError> {
			let on_chain_version = Pallet::<T>::on_chain_storage_version();
			let current_version = Pallet::<T>::in_code_storage_version();

			info!(
				target: LOG_TARGET,
				"Executing `pre_upgrade` check of v3 migration with current storage version {:?} / onchain {:?}",
				current_version,
				on_chain_version
			);

			let prev_bucket_id = v3::BucketsCount::<T>::get();
			let prev_count = v2::Buckets::<T>::iter().count();

			Ok((prev_bucket_id, prev_count as u64).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(prev_state: Vec<u8>) -> Result<(), DispatchError> {
			let (prev_bucket_id, prev_count): (u64, u64) = Decode::decode(&mut &prev_state[..])
				.expect("pre_upgrade provides a valid state; qed");

			info!(
				target: LOG_TARGET,
				"Executing post check of v3 migration prev_count={:?}, prev_bucket_id={:?} ...", prev_count, prev_bucket_id
			);

			let post_bucket_id = BucketsCount::<T>::get();
			ensure!(
				prev_bucket_id == post_bucket_id,
				"the last bucket ID before and after the v3 migration should be the same"
			);

			let post_count = v3::Buckets::<T>::iter().count() as u64;
			ensure!(
				prev_count == post_count,
				"the bucket count before and after the v3 migration should be the same"
			);

			let current_version = Pallet::<T>::in_code_storage_version();
			let on_chain_version = Pallet::<T>::on_chain_storage_version();

			polkadot_sdk::frame_support::ensure!(current_version == 3, "must_upgrade");

			ensure!(
				current_version == on_chain_version,
				"the current_version and on_chain_version should be the same after the v3 migration"
			);

			Ok(())
		}
	}
}

pub mod v3_mbm {
	use polkadot_sdk::frame_support::{
		migrations::{MigrationId, SteppedMigration, SteppedMigrationError},
		pallet_prelude::*,
		weights::WeightMeter,
	};

	use super::*;

	/// Progressive states of a migration. The migration starts with the first variant and ends with
	/// the last.
	#[derive(Decode, Encode, MaxEncodedLen, Eq, PartialEq, Debug)]
	pub enum MigrationState {
		MigratingBuckets(BucketId),
		Finished,
	}

	pub struct LazyMigrationV2ToV3<T: Config>(PhantomData<T>);

	impl<T: Config> SteppedMigration for LazyMigrationV2ToV3<T> {
		type Cursor = MigrationState;
		type Identifier = MigrationId<20>;

		fn id() -> Self::Identifier {
			MigrationId { pallet_id: *PALLET_MIGRATIONS_ID, version_from: 2, version_to: 3 }
		}

		fn step(
			mut cursor: Option<Self::Cursor>,
			meter: &mut WeightMeter,
		) -> Result<Option<Self::Cursor>, SteppedMigrationError> {
			info!(
				target: LOG_TARGET,
				"Step in v3 migration cursor={:?}", cursor
			);

			if Pallet::<T>::on_chain_storage_version() != Self::id().version_from as u16 {
				return Ok(None);
			}

			// Check that we have enough weight for at least the next step. If we don't, then the
			// migration cannot be complete.
			let required = match &cursor {
				Some(state) => Self::required_weight(state),
				None => <T as pallet::Config>::WeightInfo::migration_v3_buckets_step(),
			};
			if meter.remaining().any_lt(required) {
				return Err(SteppedMigrationError::InsufficientWeight { required });
			}

			loop {
				// Check that we would have enough weight to perform this step in the worst case
				// scenario.
				let required_weight = match &cursor {
					Some(state) => Self::required_weight(state),
					None => <T as pallet::Config>::WeightInfo::migration_v3_buckets_step(),
				};
				if !meter.can_consume(required_weight) {
					break;
				}

				let next = match &cursor {
					None => Self::buckets_step(None),
					Some(MigrationState::MigratingBuckets(maybe_last_bucket)) => {
						Self::buckets_step(Some(maybe_last_bucket))
					},
					Some(MigrationState::Finished) => {
						StorageVersion::new(Self::id().version_to as u16).put::<Pallet<T>>();
						return Ok(None);
					},
				};

				cursor = Some(next);
				meter.consume(required_weight);
			}

			Ok(cursor)
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::TryRuntimeError> {
			info!(
				target: LOG_TARGET,
				"PRE-CHECK Step in v3 migration"
			);

			let on_chain_version = Pallet::<T>::on_chain_storage_version();
			let current_version = Pallet::<T>::in_code_storage_version();

			info!(
				target: LOG_TARGET,
				"Executing `pre_upgrade` check of v3 migration with current storage version {:?} / onchain {:?}",
				current_version,
				on_chain_version
			);

			let prev_bucket_id = BucketsCount::<T>::get();
			let prev_count = v2::Buckets::<T>::iter().count();

			Ok((prev_bucket_id, prev_count as u64).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(prev_state: Vec<u8>) -> Result<(), DispatchError> {
			info!(
				target: LOG_TARGET,
				"POST-CHECK Step in v3 migration"
			);

			let (prev_bucket_id, prev_count): (u64, u64) = Decode::decode(&mut &prev_state[..])
				.expect("pre_upgrade provides a valid state; qed");

			info!(
				target: LOG_TARGET,
				"Executing post check of v3 migration prev_count={:?}, prev_bucket_id={:?} ...", prev_count, prev_bucket_id
			);

			let post_bucket_id = BucketsCount::<T>::get();
			ensure!(
				prev_bucket_id == post_bucket_id,
				"the last bucket ID before and after the v3 migration should be the same"
			);

			let post_count = v3::Buckets::<T>::iter().count() as u64;
			ensure!(
				prev_count == post_count,
				"the bucket count before and after the v3 migration should be the same"
			);

			let current_version = Pallet::<T>::in_code_storage_version();
			let on_chain_version = Pallet::<T>::on_chain_storage_version();

			polkadot_sdk::frame_support::ensure!(
				current_version >= 3,
				"must_upgrade to 3rd version or higher"
			);

			ensure!(
				on_chain_version == 3,
				"the `on_chain_version` version should be the 3rd after the v3 migration"
			);

			Ok(())
		}
	}

	impl<T: Config> LazyMigrationV2ToV3<T> {
		pub(crate) fn buckets_step(maybe_last_key: Option<&BucketId>) -> MigrationState {
			let mut iter = if let Some(last_key) = maybe_last_key {
				v2::Buckets::<T>::iter_from(v2::Buckets::<T>::hashed_key_for(last_key))
			} else {
				v2::Buckets::<T>::iter()
			};
			if let Some((bucket_id, bucket_v2)) = iter.next() {
				let bucket_v3 = v3::Bucket {
					bucket_id: bucket_v2.bucket_id,
					owner_id: bucket_v2.owner_id,
					cluster_id: bucket_v2.cluster_id,
					is_public: bucket_v2.is_public,
					is_removed: bucket_v2.is_removed,
				};
				v3::Buckets::<T>::insert(bucket_id, bucket_v3);
				MigrationState::MigratingBuckets(bucket_id)
			} else {
				MigrationState::Finished
			}
		}

		pub(crate) fn required_weight(step: &MigrationState) -> Weight {
			match step {
				MigrationState::MigratingBuckets(_) => {
					<T as pallet::Config>::WeightInfo::migration_v3_buckets_step()
				},
				MigrationState::Finished => Weight::zero(),
			}
		}
	}

	#[cfg(feature = "runtime-benchmarks")]
	pub(crate) struct BenchmarkingSetupV2ToV3 {
		pub(crate) bucket_id: BucketId,
	}

	#[cfg(feature = "runtime-benchmarks")]
	impl<T: Config> LazyMigrationV2ToV3<T> {
		pub(crate) fn setup_benchmark_env_for_migration() -> BenchmarkingSetupV2ToV3 {
			let bucket_id = 0;
			let owner_id: T::AccountId = polkadot_sdk::frame_benchmarking::account("account", 1, 0);
			let cluster_id = ClusterId::from([0; 20]);

			let bucket = v2::Bucket {
				bucket_id,
				owner_id,
				cluster_id,
				is_public: true,
				is_removed: false,
				total_customers_usage: None,
			};

			v2::Buckets::<T>::insert(bucket_id, &bucket);

			BenchmarkingSetupV2ToV3 { bucket_id }
		}
	}
}

pub mod v4_mbm {
	use polkadot_sdk::frame_support::{
		migrations::{MigrationId, SteppedMigration, SteppedMigrationError},
		pallet_prelude::*,
		weights::WeightMeter,
	};

	const DEVNET_CLUSTER: [u8; 20] = hex!("7f82864e4f097e63d04cc279e4d8d2eb45a42ffa");
	const TESTNET_CLUSTER: [u8; 20] = hex!("825c4b2352850de9986d9d28568db6f0c023a1e3");
	const QANET_CLUSTER: [u8; 20] = hex!("b1242a78440e20f50841ffa399fd9d607a2e93b8");
	const MAINNET_CLUSTER: [u8; 20] = hex!("0059f5ada35eee46802d80750d5ca4a490640511");
	const DEFAULT_CLUSTER: [u8; 20] = hex!("0000000000000000000000000000000000000001");

	use super::*;

	#[storage_alias]
	pub type Ledger<T: Config> = StorageMap<
		crate::Pallet<T>,
		Blake2_128Concat,
		<T as polkadot_sdk::frame_system::Config>::AccountId,
		CustomerLedger<T>,
	>;

	/// Progressive states of a migration. The migration starts with the first variant and ends with
	/// the last.
	#[derive(Decode, Encode, MaxEncodedLen, Eq, PartialEq, Debug)]
	pub enum MigrationState<A> {
		MigratingLedgers(A, ClusterId),
		TransferringBalance(ClusterId),
		Finished,
	}

	pub struct LazyMigrationV3ToV4<T: Config>(PhantomData<T>);
	impl<T: Config> SteppedMigration for LazyMigrationV3ToV4<T> {
		type Cursor = MigrationState<T::AccountId>;
		type Identifier = MigrationId<20>;

		fn id() -> Self::Identifier {
			MigrationId { pallet_id: *PALLET_MIGRATIONS_ID, version_from: 1, version_to: 4 }
			// from 1 to 4 for TESTNET and MAINNET
		}

		fn step(
			mut cursor: Option<Self::Cursor>,
			meter: &mut WeightMeter,
		) -> Result<Option<Self::Cursor>, SteppedMigrationError> {
			info!(
				target: LOG_TARGET,
				"Step in v4 migration cursor={:?}", cursor
			);

			if Pallet::<T>::on_chain_storage_version() != Self::id().version_from as u16 {
				return Ok(None);
			}

			// Check that we have enough weight for at least the next step. If we don't, then the
			// migration cannot be complete.
			let required = match &cursor {
				Some(state) => Self::required_weight(state),
				None => <T as pallet::Config>::WeightInfo::migration_v4_ledgers_step(),
			};
			if meter.remaining().any_lt(required) {
				return Err(SteppedMigrationError::InsufficientWeight { required });
			}

			loop {
				// Check that we would have enough weight to perform this step in the worst case
				// scenario.
				let required_weight = match &cursor {
					Some(state) => Self::required_weight(state),
					None => <T as pallet::Config>::WeightInfo::migration_v4_ledgers_step(),
				};
				if !meter.can_consume(required_weight) {
					break;
				}

				let next = match &cursor {
					None => Self::ledgers_step(None, None),
					Some(MigrationState::MigratingLedgers(maybe_last_ledger, maybe_cluster_id)) => {
						Self::ledgers_step(Some(maybe_last_ledger), Some(maybe_cluster_id))
					},
					Some(MigrationState::TransferringBalance(cluster_id)) => {
						Self::transfer_balance_step(cluster_id)
					},
					Some(MigrationState::Finished) => {
						StorageVersion::new(Self::id().version_to as u16).put::<Pallet<T>>();
						return Ok(None);
					},
				};

				cursor = Some(next);
				meter.consume(required_weight);
			}

			Ok(cursor)
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::TryRuntimeError> {
			info!(
				target: LOG_TARGET,
				"PRE-CHECK Step in v4 migration"
			);

			let on_chain_version = Pallet::<T>::on_chain_storage_version();
			let current_version = Pallet::<T>::in_code_storage_version();

			info!(
				target: LOG_TARGET,
				"Executing `pre_upgrade` check of v4 migration with current storage version {:?} / onchain {:?}",
				current_version,
				on_chain_version
			);

			let prev_count = v4_mbm::Ledger::<T>::iter().count();

			Ok((prev_count as u64).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(prev_state: Vec<u8>) -> Result<(), DispatchError> {
			info!(
				target: LOG_TARGET,
				"POST-CHECK Step in v4 migration"
			);

			let prev_count: u64 = Decode::decode(&mut &prev_state[..])
				.expect("pre_upgrade provides a valid state; qed");

			info!(
				target: LOG_TARGET,
				"Executing post check of v4 migration prev_count={:?} ...", prev_count
			);

			let post_count = v4_mbm::Ledger::<T>::iter().count() as u64;
			ensure!(
				prev_count == post_count,
				"ledger count before and after the v4 migration should be the same"
			);

			let current_version = Pallet::<T>::in_code_storage_version();
			let on_chain_version = Pallet::<T>::on_chain_storage_version();

			polkadot_sdk::frame_support::ensure!(
				current_version >= 4,
				"must_upgrade to 4th version or higher"
			);

			ensure!(
				on_chain_version == 4,
				"the `on_chain_version` version should be the 4th after the v4 migration"
			);

			Ok(())
		}
	}

	impl<T: Config> LazyMigrationV3ToV4<T> {
		pub(crate) fn ledgers_step(
			maybe_last_key: Option<&T::AccountId>,
			maybe_cluster_id: Option<&ClusterId>,
		) -> MigrationState<T::AccountId> {
			let mut iter = if let Some(last_key) = maybe_last_key {
				v4_mbm::Ledger::<T>::iter_from(v4_mbm::Ledger::<T>::hashed_key_for(last_key))
			} else {
				v4_mbm::Ledger::<T>::iter()
			};

			let cluster_id = if maybe_cluster_id.is_some() {
				*maybe_cluster_id.unwrap()
			} else {
				if <T::ClusterProtocol as ClusterQuery<T::AccountId>>::cluster_exists(
					&ClusterId::from(MAINNET_CLUSTER),
				) {
					info!(
						target: LOG_TARGET,
						"Migrating ledgers to MAINNET_CLUSTER"
					);
					ClusterId::from(MAINNET_CLUSTER)
				} else if <T::ClusterProtocol as ClusterQuery<T::AccountId>>::cluster_exists(
					&ClusterId::from(TESTNET_CLUSTER),
				) {
					info!(
						target: LOG_TARGET,
						"Migrating ledgers to TESTNET_CLUSTER"
					);
					ClusterId::from(TESTNET_CLUSTER)
				} else if <T::ClusterProtocol as ClusterQuery<T::AccountId>>::cluster_exists(
					&ClusterId::from(QANET_CLUSTER),
				) {
					info!(
						target: LOG_TARGET,
						"Migrating ledgers to QANET_CLUSTER"
					);
					ClusterId::from(QANET_CLUSTER)
				} else if <T::ClusterProtocol as ClusterQuery<T::AccountId>>::cluster_exists(
					&ClusterId::from(DEVNET_CLUSTER),
				) {
					info!(
						target: LOG_TARGET,
						"Migrating ledgers to DEVNET_CLUSTER"
					);
					ClusterId::from(DEVNET_CLUSTER)
				} else {
					warn!(
						target: LOG_TARGET,
						"Failling back to DEFAULT_CLUSTER"
					);
					ClusterId::from(DEFAULT_CLUSTER)
				}
			};

			if let Some((key, ledger)) = iter.next() {
				ClusterLedger::<T>::insert(cluster_id, key.clone(), ledger);
				MigrationState::MigratingLedgers(key, cluster_id)
			} else {
				MigrationState::TransferringBalance(cluster_id)
			}
		}

		pub(crate) fn transfer_balance_step(
			cluster_id: &ClusterId,
		) -> MigrationState<T::AccountId> {
			let pallet_account_id = crate::Pallet::<T>::pallet_account_id();
			let cluster_vault_id = crate::Pallet::<T>::cluster_vault_id(cluster_id);

			let pallet_balance = <T as pallet::Config>::Currency::free_balance(&pallet_account_id);

			if pallet_balance > <T as pallet::Config>::Currency::minimum_balance() {
				if let Err(e) = <T as pallet::Config>::Currency::transfer(
					&pallet_account_id,
					&cluster_vault_id,
					pallet_balance,
					ExistenceRequirement::AllowDeath,
				) {
					log::error!("❌ Error transferring balance: {:?}. Resolve this issue manually after the migration.", e);
				} else {
					log::info!(
						"✅ Successfully transferred {:?} tokens from pallet {:?} to cluster vault {:?}",
						pallet_balance,
						pallet_account_id,
						cluster_vault_id
					);
				}
			}

			MigrationState::Finished
		}

		pub(crate) fn required_weight(step: &MigrationState<T::AccountId>) -> Weight {
			match step {
				MigrationState::MigratingLedgers(_, _) => {
					<T as pallet::Config>::WeightInfo::migration_v4_ledgers_step()
				},
				MigrationState::TransferringBalance(_) => {
					// This is copied from polkadot_sdk::pallet_balances::WeightInfo::transfer_allow_death()

					// Proof Size summary in bytes:
					//  Measured:  `0`
					//  Estimated: `3593`
					// Minimum execution time: 44_771_000 picoseconds.
					Weight::from_parts(45_635_000, 0)
						.saturating_add(Weight::from_parts(0, 3593))
						.saturating_add(T::DbWeight::get().reads(1))
						.saturating_add(T::DbWeight::get().writes(1))
				},
				MigrationState::Finished => Weight::zero(),
			}
		}
	}

	#[cfg(feature = "runtime-benchmarks")]
	pub(crate) struct BenchmarkingSetupV3ToV4<A> {
		pub(crate) ledger_owner: A,
		pub(crate) cluster_id: ClusterId,
	}

	#[cfg(feature = "runtime-benchmarks")]
	impl<T: Config> LazyMigrationV3ToV4<T> {
		pub(crate) fn setup_benchmark_env_for_migration() -> BenchmarkingSetupV3ToV4<T::AccountId> {
			use ddc_primitives::{ClusterParams, ClusterProtocolParams};
			use polkadot_sdk::sp_runtime::Perquintill;

			let cluster_id = ClusterId::from(DEFAULT_CLUSTER);
			let cluster_owner: T::AccountId =
				polkadot_sdk::frame_benchmarking::account("account", 1, 0);
			let customer_deposit_contract = polkadot_sdk::frame_benchmarking::account::<T::AccountId>(
				"customer_deposit_contract",
				1,
				0,
			);

			// note(yahortsaryk): it's not critical to use upgraded cluster protocol params in the benchmark, because the migration will be performed after the benchmark
			let cluster_protocol_params: ClusterProtocolParams<
				BalanceOf<T>,
				BlockNumberFor<T>,
				T::AccountId,
			> = ClusterProtocolParams {
				treasury_share: Perquintill::default(),
				validators_share: Perquintill::default(),
				cluster_reserve_share: Perquintill::default(),
				storage_bond_size: 100u32.into(),
				storage_chill_delay: 50u32.into(),
				storage_unbonding_delay: 50u32.into(),
				cost_per_mb_stored: 10,
				cost_per_mb_streamed: 10,
				cost_per_put_request: 10,
				cost_per_get_request: 10,
				cost_per_gpu_unit: 0,
				cost_per_cpu_unit: 0,
				cost_per_ram_unit: 0,
				customer_deposit_contract,
				min_monthly_yield: 0,
			};

			let cluster_params = ClusterParams {
				node_provider_auth_contract: None,
				erasure_coding_required: 4,
				erasure_coding_total: 6,
				replication_total: 3,
			};

			let _ = <T as pallet::Config>::ClusterCreator::create_cluster(
				cluster_id,
				cluster_owner.clone(),
				cluster_owner.clone(),
				cluster_params,
				cluster_protocol_params,
			);

			let owner: T::AccountId = polkadot_sdk::frame_benchmarking::account("account", 2, 0);
			let ledger = CustomerLedger::default_from(owner.clone());

			v4_mbm::Ledger::<T>::insert(&owner, &ledger);

			BenchmarkingSetupV3ToV4::<T::AccountId> { ledger_owner: owner, cluster_id }
		}
	}
}

pub mod v5_mbm {

	use codec::{Decode, Encode};
	use ddc_primitives::DOLLARS as CERE;
	use polkadot_sdk::frame_support::traits::Currency;
	use polkadot_sdk::frame_support::{
		migrations::{MigrationId, SteppedMigration, SteppedMigrationError},
		pallet_prelude::*,
		weights::WeightMeter,
	};
	use polkadot_sdk::sp_io::storage;

	const DEVNET_CLUSTER: [u8; 20] = hex!("7f82864e4f097e63d04cc279e4d8d2eb45a42ffa");
	const TESTNET_CLUSTER: [u8; 20] = hex!("825c4b2352850de9986d9d28568db6f0c023a1e3");
	const QANET_CLUSTER: [u8; 20] = hex!("b1242a78440e20f50841ffa399fd9d607a2e93b8");
	const MAINNET_CLUSTER: [u8; 20] = hex!("0059f5ada35eee46802d80750d5ca4a490640511");
	const DEFAULT_CLUSTER: [u8; 20] = hex!("0000000000000000000000000000000000000001");

	use super::*;

	pub type LedgerDoubleMapKey = [u8; 96];
	pub const DEPOSIT_CONTRACT_FEE: u128 = 6 * CERE; // ~ 6 CERE

	/// Progressive states of a migration. The migration starts with the first variant and ends with
	/// the last.
	#[derive(Decode, Encode, MaxEncodedLen, Eq, PartialEq, Debug)]
	pub enum MigrationState {
		MigratingLedgersFromPalletToContract(LedgerDoubleMapKey, ClusterId),
		Finished,
	}

	pub struct LazyMigrationV4ToV5<T: Config>(PhantomData<T>);
	impl<T: Config> SteppedMigration for LazyMigrationV4ToV5<T> {
		type Cursor = MigrationState;
		type Identifier = MigrationId<20>;

		fn id() -> Self::Identifier {
			// For MAINNET, change it as: version_from = 1 version_to = 5
			MigrationId { pallet_id: *PALLET_MIGRATIONS_ID, version_from: 4, version_to: 5 }
		}

		fn step(
			mut cursor: Option<Self::Cursor>,
			meter: &mut WeightMeter,
		) -> Result<Option<Self::Cursor>, SteppedMigrationError> {
			info!(
				target: LOG_TARGET,
				"Step in v5 migration cursor={:?}", cursor
			);

			if Pallet::<T>::on_chain_storage_version() != Self::id().version_from as u16 {
				return Ok(None);
			}

			// Check that we have enough weight for at least the next step. If we don't, then the
			// migration cannot be complete.
			let required = match &cursor {
				Some(state) => Self::required_weight(state),
				None => <T as pallet::Config>::WeightInfo::migration_v5_ledgers_step(),
			};
			if meter.remaining().any_lt(required) {
				return Err(SteppedMigrationError::InsufficientWeight { required });
			}

			loop {
				// Check that we would have enough weight to perform this step in the worst case
				// scenario.
				let required_weight = match &cursor {
					Some(state) => Self::required_weight(state),
					None => <T as pallet::Config>::WeightInfo::migration_v5_ledgers_step(),
				};
				if !meter.can_consume(required_weight) {
					break;
				}

				let next = match &cursor {
					None => Self::ledgers_step(None, None),
					Some(MigrationState::MigratingLedgersFromPalletToContract(
						maybe_last_key,
						maybe_cluster_id,
					)) => Self::ledgers_step(Some(Vec::from(maybe_last_key)), Some(maybe_cluster_id)),
					Some(MigrationState::Finished) => {
						StorageVersion::new(Self::id().version_to as u16).put::<Pallet<T>>();
						return Ok(None);
					},
				};

				cursor = Some(next);
				meter.consume(required_weight);
			}

			Ok(cursor)
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::TryRuntimeError> {
			info!(
				target: LOG_TARGET,
				"PRE-CHECK Step in v5 migration"
			);

			let on_chain_version = Pallet::<T>::on_chain_storage_version();
			let current_version = Pallet::<T>::in_code_storage_version();

			info!(
				target: LOG_TARGET,
				"Executing `pre_upgrade` check of v5 migration with current storage version {:?} / onchain {:?}",
				current_version,
				on_chain_version
			);

			ensure!(
				on_chain_version < 5,
				"the `on_chain_version` version should be the 5th after the v5 migration"
			);

			Ok(vec![])
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(_prev_state: Vec<u8>) -> Result<(), DispatchError> {
			info!(
				target: LOG_TARGET,
				"POST-CHECK Step in v5 migration"
			);

			let current_version = Pallet::<T>::in_code_storage_version();
			let on_chain_version = Pallet::<T>::on_chain_storage_version();

			polkadot_sdk::frame_support::ensure!(
				current_version >= 5,
				"must_upgrade to 5th version or higher"
			);

			ensure!(
				v5_mbm::ClusterLedger::<T>::iter_values().count() == 0,
				"Not all legacy ledgers have been migrated"
			);

			ensure!(
				on_chain_version == 5,
				"the `on_chain_version` version should be the 5th after the v5 migration"
			);

			Ok(())
		}
	}

	#[allow(clippy::type_complexity)]
	fn page_cluster_ledgers<T: Config>(
		k1: ClusterId,
		start_after: Option<Vec<u8>>, // raw cursor; pass `None` to start
		limit: usize,
	) -> (Vec<(Vec<u8>, CustomerLedger<T>)>, Option<Vec<u8>>) {
		let blank = [0; 32];
		let blank_k2 = T::AccountId::decode(&mut &blank[..]).unwrap();

		// Build a real *full* key, then drop the last 32 bytes (H2(k2)).
		let mut full = v5_mbm::ClusterLedger::<T>::hashed_key_for(k1, blank_k2);
		// H2 = Blake2_256 → 32 bytes to trim:
		full.truncate(full.len() - 32);
		let prefix = full; // now = module+storage + H1(k1)

		// Cursor (exclusive). Start right before the first key under this prefix.
		let mut cursor = start_after.unwrap_or_else(|| prefix.clone());

		let mut out = Vec::new();

		loop {
			let Some(next_key) = storage::next_key(&cursor) else {
				break;
			};
			if !next_key.starts_with(&prefix) {
				break; // We've moved past this k1's bucket.
			}

			if let Some(val) = storage::get(&next_key) {
				let val = CustomerLedger::<T>::decode(&mut &val[..])
					.expect("Value must decode during migration");
				out.push((next_key.clone(), val));
				if out.len() >= limit {
					return (out, Some(next_key)); // return raw cursor
				}
			}
			cursor = next_key;
		}

		(out, None)
	}

	impl<T: Config> LazyMigrationV4ToV5<T> {
		pub(crate) fn ledgers_step(
			maybe_last_key: Option<Vec<u8>>,
			maybe_cluster_id: Option<&ClusterId>,
		) -> MigrationState {
			let cluster_id = if maybe_cluster_id.is_some() {
				*maybe_cluster_id.unwrap()
			} else {
				if <T::ClusterProtocol as ClusterQuery<T::AccountId>>::cluster_exists(
					&ClusterId::from(MAINNET_CLUSTER),
				) {
					info!(
						target: LOG_TARGET,
						"Migrating ledgers to MAINNET_CLUSTER"
					);
					ClusterId::from(MAINNET_CLUSTER)
				} else if <T::ClusterProtocol as ClusterQuery<T::AccountId>>::cluster_exists(
					&ClusterId::from(TESTNET_CLUSTER),
				) {
					info!(
						target: LOG_TARGET,
						"Migrating ledgers to TESTNET_CLUSTER"
					);
					ClusterId::from(TESTNET_CLUSTER)
				} else if <T::ClusterProtocol as ClusterQuery<T::AccountId>>::cluster_exists(
					&ClusterId::from(QANET_CLUSTER),
				) {
					info!(
						target: LOG_TARGET,
						"Migrating ledgers to QANET_CLUSTER"
					);
					ClusterId::from(QANET_CLUSTER)
				} else if <T::ClusterProtocol as ClusterQuery<T::AccountId>>::cluster_exists(
					&ClusterId::from(DEVNET_CLUSTER),
				) {
					info!(
						target: LOG_TARGET,
						"Migrating ledgers to DEVNET_CLUSTER"
					);
					ClusterId::from(DEVNET_CLUSTER)
				} else {
					warn!(
						target: LOG_TARGET,
						"Failling back to DEFAULT_CLUSTER"
					);
					ClusterId::from(DEFAULT_CLUSTER)
				}
			};

			let (ledgers, next_cursor) = page_cluster_ledgers::<T>(cluster_id, maybe_last_key, 1);
			for (_, ledger) in ledgers {
				let cluster_vault_id = crate::Pallet::<T>::cluster_vault_id(&cluster_id);

				if let Err(e) = <T as pallet::Config>::Currency::transfer(
					&cluster_vault_id,
					&ledger.owner,
					ledger.total,
					ExistenceRequirement::AllowDeath,
				) {
					let cluster_vault_balance =
						<T as pallet::Config>::Currency::free_balance(&cluster_vault_id);
					log::error!("❌ Error transferring {:?} tokens for customer {:?}: {:?}. Possibly, the cluster vault {:?} is out of balance ({:?}). Resolve this issue manually after finishing multi-block migration.", ledger.total, ledger.owner, e, cluster_vault_id, cluster_vault_balance);
				} else {
					// Delete pallet ledger after transferring tokens back to customer address
					v5_mbm::ClusterLedger::<T>::remove(cluster_id, &ledger.owner);

					log::info!(
						"✅ Successfully transferred {:?} tokens from cluster vault {:?} to customer {:?}",
						ledger.total,
						cluster_vault_id,
						ledger.owner
					);

					let total: u128 = ledger.total.saturated_into::<u128>();
					let deposit_value = total.saturating_sub(DEPOSIT_CONTRACT_FEE); // keeping ledger in contract's storage requires storage fee and call fee, so we keep it from the total amount

					let owner_balance =
						<T as pallet::Config>::Currency::free_balance(&ledger.owner)
							.saturated_into::<u128>();
					if deposit_value
						>= <T as pallet::Config>::Currency::minimum_balance()
							.saturated_into::<u128>()
						&& owner_balance
							>= deposit_value.saturating_add(DEPOSIT_CONTRACT_FEE).saturating_add(
								<T as pallet::Config>::Currency::minimum_balance()
									.saturated_into::<u128>(),
							) {
						log::info!(
							"Migrating {:?} deposited tokens for customer {:?} with balance {:?}",
							deposit_value,
							ledger.owner,
							owner_balance
						);

						if let Ok(contract_address) =
							<T as pallet::Config>::ClusterProtocol::get_customer_deposit_contract(
								&cluster_id,
							) {
							// ledger is removed, funds transferred to owner ledger in contract
							if let Err(e) = <T as pallet::Config>::ContractMigrator::call_contract(
								ledger.owner.clone(),
								contract_address,
								deposit_value.saturated_into::<ContractsBalanceOf<T>>(),
								Weight::from_parts(10_000_000_000, 10_000_000_000),
								None,
								vec![0x2d, 0x1d, 0x87, 0x45], // `deposit` function selector
							) {
								log::error!(
									"❌ Error calling `deposit` function in contract: {:?}. Resolve the issue manually after finishing multi-block migration.",
									e
								);
							}
						} else {
							log::error!(
								"❌ Contract address is not set for the cluster {:?}. Resolve the issue manually after finishing multi-block migration.",
								cluster_id
							);
						}
					} else {
						// ledger is removed, funds transferred to original owner address
						log::warn!("Deposit value is too low to pay the contract storage fee for customer {:?} with {:?} of original total tokens. Skipping the ledger migration.", ledger.owner, ledger.total);
					}
				}
			}

			if let Some(key) = next_cursor {
				let last_key: LedgerDoubleMapKey =
					key.try_into().expect("Vector must be exactly 96 bytes long");
				MigrationState::MigratingLedgersFromPalletToContract(last_key, cluster_id)
			} else {
				MigrationState::Finished
			}
		}

		pub(crate) fn required_weight(step: &MigrationState) -> Weight {
			match step {
				MigrationState::MigratingLedgersFromPalletToContract(_, _) => {
					<T as pallet::Config>::WeightInfo::migration_v5_ledgers_step()
				},
				MigrationState::Finished => Weight::zero(),
			}
		}
	}

	#[cfg(feature = "runtime-benchmarks")]
	#[allow(dead_code)]
	pub(crate) struct BenchmarkingSetupV4ToV5<A> {
		pub(crate) customer_deposit_contract: A,
		pub(crate) customer: A,
		pub(crate) cluster_id: ClusterId,
	}

	#[cfg(feature = "runtime-benchmarks")]
	fn endow_account<T: Config>(account: &T::AccountId, amount: u128) {
		let balance = amount.saturated_into::<BalanceOf<T>>();
		let _ = <T as pallet::Config>::Currency::make_free_balance_be(account, balance);
	}

	#[cfg(feature = "runtime-benchmarks")]
	impl<T: Config> LazyMigrationV4ToV5<T> {
		pub(crate) fn setup_benchmark_env_for_migration() -> BenchmarkingSetupV4ToV5<T::AccountId> {
			use ddc_primitives::{ClusterParams, ClusterProtocolParams, DOLLARS as CERE};
			use polkadot_sdk::sp_runtime::Perquintill;

			polkadot_sdk::frame_system::Pallet::<T>::set_block_number(BlockNumberFor::<T>::from(
				1u32,
			));

			let cluster_id = ClusterId::from(DEFAULT_CLUSTER);
			let cluster_vault_id = crate::Pallet::<T>::cluster_vault_id(&cluster_id);

			let cluster_owner =
				polkadot_sdk::frame_benchmarking::account::<T::AccountId>("account", 1, 0); // 6PrZPs13WDfipuKAqpvx3T5usCC5VG7RYCsVMJXRosnSXV3q / 0x0f34e9208feb46b0e1c36d759ebd0886ac73ba8054147a9618a526f5872b83b1
			endow_account::<T>(&cluster_owner, 1000000 * CERE);

			let contract_code = &include_bytes!("./benchmarking_customer_deposit.wasm")[..];
			let contract_data = vec![
				0x9b, 0xae, 0x9d, 0x5e, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
				0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x0a, 0x00, 0x00, 0x00,
			];
			let salt = vec![0x01];

			let deploy_result = <T as pallet::Config>::ContractMigrator::deploy_contract(
				cluster_owner.clone(),
				ContractsBalanceOf::<T>::zero(),
				Weight::from_parts(10_000_000_000, 10_000_000_000),
				None,
				contract_code.to_vec(),
				contract_data,
				salt,
			);

			assert!(deploy_result.is_ok(), "Failed to deploy customer deposit contract");
			polkadot_sdk::frame_system::Pallet::<T>::events().iter().for_each(|_event| {
				// To learn contract address, look for `Contracts(Event::Instantiated { deployer: 0f34e9208feb46b0e1c36d759ebd0886ac73ba8054147a9618a526f5872b83b1 (5CQeHxWC...), contract: 2174df6b9ad98a8b1412a4a9e0f175ebef3e06141a0fdd6479bedc7e280c6cd1 (5Cpa9zQ4...) }), topics: [] }` event
				// log::info!("emitted event {:?}", _event);
			});

			// contract address is deterministic from: deployer + contract_code + contract_data + salt, so we can rely on hardcoded contract address here
			let contract_address_bytes: [u8; 32] = [
				0x21, 0x74, 0xdf, 0x6b, 0x9a, 0xd9, 0x8a, 0x8b, 0x14, 0x12, 0xa4, 0xa9, 0xe0, 0xf1,
				0x75, 0xeb, 0xef, 0x3e, 0x06, 0x14, 0x1a, 0x0f, 0xdd, 0x64, 0x79, 0xbe, 0xdc, 0x7e,
				0x28, 0x0c, 0x6c, 0xd1,
			];
			let contract_address = T::AccountId::decode(&mut &contract_address_bytes[..]).unwrap();

			// note(yahortsaryk): it's not critical to use upgraded cluster protocol params in the benchmark, because the migration will be performed after the benchmark
			let cluster_protocol_params: ClusterProtocolParams<
				BalanceOf<T>,
				BlockNumberFor<T>,
				T::AccountId,
			> = ClusterProtocolParams {
				treasury_share: Perquintill::default(),
				validators_share: Perquintill::default(),
				cluster_reserve_share: Perquintill::default(),
				storage_bond_size: 100u32.into(),
				storage_chill_delay: 50u32.into(),
				storage_unbonding_delay: 50u32.into(),
				cost_per_mb_stored: 10,
				cost_per_mb_streamed: 10,
				cost_per_put_request: 10,
				cost_per_get_request: 10,
				cost_per_gpu_unit: 0,
				cost_per_cpu_unit: 0,
				cost_per_ram_unit: 0,
				customer_deposit_contract: contract_address.clone(),
				min_monthly_yield: 0,
			};

			let cluster_params = ClusterParams {
				node_provider_auth_contract: None,
				erasure_coding_required: 4,
				erasure_coding_total: 6,
				replication_total: 3,
			};

			let create_cluster_result = <T as pallet::Config>::ClusterCreator::create_cluster(
				cluster_id,
				cluster_owner.clone(),
				cluster_owner.clone(),
				cluster_params,
				cluster_protocol_params,
			);
			assert!(create_cluster_result.is_ok(), "Failed to create cluster");

			let customer =
				polkadot_sdk::frame_benchmarking::account::<T::AccountId>("customer", 1, 0);
			let customer_endowment = 100_u128 * CERE;
			endow_account::<T>(&customer, customer_endowment);

			let customer_deposit = 90_u128 * CERE;
			let deposit_transfer_result = <T as pallet::Config>::Currency::transfer(
				&customer.clone(),
				&cluster_vault_id,
				customer_deposit.saturated_into::<BalanceOf<T>>(),
				ExistenceRequirement::AllowDeath,
			);
			assert!(
				deposit_transfer_result.is_ok(),
				"Failed to transfer customer deposit to vault"
			);

			let ledger = CustomerLedger {
				owner: customer.clone(),
				total: customer_deposit.saturated_into::<BalanceOf<T>>(),
				active: customer_deposit.saturated_into::<BalanceOf<T>>(),
				unlocking: Default::default(),
			};

			v5_mbm::ClusterLedger::<T>::insert(cluster_id, &customer, &ledger);

			BenchmarkingSetupV4ToV5::<T::AccountId> {
				customer_deposit_contract: contract_address,
				customer,
				cluster_id,
			}
		}
	}
}

/// From on-chain version 1 straight to 5 by writing the version only. The legacy `Ledger` entries stay
/// in storage as raw bytes (the customer move reads them later) and `Buckets` keep their layout, which
/// is the same at versions 1 and 5. No balance moves and no multi-block migration runs.
pub mod v1_v5 {
	use polkadot_sdk::frame_support::{pallet_prelude::*, traits::Get, weights::Weight};
	use polkadot_sdk::sp_std::marker::PhantomData;

	use super::*;

	pub fn bump_v1_to_v5<T: Config>() -> Weight {
		let on_chain_version = Pallet::<T>::on_chain_storage_version();
		let current_version = Pallet::<T>::in_code_storage_version();
		info!(
			target: LOG_TARGET,
			"Running v1 -> v5 version bump with current storage version {:?} / onchain {:?}",
			current_version,
			on_chain_version
		);
		if on_chain_version != 1 || current_version != 5 {
			info!(target: LOG_TARGET, " >>> Unused v1 -> v5 version bump!");
			return T::DbWeight::get().reads(1);
		}
		StorageVersion::new(5).put::<Pallet<T>>();
		info!(target: LOG_TARGET, "Storage version set to 5; Ledger and Buckets left as stored");
		T::DbWeight::get().reads_writes(1, 1)
	}

	pub struct BumpV1ToV5<T>(PhantomData<T>);
	impl<T: Config> OnRuntimeUpgrade for BumpV1ToV5<T> {
		fn on_runtime_upgrade() -> Weight {
			bump_v1_to_v5::<T>()
		}
	}

	#[cfg(test)]
	mod test {
		use polkadot_sdk::frame_support::storage::unhashed;

		use super::*;
		use crate::mock::{AccountId, ExtBuilder, Test};

		// The legacy `Ledger` map (the alias name is the storage prefix). Only the key derivation is used:
		// the values are written and read as raw bytes.
		#[storage_alias]
		type Ledger<T: Config> = StorageMap<crate::Pallet<T>, Blake2_128Concat, AccountId, u8>;

		const LEDGER_COUNT: u8 = 5;

		fn ledger_key(i: u8) -> Vec<u8> {
			Ledger::<Test>::hashed_key_for(AccountId::from(1000 + i as u128))
		}

		fn legacy_value(i: u8) -> Vec<u8> {
			vec![i; 40 + i as usize]
		}

		fn store_v1() {
			StorageVersion::new(1).put::<Pallet<Test>>();
			for i in 0..LEDGER_COUNT {
				unhashed::put_raw(&ledger_key(i), &legacy_value(i));
			}
		}

		fn root() -> Vec<u8> {
			polkadot_sdk::sp_io::storage::root(Default::default())
		}

		fn buckets_raw() -> Vec<(BucketId, Vec<u8>)> {
			Buckets::<Test>::iter_keys()
				.map(|id| (id, unhashed::get_raw(&Buckets::<Test>::hashed_key_for(id)).unwrap()))
				.collect()
		}

		#[test]
		fn the_version_becomes_five_and_nothing_else_changes() {
			ExtBuilder.build_and_execute(|| {
				store_v1();
				let buckets = buckets_raw();
				bump_v1_to_v5::<Test>();

				assert_eq!(StorageVersion::get::<Pallet<Test>>(), 5);
				for i in 0..LEDGER_COUNT {
					assert_eq!(unhashed::get_raw(&ledger_key(i)), Some(legacy_value(i)));
				}
				assert_eq!(buckets_raw(), buckets);
			});
		}

		#[test]
		fn only_the_version_key_is_written() {
			ExtBuilder.build_and_execute(|| {
				store_v1();
				bump_v1_to_v5::<Test>();
				let after = root();
				StorageVersion::new(1).put::<Pallet<Test>>();
				store_v1();
				StorageVersion::new(5).put::<Pallet<Test>>();
				assert_eq!(root(), after);
			});
		}

		#[test]
		fn a_second_run_changes_nothing() {
			ExtBuilder.build_and_execute(|| {
				store_v1();
				bump_v1_to_v5::<Test>();
				let after_first = root();
				bump_v1_to_v5::<Test>();
				assert_eq!(root(), after_first);
			});
		}

		#[test]
		fn it_does_nothing_from_other_on_chain_versions() {
			for version in [0u16, 2, 3, 4, 5] {
				ExtBuilder.build_and_execute(|| {
					store_v1();
					StorageVersion::new(version).put::<Pallet<Test>>();
					let before = root();
					bump_v1_to_v5::<Test>();
					assert_eq!(root(), before, "version {version}");
				});
			}
		}
	}
}
