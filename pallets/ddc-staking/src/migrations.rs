pub mod v1 {
	#[cfg(feature = "try-runtime")]
	use ddc_primitives::ClusterStatus;
	use ddc_primitives::{
		traits::{ClusterProtocol, ClusterQuery, NodeManager},
		ClusterId, NodePubKey,
	};
	#[cfg(feature = "try-runtime")]
	use hex_literal::hex;
	use polkadot_sdk::frame_support::{
		pallet_prelude::*,
		traits::{Currency, LockableCurrency, OnRuntimeUpgrade, WithdrawReasons},
		weights::Weight,
	};
	use polkadot_sdk::sp_runtime::Saturating;
	use polkadot_sdk::sp_std::{collections::btree_map::BTreeMap, vec::Vec};

	use crate::{
		ClusterBonded, ClusterLedger, Config, Nodes, Pallet, StakingLedger, DDC_CLUSTER_STAKING_ID,
		LOG_TARGET,
	};

	#[cfg(feature = "try-runtime")]
	const DEVNET_CLUSTER: [u8; 20] = hex!("7f82864e4f097e63d04cc279e4d8d2eb45a42ffa");
	#[cfg(feature = "try-runtime")]
	const TESTNET_CLUSTER: [u8; 20] = hex!("825c4b2352850de9986d9d28568db6f0c023a1e3");
	#[cfg(feature = "try-runtime")]
	const MAINNET_CLUSTER: [u8; 20] = hex!("0059f5ada35eee46802d80750d5ca4a490640511");
	#[cfg(feature = "try-runtime")]
	const KNOWN_ACTIVE_CLUSTERS: [[u8; 20]; 3] = [DEVNET_CLUSTER, TESTNET_CLUSTER, MAINNET_CLUSTER];

	pub struct MigrateToV1<T>(polkadot_sdk::sp_std::marker::PhantomData<T>);
	impl<T: Config> OnRuntimeUpgrade for MigrateToV1<T> {
		fn on_runtime_upgrade() -> Weight {
			let current_version = Pallet::<T>::in_code_storage_version();
			let onchain_version = Pallet::<T>::on_chain_storage_version();
			let mut weight = T::DbWeight::get().reads(1);

			if onchain_version == 0 && current_version == 1 {
				let cluster_bonding_amount = T::ClusterBondingAmount::get();
				let minimum_balance = T::Currency::minimum_balance();
				weight.saturating_accrue(T::DbWeight::get().reads(1));
				if cluster_bonding_amount < minimum_balance {
					return weight;
				}

				let mut bonded_nodes: Vec<NodePubKey> = Vec::new();
				let mut bonded_nodes_count = 0u64;
				Nodes::<T>::iter().for_each(|(node_pub_key, _)| {
					bonded_nodes_count.saturating_inc();
					bonded_nodes.push(node_pub_key);
				});
				weight.saturating_accrue(T::DbWeight::get().reads(bonded_nodes_count));

				let mut served_clusters: BTreeMap<ClusterId, ()> = BTreeMap::new();
				for node_pub_key in bonded_nodes.iter() {
					if let Ok(Some(cluster_id)) = T::NodeManager::get_cluster_id(node_pub_key) {
						served_clusters.insert(cluster_id, ());
					}
					weight.saturating_accrue(T::DbWeight::get().reads(1));
				}

				for (cluster_id, _) in served_clusters.iter() {
					if let Ok((cluster_controller, cluster_stash)) =
						<T::ClusterProtocol as ClusterQuery<T::AccountId>>::get_manager_and_reserve_id(
							cluster_id,
						) {
						let cluster_stash_balance = T::Currency::free_balance(&cluster_stash);
						weight.saturating_accrue(T::DbWeight::get().reads(1));

						if cluster_stash_balance >= cluster_bonding_amount {
							if T::ClusterProtocol::bond_cluster(cluster_id).is_ok() {
								weight.saturating_accrue(T::DbWeight::get().reads_writes(1, 1));
							} else {
								weight.saturating_accrue(T::DbWeight::get().reads(1));
								continue;
							}

							if polkadot_sdk::frame_system::Pallet::<T>::inc_consumers(&cluster_stash).is_ok() {
								weight.saturating_accrue(T::DbWeight::get().reads_writes(1, 1));
							} else {
								weight.saturating_accrue(T::DbWeight::get().reads(1));
								continue;
							}

							<ClusterBonded<T>>::insert(&cluster_stash, &cluster_controller);
							weight.saturating_accrue(T::DbWeight::get().writes(1));

							let ledger = StakingLedger {
								stash: cluster_stash,
								total: cluster_bonding_amount,
								active: cluster_bonding_amount,
								chilling: Default::default(),
								unlocking: Default::default(),
							};

							T::Currency::set_lock(
								DDC_CLUSTER_STAKING_ID,
								&ledger.stash,
								ledger.total,
								WithdrawReasons::all(),
							);
							weight.saturating_accrue(T::DbWeight::get().writes(1));

							<ClusterLedger<T>>::insert(cluster_controller, ledger);
							weight.saturating_accrue(T::DbWeight::get().writes(1));

							if T::ClusterProtocol::activate_cluster_protocol(cluster_id).is_ok() {
								weight.saturating_accrue(T::DbWeight::get().reads_writes(1, 1));
							} else {
								weight.saturating_accrue(T::DbWeight::get().reads(1));
								continue;
							}
						}
					}
					weight.saturating_accrue(T::DbWeight::get().reads(1));
				}

				// Update storage version.
				StorageVersion::new(1).put::<Pallet<T>>();
				weight
			} else {
				log::info!(
					target: LOG_TARGET,
					"Migration did not execute. This probably should be removed"
				);

				weight
			}
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, DispatchError> {
			polkadot_sdk::frame_support::ensure!(
				Pallet::<T>::on_chain_storage_version() == 0,
				"must upgrade linearly"
			);
			let pre_clusters_bonded_count = ClusterBonded::<T>::iter().count();
			let pre_clusters_ledgers_count = ClusterLedger::<T>::iter().count();

			assert_eq!(
				pre_clusters_bonded_count, 0,
				"clusters bonds should be empty before the migration"
			);

			assert_eq!(
				pre_clusters_ledgers_count, 0,
				"clusters ledgers should be empty before the migration"
			);

			let mut clusters_to_activate: Vec<ClusterId> = Vec::new();
			for bytes_id in KNOWN_ACTIVE_CLUSTERS.iter() {
				let cluster_id = ClusterId::from(bytes_id);
				if <T::ClusterProtocol as ClusterQuery<T::AccountId>>::cluster_exists(&cluster_id) {
					clusters_to_activate.push(cluster_id);
				}
			}

			Ok(clusters_to_activate.encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(state: Vec<u8>) -> Result<(), DispatchError> {
			let clusters_to_activate: Vec<ClusterId> = Decode::decode(&mut &state[..]).expect(
				"the state parameter should be something that was generated by pre_upgrade",
			);

			for cluster_id in clusters_to_activate.iter() {
				let (cluster_controller, cluster_stash) =
					<T::ClusterProtocol as ClusterQuery<T::AccountId>>::get_manager_and_reserve_id(
						cluster_id,
					)
					.expect("no controller and stash accounts found for activating cluster");

				assert_eq!(
					<ClusterBonded<T>>::get(cluster_stash)
						.expect("binding is not created for activating cluster"),
					cluster_controller
				);

				let ledger = <ClusterLedger<T>>::get(cluster_controller)
					.expect("staking ledger is not created for activating cluster");

				let bonding_amount = T::ClusterBondingAmount::get();
				assert_eq!(ledger.total, bonding_amount);
				assert_eq!(ledger.active, bonding_amount);

				let cluster_status =
					<T::ClusterProtocol as ClusterQuery<T::AccountId>>::get_cluster_status(
						cluster_id,
					)
					.expect("no activating cluster found");

				assert_eq!(cluster_status, ClusterStatus::Activated);
			}

			Ok(())
		}
	}
}

pub mod remove_unbonded_node_pairs {
	use polkadot_sdk::frame_support::{
		pallet_prelude::*, traits::OnRuntimeUpgrade, weights::Weight,
	};
	use polkadot_sdk::sp_runtime::Saturating;
	use polkadot_sdk::sp_std::vec::Vec;

	use crate::{Bonded, Config, Nodes, Providers, LOG_TARGET};

	/// The most node pairs the migration reads in one upgrade.
	pub const MAX_NODE_PAIRS: u32 = 10_000;

	/// Removes the node pairs (`Nodes[node] = stash`, `Providers[stash] = node`) whose stash has
	/// no `Bonded` entry. Idempotent; it runs once and can be dropped afterwards.
	pub struct RemoveUnbondedNodePairs<T>(polkadot_sdk::sp_std::marker::PhantomData<T>);
	impl<T: Config> OnRuntimeUpgrade for RemoveUnbondedNodePairs<T> {
		fn on_runtime_upgrade() -> Weight {
			let pairs: Vec<_> = Nodes::<T>::iter().take(MAX_NODE_PAIRS as usize).collect();
			let mut weight = T::DbWeight::get().reads(pairs.len() as u64);
			let mut removed = 0u64;

			for (node, stash) in pairs {
				weight.saturating_accrue(T::DbWeight::get().reads(1));
				if Bonded::<T>::contains_key(&stash) {
					continue;
				}
				Nodes::<T>::remove(&node);
				weight.saturating_accrue(T::DbWeight::get().reads_writes(1, 1));
				if Providers::<T>::get(&stash).as_ref() == Some(&node) {
					Providers::<T>::remove(&stash);
					weight.saturating_accrue(T::DbWeight::get().writes(1));
				}
				removed.saturating_inc();
			}

			log::info!(target: LOG_TARGET, "Removed {} unbonded node pairs", removed);
			weight
		}

		#[cfg(feature = "try-runtime")]
		fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::TryRuntimeError> {
			let total = Nodes::<T>::iter().count() as u32;
			ensure!(total <= MAX_NODE_PAIRS, "more node pairs than the migration reads");
			let bonded = Nodes::<T>::iter()
				.filter(|(_, stash)| Bonded::<T>::contains_key(stash))
				.count() as u32;
			Ok(bonded.encode())
		}

		#[cfg(feature = "try-runtime")]
		fn post_upgrade(state: Vec<u8>) -> Result<(), polkadot_sdk::sp_runtime::TryRuntimeError> {
			let bonded_before = u32::decode(&mut &state[..])
				.map_err(|_| "the state should be the bonded pair count from pre_upgrade")?;
			ensure!(
				Nodes::<T>::iter().all(|(_, stash)| Bonded::<T>::contains_key(&stash)),
				"a node pair without a bonded stash remains"
			);
			ensure!(
				Nodes::<T>::iter().count() as u32 == bonded_before,
				"a bonded node pair was removed"
			);
			Ok(())
		}
	}
}
