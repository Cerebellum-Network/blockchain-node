//! Tests for the module.

use codec::Compact;
use ddc_primitives::{
	traits::cluster::ClusterManager, ClusterBondingParams, ClusterFeesParams, ClusterId,
	ClusterParams, ClusterPricingParams, NodeParams, NodePubKey, StorageNodeMode,
	StorageNodeParams,
};
use hex_literal::hex;
use polkadot_sdk::frame_support::{
	assert_noop, assert_ok,
	dispatch::{GetDispatchInfo, WithPostDispatchInfo},
	weights::Weight,
};
use polkadot_sdk::frame_system::Config;
use polkadot_sdk::sp_runtime::{traits::Hash, Perquintill};

use super::{mock::*, *};

#[test]
fn create_cluster_works() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);

		let cluster_id = ClusterId::from([1; 20]);
		let cluster_manager_id = AccountId::from([1; 32]);
		let cluster_reserve_id = AccountId::from([2; 32]);
		let auth_contract = AccountId::from([3; 32]);
		let customer_deposit_contract = AccountId::from([4; 32]);

		let cluster_protocol_params = ClusterProtocolParams {
			treasury_share: Perquintill::from_float(0.05),
			validators_share: Perquintill::from_float(0.01),
			cluster_reserve_share: Perquintill::from_float(0.02),
			storage_bond_size: 100,
			storage_chill_delay: 50,
			storage_unbonding_delay: 50,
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

		// Creating 1 cluster should work fine
		assert_ok!(DdcClusters::create_cluster(
			RuntimeOrigin::signed(cluster_manager_id.clone()),
			cluster_id,
			cluster_reserve_id.clone(),
			ClusterParams {
				node_provider_auth_contract: Some(auth_contract.clone()),
				erasure_coding_required: 4,
				erasure_coding_total: 6,
				replication_total: 3,
			},
			cluster_protocol_params.clone()
		));

		let created_cluster = Clusters::<Test>::get(cluster_id).unwrap();
		assert_eq!(created_cluster.cluster_id, cluster_id);
		assert_eq!(created_cluster.manager_id, cluster_manager_id);
		assert_eq!(created_cluster.reserve_id, cluster_reserve_id);
		assert_eq!(created_cluster.props.node_provider_auth_contract, Some(auth_contract.clone()));

		let created_cluster_protocol_params = ClustersGovParams::<Test>::get(cluster_id).unwrap();
		assert_eq!(
			created_cluster_protocol_params.treasury_share,
			cluster_protocol_params.treasury_share
		);
		assert_eq!(
			created_cluster_protocol_params.validators_share,
			cluster_protocol_params.validators_share
		);
		assert_eq!(
			created_cluster_protocol_params.cluster_reserve_share,
			cluster_protocol_params.cluster_reserve_share
		);
		assert_eq!(
			created_cluster_protocol_params.storage_bond_size,
			cluster_protocol_params.storage_bond_size
		);
		assert_eq!(
			created_cluster_protocol_params.storage_chill_delay,
			cluster_protocol_params.storage_chill_delay
		);
		assert_eq!(
			created_cluster_protocol_params.storage_unbonding_delay,
			cluster_protocol_params.storage_unbonding_delay
		);
		assert_eq!(
			created_cluster_protocol_params.cost_per_mb_stored,
			cluster_protocol_params.cost_per_mb_stored
		);
		assert_eq!(
			created_cluster_protocol_params.cost_per_mb_streamed,
			cluster_protocol_params.cost_per_mb_streamed
		);
		assert_eq!(
			created_cluster_protocol_params.cost_per_put_request,
			cluster_protocol_params.cost_per_put_request
		);
		assert_eq!(
			created_cluster_protocol_params.cost_per_get_request,
			cluster_protocol_params.cost_per_get_request
		);

		// Creating cluster with same id should fail
		assert_noop!(
			DdcClusters::create_cluster(
				RuntimeOrigin::signed(cluster_manager_id),
				cluster_id,
				cluster_reserve_id,
				ClusterParams {
					node_provider_auth_contract: Some(auth_contract),
					erasure_coding_required: 4,
					erasure_coding_total: 6,
					replication_total: 3,
				},
				cluster_protocol_params
			),
			Error::<Test>::ClusterAlreadyExists
		);

		// Checking storage
		assert!(Clusters::<Test>::contains_key(cluster_id));
		// Checking that event was emitted
		assert_eq!(System::events().len(), 2);
		System::assert_has_event(Event::ClusterCreated { cluster_id }.into());
		System::assert_last_event(Event::ClusterProtocolParamsSet { cluster_id }.into());
	})
}

#[test]
fn add_join_and_delete_node_works() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);

		let cluster_id = ClusterId::from([1; 20]);
		let cluster_manager_id = AccountId::from([1; 32]);
		let cluster_reserve_id = AccountId::from([2; 32]);
		let node_pub_key = AccountId::from([3; 32]);
		let node_pub_key2 = AccountId::from([4; 32]);
		let customer_deposit_contract = AccountId::from([5; 32]);

		let contract_id = deploy_contract();

		// Cluster doesn't exist
		assert_noop!(
			DdcClusters::add_node(
				RuntimeOrigin::signed(cluster_manager_id.clone()),
				cluster_id,
				NodePubKey::StoragePubKey(node_pub_key.clone()),
				ClusterNodeKind::Genesis
			),
			Error::<Test>::ClusterDoesNotExist
		);
		assert_noop!(
			DdcClusters::join_cluster(
				RuntimeOrigin::signed(cluster_manager_id.clone()),
				cluster_id,
				NodePubKey::StoragePubKey(node_pub_key.clone()),
			),
			Error::<Test>::ClusterDoesNotExist.with_weight(join_cluster_base_weight())
		);

		// Creating 1 cluster should work fine
		assert_ok!(DdcClusters::create_cluster(
			RuntimeOrigin::signed(cluster_manager_id.clone()),
			cluster_id,
			cluster_reserve_id.clone(),
			ClusterParams {
				node_provider_auth_contract: None,
				erasure_coding_required: 4,
				erasure_coding_total: 6,
				replication_total: 3,
			},
			ClusterProtocolParams {
				treasury_share: Perquintill::from_float(0.05),
				validators_share: Perquintill::from_float(0.01),
				cluster_reserve_share: Perquintill::from_float(0.02),
				storage_bond_size: 100,
				storage_chill_delay: 50,
				storage_unbonding_delay: 50,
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
		));

		// Cluster has no auth smart contract
		assert_noop!(
			DdcClusters::join_cluster(
				RuntimeOrigin::signed(cluster_manager_id.clone()),
				cluster_id,
				NodePubKey::StoragePubKey(node_pub_key.clone()),
			),
			Error::<Test>::NodeIsNotAuthorized.with_weight(join_cluster_base_weight())
		);

		// Set an incorrect address for auth contract
		assert_ok!(DdcClusters::set_cluster_params(
			RuntimeOrigin::signed(cluster_manager_id.clone()),
			cluster_id,
			ClusterParams {
				node_provider_auth_contract: Some(cluster_manager_id.clone()),
				erasure_coding_required: 4,
				erasure_coding_total: 6,
				replication_total: 3,
			},
		));

		// Not Cluster Manager
		assert_noop!(
			DdcClusters::add_node(
				RuntimeOrigin::signed(cluster_reserve_id),
				cluster_id,
				NodePubKey::StoragePubKey(node_pub_key.clone()),
				ClusterNodeKind::Genesis
			),
			Error::<Test>::OnlyClusterManager
		);

		// Node doesn't exist
		assert_noop!(
			DdcClusters::add_node(
				RuntimeOrigin::signed(cluster_manager_id.clone()),
				cluster_id,
				NodePubKey::StoragePubKey(node_pub_key.clone()),
				ClusterNodeKind::Genesis
			),
			Error::<Test>::AttemptToAddNonExistentNode
		);
		assert_noop!(
			DdcClusters::join_cluster(
				RuntimeOrigin::signed(cluster_manager_id.clone()),
				cluster_id,
				NodePubKey::StoragePubKey(node_pub_key.clone()),
			),
			Error::<Test>::AttemptToAddNonExistentNode.with_weight(join_cluster_base_weight())
		);

		let storage_node_params = StorageNodeParams {
			mode: StorageNodeMode::Storage,
			host: vec![1u8; 255],
			http_port: 35000u16,
			grpc_port: 25000u16,
			p2p_port: 15000u16,
		};

		// Node created
		assert_ok!(DdcNodes::create_node(
			RuntimeOrigin::signed(cluster_manager_id.clone()),
			NodePubKey::StoragePubKey(node_pub_key.clone()),
			NodeParams::StorageParams(storage_node_params.clone()),
		));

		// Not node provider
		assert_noop!(
			DdcClusters::join_cluster(
				RuntimeOrigin::signed(node_pub_key.clone()),
				cluster_id,
				NodePubKey::StoragePubKey(node_pub_key.clone()),
			),
			Error::<Test>::OnlyNodeProvider.with_weight(join_cluster_base_weight())
		);

		// Set the correct address for auth contract
		assert_ok!(DdcClusters::set_cluster_params(
			RuntimeOrigin::signed(cluster_manager_id.clone()),
			cluster_id,
			ClusterParams {
				node_provider_auth_contract: Some(contract_id),
				erasure_coding_required: 4,
				erasure_coding_total: 6,
				replication_total: 3,
			},
		));

		assert_ok!(DdcClusters::bond_cluster(&cluster_id));

		// Node is not authorized to join
		assert_ok!(DdcNodes::create_node(
			RuntimeOrigin::signed(cluster_manager_id.clone()),
			NodePubKey::StoragePubKey(node_pub_key2.clone()),
			NodeParams::StorageParams(storage_node_params.clone()),
		));
		assert_noop!(
			DdcClusters::join_cluster(
				RuntimeOrigin::signed(cluster_manager_id.clone()),
				cluster_id,
				NodePubKey::StoragePubKey(node_pub_key2.clone()),
			)
			.map_err(|e| e.error),
			Error::<Test>::NodeIsNotAuthorized
		);

		// Node added successfully
		assert_ok!(DdcClusters::add_node(
			RuntimeOrigin::signed(cluster_manager_id.clone()),
			cluster_id,
			NodePubKey::StoragePubKey(node_pub_key.clone()),
			ClusterNodeKind::Genesis
		));

		assert!(<DdcClusters as ClusterManager<AccountId, BlockNumberFor<Test>>>::contains_node(
			&cluster_id,
			&NodePubKey::StoragePubKey(node_pub_key.clone()),
			None
		));
		assert_eq!(
			ClustersNodes::<Test>::get(cluster_id, NodePubKey::StoragePubKey(node_pub_key.clone()))
				.map(|state| state.status),
			Some(ClusterNodeStatus::ValidationSucceeded)
		);
		assert_eq!(
			ClustersNodesStats::<Test>::get(cluster_id).map(|stats| (
				stats.await_validation,
				stats.validation_succeeded,
				stats.validation_failed
			)),
			Some((0, 1, 0))
		);

		// Node already assigned
		assert_noop!(
			DdcClusters::add_node(
				RuntimeOrigin::signed(cluster_manager_id.clone()),
				cluster_id,
				NodePubKey::StoragePubKey(node_pub_key.clone()),
				ClusterNodeKind::Genesis
			),
			Error::<Test>::AttemptToAddAlreadyAssignedNode
		);
		assert_noop!(
			DdcClusters::join_cluster(
				RuntimeOrigin::signed(cluster_manager_id.clone()),
				cluster_id,
				NodePubKey::StoragePubKey(node_pub_key.clone()),
			)
			.map_err(|e| e.error),
			Error::<Test>::AttemptToAddAlreadyAssignedNode
		);

		// Checking that event was emitted
		System::assert_last_event(
			Event::ClusterNodeAdded {
				cluster_id,
				node_pub_key: NodePubKey::StoragePubKey(node_pub_key.clone()),
			}
			.into(),
		);

		// Remove node
		assert_ok!(DdcClusters::remove_node(
			RuntimeOrigin::signed(cluster_manager_id.clone()),
			cluster_id,
			NodePubKey::StoragePubKey(node_pub_key.clone()),
		));

		// Checking that event was emitted
		System::assert_last_event(
			Event::ClusterNodeRemoved {
				cluster_id,
				node_pub_key: NodePubKey::StoragePubKey(node_pub_key.clone()),
			}
			.into(),
		);

		// Remove node should fail
		assert_noop!(
			DdcClusters::remove_node(
				RuntimeOrigin::signed(cluster_manager_id.clone()),
				cluster_id,
				NodePubKey::StoragePubKey(node_pub_key.clone()),
			),
			Error::<Test>::AttemptToRemoveNotAssignedNode
		);

		// Node joined successfully
		assert_ok!(DdcClusters::join_cluster(
			RuntimeOrigin::signed(cluster_manager_id.clone()),
			cluster_id,
			NodePubKey::StoragePubKey(node_pub_key.clone()),
		));

		assert!(<DdcClusters as ClusterManager<AccountId, BlockNumberFor<Test>>>::contains_node(
			&cluster_id,
			&NodePubKey::StoragePubKey(node_pub_key.clone()),
			None
		));
		assert_eq!(
			ClustersNodes::<Test>::get(cluster_id, NodePubKey::StoragePubKey(node_pub_key.clone()))
				.map(|state| state.status),
			Some(ClusterNodeStatus::ValidationSucceeded)
		);
		assert_eq!(
			ClustersNodesStats::<Test>::get(cluster_id).map(|stats| (
				stats.await_validation,
				stats.validation_succeeded,
				stats.validation_failed
			)),
			Some((0, 1, 0))
		);

		// Checking that event was emitted
		System::assert_last_event(
			Event::ClusterNodeAdded {
				cluster_id,
				node_pub_key: NodePubKey::StoragePubKey(node_pub_key.clone()),
			}
			.into(),
		);

		pub const CTOR_SELECTOR: [u8; 4] = hex!("9bae9d5e");

		fn encode_constructor() -> Vec<u8> {
			CTOR_SELECTOR.to_vec()
		}

		fn deploy_contract() -> AccountId {
			let cluster_manager_id = AccountId::from([1; 32]);
			let node_pub_key = AccountId::from([3; 32]);
			// Admin account who deploys the contract.
			let alice = cluster_manager_id;
			let _ = Balances::deposit_creating(&alice, 1_000_000_000_000);

			// Load the contract code.
			let wasm = &include_bytes!("./test_data/node_provider_auth.wasm")[..];
			let wasm_hash = <Test as Config>::Hashing::hash(wasm);
			let contract_args = encode_constructor();

			// Deploy the contract.
			const GAS_LIMIT: polkadot_sdk::frame_support::weights::Weight =
				Weight::from_parts(100_000_000_000, 0).set_proof_size(u64::MAX);
			const ENDOWMENT: Balance = 0;
			Contracts::instantiate_with_code(
				RuntimeOrigin::signed(alice.clone()),
				ENDOWMENT,
				GAS_LIMIT,
				Some(Compact(100)),
				wasm.to_vec(),
				contract_args.clone(),
				vec![],
			)
			.unwrap();

			// Configure worker with the contract address.
			let contract_id = Contracts::contract_address(&alice, &wasm_hash, &contract_args, &[]);

			pub const ADD_DDC_NODE_SELECTOR: [u8; 4] = hex!("7a04093d");
			let node_pub_key = NodePubKey::StoragePubKey(node_pub_key);

			let call_data = {
				// is_authorized(node_provider: AccountId, node: Vec<u8>, node_variant: u8) -> bool
				let args: ([u8; 4], Vec<u8>) =
					(ADD_DDC_NODE_SELECTOR, node_pub_key.encode()[1..].to_vec());
				args.encode()
			};

			let results = Contracts::call(
				RuntimeOrigin::signed(alice),
				contract_id.clone(),
				0,
				GAS_LIMIT,
				None,
				call_data,
			);

			results.unwrap();

			contract_id
		}
	})
}

#[test]
fn set_cluster_params_works() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);

		let cluster_id = ClusterId::from([1; 20]);
		let cluster_manager_id = AccountId::from([1; 32]);
		let cluster_reserve_id = AccountId::from([2; 32]);
		let auth_contract_1 = AccountId::from([3; 32]);
		let auth_contract_2 = AccountId::from([4; 32]);
		let customer_deposit_contract = AccountId::from([5; 32]);

		// Cluster doesn't exist
		assert_noop!(
			DdcClusters::set_cluster_params(
				RuntimeOrigin::signed(cluster_manager_id.clone()),
				cluster_id,
				ClusterParams {
					node_provider_auth_contract: Some(auth_contract_1.clone()),
					erasure_coding_required: 4,
					erasure_coding_total: 6,
					replication_total: 3,
				},
			),
			Error::<Test>::ClusterDoesNotExist
		);

		// Creating 1 cluster should work fine
		assert_ok!(DdcClusters::create_cluster(
			RuntimeOrigin::signed(cluster_manager_id.clone()),
			cluster_id,
			cluster_reserve_id.clone(),
			ClusterParams {
				node_provider_auth_contract: Some(auth_contract_1),
				erasure_coding_required: 4,
				erasure_coding_total: 6,
				replication_total: 3,
			},
			ClusterProtocolParams {
				treasury_share: Perquintill::from_float(0.05),
				validators_share: Perquintill::from_float(0.01),
				cluster_reserve_share: Perquintill::from_float(0.02),
				storage_bond_size: 100,
				storage_chill_delay: 50,
				storage_unbonding_delay: 50,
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
		));

		assert_noop!(
			DdcClusters::set_cluster_params(
				RuntimeOrigin::signed(cluster_reserve_id),
				cluster_id,
				ClusterParams {
					node_provider_auth_contract: Some(auth_contract_2.clone()),
					erasure_coding_required: 4,
					erasure_coding_total: 6,
					replication_total: 3,
				},
			),
			Error::<Test>::OnlyClusterManager
		);

		assert_noop!(
			DdcClusters::set_cluster_params(
				RuntimeOrigin::signed(cluster_manager_id.clone()),
				cluster_id,
				ClusterParams {
					node_provider_auth_contract: Some(auth_contract_2.clone()),
					erasure_coding_required: 1,
					erasure_coding_total: 6,
					replication_total: 3,
				},
			),
			Error::<Test>::ErasureCodingRequiredDidNotMeetMinimum
		);

		assert_noop!(
			DdcClusters::set_cluster_params(
				RuntimeOrigin::signed(cluster_manager_id.clone()),
				cluster_id,
				ClusterParams {
					node_provider_auth_contract: Some(auth_contract_2.clone()),
					erasure_coding_required: 4,
					erasure_coding_total: 1,
					replication_total: 3,
				},
			),
			Error::<Test>::ErasureCodingTotalNotMeetMinimum
		);

		assert_noop!(
			DdcClusters::set_cluster_params(
				RuntimeOrigin::signed(cluster_manager_id.clone()),
				cluster_id,
				ClusterParams {
					node_provider_auth_contract: Some(auth_contract_2.clone()),
					erasure_coding_required: 4,
					erasure_coding_total: 6,
					replication_total: 1,
				},
			),
			Error::<Test>::ReplicationTotalDidNotMeetMinimum
		);

		assert_ok!(DdcClusters::set_cluster_params(
			RuntimeOrigin::signed(cluster_manager_id),
			cluster_id,
			ClusterParams {
				node_provider_auth_contract: Some(auth_contract_2.clone()),
				erasure_coding_required: 4,
				erasure_coding_total: 6,
				replication_total: 3,
			},
		));

		let updated_cluster = Clusters::<Test>::get(cluster_id).unwrap();
		assert_eq!(updated_cluster.props.node_provider_auth_contract, Some(auth_contract_2));
		assert_eq!(updated_cluster.props.erasure_coding_required, 4);
		assert_eq!(updated_cluster.props.erasure_coding_total, 6);
		assert_eq!(updated_cluster.props.replication_total, 3);

		// Checking that event was emitted
		assert_eq!(System::events().len(), 3);
		System::assert_last_event(Event::ClusterParamsSet { cluster_id }.into())
	})
}

#[test]
fn set_last_validated_era_works() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);

		let cluster_id = ClusterId::from([1; 20]);
		let cluster_manager_id = AccountId::from([1; 32]);
		let cluster_reserve_id = AccountId::from([2; 32]);
		let auth_contract_1 = AccountId::from([3; 32]);
		let era_id: EhdEra = 22;
		let customer_deposit_contract = AccountId::from([4; 32]);

		// Cluster doesn't exist
		assert_noop!(
			<DdcClusters as ClusterValidator>::set_last_paid_era(&cluster_id, era_id),
			Error::<Test>::ClusterDoesNotExist
		);

		// Creating 1 cluster should work fine
		assert_ok!(DdcClusters::create_cluster(
			RuntimeOrigin::signed(cluster_manager_id.clone()),
			cluster_id,
			cluster_reserve_id.clone(),
			ClusterParams {
				node_provider_auth_contract: Some(auth_contract_1),
				erasure_coding_required: 4,
				erasure_coding_total: 6,
				replication_total: 3,
			},
			ClusterProtocolParams {
				treasury_share: Perquintill::from_float(0.05),
				validators_share: Perquintill::from_float(0.01),
				cluster_reserve_share: Perquintill::from_float(0.02),
				storage_bond_size: 100,
				storage_chill_delay: 50,
				storage_unbonding_delay: 50,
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
		));

		assert_ok!(<DdcClusters as ClusterValidator>::set_last_paid_era(&cluster_id, era_id));

		let updated_cluster = Clusters::<Test>::get(cluster_id).unwrap();
		assert_eq!(updated_cluster.last_paid_era, era_id);

		// Checking that event was emitted
		assert_eq!(System::events().len(), 3);
		System::assert_last_event(Event::ClusterEraPaid { cluster_id, era_id }.into())
	})
}

#[test]
fn cluster_visitor_works() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);

		let cluster_id = ClusterId::from([1; 20]);
		let cluster_manager_id = AccountId::from([1; 32]);
		let cluster_reserve_id = AccountId::from([2; 32]);
		let auth_contract = AccountId::from([3; 32]);
		let customer_deposit_contract = AccountId::from([4; 32]);

		let cluster_protocol_params = ClusterProtocolParams {
			treasury_share: Perquintill::from_float(0.05),
			validators_share: Perquintill::from_float(0.01),
			cluster_reserve_share: Perquintill::from_float(0.02),
			storage_bond_size: 100,
			storage_chill_delay: 50,
			storage_unbonding_delay: 50,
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

		// Creating 1 cluster should work fine
		assert_ok!(DdcClusters::create_cluster(
			RuntimeOrigin::signed(cluster_manager_id),
			cluster_id,
			cluster_reserve_id.clone(),
			ClusterParams {
				node_provider_auth_contract: Some(auth_contract),
				erasure_coding_required: 4,
				erasure_coding_total: 6,
				replication_total: 3,
			},
			cluster_protocol_params
		));

		assert!(<DdcClusters as ClusterQuery<AccountId>>::cluster_exists(&cluster_id));

		assert_eq!(
			<DdcClusters as ClusterProtocol<AccountId, BlockNumberFor<Test>, BalanceOf<Test>>>::get_bond_size(
				&cluster_id,
				NodeType::Storage
			)
			.unwrap(),
			100u128
		);
		assert_eq!(
			<DdcClusters as ClusterProtocol<AccountId, BlockNumberFor<Test>, BalanceOf<Test>>>::get_bond_size(
				&cluster_id,
				NodeType::Storage
			)
			.unwrap(),
			100u128
		);

		assert_eq!(
			<DdcClusters as ClusterProtocol<AccountId, BlockNumberFor<Test>, BalanceOf<Test>>>::get_pricing_params(
				&cluster_id
			)
			.unwrap(),
			ClusterPricingParams {
				cost_per_mb_stored: 10,
				cost_per_mb_streamed: 10,
				cost_per_put_request: 10,
				cost_per_get_request: 10,
				cost_per_gpu_unit: 0,
				cost_per_cpu_unit: 0,
				cost_per_ram_unit: 0,
			}
		);

		assert_eq!(
			<DdcClusters as ClusterProtocol<AccountId, BlockNumberFor<Test>, BalanceOf<Test>>>::get_fees_params(&cluster_id)
				.unwrap(),
			ClusterFeesParams {
				treasury_share: Perquintill::from_float(0.05),
				validators_share: Perquintill::from_float(0.01),
				cluster_reserve_share: Perquintill::from_float(0.02)
			}
		);

		assert_eq!(
			<DdcClusters as ClusterProtocol<AccountId, BlockNumberFor<Test>, BalanceOf<Test>>>::get_reserve_account_id(
				&cluster_id
			)
			.unwrap(),
			cluster_reserve_id
		);

		assert_eq!(
			<DdcClusters as ClusterProtocol<AccountId, BlockNumberFor<Test>, BalanceOf<Test>>>::get_chill_delay(
				&cluster_id,
				NodeType::Storage
			)
			.unwrap(),
			50
		);
		assert_eq!(
			<DdcClusters as ClusterProtocol<AccountId, BlockNumberFor<Test>, BalanceOf<Test>>>::get_chill_delay(
				&cluster_id,
				NodeType::Storage
			)
			.unwrap(),
			50
		);

		assert_eq!(
			<DdcClusters as ClusterProtocol<AccountId, BlockNumberFor<Test>, BalanceOf<Test>>>::get_unbonding_delay(
				&cluster_id,
				NodeType::Storage
			)
			.unwrap(),
			50
		);
		assert_eq!(
			<DdcClusters as ClusterProtocol<AccountId, BlockNumberFor<Test>, BalanceOf<Test>>>::get_unbonding_delay(
				&cluster_id,
				NodeType::Storage
			)
			.unwrap(),
			50
		);

		assert_eq!(
			<DdcClusters as ClusterProtocol<AccountId, BlockNumberFor<Test>, BalanceOf<Test>>>::get_bonding_params(
				&cluster_id
			)
			.unwrap(),
			ClusterBondingParams::<BlockNumberFor<Test>> {
				storage_bond_size: 100,
				storage_chill_delay: 50,
				storage_unbonding_delay: 50,
			}
		);
	})
}

#[test]
fn cluster_creator_works() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);

		let cluster_id = ClusterId::from([1; 20]);
		let cluster_manager_id = AccountId::from([1; 32]);
		let cluster_reserve_id = AccountId::from([2; 32]);
		let auth_contract = AccountId::from([3; 32]);
		let customer_deposit_contract = AccountId::from([4; 32]);

		let cluster_protocol_params = ClusterProtocolParams {
			treasury_share: Perquintill::from_float(0.05),
			validators_share: Perquintill::from_float(0.01),
			cluster_reserve_share: Perquintill::from_float(0.02),
			storage_bond_size: 100,
			storage_chill_delay: 50,
			storage_unbonding_delay: 50,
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

		assert_ok!(<DdcClusters as ClusterCreator<
			AccountId,
			BlockNumberFor<Test>,
			BalanceOf<Test>,
		>>::create_cluster(
			cluster_id,
			cluster_manager_id,
			cluster_reserve_id,
			ClusterParams {
				node_provider_auth_contract: Some(auth_contract),
				erasure_coding_required: 4,
				erasure_coding_total: 6,
				replication_total: 3,
			},
			cluster_protocol_params,
		));

		assert!(Clusters::<Test>::contains_key(cluster_id));
		assert!(ClustersGovParams::<Test>::contains_key(cluster_id));
	})
}

#[test]
fn every_node_status_keeps_its_encoded_index() {
	assert_eq!(ClusterNodeStatus::AwaitsValidation.encode(), vec![0]);
	assert_eq!(ClusterNodeStatus::ValidationSucceeded.encode(), vec![1]);
	assert_eq!(ClusterNodeStatus::ValidationFailed.encode(), vec![2]);
	for index in 0u8..=2 {
		assert!(ClusterNodeStatus::decode(&mut &[index][..]).is_ok());
	}
}

#[test]
fn nodes_are_no_longer_validated_by_a_call() {
	use polkadot_sdk::frame_support::traits::{GetCallIndex, GetCallName};

	assert!(!Call::<Test>::get_call_names().contains(&"validate_node"));
	assert!(!Call::<Test>::get_call_indices().contains(&4));
}

#[test]
fn cluster_era_paid_keeps_its_encoded_index() {
	let event = Event::<Test>::ClusterEraPaid { cluster_id: ClusterId::from([1; 20]), era_id: 1 };

	assert_eq!(event.encode()[0], 10);
}

fn genesis_cluster() -> ClusterId {
	ClusterId::from([0; 20])
}

fn key(byte: u8) -> AccountId {
	AccountId::from([byte; 32])
}

#[test]
fn a_manager_rotation_changes_the_manager() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		assert_ok!(DdcClusters::set_cluster_manager(
			RuntimeOrigin::signed(key(0)),
			genesis_cluster(),
			key(2)
		));

		assert_eq!(Clusters::<Test>::get(genesis_cluster()).unwrap().manager_id, key(2));
		System::assert_last_event(
			Event::ClusterManagerChanged {
				cluster_id: genesis_cluster(),
				old: key(0),
				new: key(2),
			}
			.into(),
		);
	});
}

#[test]
fn a_manager_rotation_is_refused_for_a_wrong_signer_or_the_same_account() {
	ExtBuilder.build_and_execute(|| {
		assert_noop!(
			DdcClusters::set_cluster_manager(
				RuntimeOrigin::signed(key(1)),
				genesis_cluster(),
				key(2)
			),
			Error::<Test>::OnlyClusterManager
		);
		assert_noop!(
			DdcClusters::set_cluster_manager(
				RuntimeOrigin::signed(key(0)),
				genesis_cluster(),
				key(0)
			),
			Error::<Test>::SameAccount
		);
		assert_noop!(
			DdcClusters::set_cluster_manager(
				RuntimeOrigin::signed(key(0)),
				ClusterId::from([9; 20]),
				key(2)
			),
			Error::<Test>::ClusterDoesNotExist
		);
	});
}

#[test]
fn a_manager_rotation_is_refused_while_cluster_governance_is_ongoing() {
	ExtBuilder.build_and_execute(|| {
		set_governance_ongoing(true);
		assert_noop!(
			DdcClusters::set_cluster_manager(
				RuntimeOrigin::signed(key(0)),
				genesis_cluster(),
				key(2)
			),
			Error::<Test>::ClusterGovernanceOngoing
		);

		set_governance_ongoing(false);
		assert_ok!(DdcClusters::set_cluster_manager(
			RuntimeOrigin::signed(key(0)),
			genesis_cluster(),
			key(2)
		));
	});
}

#[test]
fn a_manager_rotation_is_refused_when_the_new_manager_cannot_spend_the_gas_fee() {
	ExtBuilder.build_and_execute(|| {
		assert_noop!(
			DdcClusters::set_cluster_manager(
				RuntimeOrigin::signed(key(0)),
				genesis_cluster(),
				key(7)
			),
			Error::<Test>::NewManagerUnderfunded
		);

		<Balances as LockableCurrency<AccountId>>::set_lock(
			*b"ddcstake",
			&key(1),
			60,
			polkadot_sdk::frame_support::traits::WithdrawReasons::all(),
		);
		assert_noop!(
			DdcClusters::set_cluster_manager(
				RuntimeOrigin::signed(key(0)),
				genesis_cluster(),
				key(1)
			),
			Error::<Test>::NewManagerUnderfunded
		);

		assert_ok!(DdcClusters::set_cluster_manager(
			RuntimeOrigin::signed(key(0)),
			genesis_cluster(),
			key(2)
		));
	});
}

#[test]
fn a_manager_rotation_is_refused_when_the_new_manager_already_controls_a_bond() {
	ExtBuilder.build_and_execute(|| {
		set_bond(key(2), key(8));
		assert_noop!(
			DdcClusters::set_cluster_manager(
				RuntimeOrigin::signed(key(0)),
				genesis_cluster(),
				key(2)
			),
			Error::<Test>::AccountAlreadyControlsClusterBond
		);
	});
}

#[test]
fn a_reserve_nomination_is_refused_for_a_wrong_signer_the_same_account_or_a_bonded_target() {
	ExtBuilder.build_and_execute(|| {
		assert_noop!(
			DdcClusters::nominate_cluster_reserve(
				RuntimeOrigin::signed(key(1)),
				genesis_cluster(),
				key(2)
			),
			Error::<Test>::OnlyClusterReserve
		);
		assert_noop!(
			DdcClusters::nominate_cluster_reserve(
				RuntimeOrigin::signed(key(0)),
				genesis_cluster(),
				key(0)
			),
			Error::<Test>::SameAccount
		);

		set_bond(key(8), key(2));
		assert_noop!(
			DdcClusters::nominate_cluster_reserve(
				RuntimeOrigin::signed(key(0)),
				genesis_cluster(),
				key(2)
			),
			Error::<Test>::AccountAlreadyBacksClusterBond
		);
	});
}

#[test]
fn a_reserve_nomination_records_the_nominee_and_its_expiry() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		assert_ok!(DdcClusters::nominate_cluster_reserve(
			RuntimeOrigin::signed(key(0)),
			genesis_cluster(),
			key(2)
		));

		assert_eq!(ClusterReserveNominations::<Test>::get(genesis_cluster()), Some((key(2), 11)));
		System::assert_last_event(
			Event::ClusterReserveNominated {
				cluster_id: genesis_cluster(),
				from: key(0),
				to: key(2),
				expires_at: 11,
			}
			.into(),
		);
	});
}

#[test]
fn a_reserve_claim_is_refused_without_a_nomination_or_by_another_account() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		assert_noop!(
			DdcClusters::claim_cluster_reserve(RuntimeOrigin::signed(key(2)), genesis_cluster()),
			Error::<Test>::NoReserveNomination
		);

		assert_ok!(DdcClusters::nominate_cluster_reserve(
			RuntimeOrigin::signed(key(0)),
			genesis_cluster(),
			key(2)
		));
		assert_noop!(
			DdcClusters::claim_cluster_reserve(RuntimeOrigin::signed(key(3)), genesis_cluster()),
			Error::<Test>::NotNominatedReserve
		);
	});
}

#[test]
fn a_reserve_claim_changes_the_reserve_and_clears_the_nomination() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		assert_ok!(DdcClusters::nominate_cluster_reserve(
			RuntimeOrigin::signed(key(0)),
			genesis_cluster(),
			key(2)
		));
		System::set_block_number(11);
		assert_ok!(DdcClusters::claim_cluster_reserve(
			RuntimeOrigin::signed(key(2)),
			genesis_cluster()
		));

		assert_eq!(Clusters::<Test>::get(genesis_cluster()).unwrap().reserve_id, key(2));
		assert_eq!(ClusterReserveNominations::<Test>::get(genesis_cluster()), None);
	});
}

#[test]
fn an_expired_reserve_nomination_cannot_be_claimed_but_can_be_replaced_or_revoked() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		assert_ok!(DdcClusters::nominate_cluster_reserve(
			RuntimeOrigin::signed(key(0)),
			genesis_cluster(),
			key(2)
		));
		System::set_block_number(12);
		assert_noop!(
			DdcClusters::claim_cluster_reserve(RuntimeOrigin::signed(key(2)), genesis_cluster()),
			Error::<Test>::ReserveNominationExpired
		);
		assert_eq!(ClusterReserveNominations::<Test>::get(genesis_cluster()), Some((key(2), 11)));

		assert_ok!(DdcClusters::revoke_cluster_reserve_nomination(
			RuntimeOrigin::signed(key(2)),
			genesis_cluster()
		));
		assert_eq!(ClusterReserveNominations::<Test>::get(genesis_cluster()), None);

		assert_ok!(DdcClusters::nominate_cluster_reserve(
			RuntimeOrigin::signed(key(0)),
			genesis_cluster(),
			key(3)
		));
		System::set_block_number(30);
		assert_ok!(DdcClusters::nominate_cluster_reserve(
			RuntimeOrigin::signed(key(0)),
			genesis_cluster(),
			key(2)
		));
		assert_ok!(DdcClusters::claim_cluster_reserve(
			RuntimeOrigin::signed(key(2)),
			genesis_cluster()
		));
		assert_eq!(Clusters::<Test>::get(genesis_cluster()).unwrap().reserve_id, key(2));
	});
}

#[test]
fn a_reserve_nomination_can_be_revoked_only_by_the_reserve_or_the_nominee() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		assert_noop!(
			DdcClusters::revoke_cluster_reserve_nomination(
				RuntimeOrigin::signed(key(0)),
				genesis_cluster()
			),
			Error::<Test>::NoReserveNomination
		);

		assert_ok!(DdcClusters::nominate_cluster_reserve(
			RuntimeOrigin::signed(key(0)),
			genesis_cluster(),
			key(2)
		));
		assert_noop!(
			DdcClusters::revoke_cluster_reserve_nomination(
				RuntimeOrigin::signed(key(3)),
				genesis_cluster()
			),
			Error::<Test>::NotNominationParty
		);

		assert_ok!(DdcClusters::revoke_cluster_reserve_nomination(
			RuntimeOrigin::signed(key(0)),
			genesis_cluster()
		));
		System::assert_last_event(
			Event::ClusterReserveNominationRevoked {
				cluster_id: genesis_cluster(),
				nominee: key(2),
			}
			.into(),
		);
	});
}

fn join_cluster_base_weight() -> Weight {
	<() as crate::weights::WeightInfo>::join_cluster()
}

fn deploy_auth_contract(wasm: &[u8]) -> AccountId {
	let deployer = key(10);
	let _ = Balances::deposit_creating(&deployer, 1_000_000_000_000);
	assert_ok!(Contracts::instantiate_with_code(
		RuntimeOrigin::signed(deployer.clone()),
		0,
		Weight::from_parts(100_000_000_000, 0).set_proof_size(u64::MAX),
		Some(Compact(100)),
		wasm.to_vec(),
		vec![],
		vec![],
	));
	Contracts::contract_address(&deployer, &<Test as Config>::Hashing::hash(wasm), &[], &[])
}

fn cluster_with_auth_contract(auth_contract: AccountId) -> (ClusterId, AccountId, NodePubKey) {
	let cluster_id = ClusterId::from([7; 20]);
	let cluster_manager_id = key(11);
	let node_provider = key(12);
	let node_pub_key = NodePubKey::StoragePubKey(key(13));
	let _ = Balances::deposit_creating(&node_provider, 1_000_000_000_000);

	assert_ok!(DdcClusters::create_cluster(
		RuntimeOrigin::signed(cluster_manager_id),
		cluster_id,
		key(14),
		ClusterParams {
			node_provider_auth_contract: Some(auth_contract),
			erasure_coding_required: 4,
			erasure_coding_total: 6,
			replication_total: 3,
		},
		ClusterProtocolParams {
			treasury_share: Perquintill::from_float(0.05),
			validators_share: Perquintill::from_float(0.01),
			cluster_reserve_share: Perquintill::from_float(0.02),
			storage_bond_size: 100,
			storage_chill_delay: 50,
			storage_unbonding_delay: 50,
			cost_per_mb_stored: 10,
			cost_per_mb_streamed: 10,
			cost_per_put_request: 10,
			cost_per_get_request: 10,
			cost_per_gpu_unit: 0,
			cost_per_cpu_unit: 0,
			cost_per_ram_unit: 0,
			customer_deposit_contract: key(15),
			min_monthly_yield: 0,
		}
	));
	assert_ok!(DdcClusters::bond_cluster(&cluster_id));
	assert_ok!(DdcNodes::create_node(
		RuntimeOrigin::signed(node_provider.clone()),
		node_pub_key.clone(),
		NodeParams::StorageParams(StorageNodeParams {
			mode: StorageNodeMode::Storage,
			host: vec![1u8; 255],
			http_port: 35000u16,
			grpc_port: 25000u16,
			p2p_port: 15000u16,
		}),
	));

	(cluster_id, node_provider, node_pub_key)
}

#[test]
fn join_cluster_declares_the_auth_contract_call_limit() {
	let declared = Call::<Test>::join_cluster {
		cluster_id: ClusterId::from([7; 20]),
		node_pub_key: NodePubKey::StoragePubKey(key(13)),
	}
	.get_dispatch_info()
	.call_weight;

	assert_eq!(declared, join_cluster_base_weight().saturating_add(EXTENSION_CALL_GAS_LIMIT));
}

#[test]
fn join_cluster_charges_contract_execution() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		let wasm = include_bytes!("./test_data/node_provider_auth_allows_all.wasm");
		let (cluster_id, node_provider, node_pub_key) =
			cluster_with_auth_contract(deploy_auth_contract(wasm));

		let post_info = DdcClusters::join_cluster(
			RuntimeOrigin::signed(node_provider),
			cluster_id,
			node_pub_key.clone(),
		)
		.unwrap();

		let charged = post_info.actual_weight.unwrap();
		assert!(charged.ref_time() > join_cluster_base_weight().ref_time());
		assert!(charged.all_lt(join_cluster_base_weight().saturating_add(EXTENSION_CALL_GAS_LIMIT)));
		assert!(<DdcClusters as ClusterManager<AccountId, BlockNumberFor<Test>>>::contains_node(
			&cluster_id,
			&node_pub_key,
			None
		));
	})
}

#[test]
fn join_cluster_charges_at_most_the_limit_for_a_contract_that_does_not_return() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		let wasm = include_bytes!("./test_data/node_provider_auth_long_running.wasm");
		let (cluster_id, node_provider, node_pub_key) =
			cluster_with_auth_contract(deploy_auth_contract(wasm));

		let error = DdcClusters::join_cluster(
			RuntimeOrigin::signed(node_provider),
			cluster_id,
			node_pub_key.clone(),
		)
		.unwrap_err();

		assert_eq!(error.error, Error::<Test>::NodeAuthContractCallFailed.into());
		let charged = error.post_info.actual_weight.unwrap();
		let declared = join_cluster_base_weight().saturating_add(EXTENSION_CALL_GAS_LIMIT);
		assert!(charged.all_lte(declared));
		assert!(charged.ref_time() >= declared.ref_time() / 10 * 9);
		assert!(!<DdcClusters as ClusterManager<AccountId, BlockNumberFor<Test>>>::contains_node(
			&cluster_id,
			&node_pub_key,
			None
		));
	})
}

#[test]
fn auth_query_is_read_only() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		let wasm = include_bytes!("./test_data/node_provider_auth_writes_storage.wasm");
		let (cluster_id, node_provider, node_pub_key) =
			cluster_with_auth_contract(deploy_auth_contract(wasm));
		DepositPerItem::set(1);

		assert_noop!(
			DdcClusters::join_cluster(
				RuntimeOrigin::signed(node_provider),
				cluster_id,
				node_pub_key.clone(),
			)
			.map_err(|e| e.error),
			Error::<Test>::NodeAuthContractCallFailed
		);
	})
}

const WHITE_LIST_GAS_LIMIT: Weight = Weight::from_parts(100_000_000_000, 1024 * 1024);

fn deploy_white_list(admin: &AccountId) -> AccountId {
	let wasm = include_bytes!("./test_data/node_provider_auth.wasm");
	let constructor = hex!("9bae9d5e").to_vec();
	let _ = Balances::deposit_creating(admin, 1_000_000_000_000);
	assert_ok!(Contracts::instantiate_with_code(
		RuntimeOrigin::signed(admin.clone()),
		0,
		WHITE_LIST_GAS_LIMIT,
		None,
		wasm.to_vec(),
		constructor.clone(),
		vec![],
	));
	Contracts::contract_address(admin, &<Test as Config>::Hashing::hash(wasm), &constructor, &[])
}

fn call_white_list(
	caller: &AccountId,
	contract: &AccountId,
	data: Vec<u8>,
) -> polkadot_sdk::pallet_contracts::ExecReturnValue {
	Contracts::bare_call(
		caller.clone(),
		contract.clone(),
		0,
		WHITE_LIST_GAS_LIMIT,
		None,
		data,
		polkadot_sdk::pallet_contracts::DebugInfo::Skip,
		polkadot_sdk::pallet_contracts::CollectEvents::Skip,
		polkadot_sdk::pallet_contracts::Determinism::Enforced,
	)
	.result
	.unwrap()
}

fn white_list_message(selector: [u8; 4], node_pub_key: &NodePubKey) -> Vec<u8> {
	(selector, node_pub_key.encode()[1..].to_vec()).encode()
}

const ADD_NODE_PUB_KEY: [u8; 4] = hex!("7a04093d");
const REMOVE_NODE_PUB_KEY: [u8; 4] = hex!("ed3668b6");
const HAS_NODE_PUB_KEY: [u8; 4] = hex!("9b868ecf");
const GET_ADMIN: [u8; 4] = hex!("57b8a8a7");

#[test]
fn a_node_listed_by_the_white_list_admin_joins_the_cluster() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		let admin = key(20);
		let contract = deploy_white_list(&admin);
		let (cluster_id, node_provider, node_pub_key) =
			cluster_with_auth_contract(contract.clone());

		let added =
			call_white_list(&admin, &contract, white_list_message(ADD_NODE_PUB_KEY, &node_pub_key));
		assert!(!added.did_revert());
		assert_eq!(added.data, Ok::<Result<(), u8>, u8>(Ok(())).encode());

		let post_info = DdcClusters::join_cluster(
			RuntimeOrigin::signed(node_provider),
			cluster_id,
			node_pub_key.clone(),
		)
		.unwrap();

		assert!(<DdcClusters as ClusterManager<AccountId, BlockNumberFor<Test>>>::contains_node(
			&cluster_id,
			&node_pub_key,
			None
		));
		let contract_gas =
			post_info.actual_weight.unwrap().saturating_sub(join_cluster_base_weight());
		println!(
			"white list is_authorized gas_consumed: ref_time {}, proof_size {}",
			contract_gas.ref_time(),
			contract_gas.proof_size()
		);
		assert!(contract_gas.ref_time() > 0);
		assert!(contract_gas.ref_time().saturating_mul(100) <= EXTENSION_CALL_GAS_LIMIT.ref_time());
		assert!(
			contract_gas.proof_size().saturating_mul(10) <= EXTENSION_CALL_GAS_LIMIT.proof_size()
		);
	})
}

#[test]
fn a_node_the_white_list_does_not_hold_cannot_join_the_cluster() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		let admin = key(20);
		let contract = deploy_white_list(&admin);
		let (cluster_id, node_provider, node_pub_key) =
			cluster_with_auth_contract(contract.clone());
		let other_node = NodePubKey::StoragePubKey(key(21));
		call_white_list(&admin, &contract, white_list_message(ADD_NODE_PUB_KEY, &other_node));

		assert_noop!(
			DdcClusters::join_cluster(
				RuntimeOrigin::signed(node_provider),
				cluster_id,
				node_pub_key.clone(),
			)
			.map_err(|e| e.error),
			Error::<Test>::NodeIsNotAuthorized
		);
	})
}

#[test]
fn a_node_removed_from_the_white_list_can_no_longer_join_the_cluster() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		let admin = key(20);
		let contract = deploy_white_list(&admin);
		let (cluster_id, node_provider, node_pub_key) =
			cluster_with_auth_contract(contract.clone());
		call_white_list(&admin, &contract, white_list_message(ADD_NODE_PUB_KEY, &node_pub_key));

		let removed = call_white_list(
			&admin,
			&contract,
			white_list_message(REMOVE_NODE_PUB_KEY, &node_pub_key),
		);
		assert!(!removed.did_revert());

		assert_noop!(
			DdcClusters::join_cluster(
				RuntimeOrigin::signed(node_provider),
				cluster_id,
				node_pub_key.clone(),
			)
			.map_err(|e| e.error),
			Error::<Test>::NodeIsNotAuthorized
		);
	})
}

#[test]
fn only_the_white_list_admin_changes_the_list() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		let admin = key(20);
		let contract = deploy_white_list(&admin);
		let (cluster_id, node_provider, node_pub_key) =
			cluster_with_auth_contract(contract.clone());

		let admin_answer = call_white_list(&node_provider, &contract, GET_ADMIN.to_vec());
		assert_eq!(admin_answer.data, Ok::<AccountId, u8>(admin.clone()).encode());

		let refused = call_white_list(
			&node_provider,
			&contract,
			white_list_message(ADD_NODE_PUB_KEY, &node_pub_key),
		);
		assert!(refused.did_revert());
		let only_admin: Result<Result<(), u8>, u8> = Ok(Err(0));
		assert_eq!(refused.data, only_admin.encode());

		let listed =
			call_white_list(&admin, &contract, white_list_message(HAS_NODE_PUB_KEY, &node_pub_key));
		assert_eq!(listed.data, Ok::<bool, u8>(false).encode());
		assert_noop!(
			DdcClusters::join_cluster(
				RuntimeOrigin::signed(node_provider),
				cluster_id,
				node_pub_key.clone(),
			)
			.map_err(|e| e.error),
			Error::<Test>::NodeIsNotAuthorized
		);
	})
}

#[test]
fn an_auth_contract_answering_with_an_error_does_not_authorize() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		let wasm = include_bytes!("./test_data/node_provider_auth_answers_error.wasm");
		let (cluster_id, node_provider, node_pub_key) =
			cluster_with_auth_contract(deploy_auth_contract(wasm));

		assert_noop!(
			DdcClusters::join_cluster(
				RuntimeOrigin::signed(node_provider),
				cluster_id,
				node_pub_key.clone(),
			)
			.map_err(|e| e.error),
			Error::<Test>::NodeIsNotAuthorized
		);
	})
}

#[test]
fn an_auth_contract_call_that_reverts_does_not_authorize() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		let wasm = include_bytes!("./test_data/node_provider_auth_reverts.wasm");
		let (cluster_id, node_provider, node_pub_key) =
			cluster_with_auth_contract(deploy_auth_contract(wasm));

		assert_noop!(
			DdcClusters::join_cluster(
				RuntimeOrigin::signed(node_provider),
				cluster_id,
				node_pub_key.clone(),
			)
			.map_err(|e| e.error),
			Error::<Test>::NodeIsNotAuthorized
		);
	})
}

#[test]
fn an_auth_contract_answering_with_an_error_without_reverting_does_not_authorize() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);
		let wasm =
			include_bytes!("./test_data/node_provider_auth_answers_error_without_revert.wasm");
		let (cluster_id, node_provider, node_pub_key) =
			cluster_with_auth_contract(deploy_auth_contract(wasm));

		assert_noop!(
			DdcClusters::join_cluster(
				RuntimeOrigin::signed(node_provider),
				cluster_id,
				node_pub_key.clone(),
			)
			.map_err(|e| e.error),
			Error::<Test>::NodeIsNotAuthorized
		);
	})
}

fn protocol_params_with_shares(
	treasury: Perquintill,
	validators: Perquintill,
	reserve: Perquintill,
) -> ClusterProtocolParams<BalanceOf<Test>, BlockNumberFor<Test>, AccountId> {
	ClusterProtocolParams {
		treasury_share: treasury,
		validators_share: validators,
		cluster_reserve_share: reserve,
		storage_bond_size: 100,
		storage_chill_delay: 50,
		storage_unbonding_delay: 50,
		cost_per_mb_stored: 10,
		cost_per_mb_streamed: 10,
		cost_per_put_request: 10,
		cost_per_get_request: 10,
		cost_per_gpu_unit: 0,
		cost_per_cpu_unit: 0,
		cost_per_ram_unit: 0,
		customer_deposit_contract: key(4),
		min_monthly_yield: 0,
	}
}

fn over_100_percent() -> ClusterProtocolParams<BalanceOf<Test>, BlockNumberFor<Test>, AccountId> {
	protocol_params_with_shares(
		Perquintill::from_percent(50),
		Perquintill::from_percent(30),
		Perquintill::from_percent(20) + Perquintill::from_parts(1),
	)
}

fn exactly_100_percent() -> ClusterProtocolParams<BalanceOf<Test>, BlockNumberFor<Test>, AccountId>
{
	protocol_params_with_shares(
		Perquintill::from_percent(50),
		Perquintill::from_percent(30),
		Perquintill::from_percent(20),
	)
}

fn under_100_percent() -> ClusterProtocolParams<BalanceOf<Test>, BlockNumberFor<Test>, AccountId> {
	protocol_params_with_shares(
		Perquintill::from_percent(10),
		Perquintill::from_percent(20),
		Perquintill::from_percent(20),
	)
}

fn valid_cluster_params() -> ClusterParams<AccountId> {
	ClusterParams {
		node_provider_auth_contract: None,
		erasure_coding_required: 4,
		erasure_coding_total: 6,
		replication_total: 3,
	}
}

#[test]
fn create_cluster_refuses_protocol_shares_over_100_percent() {
	ExtBuilder.build_and_execute(|| {
		System::set_block_number(1);

		assert_noop!(
			DdcClusters::create_cluster(
				RuntimeOrigin::signed(key(1)),
				ClusterId::from([1; 20]),
				key(2),
				valid_cluster_params(),
				over_100_percent(),
			),
			Error::<Test>::ProtocolSharesExceed100Percent
		);
		assert_noop!(
			DdcClusters::create_cluster(
				RuntimeOrigin::signed(key(1)),
				ClusterId::from([1; 20]),
				key(2),
				valid_cluster_params(),
				protocol_params_with_shares(
					Perquintill::one(),
					Perquintill::one(),
					Perquintill::one()
				),
			),
			Error::<Test>::ProtocolSharesExceed100Percent
		);

		assert_ok!(DdcClusters::create_cluster(
			RuntimeOrigin::signed(key(1)),
			ClusterId::from([1; 20]),
			key(2),
			valid_cluster_params(),
			exactly_100_percent(),
		));
		assert_ok!(DdcClusters::create_cluster(
			RuntimeOrigin::signed(key(5)),
			ClusterId::from([2; 20]),
			key(6),
			valid_cluster_params(),
			under_100_percent(),
		));
		assert_eq!(
			ClustersGovParams::<Test>::get(ClusterId::from([1; 20])),
			Some(exactly_100_percent())
		);
	})
}

#[test]
fn the_cluster_creator_refuses_protocol_shares_over_100_percent() {
	ExtBuilder.build_and_execute(|| {
		let create = |cluster: [u8; 20], params| {
			<DdcClusters as ClusterCreator<AccountId, BlockNumberFor<Test>, BalanceOf<Test>>>::create_cluster(
				ClusterId::from(cluster),
				key(1),
				key(2),
				valid_cluster_params(),
				params,
			)
		};

		assert_noop!(create([1; 20], over_100_percent()), Error::<Test>::ProtocolSharesExceed100Percent);
		assert_ok!(create([1; 20], exactly_100_percent()));
		assert_ok!(create([2; 20], under_100_percent()));
	})
}

#[test]
fn a_protocol_update_refuses_shares_over_100_percent_and_keeps_the_stored_params() {
	ExtBuilder.build_and_execute(|| {
		let update = |params| {
			<DdcClusters as ClusterProtocol<AccountId, BlockNumberFor<Test>, BalanceOf<Test>>>::update_cluster_protocol(
				&genesis_cluster(),
				params,
			)
		};
		let stored = ClustersGovParams::<Test>::get(genesis_cluster());
		assert!(stored.is_some());

		assert_noop!(update(over_100_percent()), Error::<Test>::ProtocolSharesExceed100Percent);
		assert_eq!(ClustersGovParams::<Test>::get(genesis_cluster()), stored);

		assert_ok!(update(exactly_100_percent()));
		assert_eq!(ClustersGovParams::<Test>::get(genesis_cluster()), Some(exactly_100_percent()));
		assert_ok!(update(under_100_percent()));
		assert_eq!(ClustersGovParams::<Test>::get(genesis_cluster()), Some(under_100_percent()));
	})
}
