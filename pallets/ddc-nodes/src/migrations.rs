#[cfg(feature = "try-runtime")]
use ddc_primitives::StorageNodePubKey;
use log::info;
#[cfg(feature = "try-runtime")]
use polkadot_sdk::frame_support::ensure;
use polkadot_sdk::frame_support::{parameter_types, BoundedVec};
use polkadot_sdk::frame_support::{
	storage_alias,
	traits::{Get, GetStorageVersion, OnRuntimeUpgrade, StorageVersion},
	weights::Weight,
};
use polkadot_sdk::sp_runtime::Saturating;
use serde::{Deserialize, Serialize};

use super::*;
use crate::{storage_node::MaxHostLen, ClusterId};

parameter_types! {
	pub MaxDomainLen: u8 = 255;
}

// The layout v0 to v2 stored nodes in, frozen here so a later change to the
// pallet's StorageNodeProps or to ddc-primitives cannot change how they decode.
#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
pub enum StorageNodeMode {
	Full = 1,
	Storage = 2,
	Cache = 3,
	Compute = 4,
}

#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
pub struct StorageNodeProps {
	pub host: BoundedVec<u8, MaxHostLen>,
	pub domain: BoundedVec<u8, MaxDomainLen>,
	pub ssl: bool,
	pub http_port: u16,
	pub grpc_port: u16,
	pub p2p_port: u16,
	pub mode: StorageNodeMode,
}

const LOG_TARGET: &str = "ddc-nodes";
pub const PALLET_MIGRATIONS_ID: &[u8; 16] = b"pallet-ddc-nodes";

pub mod v0 {
	use polkadot_sdk::frame_support::pallet_prelude::*;

	use super::*;

	// Define the old storage node structure
	#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
	#[scale_info(skip_type_params(T))]
	pub struct StorageNode<T: polkadot_sdk::frame_system::Config> {
		pub pub_key: StorageNodePubKey,
		pub provider_id: <T as polkadot_sdk::frame_system::Config>::AccountId,
		pub cluster_id: Option<ClusterId>,
		pub props: StorageNodeProps,
	}

	#[storage_alias]
	pub type StorageNodes<T: Config> =
		StorageMap<crate::Pallet<T>, Blake2_128Concat, StorageNodePubKey, StorageNode<T>>;
}

pub mod v1 {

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
		Serialize,
		Deserialize,
		PartialOrd,
		Ord,
	)]
	pub struct NodeUsage {
		pub transferred_bytes: u64,
		pub stored_bytes: i64,
		pub number_of_puts: u64,
		pub number_of_gets: u64,
	}

	use super::*;

	#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
	#[scale_info(skip_type_params(T))]
	pub struct StorageNode<T: polkadot_sdk::frame_system::Config> {
		pub pub_key: StorageNodePubKey,
		pub provider_id: T::AccountId,
		pub cluster_id: Option<ClusterId>,
		pub props: StorageNodeProps,
		pub total_usage: Option<NodeUsage>, // new field
	}

	#[storage_alias]
	pub type StorageNodes<T: Config> =
		StorageMap<crate::Pallet<T>, Blake2_128Concat, StorageNodePubKey, StorageNode<T>>;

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
			let weight = T::DbWeight::get().reads(1);

			let mut translated = 0u64;
			let count = v0::StorageNodes::<T>::iter().count();
			info!(
				target: LOG_TARGET,
				" >>> Updating DDC Storage Nodes. Migrating {} nodes...", count
			);
			v1::StorageNodes::<T>::translate::<v0::StorageNode<T>, _>(
				|_, old: v0::StorageNode<T>| {
					let node_pub_key_ref: &[u8; 32] = old.pub_key.as_ref();
					let node_pub_key_string = hex::encode(node_pub_key_ref);
					info!(target: LOG_TARGET, "     Migrating node for node ID {:?}...", node_pub_key_string);
					translated.saturating_inc();

					Some(StorageNode {
						pub_key: old.pub_key,
						provider_id: old.provider_id,
						cluster_id: old.cluster_id,
						props: old.props,
						total_usage: None, // Default value for the new field
					})
				},
			);

			// Update storage version.
			StorageVersion::new(1).put::<Pallet<T>>();
			let count = v1::StorageNodes::<T>::iter().count();
			info!(
				target: LOG_TARGET,
				"Upgraded {} records, storage to version {:?}",
				count,
				current_version
			);

			weight.saturating_add(T::DbWeight::get().reads_writes(translated + 1, translated + 1))
		} else {
			info!(target: LOG_TARGET, " >>> Unused migration!");
			T::DbWeight::get().reads(1)
		}
	}

	pub struct MigrateToV1<T>(PhantomData<T>);

	impl<T: Config> OnRuntimeUpgrade for MigrateToV1<T> {
		fn on_runtime_upgrade() -> Weight {
			migrate_to_v1::<T>()
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::DispatchError> {
			let prev_count = v0::StorageNodes::<T>::iter().count();

			Ok((prev_count as u64).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(
			prev_state: Vec<u8>,
		) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
			let prev_count: u64 = Decode::decode(&mut &prev_state[..])
				.expect("pre_upgrade provides a valid state; qed");

			let post_count = v1::StorageNodes::<T>::iter().count() as u64;
			ensure!(
				prev_count == post_count,
				"the storage node count before and after the migration should be the same"
			);

			let current_version = Pallet::<T>::in_code_storage_version();
			let on_chain_version = Pallet::<T>::on_chain_storage_version();

			ensure!(current_version == 1, "must_upgrade");
			ensure!(
				current_version == on_chain_version,
				"after migration, the current_version and on_chain_version should be the same"
			);

			// Ensure all nodes have total_usage set to None
			for (_key, node) in v1::StorageNodes::<T>::iter() {
				ensure!(node.total_usage.is_none(), "total_usage should be None");
			}

			Ok(())
		}
	}
}

pub mod v2 {
	use super::*;

	#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
	#[scale_info(skip_type_params(T))]
	pub struct StorageNode<T: polkadot_sdk::frame_system::Config> {
		pub pub_key: StorageNodePubKey,
		pub provider_id: T::AccountId,
		pub cluster_id: Option<ClusterId>,
		pub props: StorageNodeProps,
	}

	#[storage_alias]
	pub type StorageNodes<T: Config> =
		StorageMap<crate::Pallet<T>, Blake2_128Concat, StorageNodePubKey, StorageNode<T>>;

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
			let weight = T::DbWeight::get().reads(1);

			let mut translated = 0u64;
			let count = v1::StorageNodes::<T>::iter().count();
			info!(
				target: LOG_TARGET,
				">>> Updating DDC Storage Nodes. Migrating {} nodes in v2 migration ...", count
			);
			v2::StorageNodes::<T>::translate::<v1::StorageNode<T>, _>(
				|_, old: v1::StorageNode<T>| {
					let node_pub_key_ref: &[u8; 32] = old.pub_key.as_ref();
					let node_pub_key_string = hex::encode(node_pub_key_ref);
					info!(target: LOG_TARGET, "Migrating node for node ID {:?} in v2 migration ...", node_pub_key_string);
					translated.saturating_inc();

					Some(v2::StorageNode {
						pub_key: old.pub_key,
						provider_id: old.provider_id,
						cluster_id: old.cluster_id,
						props: old.props,
					})
				},
			);

			// Update storage version.
			StorageVersion::new(2).put::<Pallet<T>>();
			info!(
				target: LOG_TARGET,
				"Upgraded {} records, storage to version {:?} in v2 migration ...",
				count,
				current_version
			);

			weight.saturating_add(T::DbWeight::get().reads_writes(translated + 1, translated + 1))
		} else {
			info!(target: LOG_TARGET, " >>> Unused v2 migration!");
			T::DbWeight::get().reads(1)
		}
	}

	pub struct MigrateToV2<T>(PhantomData<T>);
	impl<T: Config> OnRuntimeUpgrade for MigrateToV2<T> {
		fn on_runtime_upgrade() -> Weight {
			migrate_to_v2::<T>()
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::DispatchError> {
			let prev_count = v1::StorageNodes::<T>::iter().count();
			Ok((prev_count as u64).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(
			prev_state: Vec<u8>,
		) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
			let prev_count: u64 = Decode::decode(&mut &prev_state[..])
				.expect("pre_upgrade provides a valid state; qed");

			info!(
				target: LOG_TARGET,
				"Executing post check of v2 migration prev_count={:?} ...", prev_count
			);

			let post_count = v2::StorageNodes::<T>::iter().count() as u64;
			ensure!(
				prev_count == post_count,
				"the storage node count before and after the v2 migration should be the same"
			);

			let current_version = Pallet::<T>::in_code_storage_version();
			let on_chain_version = Pallet::<T>::on_chain_storage_version();

			ensure!(current_version == 2, "must_upgrade");
			ensure!(
				current_version == on_chain_version,
				"after migration, the current_version and on_chain_version should be the same in v2 migration"
			);

			Ok(())
		}
	}
}

pub mod v2_mbm {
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
		MigratingNodes(StorageNodePubKey),
		Finished,
	}

	pub struct LazyMigrationV1ToV2<T: Config>(PhantomData<T>);

	impl<T: Config> SteppedMigration for LazyMigrationV1ToV2<T> {
		type Cursor = MigrationState;
		type Identifier = MigrationId<16>;

		fn id() -> Self::Identifier {
			MigrationId { pallet_id: *PALLET_MIGRATIONS_ID, version_from: 1, version_to: 2 }
		}

		fn step(
			mut cursor: Option<Self::Cursor>,
			meter: &mut WeightMeter,
		) -> Result<Option<Self::Cursor>, SteppedMigrationError> {
			info!(
				target: LOG_TARGET,
				"Step in v2 migration cursor={:?}", cursor
			);

			if Pallet::<T>::on_chain_storage_version() != Self::id().version_from as u16 {
				return Ok(None);
			}

			// Check that we have enough weight for at least the next step. If we don't, then the
			// migration cannot be complete.
			let required = match &cursor {
				Some(state) => Self::required_weight(state),
				None => T::WeightInfo::migration_v2_nodes_step(),
			};
			if meter.remaining().any_lt(required) {
				return Err(SteppedMigrationError::InsufficientWeight { required });
			}

			loop {
				// Check that we would have enough weight to perform this step in the worst case
				// scenario.
				let required_weight = match &cursor {
					Some(state) => Self::required_weight(state),
					None => T::WeightInfo::migration_v2_nodes_step(),
				};
				if !meter.can_consume(required_weight) {
					break;
				}

				let next = match &cursor {
					None => Self::nodes_step(None),
					Some(MigrationState::MigratingNodes(maybe_last_node)) => {
						Self::nodes_step(Some(maybe_last_node))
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
				"PRE-CHECK Step in v2 migration"
			);

			let prev_count = v1::StorageNodes::<T>::iter().count();
			Ok((prev_count as u64).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(prev_state: Vec<u8>) -> Result<(), DispatchError> {
			info!(
				target: LOG_TARGET,
				"POST-CHECK Step in v2 migration"
			);

			let prev_count: u64 = Decode::decode(&mut &prev_state[..])
				.expect("pre_upgrade provides a valid state; qed");

			info!(
				target: LOG_TARGET,
				"Executing post check of v2 migration prev_count={:?} ...", prev_count
			);

			let post_count = v2::StorageNodes::<T>::iter().count() as u64;
			ensure!(
				prev_count == post_count,
				"the storage node count before and after the v2 migration should be the same"
			);

			let current_version = Pallet::<T>::in_code_storage_version();
			let on_chain_version = Pallet::<T>::on_chain_storage_version();

			ensure!(current_version == 2, "must_upgrade");
			ensure!(
				current_version == on_chain_version,
				"after migration, the current_version and on_chain_version should be the same in v2 migration"
			);

			Ok(())
		}
	}

	impl<T: Config> LazyMigrationV1ToV2<T> {
		// Migrate one entry from `UsernameAuthorities` to `AuthorityOf`.
		pub(crate) fn nodes_step(maybe_last_key: Option<&StorageNodePubKey>) -> MigrationState {
			let mut iter = if let Some(last_key) = maybe_last_key {
				v1::StorageNodes::<T>::iter_from(v1::StorageNodes::<T>::hashed_key_for(last_key))
			} else {
				v1::StorageNodes::<T>::iter()
			};
			if let Some((node_key, node_v1)) = iter.next() {
				let node_v2 = v2::StorageNode {
					pub_key: node_v1.pub_key,
					provider_id: node_v1.provider_id,
					cluster_id: node_v1.cluster_id,
					props: node_v1.props,
				};
				v2::StorageNodes::<T>::insert(&node_key, node_v2);
				MigrationState::MigratingNodes(node_key)
			} else {
				MigrationState::Finished
			}
		}

		pub(crate) fn required_weight(step: &MigrationState) -> Weight {
			match step {
				MigrationState::MigratingNodes(_) => T::WeightInfo::migration_v2_nodes_step(),
				MigrationState::Finished => Weight::zero(),
			}
		}
	}

	#[cfg(feature = "runtime-benchmarks")]
	pub(crate) struct BenchmarkingSetupV1ToV2 {
		pub(crate) node_key: StorageNodePubKey,
	}

	#[cfg(feature = "runtime-benchmarks")]
	impl<T: Config> LazyMigrationV1ToV2<T> {
		pub(crate) fn setup_benchmark_env_for_migration() -> BenchmarkingSetupV1ToV2 {
			let node_key = StorageNodePubKey::from([0; 32]);

			let provider_id: T::AccountId =
				polkadot_sdk::frame_benchmarking::account("account", 1, 0);
			let cluster_id = ClusterId::from([0; 20]);
			let props = StorageNodeProps {
				mode: StorageNodeMode::Storage,
				host: vec![3u8; 255].try_into().unwrap(),
				domain: vec![4u8; 255].try_into().unwrap(),
				ssl: true,
				http_port: 45000u16,
				grpc_port: 55000u16,
				p2p_port: 65000u16,
			};

			let node = v1::StorageNode {
				pub_key: node_key.clone(),
				provider_id,
				cluster_id: Some(cluster_id),
				props,
				total_usage: None,
			};

			v1::StorageNodes::<T>::insert(&node_key, &node);

			BenchmarkingSetupV1ToV2 { node_key }
		}
	}
}

pub mod v0_v2 {
	use super::*;

	pub fn migrate_from_v0_to_v2<T: Config>() -> Weight {
		let on_chain_version = Pallet::<T>::on_chain_storage_version();
		let current_version = Pallet::<T>::in_code_storage_version();
		let target_version: u16 = 2;

		info!(
			target: LOG_TARGET,
			"Running v0->v2 migration with current storage version {:?} / onchain {:?}",
			current_version,
			on_chain_version
		);

		if on_chain_version == 0 && current_version == target_version {
			StorageVersion::new(target_version).put::<Pallet<T>>();
			info!(
				target: LOG_TARGET,
				"StorageVersion is updated to {:?}",
				target_version
			);

			T::DbWeight::get().reads_writes(1, 1)
		} else {
			info!(target: LOG_TARGET, " >>> Unused v0->v2 migration!");
			T::DbWeight::get().reads(1)
		}
	}

	pub struct MigrateFromV0ToV2<T>(PhantomData<T>);
	impl<T: Config> OnRuntimeUpgrade for MigrateFromV0ToV2<T> {
		fn on_runtime_upgrade() -> Weight {
			migrate_from_v0_to_v2::<T>()
		}
	}
}

pub mod v3 {
	use super::*;
	use crate::storage_node::{StorageNode, StorageNodeProps as LiveStorageNodeProps};

	pub(crate) fn live_mode(mode: StorageNodeMode) -> ddc_primitives::StorageNodeMode {
		match mode {
			StorageNodeMode::Full => ddc_primitives::StorageNodeMode::Full,
			StorageNodeMode::Storage => ddc_primitives::StorageNodeMode::Storage,
			StorageNodeMode::Cache => ddc_primitives::StorageNodeMode::Cache,
			StorageNodeMode::Compute => ddc_primitives::StorageNodeMode::Compute,
		}
	}

	pub fn migrate_to_v3<T: Config>() -> Weight {
		let on_chain_version = Pallet::<T>::on_chain_storage_version();
		let current_version = Pallet::<T>::in_code_storage_version();

		info!(
			target: LOG_TARGET,
			"Running v3 migration with current storage version {:?} / onchain {:?}",
			current_version,
			on_chain_version
		);

		if on_chain_version == 2 && current_version == 3 {
			let mut translated = 0u64;
			let count = v2::StorageNodes::<T>::iter().count();
			info!(
				target: LOG_TARGET,
				">>> Updating DDC Storage Nodes. Migrating {} nodes in v3 migration ...", count
			);
			crate::StorageNodes::<T>::translate::<v2::StorageNode<T>, _>(
				|_, old: v2::StorageNode<T>| {
					translated.saturating_inc();
					Some(StorageNode {
						pub_key: old.pub_key,
						provider_id: old.provider_id,
						cluster_id: old.cluster_id,
						props: LiveStorageNodeProps {
							host: old.props.host,
							http_port: old.props.http_port,
							grpc_port: old.props.grpc_port,
							p2p_port: old.props.p2p_port,
							mode: live_mode(old.props.mode),
						},
					})
				},
			);

			// Update storage version.
			StorageVersion::new(3).put::<Pallet<T>>();
			info!(
				target: LOG_TARGET,
				"Upgraded {} records, storage to version {:?} in v3 migration ...",
				translated,
				current_version
			);

			T::DbWeight::get().reads_writes(translated + 1, translated + 1)
		} else {
			info!(target: LOG_TARGET, " >>> Unused v3 migration!");
			T::DbWeight::get().reads(1)
		}
	}

	pub struct MigrateToV3<T>(PhantomData<T>);
	impl<T: Config> OnRuntimeUpgrade for MigrateToV3<T> {
		fn on_runtime_upgrade() -> Weight {
			migrate_to_v3::<T>()
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::DispatchError> {
			let prev_count = crate::StorageNodes::<T>::iter_keys().count();
			Ok((prev_count as u64).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(
			prev_state: Vec<u8>,
		) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
			let prev_count: u64 = Decode::decode(&mut &prev_state[..])
				.expect("pre_upgrade provides a valid state; qed");

			let post_count = crate::StorageNodes::<T>::iter_keys().count() as u64;
			ensure!(
				prev_count == post_count,
				"the storage node count before and after the v3 migration should be the same"
			);

			let current_version = Pallet::<T>::in_code_storage_version();
			let on_chain_version = Pallet::<T>::on_chain_storage_version();

			ensure!(current_version == 3, "must_upgrade");
			ensure!(
				current_version == on_chain_version,
				"after migration, the current_version and on_chain_version should be the same in v3 migration"
			);

			Ok(())
		}
	}

	#[cfg(test)]
	pub(crate) mod test {
		use super::*;
		use crate::mock::{ExtBuilder, Test};

		#[cfg(feature = "try-runtime")]
		#[test]
		fn the_migration_checks_pass_when_the_migration_runs_twice() {
			let bytes = hex::decode(DEVNET_STORAGE_NODE).unwrap();
			let stored = v2::StorageNode::<Test>::decode(&mut &bytes[..]).unwrap();
			ExtBuilder.build_and_execute(|| {
				StorageVersion::new(2).put::<Pallet<Test>>();
				v2::StorageNodes::<Test>::insert(stored.pub_key.clone(), stored);

				for _ in 0..2 {
					let state = MigrateToV3::<Test>::pre_upgrade().unwrap();
					MigrateToV3::<Test>::on_runtime_upgrade();
					MigrateToV3::<Test>::post_upgrade(state).unwrap();
				}
			});
		}

		// A devnet node as stored at spec 80031: ssl=true, domain storage-7.devnet.ddc-dragon.com.
		pub(crate) const DEVNET_STORAGE_NODE: &str = "1f50f1455f60f5774564233d321a116ca45ae3188b2200999445706d04839d721e6cbb4d6962292e5210b8c986ce0d86fe00db6620c58a23b91bc428438b7125017f82864e4f097e63d04cc279e4d8d2eb45a42ffa3c3137382e3235312e3232382e3136357c73746f726167652d372e6465766e65742e6464632d647261676f6e2e636f6d01901f82236e2302";

		#[test]
		fn a_stored_node_with_domain_and_ssl_decodes_in_the_v2_layout_and_migrates() {
			let bytes = hex::decode(DEVNET_STORAGE_NODE).unwrap();
			let stored = v2::StorageNode::<Test>::decode(&mut &bytes[..]).unwrap();
			assert_eq!(stored.props.host.to_vec(), b"178.251.228.165".to_vec());
			assert_eq!(stored.props.domain.to_vec(), b"storage-7.devnet.ddc-dragon.com".to_vec());
			assert!(stored.props.ssl);
			assert_eq!(stored.props.mode, StorageNodeMode::Storage);
			assert_eq!(stored.encode(), bytes);

			ExtBuilder.build_and_execute(|| {
				StorageVersion::new(2).put::<Pallet<Test>>();
				v2::StorageNodes::<Test>::insert(stored.pub_key.clone(), stored.clone());

				MigrateToV3::<Test>::on_runtime_upgrade();

				assert_eq!(StorageVersion::get::<Pallet<Test>>(), 3);
				let migrated = crate::StorageNodes::<Test>::get(stored.pub_key.clone()).unwrap();
				assert_eq!(migrated.provider_id, stored.provider_id);
				assert_eq!(migrated.cluster_id, stored.cluster_id);
				assert_eq!(
					migrated.props,
					LiveStorageNodeProps {
						host: stored.props.host.clone(),
						http_port: 8080,
						grpc_port: 9090,
						p2p_port: 9070,
						mode: ddc_primitives::StorageNodeMode::Storage,
					}
				);
			});
		}
	}
}

#[cfg(test)]
#[cfg(feature = "try-runtime")]
mod test {
	use polkadot_sdk::frame_support::pallet_prelude::StorageVersion;

	use super::*;
	use crate::mock::{Test as T, *};

	#[test]
	fn storage_node_migration_works() {
		ExtBuilder.build_and_execute(|| {
			let node_pub_key0 = StorageNodePubKey::from([0; 32]);
			let node_pub_key1 = StorageNodePubKey::from([1; 32]);
			let node_pub_key2 = StorageNodePubKey::from([2; 32]);
			let provider_id = AccountId::from([1; 32]);
			let cluster_id = Some(ClusterId::from([1; 20]));

			assert_eq!(StorageVersion::get::<Pallet<T>>(), 0);

			let node1 = v0::StorageNode {
				pub_key: node_pub_key1.clone(),
				provider_id: provider_id.clone(),
				cluster_id,
				props: StorageNodeProps {
					mode: StorageNodeMode::Storage,
					host: vec![3u8; 255].try_into().unwrap(),
					domain: vec![4u8; 255].try_into().unwrap(),
					ssl: true,
					http_port: 45000u16,
					grpc_port: 55000u16,
					p2p_port: 65000u16,
				},
			};

			v0::StorageNodes::<T>::insert(node_pub_key1.clone(), node1);
			let node2 = v0::StorageNode {
				pub_key: node_pub_key2.clone(),
				provider_id: provider_id.clone(),
				cluster_id,
				props: StorageNodeProps {
					mode: StorageNodeMode::Storage,
					host: vec![3u8; 255].try_into().unwrap(),
					domain: vec![4u8; 255].try_into().unwrap(),
					ssl: true,
					http_port: 45000u16,
					grpc_port: 55000u16,
					p2p_port: 65000u16,
				},
			};

			v0::StorageNodes::<T>::insert(node_pub_key2.clone(), node2);
			let node_count = v0::StorageNodes::<T>::iter_values().count() as u32;

			assert_eq!(node_count, 2);
			let state = v1::MigrateToV1::<T>::pre_upgrade().unwrap();
			let _weight = v1::MigrateToV1::<T>::on_runtime_upgrade();
			v1::MigrateToV1::<T>::post_upgrade(state).unwrap();

			let node_count_after_upgrade = v1::StorageNodes::<T>::iter_values().count() as u32;

			assert_eq!(StorageVersion::get::<Pallet<T>>(), 1);
			assert_eq!(node_count_after_upgrade, 2);
			assert_eq!(v1::StorageNodes::<T>::get(node_pub_key0), None);
			assert!(v1::StorageNodes::<T>::get(node_pub_key1.clone()).is_some());
			assert!(v1::StorageNodes::<T>::get(node_pub_key2.clone()).is_some());
		});
	}
}

/// From on-chain version 0 straight to 3: the layout Mainnet still stores (host, domain, ssl, ports,
/// mode) becomes the current one (host, ports, mode). The v0 and v2 layouts are the same bytes; this
/// migration exists because v3 runs only from on-chain version 2.
pub mod v0_v3 {
	use polkadot_sdk::frame_support::storage::unhashed;

	use super::*;
	use crate::storage_node::{StorageNode, StorageNodeProps as LiveStorageNodeProps};

	/// Every stored node decoded in the v0 layout, each decode consuming exactly the stored bytes.
	/// `None` if any entry does not decode that way.
	fn decode_all_v0<T: Config>() -> Option<Vec<(StorageNodePubKey, v0::StorageNode<T>)>> {
		let mut nodes = Vec::new();
		for key in crate::StorageNodes::<T>::iter_keys() {
			let raw = unhashed::get_raw(&crate::StorageNodes::<T>::hashed_key_for(&key))?;
			let mut input = &raw[..];
			let node = v0::StorageNode::<T>::decode(&mut input).ok()?;
			if !input.is_empty() {
				return None;
			}
			nodes.push((key, node));
		}
		Some(nodes)
	}

	pub fn migrate_v0_to_v3<T: Config>() -> Weight {
		let on_chain_version = Pallet::<T>::on_chain_storage_version();
		let current_version = Pallet::<T>::in_code_storage_version();

		info!(
			target: LOG_TARGET,
			"Running v0 -> v3 migration with current storage version {:?} / onchain {:?}",
			current_version,
			on_chain_version
		);

		if on_chain_version != 0 || current_version != 3 {
			info!(target: LOG_TARGET, " >>> Unused v0 -> v3 migration!");
			return T::DbWeight::get().reads(1);
		}

		let key_count = crate::StorageNodes::<T>::iter_keys().count() as u64;
		let Some(nodes) = decode_all_v0::<T>() else {
			log::error!(
				target: LOG_TARGET,
				"a stored node does not decode in the v0 layout; v0 -> v3 migration left storage unchanged"
			);
			return T::DbWeight::get().reads(key_count.saturating_mul(2).saturating_add(1));
		};

		let migrated = nodes.len() as u64;
		for (key, old) in nodes {
			crate::StorageNodes::<T>::insert(
				key,
				StorageNode {
					pub_key: old.pub_key,
					provider_id: old.provider_id,
					cluster_id: old.cluster_id,
					props: LiveStorageNodeProps {
						host: old.props.host,
						http_port: old.props.http_port,
						grpc_port: old.props.grpc_port,
						p2p_port: old.props.p2p_port,
						mode: v3::live_mode(old.props.mode),
					},
				},
			);
		}
		StorageVersion::new(3).put::<Pallet<T>>();
		info!(
			target: LOG_TARGET,
			"Upgraded {} storage nodes from v0 to v3", migrated
		);

		T::DbWeight::get().reads_writes(key_count.saturating_mul(2).saturating_add(1), migrated + 1)
	}

	pub struct MigrateV0ToV3<T>(PhantomData<T>);
	impl<T: Config> OnRuntimeUpgrade for MigrateV0ToV3<T> {
		fn on_runtime_upgrade() -> Weight {
			migrate_v0_to_v3::<T>()
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::DispatchError> {
			if Pallet::<T>::on_chain_storage_version() != 0 {
				return Ok(None::<Vec<(StorageNodePubKey, v0::StorageNode<T>)>>.encode());
			}
			let nodes = decode_all_v0::<T>()
				.ok_or("a stored node does not decode in the v0 layout with all bytes consumed")?;
			Ok(Some(nodes).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(state: Vec<u8>) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
			let before: Option<Vec<(StorageNodePubKey, v0::StorageNode<T>)>> =
				Decode::decode(&mut &state[..]).map_err(|_| "pre_upgrade state does not decode")?;
			let Some(before) = before else {
				return Ok(());
			};

			ensure!(Pallet::<T>::on_chain_storage_version() == 3, "storage version is not 3");
			ensure!(
				crate::StorageNodes::<T>::iter_keys().count() == before.len(),
				"the storage node count changed in the v0 -> v3 migration"
			);
			for (key, old) in before {
				let raw = unhashed::get_raw(&crate::StorageNodes::<T>::hashed_key_for(&key))
					.ok_or("a storage node is missing after the v0 -> v3 migration")?;
				let mut input = &raw[..];
				let new = StorageNode::<T>::decode(&mut input)
					.map_err(|_| "a migrated storage node does not decode in the v3 layout")?;
				ensure!(input.is_empty(), "a migrated storage node has trailing bytes");
				ensure!(new.pub_key == old.pub_key, "pub_key changed");
				ensure!(new.provider_id == old.provider_id, "provider_id changed");
				ensure!(new.cluster_id == old.cluster_id, "cluster_id changed");
				ensure!(new.props.host == old.props.host, "host changed");
				ensure!(new.props.http_port == old.props.http_port, "http_port changed");
				ensure!(new.props.grpc_port == old.props.grpc_port, "grpc_port changed");
				ensure!(new.props.p2p_port == old.props.p2p_port, "p2p_port changed");
				ensure!(new.props.mode.encode() == old.props.mode.encode(), "mode changed");
			}
			Ok(())
		}
	}

	#[cfg(test)]
	mod test {
		use ddc_primitives::{traits::node::NodeManager, NodePubKey};
		use polkadot_sdk::sp_core::H160;
		use polkadot_sdk::sp_runtime::AccountId32;

		use super::*;
		use crate::migrations::v3::test::DEVNET_STORAGE_NODE;
		use crate::mock::{ExtBuilder, Test};

		fn devnet_node() -> v0::StorageNode<Test> {
			let bytes = hex::decode(DEVNET_STORAGE_NODE).unwrap();
			v0::StorageNode::<Test>::decode(&mut &bytes[..]).unwrap()
		}

		fn node(key: u8, mode: StorageNodeMode) -> v0::StorageNode<Test> {
			v0::StorageNode {
				pub_key: AccountId32::from([key; 32]),
				provider_id: AccountId32::from([key.wrapping_add(100); 32]),
				cluster_id: Some(H160::from([key; 20])),
				props: StorageNodeProps {
					host: vec![key; 15].try_into().unwrap(),
					domain: vec![b'd'; 31].try_into().unwrap(),
					ssl: true,
					http_port: 8080 + key as u16,
					grpc_port: 9090 + key as u16,
					p2p_port: 9070 + key as u16,
					mode,
				},
			}
		}

		fn v0_nodes() -> Vec<v0::StorageNode<Test>> {
			vec![
				devnet_node(),
				node(1, StorageNodeMode::Full),
				node(2, StorageNodeMode::Storage),
				node(3, StorageNodeMode::Cache),
			]
		}

		fn store(nodes: &[v0::StorageNode<Test>]) {
			StorageVersion::new(0).put::<Pallet<Test>>();
			for n in nodes {
				v0::StorageNodes::<Test>::insert(n.pub_key.clone(), n.clone());
			}
		}

		#[test]
		fn every_node_keeps_its_fields_without_domain_and_ssl() {
			ExtBuilder.build_and_execute(|| {
				let nodes = v0_nodes();
				store(&nodes);

				migrate_v0_to_v3::<Test>();

				assert_eq!(StorageVersion::get::<Pallet<Test>>(), 3);
				assert_eq!(crate::StorageNodes::<Test>::iter_keys().count(), nodes.len());
				for old in &nodes {
					let raw = unhashed::get_raw(&crate::StorageNodes::<Test>::hashed_key_for(
						&old.pub_key,
					))
					.unwrap();
					let mut input = &raw[..];
					let new = StorageNode::<Test>::decode(&mut input).unwrap();
					assert!(input.is_empty());
					assert_eq!(new.provider_id, old.provider_id);
					assert_eq!(new.cluster_id, old.cluster_id);
					assert_eq!(new.props.host, old.props.host);
					assert_eq!(new.props.http_port, old.props.http_port);
					assert_eq!(new.props.grpc_port, old.props.grpc_port);
					assert_eq!(new.props.p2p_port, old.props.p2p_port);
					assert_eq!(new.props.mode.encode(), old.props.mode.encode());
				}
			});
		}

		#[test]
		fn a_v0_node_reads_as_deleted_before_the_migration_and_as_a_cluster_member_after() {
			ExtBuilder.build_and_execute(|| {
				let old = devnet_node();
				store(&[old.clone()]);
				let key = NodePubKey::StoragePubKey(old.pub_key.clone());

				assert!(!<Pallet<Test> as NodeManager<AccountId32>>::exists(&key));

				migrate_v0_to_v3::<Test>();

				assert!(<Pallet<Test> as NodeManager<AccountId32>>::exists(&key));
				assert_eq!(
					<Pallet<Test> as NodeManager<AccountId32>>::get_cluster_id(&key).unwrap(),
					old.cluster_id
				);
			});
		}

		#[test]
		fn a_second_run_changes_nothing() {
			ExtBuilder.build_and_execute(|| {
				store(&v0_nodes());
				migrate_v0_to_v3::<Test>();
				let root = polkadot_sdk::sp_io::storage::root(Default::default());
				migrate_v0_to_v3::<Test>();
				assert_eq!(polkadot_sdk::sp_io::storage::root(Default::default()), root);
			});
		}

		#[test]
		fn it_does_nothing_from_on_chain_version_two() {
			ExtBuilder.build_and_execute(|| {
				store(&v0_nodes());
				StorageVersion::new(2).put::<Pallet<Test>>();
				let root = polkadot_sdk::sp_io::storage::root(Default::default());
				migrate_v0_to_v3::<Test>();
				assert_eq!(polkadot_sdk::sp_io::storage::root(Default::default()), root);
				assert_eq!(StorageVersion::get::<Pallet<Test>>(), 2);
			});
		}

		#[test]
		fn an_entry_that_does_not_decode_as_v0_leaves_all_nodes_and_the_version_untouched() {
			ExtBuilder.build_and_execute(|| {
				let nodes = v0_nodes();
				store(&nodes);
				let mut trailing = nodes[1].encode();
				trailing.push(0);
				unhashed::put_raw(
					&crate::StorageNodes::<Test>::hashed_key_for(&nodes[1].pub_key),
					&trailing,
				);
				let root = polkadot_sdk::sp_io::storage::root(Default::default());

				migrate_v0_to_v3::<Test>();

				assert_eq!(polkadot_sdk::sp_io::storage::root(Default::default()), root);
				assert_eq!(StorageVersion::get::<Pallet<Test>>(), 0);
			});
		}

		#[cfg(feature = "try-runtime")]
		#[test]
		fn the_try_runtime_checks_pass_on_the_first_and_second_run() {
			ExtBuilder.build_and_execute(|| {
				store(&v0_nodes());
				for _ in 0..2 {
					let state = MigrateV0ToV3::<Test>::pre_upgrade().unwrap();
					MigrateV0ToV3::<Test>::on_runtime_upgrade();
					MigrateV0ToV3::<Test>::post_upgrade(state).unwrap();
				}
			});
		}
	}
}
