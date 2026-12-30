use log::info;
use polkadot_sdk::frame_support::{storage_alias, traits::OnRuntimeUpgrade};
use polkadot_sdk::sp_runtime::{Perquintill, Saturating};
use serde::{Deserialize, Serialize};

use super::*;

const LOG_TARGET: &str = "ddc-clusters";

pub mod v0 {
	use polkadot_sdk::frame_support::pallet_prelude::*;

	use super::*;

	#[derive(PartialEq, Eq, Clone, Encode, Decode, RuntimeDebug, TypeInfo)]
	pub struct Cluster<AccountId> {
		pub cluster_id: ClusterId,
		pub manager_id: AccountId,
		pub reserve_id: AccountId,
		pub props: ClusterProps<AccountId>,
	}

	#[derive(PartialEq, Eq, Clone, Encode, Decode, RuntimeDebug, TypeInfo)]
	pub struct ClusterProps<AccountId> {
		pub node_provider_auth_contract: Option<AccountId>,
	}

	#[storage_alias]
	pub(super) type Clusters<T: Config> = StorageMap<
		crate::Pallet<T>,
		Blake2_128Concat,
		ClusterId,
		Cluster<<T as polkadot_sdk::frame_system::Config>::AccountId>,
	>;
}

pub mod v1 {
	use polkadot_sdk::frame_support::pallet_prelude::*;

	use super::*;

	#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
	pub struct Cluster<AccountId> {
		pub cluster_id: ClusterId,
		pub manager_id: AccountId,
		pub reserve_id: AccountId,
		pub props: ClusterProps<AccountId>,
	}

	#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
	pub struct ClusterProps<AccountId> {
		pub node_provider_auth_contract: Option<AccountId>,
		pub erasure_coding_required: u32, // new field
		pub erasure_coding_total: u32,    // new field
		pub replication_total: u32,       // new field
	}

	#[storage_alias]
	pub(super) type Clusters<T: Config> = StorageMap<
		crate::Pallet<T>,
		Blake2_128Concat,
		ClusterId,
		Cluster<<T as polkadot_sdk::frame_system::Config>::AccountId>,
	>;

	pub fn migrate_to_v1<T: Config>() -> Weight {
		let on_chain_version = Pallet::<T>::on_chain_storage_version();
		let current_version = Pallet::<T>::in_code_storage_version();

		info!(
			target: LOG_TARGET,
			"Running migration with current storage version {:?} / onchain {:?}",
			current_version,
			on_chain_version
		);

		if on_chain_version == 0 && current_version == 1 {
			let mut translated = 0u64;
			let count = v0::Clusters::<T>::iter().count();
			info!(
				target: LOG_TARGET,
				" >>> Updating DDC Cluster storage. Migrating {} clusters...", count
			);

			v1::Clusters::<T>::translate::<v0::Cluster<T::AccountId>, _>(
				|cluster_id: ClusterId, cluster: v0::Cluster<T::AccountId>| {
					info!(target: LOG_TARGET, "     Migrating cluster for cluster ID {:?}...", cluster_id);
					translated.saturating_inc();
					let props = ClusterProps {
						node_provider_auth_contract: cluster.props.node_provider_auth_contract,
						erasure_coding_required: 16,
						erasure_coding_total: 48,
						replication_total: 20,
					};

					Some(v1::Cluster {
						cluster_id: cluster.cluster_id,
						manager_id: cluster.manager_id,
						reserve_id: cluster.reserve_id,
						props,
					})
				},
			);

			// Update storage version.
			StorageVersion::new(1).put::<Pallet<T>>();
			info!(
				target: LOG_TARGET,
				"Upgraded {} records, storage to version {:?}",
				translated,
				current_version
			);

			T::DbWeight::get().reads_writes(translated + 1, translated + 1)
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
			let prev_count = v0::Clusters::<T>::iter().count();

			Ok((prev_count as u64).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(prev_state: Vec<u8>) -> Result<(), DispatchError> {
			let prev_count: u64 = Decode::decode(&mut &prev_state[..])
				.expect("pre_upgrade provides a valid state; qed");

			let post_count = Clusters::<T>::iter().count() as u64;
			ensure!(
				prev_count == post_count,
				"the cluster count before and after the migration should be the same"
			);

			let current_version = Pallet::<T>::in_code_storage_version();
			let on_chain_version = Pallet::<T>::on_chain_storage_version();

			polkadot_sdk::frame_support::ensure!(current_version == 1, "must_upgrade");
			ensure!(
				current_version == on_chain_version,
				"after migration, the current_version and on_chain_version should be the same"
			);
			Ok(())
		}
	}
}

pub mod v2 {
	use ddc_primitives::{
		ClusterId, ClusterNodeKind, ClusterNodeState, ClusterNodeStatus, ClusterNodesCount,
		ClusterNodesStats, ClusterStatus,
	};
	use polkadot_sdk::frame_support::{
		pallet_prelude::*, traits::OnRuntimeUpgrade, weights::Weight,
	};
	use polkadot_sdk::sp_runtime::Saturating;
	use polkadot_sdk::sp_std::collections::btree_map::BTreeMap;
	#[cfg(feature = "try-runtime")]
	use polkadot_sdk::sp_std::vec::Vec;

	use super::*;
	use crate::{ClustersNodes, ClustersNodesStats, Config, Pallet, LOG_TARGET};

	#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
	pub struct Cluster<AccountId> {
		pub cluster_id: ClusterId,
		pub manager_id: AccountId,
		pub reserve_id: AccountId,
		pub props: ClusterProps<AccountId>,
		pub status: ClusterStatus, // new field
	}

	#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
	pub struct ClusterProps<AccountId> {
		pub node_provider_auth_contract: Option<AccountId>,
		pub erasure_coding_required: u32,
		pub erasure_coding_total: u32,
		pub replication_total: u32,
	}

	#[storage_alias]
	pub(super) type Clusters<T: Config> = StorageMap<
		crate::Pallet<T>,
		Blake2_128Concat,
		ClusterId,
		Cluster<<T as polkadot_sdk::frame_system::Config>::AccountId>,
	>;

	pub type OldNodeStatus = bool;

	pub fn migrate_to_v2<T: Config>() -> Weight {
		let current_version = Pallet::<T>::in_code_storage_version();
		let onchain_version = Pallet::<T>::on_chain_storage_version();
		let mut weight = T::DbWeight::get().reads(1);

		if onchain_version == 1 && current_version == 2 {
			let mut nodes_count_by_cluster: BTreeMap<ClusterId, ClusterNodesCount> =
				BTreeMap::new();

			let mut translated_clusters = 0u64;
			v2::Clusters::<T>::translate::<v1::Cluster<T::AccountId>, _>(
				|cluster_id, old_cluster| {
					translated_clusters.saturating_inc();
					nodes_count_by_cluster.insert(cluster_id, 0);

					// all clusters are unbonded by default
					let status = ClusterStatus::Unbonded;
					let new_cluster = Cluster {
						cluster_id: old_cluster.cluster_id,
						manager_id: old_cluster.manager_id,
						reserve_id: old_cluster.reserve_id,
						props: ClusterProps {
							node_provider_auth_contract: old_cluster
								.props
								.node_provider_auth_contract,
							erasure_coding_required: old_cluster.props.erasure_coding_required,
							erasure_coding_total: old_cluster.props.erasure_coding_total,
							replication_total: old_cluster.props.replication_total,
						},
						status,
					};

					Some(new_cluster)
				},
			);
			weight.saturating_accrue(
				T::DbWeight::get().reads_writes(translated_clusters, translated_clusters),
			);

			current_version.put::<Pallet<T>>();
			weight.saturating_accrue(T::DbWeight::get().writes(1));
			log::info!(
				target: LOG_TARGET,
				"Upgraded {} clusters, storage to version {:?}",
				translated_clusters,
				current_version
			);

			let mut translated_clusters_nodes = 0u64;
			ClustersNodes::<T>::translate::<OldNodeStatus, _>(
				|cluster_id, _node_pub_key, _old_value| {
					translated_clusters_nodes.saturating_inc();

					nodes_count_by_cluster
						.entry(cluster_id)
						.and_modify(|count| *count = count.saturating_add(1)) // If exists, update
						.or_insert(1); // If not, insert with a count of 1

					Some(ClusterNodeState {
						kind: ClusterNodeKind::External,
						status: ClusterNodeStatus::ValidationSucceeded,
						added_at: <polkadot_sdk::frame_system::Pallet<T>>::block_number(),
					})
				},
			);
			weight.saturating_accrue(
				T::DbWeight::get()
					.reads_writes(translated_clusters_nodes, translated_clusters_nodes),
			);
			log::info!(
				target: LOG_TARGET,
				"Upgraded {} clusters nodes statuses, storage to version {:?}",
				translated_clusters_nodes,
				current_version
			);

			for (cluster_id, nodes_count) in nodes_count_by_cluster.iter() {
				ClustersNodesStats::<T>::insert(
					cluster_id,
					ClusterNodesStats {
						await_validation: 0,
						validation_succeeded: *nodes_count,
						validation_failed: 0,
					},
				);
				weight.saturating_accrue(T::DbWeight::get().writes(1));
			}
			log::info!(
				target: LOG_TARGET,
				"Upgraded {} clusters statistics, storage to version {:?}",
				nodes_count_by_cluster.len(),
				current_version
			);

			// Update storage version.
			StorageVersion::new(2).put::<Pallet<T>>();

			weight
		} else {
			log::info!(
				target: LOG_TARGET,
				"Migration did not execute. This probably should be removed"
			);

			weight
		}
	}

	pub struct MigrateToV2<T>(polkadot_sdk::sp_std::marker::PhantomData<T>);
	impl<T: Config> OnRuntimeUpgrade for MigrateToV2<T> {
		fn on_runtime_upgrade() -> Weight {
			migrate_to_v2::<T>()
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, DispatchError> {
			polkadot_sdk::frame_support::ensure!(
				Pallet::<T>::on_chain_storage_version() == 1,
				"must upgrade linearly"
			);
			let pre_clusters_count = Clusters::<T>::iter_keys().count();
			let pre_clusters_nodes_count = ClustersNodes::<T>::iter_keys().count();
			let pre_clusters_nodes_stats_count = ClustersNodesStats::<T>::iter_keys().count();

			assert_eq!(
				pre_clusters_nodes_stats_count, 0,
				"clusters statistics should be empty before the migration"
			);

			Ok((pre_clusters_count as u32, pre_clusters_nodes_count as u32).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(state: Vec<u8>) -> Result<(), DispatchError> {
			let (pre_clusters_count, pre_clusters_nodes_count): (u32, u32) = Decode::decode(
				&mut &state[..],
			)
			.expect("the state parameter should be something that was generated by pre_upgrade");

			let post_clusters_count = Clusters::<T>::iter().count() as u32;
			assert_eq!(
                pre_clusters_count, post_clusters_count,
                "the clusters count before (pre: {}) and after (post: {}) the migration should be the same",
                pre_clusters_count, post_clusters_count
            );
			let post_clusters_nodes_count = ClustersNodes::<T>::iter().count() as u32;
			assert_eq!(
                pre_clusters_nodes_count, post_clusters_nodes_count,
                "the clusters nodes count before (pre: {}) and after (post: {})  the migration should be the same",
                pre_clusters_nodes_count, post_clusters_nodes_count
            );

			let post_clusters_nodes_stats_count = ClustersNodesStats::<T>::iter().count() as u32;
			assert_eq!(
                post_clusters_nodes_stats_count, post_clusters_count,
                "the clusters statistics ({}) should be equal to clusters count ({}) after the migration",
                post_clusters_nodes_stats_count, post_clusters_count
            );

			let current_version = Pallet::<T>::in_code_storage_version();
			let onchain_version = Pallet::<T>::on_chain_storage_version();

			polkadot_sdk::frame_support::ensure!(current_version == 2, "must_upgrade");
			assert_eq!(
				current_version, onchain_version,
				"after migration, the current_version and onchain_version should be the same"
			);

			Clusters::<T>::iter().for_each(|(_id, cluster)| {
				assert!(
					cluster.status == ClusterStatus::Unbonded,
					"cluster status should only be 'Unbonded'."
				)
			});
			Ok(())
		}
	}
}

pub mod v3 {
	use polkadot_sdk::frame_support::{
		pallet_prelude::*,
		traits::{Get, OnRuntimeUpgrade},
		weights::Weight,
	};
	use polkadot_sdk::sp_std::marker::PhantomData;
	#[cfg(feature = "try-runtime")]
	use polkadot_sdk::sp_std::vec::Vec;

	#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
	pub struct Cluster<AccountId> {
		pub cluster_id: ClusterId,
		pub manager_id: AccountId,
		pub reserve_id: AccountId,
		pub props: ClusterProps<AccountId>,
		pub status: ClusterStatus,
		pub last_paid_era: EhdEra, // new field
	}

	#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
	pub struct ClusterProps<AccountId> {
		pub node_provider_auth_contract: Option<AccountId>,
		pub erasure_coding_required: u32,
		pub erasure_coding_total: u32,
		pub replication_total: u32,
	}

	#[storage_alias]
	pub(super) type Clusters<T: Config> = StorageMap<
		crate::Pallet<T>,
		Blake2_128Concat,
		ClusterId,
		Cluster<<T as polkadot_sdk::frame_system::Config>::AccountId>,
	>;

	#[derive(
		Clone,
		Encode,
		Decode,
		DecodeWithMemTracking,
		RuntimeDebug,
		TypeInfo,
		PartialEq,
		Default,
		Serialize,
		Deserialize,
	)]
	#[scale_info(skip_type_params(Balance, BlockNumber, T))]
	pub struct ClusterProtocolParams<Balance, BlockNumber> {
		pub treasury_share: Perquintill,
		pub validators_share: Perquintill,
		pub cluster_reserve_share: Perquintill,
		pub storage_bond_size: Balance,
		pub storage_chill_delay: BlockNumber,
		pub storage_unbonding_delay: BlockNumber,
		pub unit_per_mb_stored: u128,
		pub unit_per_mb_streamed: u128,
		pub unit_per_put_request: u128,
		pub unit_per_get_request: u128,
	}

	#[storage_alias]
	pub type ClustersGovParams<T: Config> = StorageMap<
		crate::Pallet<T>,
		Twox64Concat,
		ClusterId,
		ClusterProtocolParams<BalanceOf<T>, BlockNumberFor<T>>,
	>;

	use super::*;
	pub fn migrate_to_v3<T: Config>() -> Weight {
		let on_chain_version = Pallet::<T>::on_chain_storage_version();
		let current_version = Pallet::<T>::in_code_storage_version();

		info!(
			target: LOG_TARGET,
			"Running migration with current storage version {:?} / onchain {:?}",
			current_version,
			on_chain_version
		);

		if on_chain_version == 2 && current_version == 3 {
			let mut translated = 0u64;
			let count = v2::Clusters::<T>::iter().count();
			info!(
				target: LOG_TARGET,
				" >>> Updating DDC Cluster storage. Migrating {} clusters...", count
			);

			v3::Clusters::<T>::translate::<v2::Cluster<T::AccountId>, _>(
				|cluster_id: ClusterId, old_cluster: v2::Cluster<T::AccountId>| {
					info!(target: LOG_TARGET, "     Migrating cluster for cluster ID {:?}...", cluster_id);
					translated.saturating_inc();
					Some(Cluster {
						cluster_id: old_cluster.cluster_id,
						manager_id: old_cluster.manager_id,
						reserve_id: old_cluster.reserve_id,
						props: ClusterProps {
							node_provider_auth_contract: old_cluster
								.props
								.node_provider_auth_contract,
							erasure_coding_required: old_cluster.props.erasure_coding_required,
							erasure_coding_total: old_cluster.props.erasure_coding_total,
							replication_total: old_cluster.props.replication_total,
						},
						status: old_cluster.status,
						last_paid_era: 0,
					})
				},
			);

			// Update storage version.
			StorageVersion::new(3).put::<Pallet<T>>();
			info!(
				target: LOG_TARGET,
				"Upgraded {} records, storage to version {:?}",
				count,
				current_version
			);

			T::DbWeight::get().reads_writes(translated + 1, translated + 1)
		} else {
			info!(target: LOG_TARGET, " >>> Unused migration!");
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
			let prev_count = v2::Clusters::<T>::iter().count();

			Ok((prev_count as u64).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(
			prev_state: Vec<u8>,
		) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
			let prev_count: u64 = Decode::decode(&mut &prev_state[..])
				.expect("pre_upgrade provides a valid state; qed");

			let post_count = v3::Clusters::<T>::iter().count() as u64;
			ensure!(
				prev_count == post_count,
				"the cluster count before and after the migration should be the same"
			);

			let current_version = Pallet::<T>::in_code_storage_version();
			let on_chain_version = Pallet::<T>::on_chain_storage_version();

			ensure!(current_version == 3, "must_upgrade");
			ensure!(
				current_version == on_chain_version,
				"after migration, the current_version and on_chain_version should be the same"
			);
			Ok(())
		}
	}
}

pub mod v4 {
	use super::*;
	use crate::BalanceOf;
	use polkadot_sdk::frame_support::{pallet_prelude::*, traits::Get, weights::Weight};

	#[derive(
		Clone,
		Encode,
		Decode,
		DecodeWithMemTracking,
		RuntimeDebug,
		TypeInfo,
		PartialEq,
		Default,
		Serialize,
		Deserialize,
	)]
	#[scale_info(skip_type_params(Balance, BlockNumber, T))]
	pub struct ClusterProtocolParams<Balance, BlockNumber, AccountId> {
		pub treasury_share: Perquintill,
		pub validators_share: Perquintill,
		pub cluster_reserve_share: Perquintill,
		pub storage_bond_size: Balance,
		pub storage_chill_delay: BlockNumber,
		pub storage_unbonding_delay: BlockNumber,
		pub unit_per_mb_stored: u128,
		pub unit_per_mb_streamed: u128,
		pub unit_per_put_request: u128,
		pub unit_per_get_request: u128,
		pub customer_deposit_contract: AccountId,
	}

	#[storage_alias]
	pub type ClustersGovParams<T: Config> = StorageMap<
		crate::Pallet<T>,
		Twox64Concat,
		ClusterId,
		ClusterProtocolParams<
			BalanceOf<T>,
			BlockNumberFor<T>,
			<T as polkadot_sdk::frame_system::Config>::AccountId,
		>,
	>;

	pub fn migrate_to_v4<T: Config>() -> Weight {
		let on_chain_version = Pallet::<T>::on_chain_storage_version();
		let current_version = Pallet::<T>::in_code_storage_version();

		info!(
			target: LOG_TARGET,
			"Running migration with current storage version {:?} / onchain {:?}",
			current_version,
			on_chain_version
		);

		// Allow bundled runtime: when in-code is already 5/6, we still need to run 3->4
		if on_chain_version == 3 && current_version >= 4 {
			let mut translated = 0u64;
			let count = v3::ClustersGovParams::<T>::iter().count();
			info!(
				target: LOG_TARGET,
				" >>> Updating DDC Cluster protocol params storage. Migrating {} cluster protocol params...", count
			);

			v4::ClustersGovParams::<T>::translate::<v3::ClusterProtocolParams<BalanceOf<T>, BlockNumberFor<T>>, _>(
				|cluster_id: ClusterId, old_cluster_params: v3::ClusterProtocolParams<BalanceOf<T>, BlockNumberFor<T>>| {
					info!(target: LOG_TARGET, "     Migrating protocol params for cluster {:?} ...", cluster_id);
					translated.saturating_inc();
					let bytes = [0u8; 32];
					let default_customer_deposit_contract = T::AccountId::decode(&mut &bytes.encode()[..])
						.expect("Customer deposit contract to be parsed");

					Some(v4::ClusterProtocolParams {
						treasury_share: old_cluster_params.treasury_share,
						validators_share: old_cluster_params.validators_share,
						cluster_reserve_share: old_cluster_params.cluster_reserve_share,
						storage_bond_size: old_cluster_params.storage_bond_size,
						storage_chill_delay: old_cluster_params.storage_chill_delay,
						storage_unbonding_delay: old_cluster_params.storage_unbonding_delay,
						unit_per_mb_stored: old_cluster_params.unit_per_mb_stored,
						unit_per_mb_streamed: old_cluster_params.unit_per_mb_streamed,
						unit_per_put_request: old_cluster_params.unit_per_put_request,
						unit_per_get_request: old_cluster_params.unit_per_get_request,
						customer_deposit_contract: default_customer_deposit_contract,
					})
				},
			);

			// Update storage version.
			StorageVersion::new(4).put::<Pallet<T>>();
			info!(
				target: LOG_TARGET,
				"Upgraded {} records, storage to version {:?}",
				count,
				current_version
			);

			T::DbWeight::get().reads_writes(translated + 1, translated + 1)
		} else {
			info!(target: LOG_TARGET, " >>> Unused migration!");
			T::DbWeight::get().reads(1)
		}
	}

	pub struct MigrateToV4<T>(PhantomData<T>);

	impl<T: Config> OnRuntimeUpgrade for MigrateToV4<T> {
		fn on_runtime_upgrade() -> Weight {
			migrate_to_v4::<T>()
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::DispatchError> {
			let on_chain_version = Pallet::<T>::on_chain_storage_version();
			let current_version = Pallet::<T>::in_code_storage_version();
			let will_run = on_chain_version == 3 && current_version >= 4;
			let prev_count =
				if will_run { v3::ClustersGovParams::<T>::iter().count() as u64 } else { 0u64 };
			Ok((will_run, prev_count).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(
			prev_state: Vec<u8>,
		) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
			let (will_run, prev_count): (bool, u64) = Decode::decode(&mut &prev_state[..])
				.expect("pre_upgrade provides a valid state; qed");

			if will_run {
				let post_count = v4::ClustersGovParams::<T>::iter().count() as u64;
				ensure!(
					prev_count == post_count,
					"the cluster protocol params count before and after the migration should be the same"
				);

				let on_chain_version = Pallet::<T>::on_chain_storage_version();
				ensure!(on_chain_version == 4, "after migration, the on_chain_version should be 4");
			}
			Ok(())
		}
	}
}

pub mod v5 {
	use ddc_primitives::StorageNodePubKey;
	use polkadot_sdk::frame_support::pallet_prelude::*;

	use super::*;

	// The layout the v5 bytes were written in, frozen here so a later change to
	// ddc-primitives cannot change how they decode.
	#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
	pub enum NodePubKey {
		StoragePubKey(StorageNodePubKey),
	}

	#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
	pub enum StorageNodeMode {
		Full = 1,
		Storage = 2,
		Cache = 3,
		Compute = 4,
	}

	#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
	pub struct StorageNodeParams {
		pub mode: StorageNodeMode,
		pub host: Vec<u8>,
		pub domain: Vec<u8>,
		pub ssl: bool,
		pub http_port: u16,
		pub grpc_port: u16,
		pub p2p_port: u16,
	}

	#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
	pub struct InspectionDryRunParams {
		pub enabled: bool,
		pub sync_node_key: NodePubKey,
		pub sync_node_params: StorageNodeParams,
	}

	#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
	pub struct Cluster<AccountId> {
		pub cluster_id: ClusterId,
		pub manager_id: AccountId,
		pub reserve_id: AccountId,
		pub props: ClusterProps<AccountId>,
		pub status: ClusterStatus,
		pub last_paid_era: EhdEra,
	}

	#[derive(Clone, Encode, Decode, RuntimeDebug, TypeInfo, PartialEq, Serialize, Deserialize)]
	pub struct ClusterProps<AccountId> {
		pub node_provider_auth_contract: Option<AccountId>,
		pub erasure_coding_required: u32,
		pub erasure_coding_total: u32,
		pub replication_total: u32,
		pub inspection_dry_run_params: Option<InspectionDryRunParams>, // new field
	}

	#[storage_alias]
	pub(super) type Clusters<T: Config> = StorageMap<
		crate::Pallet<T>,
		Blake2_128Concat,
		ClusterId,
		Cluster<<T as polkadot_sdk::frame_system::Config>::AccountId>,
	>;

	pub fn migrate_to_v5<T: Config>() -> Weight {
		let on_chain_version = Pallet::<T>::on_chain_storage_version();
		let current_version = Pallet::<T>::in_code_storage_version();

		info!(
			target: LOG_TARGET,
			"Running migration with current storage version {:?} / onchain {:?}",
			current_version,
			on_chain_version
		);

		// Allow bundled runtime: when in-code is already 6, we still need to run 4->5 then 5->6
		if on_chain_version == 4 && current_version >= 5 {
			let mut translated = 0u64;
			let count = v3::Clusters::<T>::iter().count();
			info!(
				target: LOG_TARGET,
				" >>> Updating DDC Cluster storage. Migrating {} clusters...", count
			);

			v5::Clusters::<T>::translate::<v3::Cluster<T::AccountId>, _>(
				|cluster_id: ClusterId, cluster: v3::Cluster<T::AccountId>| {
					info!(target: LOG_TARGET, "     Migrating cluster for cluster ID {:?}...", cluster_id);
					translated.saturating_inc();
					let props = ClusterProps {
						node_provider_auth_contract: cluster.props.node_provider_auth_contract,
						erasure_coding_required: 16,
						erasure_coding_total: 48,
						replication_total: 20,
						inspection_dry_run_params: None,
					};

					Some(v5::Cluster {
						cluster_id: cluster.cluster_id,
						manager_id: cluster.manager_id,
						reserve_id: cluster.reserve_id,
						status: cluster.status,
						last_paid_era: cluster.last_paid_era,
						props,
					})
				},
			);

			// Update storage version.
			StorageVersion::new(5).put::<Pallet<T>>();
			info!(
				target: LOG_TARGET,
				"Upgraded {} records, storage to version {:?}",
				translated,
				current_version
			);

			T::DbWeight::get().reads_writes(translated + 1, translated + 1)
		} else {
			info!(target: LOG_TARGET, " >>> Unused migration!");
			T::DbWeight::get().reads(1)
		}
	}
	pub struct MigrateToV5<T>(polkadot_sdk::sp_std::marker::PhantomData<T>);
	impl<T: Config> OnRuntimeUpgrade for MigrateToV5<T> {
		fn on_runtime_upgrade() -> Weight {
			migrate_to_v5::<T>()
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, DispatchError> {
			let on_chain_version = Pallet::<T>::on_chain_storage_version();
			let current_version = Pallet::<T>::in_code_storage_version();
			let will_run = on_chain_version == 4 && current_version >= 5;
			let prev_count = if will_run { v3::Clusters::<T>::iter().count() as u64 } else { 0u64 };
			Ok((will_run, prev_count).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(prev_state: Vec<u8>) -> Result<(), DispatchError> {
			let (will_run, prev_count): (bool, u64) = Decode::decode(&mut &prev_state[..])
				.expect("pre_upgrade provides a valid state; qed");

			if will_run {
				let post_count = v5::Clusters::<T>::iter().count() as u64;
				ensure!(
					prev_count == post_count,
					"the cluster count before and after the migration should be the same"
				);

				let on_chain_version = Pallet::<T>::on_chain_storage_version();
				ensure!(on_chain_version == 5, "after migration, the on_chain_version should be 5");
			}
			Ok(())
		}
	}
}

pub mod v6 {
	use super::*;
	use crate::BalanceOf;
	use polkadot_sdk::frame_support::{pallet_prelude::*, traits::Get, weights::Weight};
	use polkadot_sdk::sp_std::marker::PhantomData;
	#[cfg(feature = "try-runtime")]
	use polkadot_sdk::sp_std::vec::Vec;

	#[derive(
		Clone,
		Encode,
		Decode,
		DecodeWithMemTracking,
		RuntimeDebug,
		TypeInfo,
		PartialEq,
		Default,
		Serialize,
		Deserialize,
	)]
	#[scale_info(skip_type_params(Balance, BlockNumber, T))]
	pub struct ClusterProtocolParams<Balance, BlockNumber, AccountId> {
		pub treasury_share: Perquintill,
		pub validators_share: Perquintill,
		pub cluster_reserve_share: Perquintill,
		pub storage_bond_size: Balance,
		pub storage_chill_delay: BlockNumber,
		pub storage_unbonding_delay: BlockNumber,
		pub cost_per_mb_stored: u128,
		pub cost_per_mb_streamed: u128,
		pub cost_per_put_request: u128,
		pub cost_per_get_request: u128,
		pub cost_per_gpu_unit: u128,
		pub cost_per_cpu_unit: u128,
		pub cost_per_ram_unit: u128,
		pub customer_deposit_contract: AccountId,
	}

	#[storage_alias]
	pub type ClustersGovParams<T: Config> = StorageMap<
		crate::Pallet<T>,
		Twox64Concat,
		ClusterId,
		ClusterProtocolParams<
			BalanceOf<T>,
			BlockNumberFor<T>,
			<T as polkadot_sdk::frame_system::Config>::AccountId,
		>,
	>;

	pub fn migrate_to_v6<T: Config>() -> Weight {
		let on_chain_version = Pallet::<T>::on_chain_storage_version();
		let current_version = Pallet::<T>::in_code_storage_version();

		info!(
			target: LOG_TARGET,
			"Running migration with current storage version {:?} / onchain {:?}",
			current_version,
			on_chain_version
		);

		// Allow bundled runtime: when in-code is 6 and chain is 5, run 5->6
		if on_chain_version == 5 && current_version >= 6 {
			let mut translated = 0u64;
			let count = v4::ClustersGovParams::<T>::iter().count();
			info!(
				target: LOG_TARGET,
				" >>> Updating DDC Cluster protocol params storage. Migrating {} cluster protocol params...", count
			);

			v6::ClustersGovParams::<T>::translate::<
				v4::ClusterProtocolParams<
					BalanceOf<T>,
					BlockNumberFor<T>,
					<T as polkadot_sdk::frame_system::Config>::AccountId,
				>,
				_,
			>(
				|cluster_id: ClusterId,
				 old_cluster_params: v4::ClusterProtocolParams<
					BalanceOf<T>,
					BlockNumberFor<T>,
					<T as polkadot_sdk::frame_system::Config>::AccountId,
				>| {
					info!(target: LOG_TARGET, "     Migrating protocol params for cluster {:?} ...", cluster_id);
					translated.saturating_inc();

					Some(v6::ClusterProtocolParams {
						treasury_share: old_cluster_params.treasury_share,
						validators_share: old_cluster_params.validators_share,
						cluster_reserve_share: old_cluster_params.cluster_reserve_share,
						storage_bond_size: old_cluster_params.storage_bond_size,
						storage_chill_delay: old_cluster_params.storage_chill_delay,
						storage_unbonding_delay: old_cluster_params.storage_unbonding_delay,
						cost_per_mb_stored: old_cluster_params.unit_per_mb_stored,
						cost_per_mb_streamed: old_cluster_params.unit_per_mb_streamed,
						cost_per_put_request: old_cluster_params.unit_per_put_request,
						cost_per_get_request: old_cluster_params.unit_per_get_request,
						cost_per_gpu_unit: 0,
						cost_per_cpu_unit: 0,
						cost_per_ram_unit: 0,
						customer_deposit_contract: old_cluster_params.customer_deposit_contract,
					})
				},
			);

			// Update storage version.
			StorageVersion::new(6).put::<Pallet<T>>();
			info!(
				target: LOG_TARGET,
				"Upgraded {} records, storage to version {:?}",
				count,
				current_version
			);

			T::DbWeight::get().reads_writes(translated + 1, translated + 1)
		} else {
			info!(target: LOG_TARGET, " >>> Unused migration!");
			T::DbWeight::get().reads(1)
		}
	}

	pub struct MigrateToV6<T>(PhantomData<T>);

	impl<T: Config> OnRuntimeUpgrade for MigrateToV6<T> {
		fn on_runtime_upgrade() -> Weight {
			migrate_to_v6::<T>()
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::DispatchError> {
			let on_chain_version = Pallet::<T>::on_chain_storage_version();
			let current_version = Pallet::<T>::in_code_storage_version();
			let will_run = on_chain_version == 5 && current_version >= 6;
			let prev_count =
				if will_run { v4::ClustersGovParams::<T>::iter().count() as u64 } else { 0u64 };
			Ok((will_run, prev_count).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(
			prev_state: Vec<u8>,
		) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
			let (will_run, prev_count): (bool, u64) = Decode::decode(&mut &prev_state[..])
				.expect("pre_upgrade provides a valid state; qed");

			if will_run {
				let post_count = v6::ClustersGovParams::<T>::iter().count() as u64;
				ensure!(
					prev_count == post_count,
					"the cluster protocol params count before and after the migration should be the same"
				);

				let on_chain_version = Pallet::<T>::on_chain_storage_version();
				ensure!(on_chain_version == 6, "after migration, the on_chain_version should be 6");
			}
			Ok(())
		}
	}
}

pub mod v7 {
	use super::*;
	use crate::cluster::{Cluster, ClusterProps};
	use polkadot_sdk::frame_support::{pallet_prelude::*, traits::Get, weights::Weight};
	use polkadot_sdk::sp_std::marker::PhantomData;
	#[cfg(feature = "try-runtime")]
	use polkadot_sdk::sp_std::vec::Vec;

	pub fn migrate_to_v7<T: Config>() -> Weight {
		let on_chain_version = Pallet::<T>::on_chain_storage_version();
		let current_version = Pallet::<T>::in_code_storage_version();

		info!(
			target: LOG_TARGET,
			"Running migration with current storage version {:?} / onchain {:?}",
			current_version,
			on_chain_version
		);

		if on_chain_version == 6 && current_version >= 7 {
			let mut translated = 0u64;
			let count = v5::Clusters::<T>::iter().count();
			info!(
				target: LOG_TARGET,
				" >>> Updating DDC Cluster storage. Migrating {} clusters...", count
			);

			Clusters::<T>::translate::<v5::Cluster<T::AccountId>, _>(
				|cluster_id: ClusterId, cluster: v5::Cluster<T::AccountId>| {
					info!(target: LOG_TARGET, "     Migrating cluster for cluster ID {:?}...", cluster_id);
					translated.saturating_inc();

					Some(Cluster {
						cluster_id: cluster.cluster_id,
						manager_id: cluster.manager_id,
						reserve_id: cluster.reserve_id,
						props: ClusterProps {
							node_provider_auth_contract: cluster.props.node_provider_auth_contract,
							erasure_coding_required: cluster.props.erasure_coding_required,
							erasure_coding_total: cluster.props.erasure_coding_total,
							replication_total: cluster.props.replication_total,
						},
						status: cluster.status,
						last_paid_era: cluster.last_paid_era,
					})
				},
			);

			// Update storage version.
			StorageVersion::new(7).put::<Pallet<T>>();
			info!(
				target: LOG_TARGET,
				"Upgraded {} records, storage to version {:?}",
				translated,
				current_version
			);

			T::DbWeight::get().reads_writes(translated + 1, translated + 1)
		} else {
			info!(target: LOG_TARGET, " >>> Unused migration!");
			T::DbWeight::get().reads(1)
		}
	}

	pub struct MigrateToV7<T>(PhantomData<T>);

	impl<T: Config> OnRuntimeUpgrade for MigrateToV7<T> {
		fn on_runtime_upgrade() -> Weight {
			migrate_to_v7::<T>()
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::DispatchError> {
			let prev_count = Clusters::<T>::iter_keys().count();

			Ok((prev_count as u64).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(
			prev_state: Vec<u8>,
		) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
			let prev_count: u64 = Decode::decode(&mut &prev_state[..])
				.expect("pre_upgrade provides a valid state; qed");

			let post_count = Clusters::<T>::iter_keys().count() as u64;
			ensure!(
				prev_count == post_count,
				"the cluster count before and after the migration should be the same"
			);

			let current_version = Pallet::<T>::in_code_storage_version();
			let on_chain_version = Pallet::<T>::on_chain_storage_version();

			ensure!(current_version >= 7, "must_upgrade");
			ensure!(
				on_chain_version >= 7,
				"after migration, the on_chain_version should be at least 7"
			);
			Ok(())
		}
	}

	#[cfg(test)]
	mod test {
		use super::*;
		use crate::mock::{AccountId, ExtBuilder, Test};
		use ddc_primitives::StorageNodePubKey;

		fn a_v6_chain() -> Cluster<AccountId> {
			StorageVersion::new(6).put::<Pallet<Test>>();
			let genesis_id = ClusterId::from([0; 20]);
			let genesis = Clusters::<Test>::get(genesis_id).unwrap();
			v5::Clusters::<Test>::insert(
				genesis_id,
				v5::Cluster {
					cluster_id: genesis.cluster_id,
					manager_id: genesis.manager_id.clone(),
					reserve_id: genesis.reserve_id.clone(),
					props: v5::ClusterProps {
						node_provider_auth_contract: genesis
							.props
							.node_provider_auth_contract
							.clone(),
						erasure_coding_required: genesis.props.erasure_coding_required,
						erasure_coding_total: genesis.props.erasure_coding_total,
						replication_total: genesis.props.replication_total,
						inspection_dry_run_params: None,
					},
					status: genesis.status.clone(),
					last_paid_era: genesis.last_paid_era,
				},
			);
			genesis
		}

		fn stored_cluster(
			cluster_id: ClusterId,
			dry_run: Option<v5::InspectionDryRunParams>,
		) -> v5::Cluster<AccountId> {
			v5::Cluster {
				cluster_id,
				manager_id: AccountId::from([1; 32]),
				reserve_id: AccountId::from([2; 32]),
				props: v5::ClusterProps {
					node_provider_auth_contract: Some(AccountId::from([3; 32])),
					erasure_coding_required: 4,
					erasure_coding_total: 6,
					replication_total: 3,
					inspection_dry_run_params: dry_run,
				},
				status: ClusterStatus::Activated,
				last_paid_era: 9_968_463,
			}
		}

		#[test]
		fn every_cluster_keeps_its_fields_without_the_dry_run_params() {
			ExtBuilder.build_and_execute(|| {
				let genesis = a_v6_chain();
				let with_dry_run = ClusterId::from([10; 20]);
				let without_dry_run = ClusterId::from([11; 20]);
				v5::Clusters::<Test>::insert(
					with_dry_run,
					stored_cluster(
						with_dry_run,
						Some(v5::InspectionDryRunParams {
							enabled: true,
							sync_node_key: v5::NodePubKey::StoragePubKey(StorageNodePubKey::from(
								[12; 32],
							)),
							sync_node_params: v5::StorageNodeParams {
								mode: v5::StorageNodeMode::Storage,
								host: vec![1u8; 255],
								domain: vec![2u8; 255],
								ssl: true,
								http_port: 8080,
								grpc_port: 9090,
								p2p_port: 9070,
							},
						}),
					),
				);
				v5::Clusters::<Test>::insert(
					without_dry_run,
					stored_cluster(without_dry_run, None),
				);

				MigrateToV7::<Test>::on_runtime_upgrade();

				assert_eq!(StorageVersion::get::<Pallet<Test>>(), 7);
				for cluster_id in [with_dry_run, without_dry_run] {
					assert_eq!(
						Clusters::<Test>::get(cluster_id),
						Some(Cluster {
							cluster_id,
							manager_id: AccountId::from([1; 32]),
							reserve_id: AccountId::from([2; 32]),
							props: ClusterProps {
								node_provider_auth_contract: Some(AccountId::from([3; 32])),
								erasure_coding_required: 4,
								erasure_coding_total: 6,
								replication_total: 3,
							},
							status: ClusterStatus::Activated,
							last_paid_era: 9_968_463,
						})
					);
				}
				assert_eq!(Clusters::<Test>::get(genesis.cluster_id), Some(genesis));
			});
		}

		#[cfg(feature = "try-runtime")]
		#[test]
		fn the_migration_checks_pass_when_the_migration_runs_twice() {
			ExtBuilder.build_and_execute(|| {
				a_v6_chain();
				let cluster_id = ClusterId::from([10; 20]);
				v5::Clusters::<Test>::insert(cluster_id, stored_cluster(cluster_id, None));

				for _ in 0..2 {
					let state = MigrateToV7::<Test>::pre_upgrade().unwrap();
					MigrateToV7::<Test>::on_runtime_upgrade();
					MigrateToV7::<Test>::post_upgrade(state).unwrap();
				}
			});
		}

		// Devnet's 0xb1242a78…93b8 as stored at spec 80031, with Some(enabled) params.
		const DEVNET_DRY_RUN_CLUSTER: [u8; 193] = hex_literal::hex!("b1242a78440e20f50841ffa399fd9d607a2e93b852b00f4073ad4851011a2755d702cb3f4df25a55465a07607e28c0f89cfaff3252b00f4073ad4851011a2755d702cb3f4df25a55465a07607e28c0f89cfaff32001000000030000000140000000101009ef98ad9c3626ba725e78d76cfcfc4b4d07e84f0388465bc7eb992e3e117234a013c3137382e3235312e3232382e3233367c73746f726167652d312e6465766e65742e6464632d647261676f6e2e636f6d01901f82236e2302b4770700");

		#[test]
		fn a_stored_cluster_with_dry_run_params_decodes_in_the_v5_layout_and_migrates() {
			let bytes = DEVNET_DRY_RUN_CLUSTER.to_vec();
			let stored = v5::Cluster::<AccountId>::decode(&mut &bytes[..]).unwrap();
			let params = stored.props.inspection_dry_run_params.clone().unwrap();
			assert!(params.enabled);
			assert_eq!(params.sync_node_params.mode, v5::StorageNodeMode::Full);
			assert_eq!(params.sync_node_params.host, b"178.251.228.236".to_vec());
			assert_eq!(stored.status, ClusterStatus::Activated);
			assert_eq!(stored.encode(), bytes);

			ExtBuilder.build_and_execute(|| {
				a_v6_chain();
				v5::Clusters::<Test>::insert(stored.cluster_id, stored.clone());

				MigrateToV7::<Test>::on_runtime_upgrade();

				let migrated = Clusters::<Test>::get(stored.cluster_id).unwrap();
				assert_eq!(migrated.status, ClusterStatus::Activated);
				assert_eq!(migrated.last_paid_era, stored.last_paid_era);
				assert_eq!(migrated.props.replication_total, stored.props.replication_total);
			});
		}
	}
}

/// From on-chain version 2 straight to 7, for chains (Mainnet) that never ran v3..v6:
/// - Clusters gain `last_paid_era = 0`; their erasure-coding and replication params are kept as stored;
/// - ClustersGovParams keep their shares, bond and delays; all seven `cost_per_*` are `UNSET_COST`, because
///   v2's `unit_per_*` are CERE planck and v7's costs are atto-USD (Root sets real prices later); and
///   `customer_deposit_contract` is the zero account (set later by Root);
/// - ClustersNodes already have the v7 layout; they are checked, not rewritten.
///
/// Nothing is written unless every entry of all three maps decodes with all of its bytes consumed.
pub mod v2_v7 {
	use ddc_primitives::ClusterNodeState;
	use polkadot_sdk::frame_support::{
		pallet_prelude::*, storage::unhashed, traits::Get, weights::Weight,
	};
	use polkadot_sdk::sp_runtime::traits::TrailingZeroInput;
	use polkadot_sdk::sp_std::marker::PhantomData;
	use polkadot_sdk::sp_std::vec::Vec;

	use super::*;
	use crate::cluster::{Cluster, ClusterProps};

	/// Every `cost_per_*` after the migration: unset. A carried `unit_per_*` would be read in a different unit.
	pub const UNSET_COST: u128 = 0;

	type OldParams<T> = v3::ClusterProtocolParams<BalanceOf<T>, BlockNumberFor<T>>;
	#[cfg(feature = "try-runtime")]
	type Snapshot<T> = (
		Vec<(ClusterId, v2::Cluster<<T as polkadot_sdk::frame_system::Config>::AccountId>)>,
		Vec<(ClusterId, OldParams<T>)>,
		u64,
	);
	type NewParams<T> = v6::ClusterProtocolParams<
		BalanceOf<T>,
		BlockNumberFor<T>,
		<T as polkadot_sdk::frame_system::Config>::AccountId,
	>;

	/// The decoded v2 state, or `None` if any value does not decode with all of its bytes consumed.
	pub struct V2State<T: Config> {
		pub clusters: Vec<(ClusterId, v2::Cluster<T::AccountId>)>,
		pub params: Vec<(ClusterId, OldParams<T>)>,
		pub nodes: u64,
	}

	fn decode_exact<V: Decode>(raw: &[u8]) -> Option<V> {
		let mut input = raw;
		let value = V::decode(&mut input).ok()?;
		input.is_empty().then_some(value)
	}

	pub fn read_v2<T: Config>() -> Option<V2State<T>> {
		let mut clusters = Vec::new();
		for id in Clusters::<T>::iter_keys() {
			let raw = unhashed::get_raw(&Clusters::<T>::hashed_key_for(id))?;
			clusters.push((id, decode_exact::<v2::Cluster<T::AccountId>>(&raw)?));
		}
		let mut params = Vec::new();
		for id in ClustersGovParams::<T>::iter_keys() {
			let raw = unhashed::get_raw(&ClustersGovParams::<T>::hashed_key_for(id))?;
			params.push((id, decode_exact::<OldParams<T>>(&raw)?));
		}
		let mut nodes = 0u64;
		for (cluster_id, node) in ClustersNodes::<T>::iter_keys() {
			let raw = unhashed::get_raw(&ClustersNodes::<T>::hashed_key_for(cluster_id, node))?;
			decode_exact::<ClusterNodeState<BlockNumberFor<T>>>(&raw)?;
			nodes.saturating_inc();
		}
		Some(V2State { clusters, params, nodes })
	}

	fn zero_account<T: Config>() -> Option<T::AccountId> {
		T::AccountId::decode(&mut TrailingZeroInput::zeroes()).ok()
	}

	pub fn migrate_v2_to_v7<T: Config>() -> Weight {
		let on_chain_version = Pallet::<T>::on_chain_storage_version();
		let current_version = Pallet::<T>::in_code_storage_version();
		info!(
			target: LOG_TARGET,
			"Running v2 -> v7 migration with current storage version {:?} / onchain {:?}",
			current_version,
			on_chain_version
		);
		if on_chain_version != 2 || current_version < 7 {
			info!(target: LOG_TARGET, " >>> Unused v2 -> v7 migration!");
			return T::DbWeight::get().reads(1);
		}

		let (Some(state), Some(zero)) = (read_v2::<T>(), zero_account::<T>()) else {
			log::error!(
				target: LOG_TARGET,
				"a cluster, its protocol params or a cluster node does not decode in the v2 layout; \
				 v2 -> v7 migration left storage unchanged"
			);
			return T::DbWeight::get().reads(1);
		};
		let reads = (state.clusters.len() + state.params.len()) as u64 + state.nodes;

		for (id, old) in &state.clusters {
			Clusters::<T>::insert(
				id,
				Cluster {
					cluster_id: old.cluster_id,
					manager_id: old.manager_id.clone(),
					reserve_id: old.reserve_id.clone(),
					props: ClusterProps {
						node_provider_auth_contract: old.props.node_provider_auth_contract.clone(),
						erasure_coding_required: old.props.erasure_coding_required,
						erasure_coding_total: old.props.erasure_coding_total,
						replication_total: old.props.replication_total,
					},
					status: old.status.clone(),
					last_paid_era: 0,
				},
			);
		}
		for (id, old) in &state.params {
			unhashed::put(
				&ClustersGovParams::<T>::hashed_key_for(id),
				&NewParams::<T> {
					treasury_share: old.treasury_share,
					validators_share: old.validators_share,
					cluster_reserve_share: old.cluster_reserve_share,
					storage_bond_size: old.storage_bond_size,
					storage_chill_delay: old.storage_chill_delay,
					storage_unbonding_delay: old.storage_unbonding_delay,
					cost_per_mb_stored: UNSET_COST,
					cost_per_mb_streamed: UNSET_COST,
					cost_per_put_request: UNSET_COST,
					cost_per_get_request: UNSET_COST,
					cost_per_gpu_unit: UNSET_COST,
					cost_per_cpu_unit: UNSET_COST,
					cost_per_ram_unit: UNSET_COST,
					customer_deposit_contract: zero.clone(),
				},
			);
		}
		StorageVersion::new(7).put::<Pallet<T>>();
		let writes = (state.clusters.len() + state.params.len()) as u64 + 1;
		info!(
			target: LOG_TARGET,
			"Upgraded {} clusters, {} protocol params, checked {} cluster nodes, storage to version 7",
			state.clusters.len(),
			state.params.len(),
			state.nodes
		);
		T::DbWeight::get().reads_writes(reads.saturating_mul(2).saturating_add(1), writes)
	}

	pub struct MigrateV2ToV7<T>(PhantomData<T>);
	impl<T: Config> OnRuntimeUpgrade for MigrateV2ToV7<T> {
		fn on_runtime_upgrade() -> Weight {
			migrate_v2_to_v7::<T>()
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::DispatchError> {
			if Pallet::<T>::on_chain_storage_version() != 2 {
				return Ok(None::<(
					Vec<(ClusterId, v2::Cluster<T::AccountId>)>,
					Vec<(ClusterId, OldParams<T>)>,
					u64,
				)>
					.encode());
			}
			let state = read_v2::<T>()
				.ok_or("a value does not decode in the v2 layout with all bytes consumed")?;
			Ok(Some((state.clusters, state.params, state.nodes)).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(state: Vec<u8>) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
			let before: Option<Snapshot<T>> =
				Decode::decode(&mut &state[..]).map_err(|_| "pre_upgrade state does not decode")?;
			let Some((clusters, params, nodes)) = before else {
				return Ok(());
			};
			ensure!(Pallet::<T>::on_chain_storage_version() == 7, "storage version is not 7");
			ensure!(Clusters::<T>::iter_keys().count() == clusters.len(), "cluster count changed");
			ensure!(
				ClustersGovParams::<T>::iter_keys().count() == params.len(),
				"protocol params count changed"
			);
			ensure!(
				ClustersNodes::<T>::iter_keys().count() as u64 == nodes,
				"cluster node count changed"
			);
			let zero = zero_account::<T>().ok_or("no zero account")?;
			for (id, old) in clusters {
				let raw = unhashed::get_raw(&Clusters::<T>::hashed_key_for(id))
					.ok_or("a cluster is missing")?;
				let new = decode_exact::<Cluster<T::AccountId>>(&raw)
					.ok_or("a cluster does not decode as v7")?;
				ensure!(new.cluster_id == old.cluster_id, "cluster_id changed");
				ensure!(new.manager_id == old.manager_id, "manager_id changed");
				ensure!(new.reserve_id == old.reserve_id, "reserve_id changed");
				ensure!(
					new.props.node_provider_auth_contract == old.props.node_provider_auth_contract,
					"node_provider_auth_contract changed"
				);
				ensure!(
					new.props.erasure_coding_required == old.props.erasure_coding_required,
					"erasure_coding_required changed"
				);
				ensure!(
					new.props.erasure_coding_total == old.props.erasure_coding_total,
					"erasure_coding_total changed"
				);
				ensure!(
					new.props.replication_total == old.props.replication_total,
					"replication_total changed"
				);
				ensure!(new.status == old.status, "status changed");
				ensure!(new.last_paid_era == 0, "last_paid_era is not 0");
			}
			for (id, old) in params {
				let raw = unhashed::get_raw(&ClustersGovParams::<T>::hashed_key_for(id))
					.ok_or("protocol params are missing")?;
				let new = decode_exact::<NewParams<T>>(&raw)
					.ok_or("protocol params do not decode as v7")?;
				ensure!(new.treasury_share == old.treasury_share, "treasury_share changed");
				ensure!(new.validators_share == old.validators_share, "validators_share changed");
				ensure!(
					new.cluster_reserve_share == old.cluster_reserve_share,
					"cluster_reserve_share changed"
				);
				ensure!(
					new.storage_bond_size == old.storage_bond_size,
					"storage_bond_size changed"
				);
				ensure!(
					new.storage_chill_delay == old.storage_chill_delay,
					"storage_chill_delay changed"
				);
				ensure!(
					new.storage_unbonding_delay == old.storage_unbonding_delay,
					"storage_unbonding_delay changed"
				);
				ensure!(
					[
						new.cost_per_mb_stored,
						new.cost_per_mb_streamed,
						new.cost_per_put_request,
						new.cost_per_get_request,
						new.cost_per_gpu_unit,
						new.cost_per_cpu_unit,
						new.cost_per_ram_unit,
					] == [UNSET_COST; 7],
					"a cost_per_* field is not unset"
				);
				ensure!(
					new.customer_deposit_contract == zero,
					"customer_deposit_contract is not the zero account"
				);
			}
			Ok(())
		}
	}

	#[cfg(test)]
	mod test {
		use ddc_primitives::{ClusterNodeKind, ClusterNodeStatus, ClusterStatus, NodePubKey};
		use polkadot_sdk::frame_support::traits::OnRuntimeUpgrade;
		use polkadot_sdk::sp_runtime::{AccountId32, Perquintill};

		use super::*;
		use crate::mock::{ExtBuilder, Test};

		// Mainnet's cluster as decoded at block #28,200,401 (spec 73158), re-encoded in the v2 layout.
		fn mainnet_cluster_id() -> ClusterId {
			ClusterId::from(hex_literal::hex!("0059f5ada35eee46802d80750d5ca4a490640511"))
		}

		fn mainnet_cluster() -> v2::Cluster<AccountId32> {
			v2::Cluster {
				cluster_id: mainnet_cluster_id(),
				manager_id: AccountId32::from([1; 32]),
				reserve_id: AccountId32::from([2; 32]),
				props: v2::ClusterProps {
					node_provider_auth_contract: None,
					erasure_coding_required: 4,
					erasure_coding_total: 12,
					replication_total: 20,
				},
				status: ClusterStatus::Activated,
			}
		}

		fn mainnet_params() -> v3::ClusterProtocolParams<u128, u64> {
			v3::ClusterProtocolParams {
				treasury_share: Perquintill::from_percent(10),
				validators_share: Perquintill::from_percent(20),
				cluster_reserve_share: Perquintill::from_percent(20),
				storage_bond_size: 10_000_000_000_000,
				storage_chill_delay: 14_400,
				storage_unbonding_delay: 14_400,
				unit_per_mb_stored: 9_765_625,
				unit_per_mb_streamed: 4_882_813,
				unit_per_put_request: 2_500_000,
				unit_per_get_request: 200_000,
			}
		}

		const NODE_COUNT: u8 = 3;

		fn node_key(i: u8) -> NodePubKey {
			NodePubKey::StoragePubKey(AccountId32::from([100 + i; 32]))
		}

		fn node_state() -> ClusterNodeState<u64> {
			ClusterNodeState {
				kind: ClusterNodeKind::External,
				status: ClusterNodeStatus::ValidationSucceeded,
				added_at: 100,
			}
		}

		fn store_v2() {
			let _ = Clusters::<Test>::clear(u32::MAX, None);
			let _ = ClustersGovParams::<Test>::clear(u32::MAX, None);
			let _ = ClustersNodes::<Test>::clear(u32::MAX, None);
			let id = mainnet_cluster_id();
			unhashed::put_raw(&Clusters::<Test>::hashed_key_for(id), &mainnet_cluster().encode());
			unhashed::put_raw(
				&ClustersGovParams::<Test>::hashed_key_for(id),
				&mainnet_params().encode(),
			);
			for i in 0..NODE_COUNT {
				ClustersNodes::<Test>::insert(id, node_key(i), node_state());
			}
			StorageVersion::new(2).put::<Pallet<Test>>();
		}

		fn root() -> Vec<u8> {
			polkadot_sdk::sp_io::storage::root(Default::default())
		}

		#[test]
		fn the_cluster_keeps_its_fields_and_erasure_params_and_gains_last_paid_era_zero() {
			ExtBuilder.build_and_execute(|| {
				store_v2();
				migrate_v2_to_v7::<Test>();

				assert_eq!(StorageVersion::get::<Pallet<Test>>(), 7);
				let old = mainnet_cluster();
				let raw =
					unhashed::get_raw(&Clusters::<Test>::hashed_key_for(mainnet_cluster_id()))
						.unwrap();
				let new = decode_exact::<Cluster<AccountId32>>(&raw)
					.expect("v7 layout, all bytes consumed");
				assert_eq!(new.cluster_id, old.cluster_id);
				assert_eq!(new.manager_id, old.manager_id);
				assert_eq!(new.reserve_id, old.reserve_id);
				assert_eq!(new.props.node_provider_auth_contract, None);
				assert_eq!(
					(
						new.props.erasure_coding_required,
						new.props.erasure_coding_total,
						new.props.replication_total
					),
					(4, 12, 20)
				);
				assert_eq!(new.status, ClusterStatus::Activated);
				assert_eq!(new.last_paid_era, 0);
			});
		}

		#[test]
		fn protocol_params_keep_shares_bond_and_delays_and_all_seven_costs_are_zero() {
			ExtBuilder.build_and_execute(|| {
				store_v2();
				migrate_v2_to_v7::<Test>();

				let old = mainnet_params();
				let raw = unhashed::get_raw(&ClustersGovParams::<Test>::hashed_key_for(
					mainnet_cluster_id(),
				))
				.unwrap();
				let new = decode_exact::<v6::ClusterProtocolParams<u128, u64, AccountId32>>(&raw)
					.expect("v7 layout, all bytes consumed");
				assert_eq!(new.treasury_share, old.treasury_share);
				assert_eq!(new.validators_share, old.validators_share);
				assert_eq!(new.cluster_reserve_share, old.cluster_reserve_share);
				assert_eq!(new.storage_bond_size, old.storage_bond_size);
				assert_eq!(new.storage_chill_delay, old.storage_chill_delay);
				assert_eq!(new.storage_unbonding_delay, old.storage_unbonding_delay);
				assert_eq!(new.customer_deposit_contract, AccountId32::from([0; 32]));
				assert_eq!(
					[
						new.cost_per_mb_stored,
						new.cost_per_mb_streamed,
						new.cost_per_put_request,
						new.cost_per_get_request,
						new.cost_per_gpu_unit,
						new.cost_per_cpu_unit,
						new.cost_per_ram_unit,
					],
					[0; 7]
				);
			});
		}

		#[test]
		fn cluster_nodes_are_left_byte_for_byte() {
			ExtBuilder.build_and_execute(|| {
				store_v2();
				let id = mainnet_cluster_id();
				let before: Vec<_> = (0..NODE_COUNT)
					.map(|i| {
						unhashed::get_raw(&ClustersNodes::<Test>::hashed_key_for(id, node_key(i)))
							.unwrap()
					})
					.collect();
				migrate_v2_to_v7::<Test>();
				for (i, raw) in before.iter().enumerate() {
					let after = unhashed::get_raw(&ClustersNodes::<Test>::hashed_key_for(
						id,
						node_key(i as u8),
					))
					.unwrap();
					assert_eq!(&after, raw);
				}
				assert_eq!(ClustersNodes::<Test>::iter_keys().count(), NODE_COUNT as usize);
			});
		}

		#[test]
		fn v2_bytes_do_not_read_as_a_cluster_before_the_migration_and_do_after() {
			ExtBuilder.build_and_execute(|| {
				store_v2();
				let params = || {
					unhashed::get_raw(&ClustersGovParams::<Test>::hashed_key_for(
						mainnet_cluster_id(),
					))
					.and_then(|raw| {
						decode_exact::<v6::ClusterProtocolParams<u128, u64, AccountId32>>(&raw)
					})
				};
				assert!(Clusters::<Test>::get(mainnet_cluster_id()).is_none());
				assert!(params().is_none());
				migrate_v2_to_v7::<Test>();
				assert!(Clusters::<Test>::get(mainnet_cluster_id()).is_some());
				assert!(params().is_some());
			});
		}

		#[test]
		fn a_second_run_changes_nothing() {
			ExtBuilder.build_and_execute(|| {
				store_v2();
				migrate_v2_to_v7::<Test>();
				let after_first = root();
				migrate_v2_to_v7::<Test>();
				assert_eq!(root(), after_first);
			});
		}

		#[test]
		fn it_does_nothing_from_other_on_chain_versions() {
			for version in [0u16, 1, 3, 6, 7] {
				ExtBuilder.build_and_execute(|| {
					store_v2();
					StorageVersion::new(version).put::<Pallet<Test>>();
					let before = root();
					migrate_v2_to_v7::<Test>();
					assert_eq!(root(), before, "version {version}");
				});
			}
		}

		#[test]
		fn a_value_with_trailing_bytes_leaves_everything_untouched() {
			ExtBuilder.build_and_execute(|| {
				store_v2();
				let mut params = mainnet_params().encode();
				params.push(0);
				unhashed::put_raw(
					&ClustersGovParams::<Test>::hashed_key_for(mainnet_cluster_id()),
					&params,
				);
				let before = root();
				migrate_v2_to_v7::<Test>();
				assert_eq!(root(), before);
				assert_eq!(StorageVersion::get::<Pallet<Test>>(), 2);
			});
		}

		#[cfg(feature = "try-runtime")]
		#[test]
		fn the_try_runtime_checks_pass_on_the_first_and_second_run() {
			ExtBuilder.build_and_execute(|| {
				store_v2();
				for _ in 0..2 {
					let state = MigrateV2ToV7::<Test>::pre_upgrade().unwrap();
					MigrateV2ToV7::<Test>::on_runtime_upgrade();
					MigrateV2ToV7::<Test>::post_upgrade(state).unwrap();
				}
			});
		}
	}
}

pub mod v8 {
	use super::*;
	use crate::{BalanceOf, ClustersGovParams};
	use ddc_primitives::ClusterProtocolParams;
	use polkadot_sdk::frame_support::{pallet_prelude::*, traits::Get, weights::Weight};
	use polkadot_sdk::sp_std::marker::PhantomData;
	#[cfg(feature = "try-runtime")]
	use polkadot_sdk::sp_std::vec::Vec;

	type OldParams<T> = v6::ClusterProtocolParams<
		BalanceOf<T>,
		BlockNumberFor<T>,
		<T as polkadot_sdk::frame_system::Config>::AccountId,
	>;

	/// Appends `min_monthly_yield` to every stored cluster protocol params, set to 0.
	pub fn migrate_to_v8<T: Config>() -> Weight {
		let on_chain_version = Pallet::<T>::on_chain_storage_version();
		let current_version = Pallet::<T>::in_code_storage_version();

		info!(
			target: LOG_TARGET,
			"Running migration with current storage version {:?} / onchain {:?}",
			current_version,
			on_chain_version
		);

		if on_chain_version == 7 && current_version >= 8 {
			let mut translated = 0u64;

			ClustersGovParams::<T>::translate::<OldParams<T>, _>(
				|cluster_id: ClusterId, old: OldParams<T>| {
					info!(target: LOG_TARGET, "     Migrating protocol params for cluster {:?} ...", cluster_id);
					translated.saturating_inc();

					Some(ClusterProtocolParams {
						treasury_share: old.treasury_share,
						validators_share: old.validators_share,
						cluster_reserve_share: old.cluster_reserve_share,
						storage_bond_size: old.storage_bond_size,
						storage_chill_delay: old.storage_chill_delay,
						storage_unbonding_delay: old.storage_unbonding_delay,
						cost_per_mb_stored: old.cost_per_mb_stored,
						cost_per_mb_streamed: old.cost_per_mb_streamed,
						cost_per_put_request: old.cost_per_put_request,
						cost_per_get_request: old.cost_per_get_request,
						cost_per_gpu_unit: old.cost_per_gpu_unit,
						cost_per_cpu_unit: old.cost_per_cpu_unit,
						cost_per_ram_unit: old.cost_per_ram_unit,
						customer_deposit_contract: old.customer_deposit_contract,
						min_monthly_yield: 0,
					})
				},
			);

			StorageVersion::new(8).put::<Pallet<T>>();
			info!(
				target: LOG_TARGET,
				"Upgraded {} records, storage to version {:?}",
				translated,
				current_version
			);

			T::DbWeight::get().reads_writes(translated + 1, translated + 1)
		} else {
			info!(target: LOG_TARGET, " >>> Unused migration!");
			T::DbWeight::get().reads(1)
		}
	}

	pub struct MigrateToV8<T>(PhantomData<T>);

	impl<T: Config> OnRuntimeUpgrade for MigrateToV8<T> {
		fn on_runtime_upgrade() -> Weight {
			migrate_to_v8::<T>()
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::DispatchError> {
			let keys = ClustersGovParams::<T>::iter_keys().count() as u64;
			if Pallet::<T>::on_chain_storage_version() != 7 {
				return Ok((keys, Vec::<(ClusterId, OldParams<T>)>::new()).encode());
			}
			let old: Vec<(ClusterId, OldParams<T>)> = v6::ClustersGovParams::<T>::iter().collect();
			Ok((keys, old).encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(
			prev_state: Vec<u8>,
		) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
			let (keys, old): (u64, Vec<(ClusterId, OldParams<T>)>) =
				Decode::decode(&mut &prev_state[..])
					.map_err(|_| "pre_upgrade state does not decode")?;

			// A row that does not decode is not translated, so every key must still be there and
			// decode in the v8 layout.
			ensure!(
				ClustersGovParams::<T>::iter_keys().count() as u64 == keys,
				"the cluster protocol params count before and after the migration should be the same"
			);
			ensure!(
				ClustersGovParams::<T>::iter().count() as u64 == keys,
				"a cluster protocol params row does not decode after the migration"
			);
			for (cluster_id, before) in old {
				let after = ClustersGovParams::<T>::get(cluster_id)
					.ok_or("cluster protocol params missing after the migration")?;
				ensure!(
					after.treasury_share == before.treasury_share
						&& after.validators_share == before.validators_share
						&& after.cluster_reserve_share == before.cluster_reserve_share
						&& after.storage_bond_size == before.storage_bond_size
						&& after.storage_chill_delay == before.storage_chill_delay
						&& after.storage_unbonding_delay == before.storage_unbonding_delay
						&& after.cost_per_mb_stored == before.cost_per_mb_stored
						&& after.cost_per_mb_streamed == before.cost_per_mb_streamed
						&& after.cost_per_put_request == before.cost_per_put_request
						&& after.cost_per_get_request == before.cost_per_get_request
						&& after.cost_per_gpu_unit == before.cost_per_gpu_unit
						&& after.cost_per_cpu_unit == before.cost_per_cpu_unit
						&& after.cost_per_ram_unit == before.cost_per_ram_unit
						&& after.customer_deposit_contract == before.customer_deposit_contract,
					"a cluster protocol param changed in the migration"
				);
				ensure!(after.min_monthly_yield == 0, "min_monthly_yield must start at 0");
			}

			let current_version = Pallet::<T>::in_code_storage_version();
			let on_chain_version = Pallet::<T>::on_chain_storage_version();
			ensure!(current_version >= 8, "must_upgrade");
			ensure!(
				on_chain_version >= 8,
				"after migration, the on_chain_version should be at least 8"
			);
			Ok(())
		}
	}

	#[cfg(test)]
	mod test {
		use super::*;
		use crate::mock::{AccountId, ExtBuilder, Test};
		use polkadot_sdk::frame_support::storage::unhashed;

		fn stored_params(seed: u8) -> OldParams<Test> {
			v6::ClusterProtocolParams {
				treasury_share: Perquintill::from_percent(1),
				validators_share: Perquintill::from_percent(2),
				cluster_reserve_share: Perquintill::from_percent(3),
				storage_bond_size: 650_000,
				storage_chill_delay: 100_800,
				storage_unbonding_delay: 100_801,
				cost_per_mb_stored: 10_742_187_500_000,
				cost_per_mb_streamed: 11,
				cost_per_put_request: 12,
				cost_per_get_request: 13,
				cost_per_gpu_unit: 14,
				cost_per_cpu_unit: 15,
				cost_per_ram_unit: 16,
				customer_deposit_contract: AccountId::from([seed; 32]),
			}
		}

		fn migrated(old: OldParams<Test>) -> ClusterProtocolParams<u128, u64, AccountId> {
			ClusterProtocolParams {
				treasury_share: old.treasury_share,
				validators_share: old.validators_share,
				cluster_reserve_share: old.cluster_reserve_share,
				storage_bond_size: old.storage_bond_size,
				storage_chill_delay: old.storage_chill_delay,
				storage_unbonding_delay: old.storage_unbonding_delay,
				cost_per_mb_stored: old.cost_per_mb_stored,
				cost_per_mb_streamed: old.cost_per_mb_streamed,
				cost_per_put_request: old.cost_per_put_request,
				cost_per_get_request: old.cost_per_get_request,
				cost_per_gpu_unit: old.cost_per_gpu_unit,
				cost_per_cpu_unit: old.cost_per_cpu_unit,
				cost_per_ram_unit: old.cost_per_ram_unit,
				customer_deposit_contract: old.customer_deposit_contract,
				min_monthly_yield: 0,
			}
		}

		fn a_v7_chain_with(clusters: &[ClusterId]) {
			StorageVersion::new(7).put::<Pallet<Test>>();
			let _ = v6::ClustersGovParams::<Test>::clear(u32::MAX, None);
			for (i, cluster_id) in clusters.iter().enumerate() {
				v6::ClustersGovParams::<Test>::insert(cluster_id, stored_params(i as u8 + 1));
			}
		}

		#[test]
		fn every_cluster_keeps_its_params_and_gets_a_zero_min_monthly_yield() {
			ExtBuilder.build_and_execute(|| {
				let clusters = [ClusterId::from([10; 20]), ClusterId::from([11; 20])];
				a_v7_chain_with(&clusters);

				MigrateToV8::<Test>::on_runtime_upgrade();

				assert_eq!(StorageVersion::get::<Pallet<Test>>(), 8);
				for (i, cluster_id) in clusters.iter().enumerate() {
					assert_eq!(
						ClustersGovParams::<Test>::get(cluster_id),
						Some(migrated(stored_params(i as u8 + 1)))
					);
				}
				assert_eq!(ClustersGovParams::<Test>::iter_keys().count(), 2);
			});
		}

		#[test]
		fn a_v6_chain_runs_v7_then_v8_in_one_upgrade() {
			ExtBuilder.build_and_execute(|| {
				let cluster_id = ClusterId::from([10; 20]);
				a_v7_chain_with(&[cluster_id]);
				let _ = v5::Clusters::<Test>::clear(u32::MAX, None);
				StorageVersion::new(6).put::<Pallet<Test>>();

				<(v7::MigrateToV7<Test>, MigrateToV8<Test>)>::on_runtime_upgrade();

				assert_eq!(StorageVersion::get::<Pallet<Test>>(), 8);
				assert_eq!(
					ClustersGovParams::<Test>::get(cluster_id),
					Some(migrated(stored_params(1)))
				);
			});
		}

		#[test]
		fn the_migration_does_nothing_once_the_storage_is_at_v8() {
			ExtBuilder.build_and_execute(|| {
				let cluster_id = ClusterId::from([10; 20]);
				a_v7_chain_with(&[cluster_id]);
				MigrateToV8::<Test>::on_runtime_upgrade();
				let after_first = ClustersGovParams::<Test>::get(cluster_id);

				MigrateToV8::<Test>::on_runtime_upgrade();

				assert_eq!(ClustersGovParams::<Test>::get(cluster_id), after_first);
			});
		}

		#[cfg(feature = "try-runtime")]
		#[test]
		fn the_migration_checks_pass_when_the_migration_runs_twice() {
			ExtBuilder.build_and_execute(|| {
				a_v7_chain_with(&[ClusterId::from([10; 20]), ClusterId::from([11; 20])]);

				for _ in 0..2 {
					let state = MigrateToV8::<Test>::pre_upgrade().unwrap();
					MigrateToV8::<Test>::on_runtime_upgrade();
					MigrateToV8::<Test>::post_upgrade(state).unwrap();
				}
			});
		}

		#[cfg(feature = "try-runtime")]
		#[test]
		fn the_migration_checks_fail_when_the_only_params_row_does_not_decode() {
			ExtBuilder.build_and_execute(|| {
				a_v7_chain_with(&[]);
				let broken = ClusterId::from([11; 20]);
				unhashed::put_raw(&ClustersGovParams::<Test>::hashed_key_for(broken), &[1, 2, 3]);

				let state = MigrateToV8::<Test>::pre_upgrade().unwrap();
				MigrateToV8::<Test>::on_runtime_upgrade();

				assert!(MigrateToV8::<Test>::post_upgrade(state).is_err());
			});
		}
	}
}
