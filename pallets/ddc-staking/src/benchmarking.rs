//! DdcStaking pallet benchmarking.

use polkadot_sdk::*;

use ddc_primitives::{
	ClusterParams, ClusterProtocolParams, NodeParams, NodeType, StorageNodeMode, StorageNodeParams,
	StorageNodePubKey,
};
pub use polkadot_sdk::frame_benchmarking::{
	account, benchmarks, impl_benchmark_test_suite, whitelist_account, whitelisted_caller,
};
use polkadot_sdk::frame_support::traits::Currency;
use polkadot_sdk::frame_system::RawOrigin;
use polkadot_sdk::sp_runtime::{traits::StaticLookup, Perquintill};
use polkadot_sdk::sp_std::prelude::*;
use testing_utils::*;

use super::*;
use crate::Pallet as DdcStaking;

const USER_SEED: u32 = 999666;

fn next_block<T: Config>() {
	polkadot_sdk::frame_system::Pallet::<T>::set_block_number(
		polkadot_sdk::frame_system::Pallet::<T>::block_number() + BlockNumberFor::<T>::from(1_u32),
	);
}

fn fast_forward_to<T: Config>(n: BlockNumberFor<T>) {
	while polkadot_sdk::frame_system::Pallet::<T>::block_number() < n {
		next_block::<T>();
	}
}

fn assert_last_event<T: Config>(generic_event: <T as Config>::RuntimeEvent) {
	polkadot_sdk::frame_system::Pallet::<T>::assert_last_event(generic_event.into());
}

fn assert_has_event<T: Config>(generic_event: <T as Config>::RuntimeEvent) {
	polkadot_sdk::frame_system::Pallet::<T>::assert_has_event(generic_event.into());
}

benchmarks! {
	bond {
		let stash = create_funded_user::<T>("stash", USER_SEED, 100);
		let controller = create_funded_user::<T>("controller", USER_SEED, 100);
		let controller_lookup: <T::Lookup as StaticLookup>::Source
			= T::Lookup::unlookup(controller.clone());
		let node = NodePubKey::StoragePubKey(StorageNodePubKey::new([0; 32]));
		let _ = T::NodeManager::create_node(
			node.clone(),
			stash.clone(),
			NodeParams::StorageParams(StorageNodeParams {
				mode: StorageNodeMode::Storage,
				host: vec![1u8; 255],
				http_port: 35000u16,
				grpc_port: 25000u16,
				p2p_port: 15000u16,
			})
		)?;
		DdcStaking::<T>::nominate_stash(RawOrigin::Signed(stash.clone()).into(), node.clone(), Some(stash.clone()))?;
		let amount = T::Currency::minimum_balance() * 10u32.into();
		whitelist_account!(stash);
	}: _(RawOrigin::Signed(stash.clone()), controller_lookup, node.clone(), amount)
	verify {
		assert!(Bonded::<T>::contains_key(stash));
		assert!(Ledger::<T>::contains_key(controller));
		assert!(Nodes::<T>::contains_key(node));
	}

	unbond {
		// clean up any existing state.
		clear_activated_nodes::<T>();

		let (stash, controller, _) = create_stash_controller_node::<T>(0, 100)?;
		let ledger = Ledger::<T>::get(&controller).ok_or("ledger not created before")?;
		let original_bonded: BalanceOf<T> = ledger.active;
		let amount = T::Currency::minimum_balance() * 5u32.into(); // Half of total

		whitelist_account!(controller);
	}: _(RawOrigin::Signed(controller.clone()), amount)
	verify {
		let ledger = Ledger::<T>::get(&controller).ok_or("ledger not created after")?;
		let new_bonded: BalanceOf<T> = ledger.active;
		assert!(original_bonded > new_bonded);
	}

	withdraw_unbonded {
		let (stash, controller, _) = create_stash_controller_node::<T>(0, 100)?;
		let amount = T::Currency::minimum_balance() * 5u32.into(); // Half of total
		DdcStaking::<T>::unbond(RawOrigin::Signed(controller.clone()).into(), amount)?;
		polkadot_sdk::frame_system::Pallet::<T>::set_block_number(BlockNumberFor::<T>::from(1000u32));
		let ledger = Ledger::<T>::get(&controller).ok_or("ledger not created before")?;
		let original_total: BalanceOf<T> = ledger.total;
		whitelist_account!(controller);
	}: _(RawOrigin::Signed(controller.clone()))
	verify {
		let ledger = Ledger::<T>::get(&controller).ok_or("ledger not created after")?;
		let new_total: BalanceOf<T> = ledger.total;
		assert!(original_total > new_total);
	}

	store {
		let node_pub_key = NodePubKey::StoragePubKey(StorageNodePubKey::new([0; 32]));
		let (stash, controller, _) = create_stash_controller_node_with_balance::<T>(0, T::ClusterProtocol::get_bond_size(&ClusterId::from([1; 20]), NodeType::Storage).unwrap_or(100u128), node_pub_key)?;

		whitelist_account!(controller);
	}: _(RawOrigin::Signed(controller), ClusterId::from([1; 20]))
	verify {
		assert!(Storages::<T>::contains_key(&stash));
	}


	chill {
		// clean up any existing state.
		clear_activated_nodes::<T>();

		let node_pub_key = NodePubKey::StoragePubKey(StorageNodePubKey::new([0; 32]));
		let (storage_stash, storage_controller, _) = create_stash_controller_node_with_balance::<T>(0, T::ClusterProtocol::get_bond_size(&ClusterId::from([1; 20]), NodeType::Storage).unwrap_or(10u128), node_pub_key)?;
		DdcStaking::<T>::store(RawOrigin::Signed(storage_controller.clone()).into(), ClusterId::from([1; 20]))?;
		assert!(Storages::<T>::contains_key(&storage_stash));
		polkadot_sdk::frame_system::Pallet::<T>::set_block_number(BlockNumberFor::<T>::from(1u32));
		DdcStaking::<T>::chill(RawOrigin::Signed(storage_controller.clone()).into())?;
		polkadot_sdk::frame_system::Pallet::<T>::set_block_number(BlockNumberFor::<T>::from(1u32) + T::ClusterProtocol::get_chill_delay(&ClusterId::from([1; 20]), NodeType::Storage).unwrap_or_else(|_| BlockNumberFor::<T>::from(10u32)));

		whitelist_account!(storage_controller);
	}: _(RawOrigin::Signed(storage_controller))
	verify {
		assert!(!Storages::<T>::contains_key(&storage_stash));
	}

	set_controller {
		let (stash, _, _) = create_stash_controller_node::<T>(USER_SEED, 100)?;
		let new_controller = create_funded_user::<T>("new_controller", USER_SEED, 100);
		let new_controller_lookup = T::Lookup::unlookup(new_controller.clone());
		whitelist_account!(stash);
	}: _(RawOrigin::Signed(stash), new_controller_lookup)
	verify {
		assert!(Ledger::<T>::contains_key(&new_controller));
	}

	set_node {
		let (stash, _, _) = create_stash_controller_node::<T>(USER_SEED, 100)?;
		let new_node = NodePubKey::StoragePubKey(StorageNodePubKey::new([1; 32]));
		T::NodeManager::create_node(
			new_node.clone(),
			stash.clone(),
			NodeParams::StorageParams(StorageNodeParams {
				mode: StorageNodeMode::Storage,
				host: vec![1u8; 255],
				http_port: 35000u16,
				grpc_port: 25000u16,
				p2p_port: 15000u16,
			})
		)?;
		DdcStaking::<T>::nominate_stash(RawOrigin::Signed(stash.clone()).into(), new_node.clone(), Some(stash.clone()))?;
		whitelist_account!(stash);
	}: _(RawOrigin::Signed(stash), new_node.clone())
	verify {
		assert!(Nodes::<T>::contains_key(&new_node));
	}

	nominate_stash {
		let provider = create_funded_user::<T>("provider", USER_SEED, 100);
		let stash = create_funded_user::<T>("stash", USER_SEED, 100);
		let node = NodePubKey::StoragePubKey(StorageNodePubKey::new([0; 32]));
		T::NodeManager::create_node(
			node.clone(),
			provider.clone(),
			NodeParams::StorageParams(StorageNodeParams {
				mode: StorageNodeMode::Storage,
				host: vec![1u8; 255],
				http_port: 35000u16,
				grpc_port: 25000u16,
				p2p_port: 15000u16,
			})
		)?;
		whitelist_account!(provider);
	}: _(RawOrigin::Signed(provider.clone()), node.clone(), Some(stash.clone()))
	verify {
		assert_eq!(NominatedStash::<T>::get(&node), Some((provider, stash)));
	}

	fast_chill {
		let node_pub_key = NodePubKey::StoragePubKey(StorageNodePubKey::new([1; 32]));
		let (stash, controller, _) = create_stash_controller_node_with_balance::<T>(0, T::ClusterProtocol::get_bond_size(&ClusterId::from([1; 20]), NodeType::Storage).unwrap_or(100u128), node_pub_key)?;
		DdcStaking::<T>::store(RawOrigin::Signed(controller.clone()).into(), ClusterId::from([1; 20]))?;

		whitelist_account!(controller);
	}: _(RawOrigin::Signed(controller.clone()))
	verify {
		let ledger = Ledger::<T>::get(&controller).ok_or("ledger not created after")?;
		let chilling = ledger.chilling;
		assert!(chilling.is_some());
	}

	bond_cluster {
		let cluster_id = ClusterId::from([1; 20]);
		let cluster_manager_id = create_funded_user_with_balance::<T>("cluster-controller", 0, 1_000_000);
		let cluster_reserve_id = create_funded_user_with_balance::<T>("cluster-stash", 0, 1_000_000);
		let customer_deposit_contract = create_funded_user_with_balance::<T>("customer-deposit-contract", 0, 1_000_000);

		T::ClusterCreator::create_cluster(
			cluster_id,
			cluster_manager_id.clone(),
			cluster_reserve_id.clone(),
			ClusterParams {
				node_provider_auth_contract: None,
				erasure_coding_required: 0,
				erasure_coding_total: 0,
				replication_total: 0,
			},
			ClusterProtocolParams {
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
			}
		)?;

		whitelist_account!(cluster_reserve_id);

	}: _(RawOrigin::Signed(cluster_reserve_id.clone()), cluster_id)
	verify {
		assert!(ClusterBonded::<T>::contains_key(&cluster_reserve_id));
		assert!(ClusterLedger::<T>::contains_key(&cluster_manager_id));
		let amount = DdcStaking::<T>::cluster_bond_amount();
		assert_has_event::<T>(Event::Bonded(cluster_reserve_id, amount).into());
	}

	unbond_cluster {
		let cluster_id = ClusterId::from([1; 20]);
		let cluster_manager_id = create_funded_user_with_balance::<T>("cluster-controller", 0, 1_000_000);
		let cluster_reserve_id = create_funded_user_with_balance::<T>("cluster-stash", 0, 1_000_000);
		let customer_deposit_contract = create_funded_user_with_balance::<T>("customer-deposit-contract", 0, 1_000_000);

		T::ClusterCreator::create_cluster(
			cluster_id,
			cluster_manager_id.clone(),
			cluster_reserve_id.clone(),
			ClusterParams {
				node_provider_auth_contract: None,
				erasure_coding_required: 0,
				erasure_coding_total: 0,
				replication_total: 0,
			},
			ClusterProtocolParams {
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
			}
		)?;

		DdcStaking::<T>::bond_cluster(RawOrigin::Signed(cluster_reserve_id.clone()).into(), cluster_id)?;

		whitelist_account!(cluster_manager_id);

	}: _(RawOrigin::Signed(cluster_manager_id.clone()), cluster_id)
	verify {
		let amount = DdcStaking::<T>::cluster_bond_amount();
		assert_last_event::<T>(Event::Unbonded(cluster_reserve_id, amount).into());
	}

	withdraw_unbonded_cluster {
		let cluster_id = ClusterId::from([1; 20]);
		let cluster_manager_id = create_funded_user_with_balance::<T>("cluster-controller", 0, 1_000_000);
		let cluster_reserve_id = create_funded_user_with_balance::<T>("cluster-stash", 0, 1_000_000);
		let customer_deposit_contract = create_funded_user_with_balance::<T>("customer-deposit-contract", 0, 1_000_000);

		T::ClusterCreator::create_cluster(
			cluster_id,
			cluster_manager_id.clone(),
			cluster_reserve_id.clone(),
			ClusterParams {
				node_provider_auth_contract: None,
				erasure_coding_required: 0,
				erasure_coding_total: 0,
				replication_total: 0,
			},
			ClusterProtocolParams {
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
			}
		)?;

		DdcStaking::<T>::bond_cluster(RawOrigin::Signed(cluster_reserve_id.clone()).into(), cluster_id)?;
		next_block::<T>();

		DdcStaking::<T>::unbond_cluster(RawOrigin::Signed(cluster_manager_id.clone()).into(), cluster_id)?;
		fast_forward_to::<T>(polkadot_sdk::frame_system::Pallet::<T>::block_number() + T::ClusterUnboningDelay::get() + BlockNumberFor::<T>::from(1_u32));

		whitelist_account!(cluster_reserve_id);

	}: _(RawOrigin::Signed(cluster_manager_id.clone()), cluster_id)
	verify {
		assert!(!ClusterBonded::<T>::contains_key(&cluster_reserve_id));
		assert!(!ClusterLedger::<T>::contains_key(&cluster_manager_id));
		let amount = DdcStaking::<T>::cluster_bond_amount();
		assert_last_event::<T>(Event::Withdrawn(cluster_reserve_id, amount).into());
	}

	set_cluster_bond_amount {
		let amount: BalanceOf<T> = T::Currency::minimum_balance().saturating_mul(1_000u32.into());
	}: _(RawOrigin::Root, amount)
	verify {
		assert_eq!(ClusterBondAmount::<T>::get(), Some(amount));
	}

	bond_extra_cluster {
		let cluster_id = ClusterId::from([1; 20]);
		let cluster_manager_id = create_funded_user_with_balance::<T>("cluster-controller", 0, 1_000_000);
		let cluster_reserve_id = create_funded_user_with_balance::<T>("cluster-stash", 0, 1_000_000);
		let customer_deposit_contract = create_funded_user_with_balance::<T>("customer-deposit-contract", 0, 1_000_000);

		T::ClusterCreator::create_cluster(
			cluster_id,
			cluster_manager_id.clone(),
			cluster_reserve_id.clone(),
			ClusterParams {
				node_provider_auth_contract: None,
				erasure_coding_required: 0,
				erasure_coding_total: 0,
				replication_total: 0,
			},
			ClusterProtocolParams {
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
			}
		)?;

		DdcStaking::<T>::bond_cluster(RawOrigin::Signed(cluster_reserve_id.clone()).into(), cluster_id)?;
		let extra = T::Currency::minimum_balance();

		whitelist_account!(cluster_reserve_id);

	}: _(RawOrigin::Signed(cluster_reserve_id.clone()), cluster_id, extra)
	verify {
		let total = DdcStaking::<T>::cluster_bond_amount() + extra;
		assert_eq!(ClusterLedger::<T>::get(&cluster_manager_id).map(|ledger| ledger.total), Some(total));
		assert_last_event::<T>(Event::ClusterBondExtra { cluster_id, stash: cluster_reserve_id, amount: extra }.into());
	}
}
