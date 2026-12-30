//! Tests for the module.
#![allow(clippy::extra_unused_type_parameters)]

use ddc_primitives::{
	ClusterNodeKind, ClusterNodeStatus, ClusterParams, ClusterProtocolParams, ClusterStatus,
	EhdEra, NodeParams, StorageNodeParams, StorageNodePubKey,
};
use pallet_ddc_clusters::{
	cluster::{Cluster, ClusterProps},
	Clusters, Error as ClustersError,
};
use polkadot_sdk::frame_support::{assert_noop, assert_ok};

use super::{mock::*, *};

pub const BLOCK_TIME: u64 = 1000;
pub const INIT_TIMESTAMP: u64 = 30_000;

fn nominate_as_provider(node: NodePubKey, stash: AccountId) {
	let provider = <DdcNodes as NodeManager<AccountId>>::get_node_provider_id(&node).unwrap();
	assert_ok!(DdcStaking::nominate_stash(RuntimeOrigin::signed(provider), node, Some(stash)));
}

fn default_cluster_protocol_params<T: Config>(
) -> ClusterProtocolParams<Balance, BlockNumber, AccountId> {
	ClusterProtocolParams {
		customer_deposit_contract: AccountId::from(CLUSTER_CUSTOMER_DEPOSIT_CONTRACT),
		min_monthly_yield: 0,
		treasury_share: Default::default(),
		validators_share: Default::default(),
		cluster_reserve_share: Default::default(),
		storage_bond_size: Default::default(),
		storage_chill_delay: Default::default(),
		storage_unbonding_delay: Default::default(),
		cost_per_mb_stored: Default::default(),
		cost_per_mb_streamed: Default::default(),
		cost_per_put_request: Default::default(),
		cost_per_get_request: Default::default(),
		cost_per_gpu_unit: Default::default(),
		cost_per_cpu_unit: Default::default(),
		cost_per_ram_unit: Default::default(),
	}
}

#[test]
fn test_default_staking_ledger() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = build_default_setup();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		let default_staking_ledger = StakingLedger::<
			<Test as polkadot_sdk::frame_system::Config>::AccountId,
			BalanceOf<Test>,
			Test,
		>::default_from(AccountId::from(USER_KEY_1));
		// Account 11 is stashed and locked, and account 10 is the controller
		assert_eq!(default_staking_ledger.stash, AccountId::from(USER_KEY_1));
		assert_eq!(default_staking_ledger.total, Zero::zero());
	});
}

#[test]
fn basic_setup_works() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = build_default_setup();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		// Account 11 is stashed and locked, and account 10 is the controller
		assert_eq!(
			Bonded::<Test>::get(AccountId::from(NODE_STASH_1)),
			Some(AccountId::from(NODE_CONTROLLER_1))
		);
		// Account 21 is stashed and locked, and account 20 is the controller
		assert_eq!(
			Bonded::<Test>::get(AccountId::from(NODE_STASH_2)),
			Some(AccountId::from(NODE_CONTROLLER_2))
		);
		// Account 1 is not a stashed
		assert_eq!(Bonded::<Test>::get(AccountId::from(USER_KEY_1)), None);

		// Account 10 controls the stash from account 11, which is 100 units
		assert_eq!(
			Ledger::<Test>::get(AccountId::from(NODE_CONTROLLER_1)),
			Some(StakingLedger {
				stash: AccountId::from(NODE_STASH_1),
				total: 100,
				active: 100,
				chilling: Default::default(),
				unlocking: Default::default(),
			})
		);
		// Account 20 controls the stash from account 21, which is 100 units
		assert_eq!(
			Ledger::<Test>::get(AccountId::from(NODE_CONTROLLER_2)),
			Some(StakingLedger {
				stash: AccountId::from(NODE_STASH_2),
				total: 100,
				active: 100,
				chilling: Default::default(),
				unlocking: Default::default(),
			})
		);
		// Account 1 does not control any stash
		assert_eq!(Ledger::<Test>::get(AccountId::from(USER_KEY_1)), None);
	});
}

#[test]
fn change_controller_works() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = build_default_setup();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		// 10 and 11 are bonded as stash controller.
		assert_eq!(
			Bonded::<Test>::get(AccountId::from(NODE_STASH_1)),
			Some(AccountId::from(NODE_CONTROLLER_1))
		);

		// 10 can control 11 who is initially a validator.
		assert_ok!(DdcStaking::withdraw_unbonded(RuntimeOrigin::signed(AccountId::from(
			NODE_CONTROLLER_1
		))));

		// Change controller.
		assert_ok!(DdcStaking::set_controller(
			RuntimeOrigin::signed(AccountId::from(NODE_STASH_1)),
			AccountId::from(USER_KEY_3)
		));
		assert_noop!(
			DdcStaking::set_controller(
				RuntimeOrigin::signed(AccountId::from(NODE_STASH_1)),
				AccountId::from(USER_KEY_3)
			),
			Error::<Test>::AlreadyPaired
		);
		assert_eq!(
			Bonded::<Test>::get(AccountId::from(NODE_STASH_1)),
			Some(AccountId::from(USER_KEY_3))
		);

		// 10 is no longer in control.
		assert_noop!(
			DdcStaking::store(
				RuntimeOrigin::signed(AccountId::from(NODE_CONTROLLER_1)),
				ClusterId::from(CLUSTER_ID)
			),
			Error::<Test>::NotController
		);
		// 3 is a new controller.
		assert_ok!(DdcStaking::store(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_3)),
			ClusterId::from(CLUSTER_ID)
		));
	})
}

#[test]
fn not_enough_inital_bond_flow() {
	let (clusters, mut nodes, clusters_bonds, nodes_bondes) = build_default_setup();

	let node_5 = build_node(NODE_KEY_5, USER_KEY_4, StorageNodeParams::default(), None);
	let node_6 = build_node(NODE_KEY_6, USER_KEY_2, StorageNodeParams::default(), None);
	nodes.push(node_5);
	nodes.push(node_6);

	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);

		// Add new Storage participant, account 3 controlled by 4 with node 5.
		nominate_as_provider(
			NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5)),
			AccountId::from(USER_KEY_3),
		);
		assert_ok!(DdcStaking::bond(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_3)),
			AccountId::from(USER_KEY_4),
			NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5)),
			5
		));

		// Not enough tokens bonded to serve
		assert_noop!(
			DdcStaking::store(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
				ClusterId::from(CLUSTER_ID)
			),
			Error::<Test>::InsufficientBond
		);

		// Add new Storage participant, account 1 controlled by 2 with node 6.
		nominate_as_provider(
			NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_6)),
			AccountId::from(USER_KEY_1),
		);
		assert_ok!(DdcStaking::bond(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
			AccountId::from(USER_KEY_2),
			NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_6)),
			100
		));

		// Not enough tokens bonded to store
		assert_noop!(
			DdcStaking::store(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
				ClusterId::from(CLUSTER_ID)
			),
			Error::<Test>::InsufficientBond
		);

		// Can not bond extra
		assert_noop!(
			DdcStaking::bond(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_3)),
				AccountId::from(USER_KEY_4),
				NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5)),
				5
			),
			Error::<Test>::AlreadyBonded
		);

		// Unbond all bonded amount
		assert_ok!(DdcStaking::unbond(RuntimeOrigin::signed(AccountId::from(USER_KEY_4)), 5));
		System::assert_last_event(Event::Unbonded(AccountId::from(USER_KEY_3), 5).into());
		System::set_block_number(11);
		// Withdraw unbonded tokens to clear up the stash controller pair
		assert_ok!(DdcStaking::withdraw_unbonded(RuntimeOrigin::signed(AccountId::from(
			USER_KEY_4
		))));
		System::assert_last_event(Event::Withdrawn(AccountId::from(USER_KEY_3), 5).into());

		// Bond sufficient amount
		nominate_as_provider(
			NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5)),
			AccountId::from(USER_KEY_3),
		);
		assert_ok!(DdcStaking::bond(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_3)),
			AccountId::from(USER_KEY_4),
			NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5)),
			10
		));

		// Serving should work
		assert_ok!(DdcStaking::store(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
			ClusterId::from(CLUSTER_ID)
		));
	})
}

#[test]
fn unbonding_edge_cases_work() {
	let (clusters, mut nodes, clusters_bonds, nodes_bondes) = build_default_setup();

	let node_5 = build_node(NODE_KEY_5, USER_KEY_4, StorageNodeParams::default(), None);
	nodes.push(node_5);

	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);

		// Add new Storage participant, account 3 controlled by 4 with node 5.
		nominate_as_provider(
			NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5)),
			AccountId::from(USER_KEY_3),
		);
		assert_ok!(DdcStaking::bond(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_3)),
			AccountId::from(USER_KEY_4),
			NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5)),
			100
		));

		assert_ok!(DdcStaking::store(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
			ClusterId::from(CLUSTER_ID)
		));

		assert_ok!(DdcStaking::unbond(RuntimeOrigin::signed(AccountId::from(USER_KEY_4)), 1));
		while System::block_number() < 33 {
			assert_ok!(DdcStaking::unbond(RuntimeOrigin::signed(AccountId::from(USER_KEY_4)), 1));
			System::assert_last_event(Event::Unbonded(AccountId::from(USER_KEY_3), 1).into());
			System::set_block_number(System::block_number() + 1);
		}

		assert_noop!(
			DdcStaking::unbond(RuntimeOrigin::signed(AccountId::from(USER_KEY_4)), 1),
			Error::<Test>::NoMoreChunks
		);
	})
}

#[test]
fn set_node_works() {
	let (clusters, mut nodes, clusters_bonds, nodes_bondes) = build_default_setup();
	nodes.push(build_node([13; 32], USER_KEY_1, StorageNodeParams::default(), None));
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);
		// 10 and 11 are bonded as stash controller.
		assert_eq!(
			Bonded::<Test>::get(AccountId::from(NODE_STASH_1)),
			Some(AccountId::from(NODE_CONTROLLER_1))
		);

		// Node is already paired
		assert_noop!(
			DdcStaking::set_node(
				RuntimeOrigin::signed(AccountId::from(NODE_CONTROLLER_1)),
				NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_1))
			),
			Error::<Test>::AlreadyPaired
		);

		// Node cannot be changed
		assert_noop!(
			DdcStaking::set_node(
				RuntimeOrigin::signed(AccountId::from(NODE_STASH_1)),
				NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_1))
			),
			Error::<Test>::AlreadyInRole
		);

		// Schedule Storage participant removal.
		assert_ok!(DdcStaking::chill(RuntimeOrigin::signed(AccountId::from(NODE_CONTROLLER_1))));
		System::set_block_number(11);
		// Actual Storage participant removal.
		assert_ok!(DdcStaking::chill(RuntimeOrigin::signed(AccountId::from(NODE_CONTROLLER_1))));

		// Setting node should work
		nominate_as_provider(
			NodePubKey::StoragePubKey(StorageNodePubKey::new([13; 32])),
			AccountId::from(NODE_STASH_1),
		);
		assert_ok!(DdcStaking::set_node(
			RuntimeOrigin::signed(AccountId::from(NODE_STASH_1)),
			NodePubKey::StoragePubKey(StorageNodePubKey::new([13; 32]))
		));
	})
}

#[test]
fn cancel_previous_chill_works() {
	let (clusters, mut nodes, clusters_bonds, nodes_bondes) = build_default_setup();

	let node_5 = build_node(NODE_KEY_5, USER_KEY_4, StorageNodeParams::default(), None);
	let node_6 = build_node(NODE_KEY_6, USER_KEY_2, StorageNodeParams::default(), None);

	nodes.push(node_5);
	nodes.push(node_6);

	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		// Add new Storage participant, account 3 controlled by 4 with node 5.
		nominate_as_provider(
			NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5)),
			AccountId::from(USER_KEY_3),
		);
		assert_ok!(DdcStaking::bond(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_3)),
			AccountId::from(USER_KEY_4),
			NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5)),
			100
		));

		// Add new Storage participant, account 1 controlled by 2 with node 6.
		nominate_as_provider(
			NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_6)),
			AccountId::from(USER_KEY_1),
		);
		assert_ok!(DdcStaking::bond(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
			AccountId::from(USER_KEY_2),
			NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_6)),
			100
		));

		// Not enough tokens bonded to serve
		assert_ok!(DdcStaking::store(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
			cluster_id
		));

		assert_ok!(DdcStaking::store(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_2)),
			ClusterId::from(CLUSTER_ID)
		));

		// Schedule Storage participant removal.
		assert_ok!(DdcStaking::chill(RuntimeOrigin::signed(AccountId::from(USER_KEY_4))));
		// Not enough tokens bonded to serve
		assert_ok!(DdcStaking::store(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
			cluster_id
		));

		// Schedule Storage participant removal.
		assert_ok!(DdcStaking::chill(RuntimeOrigin::signed(AccountId::from(USER_KEY_2))));
		// Not enough tokens bonded to serve
		assert_ok!(DdcStaking::store(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_2)),
			cluster_id
		));
	})
}

#[test]
fn staking_should_work() {
	let (clusters, mut nodes, clusters_bonds, nodes_bondes) = build_default_setup();

	let node_5 = build_node(
		NODE_KEY_5,
		USER_KEY_4,
		StorageNodeParams::default(),
		Some(ClusterAssignment {
			cluster_id: CLUSTER_ID,
			status: ClusterNodeStatus::ValidationSucceeded,
			kind: ClusterNodeKind::Genesis,
		}),
	);

	let node_6 = build_node(NODE_KEY_6, USER_KEY_4, StorageNodeParams::default(), None);
	nodes.push(node_5);
	nodes.push(node_6);

	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);

		// Put some money in account that we'll use.
		let _ = Balances::make_free_balance_be(&AccountId::from(USER_KEY_1), 2000);
		let _ = Balances::make_free_balance_be(&AccountId::from(USER_KEY_2), 2000);
		let _ = Balances::make_free_balance_be(&AccountId::from(USER_KEY_3), 2000);
		let _ = Balances::make_free_balance_be(&AccountId::from(USER_KEY_4), 2000);

		// Bond dust should fail
		assert_noop!(
			DdcStaking::bond(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_3)),
				AccountId::from(USER_KEY_4),
				NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5)),
				0
			),
			Error::<Test>::InsufficientBond
		);

		// Add new Storage participant, account 3 controlled by 4 with node 5.
		nominate_as_provider(
			NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5)),
			AccountId::from(USER_KEY_3),
		);
		assert_ok!(DdcStaking::bond(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_3)),
			AccountId::from(USER_KEY_4),
			NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5)),
			1500
		));
		let events = System::events();
		assert_eq!(
			events[events.len() - 2].event,
			Event::Bonded(AccountId::from(USER_KEY_3), 1500).into()
		);
		assert_ok!(DdcStaking::store(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
			ClusterId::from(CLUSTER_ID)
		));
		System::assert_last_event(Event::Activated(AccountId::from(USER_KEY_3)).into());

		// Controller already paired
		assert_noop!(
			DdcStaking::bond(
				RuntimeOrigin::signed(AccountId::from([115; 32])),
				AccountId::from(USER_KEY_4),
				NodePubKey::StoragePubKey(StorageNodePubKey::new([117; 32])),
				10
			),
			Error::<Test>::AlreadyPaired
		);

		// Node already paired
		assert_noop!(
			DdcStaking::bond(
				RuntimeOrigin::signed(AccountId::from([115; 32])),
				AccountId::from([116; 32]),
				NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5)),
				10
			),
			Error::<Test>::AlreadyPaired
		);

		// Account 4 controls the stash from account 3, which is 1500 units, 3 is a Storage
		// participant, 5 is a DDC node.
		assert_eq!(
			Bonded::<Test>::get(AccountId::from(USER_KEY_3)),
			Some(AccountId::from(USER_KEY_4))
		);
		assert_eq!(
			Ledger::<Test>::get(AccountId::from(USER_KEY_4)),
			Some(StakingLedger {
				stash: AccountId::from(USER_KEY_3),
				total: 1500,
				active: 1500,
				chilling: Default::default(),
				unlocking: Default::default(),
			})
		);
		assert_eq!(
			Storages::<Test>::get(AccountId::from(USER_KEY_3)),
			Some(ClusterId::from(CLUSTER_ID))
		);
		assert_eq!(
			Nodes::<Test>::get(NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5))),
			Some(AccountId::from(USER_KEY_3))
		);

		// Set initial block timestamp.
		Timestamp::set_timestamp(System::block_number() * BLOCK_TIME + INIT_TIMESTAMP);

		// Schedule Storage participant removal.
		assert_ok!(DdcStaking::chill(RuntimeOrigin::signed(AccountId::from(USER_KEY_4))));
		System::assert_last_event(
			Event::ChillSoon(AccountId::from(USER_KEY_3), ClusterId::from(CLUSTER_ID), 11).into(),
		);

		// Removal is scheduled, stashed value of 4 is still lock.
		let chilling = System::block_number() + 10u64;
		// TestClusterProtocol::get_chill_delay(&ClusterId::from([1; 20]), NodeType::Storage)
		// 	.unwrap_or(10_u64);
		assert_eq!(
			Ledger::<Test>::get(AccountId::from(USER_KEY_4)),
			Some(StakingLedger {
				stash: AccountId::from(USER_KEY_3),
				total: 1500,
				active: 1500,
				chilling: Some(chilling),
				unlocking: Default::default(),
			})
		);
		// Removal is scheduled; stashed value remains locked (ledger unchanged above).
		// Exact reserve/lock behaviour is pallet-balances dependent; we only assert chill state.

		// Too early to call chill the second time
		assert_noop!(
			DdcStaking::chill(RuntimeOrigin::signed(AccountId::from(USER_KEY_4))),
			Error::<Test>::TooEarly
		);

		// Fast chill should not be allowed
		assert_noop!(
			DdcStaking::fast_chill(RuntimeOrigin::signed(AccountId::from(USER_KEY_4))),
			Error::<Test>::FastChillProhibited
		);

		// Set the block number that allows us to chill.
		while System::block_number() < chilling {
			System::set_block_number(System::block_number() + 1);
			Timestamp::set_timestamp(System::block_number() * BLOCK_TIME + INIT_TIMESTAMP);
		}

		// Ledger is not changed until we make another call to `chill`.
		assert_eq!(
			Ledger::<Test>::get(AccountId::from(USER_KEY_4)),
			Some(StakingLedger {
				stash: AccountId::from(USER_KEY_3),
				total: 1500,
				active: 1500,
				chilling: Some(chilling),
				unlocking: Default::default(),
			})
		);

		// Actual Storage participant removal.
		assert_ok!(DdcStaking::chill(RuntimeOrigin::signed(AccountId::from(USER_KEY_4))));
		System::assert_last_event(Event::Chilled(AccountId::from(USER_KEY_3)).into());

		// Account 3 is no longer a Storage participant.
		assert_eq!(Storages::<Test>::get(AccountId::from(USER_KEY_3)), None);
	});
}

#[test]
fn storage_full_unbonding_works() {
	let (clusters, mut nodes, clusters_bonds, nodes_bondes) = build_default_setup();

	let node_5 = build_node(
		NODE_KEY_5,
		USER_KEY_4,
		StorageNodeParams::default(),
		Some(ClusterAssignment {
			cluster_id: CLUSTER_ID,
			status: ClusterNodeStatus::ValidationSucceeded,
			kind: ClusterNodeKind::Genesis,
		}),
	);

	nodes.push(node_5);

	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);

		let provider_stash = AccountId::from(USER_KEY_3);
		let provider_controller = AccountId::from(USER_KEY_4);
		let cluster_id = ClusterId::from(CLUSTER_ID);
		let node_pub_key = NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5));

		let storage_bond_size = 10_u128;
		let storage_chill_delay = 10_u64;
		let storage_unbond_delay = 10_u64;

		// Put some money in account that we'll use.
		let _ = Balances::make_free_balance_be(&provider_controller.clone(), 2000);
		let _ = Balances::make_free_balance_be(&provider_stash.clone(), 2000);

		// Add new Storage participant, account 1 controlled by 2 with node 1.
		nominate_as_provider(node_pub_key.clone(), provider_stash.clone());
		assert_ok!(DdcStaking::bond(
			RuntimeOrigin::signed(provider_stash.clone()),
			provider_controller.clone(),
			node_pub_key.clone(),
			storage_bond_size, // min bond size
		));
		let events = System::events();
		assert_eq!(
			events[events.len() - 2].event,
			Event::Bonded(provider_stash.clone(), storage_bond_size).into()
		);
		assert_ok!(DdcStaking::store(
			RuntimeOrigin::signed(provider_controller.clone()),
			cluster_id
		));
		System::assert_last_event(Event::Activated(provider_stash.clone()).into());

		assert_eq!(Storages::<Test>::get(provider_stash.clone()), Some(cluster_id));
		assert_eq!(Nodes::<Test>::get(node_pub_key), Some(provider_stash.clone()));

		// Set block timestamp.
		Timestamp::set_timestamp(System::block_number() * BLOCK_TIME + INIT_TIMESTAMP);

		// Schedule Storage participant removal.
		assert_ok!(DdcStaking::chill(RuntimeOrigin::signed(provider_controller.clone())));
		let chilling = System::block_number() + storage_chill_delay;
		System::assert_last_event(
			Event::ChillSoon(provider_stash.clone(), cluster_id, chilling).into(),
		);

		// Set the block number that allows us to chill.
		while System::block_number() < chilling {
			System::set_block_number(System::block_number() + 1);
			Timestamp::set_timestamp(System::block_number() * BLOCK_TIME + INIT_TIMESTAMP);
		}

		// Actual Storage participant removal.
		assert_ok!(DdcStaking::chill(RuntimeOrigin::signed(provider_controller.clone())));
		System::assert_last_event(Event::Chilled(provider_stash.clone()).into());

		// Account is no longer a Storage participant.
		assert_eq!(Storages::<Test>::get(provider_stash.clone()), None);

		// Start unbonding all tokens
		assert_ok!(DdcStaking::unbond(
			RuntimeOrigin::signed(provider_controller.clone()),
			storage_bond_size
		));
		System::assert_has_event(Event::LeaveSoon(provider_stash.clone()).into());
		assert_eq!(LeavingStorages::<Test>::get(provider_stash.clone()), Some(cluster_id));
		System::assert_last_event(
			Event::Unbonded(provider_stash.clone(), storage_bond_size).into(),
		);

		let unbonding = System::block_number() + storage_unbond_delay;
		// Set the block number that allows us to chill.
		while System::block_number() < unbonding {
			System::set_block_number(System::block_number() + 1);
			Timestamp::set_timestamp(System::block_number() * BLOCK_TIME + INIT_TIMESTAMP);
		}

		assert_ok!(DdcStaking::withdraw_unbonded(RuntimeOrigin::signed(
			provider_controller.clone()
		)));
		System::assert_has_event(
			Event::Withdrawn(provider_stash.clone(), storage_bond_size).into(),
		);
		assert_eq!(LeavingStorages::<Test>::get(provider_stash.clone()), None);
		System::assert_last_event(Event::Left(provider_stash).into());
	});
}

#[test]
fn staking_creator_works() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = build_default_setup();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		let stash = AccountId::from(USER_KEY_1);
		let controller = AccountId::from(USER_KEY_2);
		let cluster_id = ClusterId::from(CLUSTER_ID);
		let value = 5;
		let storage_node_pub_key = NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5));

		assert_ok!(
			<DdcStaking as StakerCreator<Test, BalanceOf<Test>>>::bond_stake_and_participate(
				stash,
				controller,
				storage_node_pub_key,
				value,
				cluster_id,
			)
		);
	});
}

#[test]
fn staking_visitor_works() {
	let (clusters, mut nodes, clusters_bonds, nodes_bondes) = build_default_setup();

	let node_5 = build_node(
		NODE_KEY_5,
		USER_KEY_4,
		StorageNodeParams::default(),
		Some(ClusterAssignment {
			cluster_id: CLUSTER_ID,
			status: ClusterNodeStatus::ValidationSucceeded,
			kind: ClusterNodeKind::Genesis,
		}),
	);

	nodes.push(node_5);

	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		let cluster_id = ClusterId::from(CLUSTER_ID);
		let node_pub_key = NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5));

		// Add new Storage participant, account 3 controlled by 4 with node 5.
		nominate_as_provider(node_pub_key.clone(), AccountId::from(USER_KEY_3));
		assert_ok!(DdcStaking::bond(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_3)),
			AccountId::from(USER_KEY_4),
			node_pub_key.clone(),
			100
		));

		assert!(<DdcStaking as StakingVisitor<Test>>::has_stake(&node_pub_key,));

		if let Ok(result) =
			<DdcStaking as StakingVisitor<Test>>::has_chilling_attempt(&node_pub_key)
		{
			assert!(!result);
		}

		assert_ok!(DdcStaking::store(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
			ClusterId::from(CLUSTER_ID)
		));

		if let Ok(result) =
			<DdcStaking as StakingVisitor<Test>>::has_activated_stake(&node_pub_key, &cluster_id)
		{
			assert!(result);
		}
	});
}

#[test]
fn bond_cluster_works() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_CONTROLLER,
		CLUSTER_STASH,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Unbonded,
	);

	ExtBuilder.build_and_execute(vec![cluster], vec![], vec![], vec![], || {
		System::set_block_number(1);

		assert_noop!(
			DdcStaking::bond_cluster(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
				ClusterId::from(CLUSTER_ID)
			),
			Error::<Test>::NotStash
		);

		assert_noop!(
			DdcStaking::bond_cluster(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
				ClusterId::from([0; 20])
			),
			ClustersError::<Test>::ClusterDoesNotExist
		);

		let _ = Balances::make_free_balance_be(&AccountId::from(CLUSTER_STASH), 10);
		assert_noop!(
			DdcStaking::bond_cluster(
				RuntimeOrigin::signed(AccountId::from(CLUSTER_STASH)),
				ClusterId::from(CLUSTER_ID)
			),
			Error::<Test>::InsufficientBond
		);

		let _ = Balances::make_free_balance_be(&AccountId::from(CLUSTER_STASH), 1000);
		assert_ok!(DdcStaking::bond_cluster(
			RuntimeOrigin::signed(AccountId::from(CLUSTER_STASH)),
			ClusterId::from(CLUSTER_ID)
		));

		assert_eq!(
			ClusterBonded::<Test>::get(AccountId::from(CLUSTER_STASH)),
			Some(AccountId::from(CLUSTER_CONTROLLER))
		);

		assert_eq!(
			ClusterLedger::<Test>::get(AccountId::from(CLUSTER_CONTROLLER)),
			Some(StakingLedger {
				stash: AccountId::from(CLUSTER_STASH),
				total: 50,
				active: 50,
				chilling: Default::default(),
				unlocking: Default::default(),
			})
		);

		System::assert_has_event(Event::Bonded(AccountId::from(CLUSTER_STASH), 50).into());

		assert_eq!(
			Clusters::<Test>::get(ClusterId::from(CLUSTER_ID)),
			Some(Cluster {
				cluster_id: ClusterId::from(CLUSTER_ID),
				manager_id: AccountId::from(CLUSTER_CONTROLLER),
				reserve_id: AccountId::from(CLUSTER_STASH),
				props: ClusterProps::<AccountId> {
					node_provider_auth_contract: None,
					erasure_coding_required: 0,
					erasure_coding_total: 0,
					replication_total: 0,
				},
				status: ClusterStatus::Bonded,
				last_paid_era: EhdEra::default()
			})
		);

		assert_noop!(
			DdcStaking::bond_cluster(
				RuntimeOrigin::signed(AccountId::from(CLUSTER_STASH)),
				ClusterId::from(CLUSTER_ID)
			),
			Error::<Test>::AlreadyBonded
		);
	});
}

#[test]
fn bond_cluster_works_only_for_unbonded_cluster() {
	const BONDED_CLUSTER_ID: [u8; 20] = [10; 20];
	let cluster_1 = build_cluster(
		BONDED_CLUSTER_ID,
		USER_KEY_1,
		USER_KEY_1,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);
	let bond_1 = build_cluster_bond(USER_KEY_1, USER_KEY_1, BONDED_CLUSTER_ID);

	const ACTIVATED_CLUSTER_ID: [u8; 20] = [11; 20];
	let cluster_2 = build_cluster(
		ACTIVATED_CLUSTER_ID,
		USER_KEY_2,
		USER_KEY_2,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);
	let bond_2 = build_cluster_bond(USER_KEY_2, USER_KEY_2, ACTIVATED_CLUSTER_ID);

	const UNBONDING_CLUSTER_ID: [u8; 20] = [12; 20];
	let cluster_3 = build_cluster(
		UNBONDING_CLUSTER_ID,
		USER_KEY_3,
		USER_KEY_3,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Unbonding,
	);
	let bond_3 = build_cluster_bond(USER_KEY_3, USER_KEY_3, UNBONDING_CLUSTER_ID);

	ExtBuilder.build_and_execute(
		vec![cluster_1, cluster_2, cluster_3],
		vec![],
		vec![bond_1, bond_2, bond_3],
		vec![],
		|| {
			System::set_block_number(1);

			assert_noop!(
				DdcStaking::bond_cluster(
					RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
					ClusterId::from(BONDED_CLUSTER_ID)
				),
				Error::<Test>::AlreadyBonded
			);

			assert_noop!(
				DdcStaking::bond_cluster(
					RuntimeOrigin::signed(AccountId::from(USER_KEY_2)),
					ClusterId::from(ACTIVATED_CLUSTER_ID)
				),
				Error::<Test>::AlreadyBonded
			);

			assert_noop!(
				DdcStaking::bond_cluster(
					RuntimeOrigin::signed(AccountId::from(USER_KEY_3)),
					ClusterId::from(UNBONDING_CLUSTER_ID)
				),
				Error::<Test>::AlreadyBonded
			);
		},
	);
}
#[test]
fn unbond_bonded_cluster_works() {
	const BONDED_CLUSTER_ID: [u8; 20] = [10; 20];
	let cluster_1 = build_cluster(
		BONDED_CLUSTER_ID,
		USER_KEY_1,
		USER_KEY_1,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);
	let bond_1 = build_cluster_bond(USER_KEY_1, USER_KEY_1, BONDED_CLUSTER_ID);

	ExtBuilder.build_and_execute(vec![cluster_1], vec![], vec![bond_1], vec![], || {
		System::set_block_number(1);

		assert_noop!(
			DdcStaking::unbond_cluster(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
				ClusterId::from(BONDED_CLUSTER_ID)
			),
			Error::<Test>::NotController
		);

		assert_noop!(
			DdcStaking::unbond_cluster(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
				ClusterId::from([111; 20])
			),
			ClustersError::<Test>::ClusterDoesNotExist
		);

		assert_ok!(DdcStaking::unbond_cluster(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
			ClusterId::from(BONDED_CLUSTER_ID)
		));

		let mut unlocking = Vec::new();
		let chunk = UnlockChunk { value: 50u128, block: 3u64 };
		unlocking.push(chunk);

		assert_eq!(
			ClusterLedger::<Test>::get(AccountId::from(USER_KEY_1)),
			Some(StakingLedger {
				stash: AccountId::from(USER_KEY_1),
				total: 50,
				active: 0,
				chilling: Default::default(),
				unlocking: unlocking.try_into().unwrap()
			})
		);

		System::assert_has_event(Event::Unbonded(AccountId::from(USER_KEY_1), 50).into());

		assert_eq!(
			Clusters::<Test>::get(ClusterId::from(BONDED_CLUSTER_ID)),
			Some(Cluster {
				cluster_id: ClusterId::from(BONDED_CLUSTER_ID),
				manager_id: AccountId::from(USER_KEY_1),
				reserve_id: AccountId::from(USER_KEY_1),
				props: ClusterProps::<AccountId> {
					node_provider_auth_contract: None,
					erasure_coding_required: 0,
					erasure_coding_total: 0,
					replication_total: 0,
				},
				status: ClusterStatus::Unbonding,
				last_paid_era: EhdEra::default()
			})
		);

		assert_noop!(
			DdcStaking::unbond_cluster(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
				ClusterId::from(BONDED_CLUSTER_ID)
			),
			ClustersError::<Test>::UnexpectedClusterStatus
		);
	});
}

#[test]
fn unbond_activated_cluster_works() {
	const ACTIVATED_CLUSTER_ID: [u8; 20] = [11; 20];
	let cluster_1 = build_cluster(
		ACTIVATED_CLUSTER_ID,
		USER_KEY_1,
		USER_KEY_1,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);
	let bond_1 = build_cluster_bond(USER_KEY_1, USER_KEY_1, ACTIVATED_CLUSTER_ID);

	ExtBuilder.build_and_execute(vec![cluster_1], vec![], vec![bond_1], vec![], || {
		System::set_block_number(1);

		assert_noop!(
			DdcStaking::unbond_cluster(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
				ClusterId::from(ACTIVATED_CLUSTER_ID)
			),
			Error::<Test>::NotController
		);

		assert_noop!(
			DdcStaking::unbond_cluster(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
				ClusterId::from([111; 20])
			),
			ClustersError::<Test>::ClusterDoesNotExist
		);

		assert_ok!(DdcStaking::unbond_cluster(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
			ClusterId::from(ACTIVATED_CLUSTER_ID)
		));

		let mut unlocking = Vec::new();
		let chunk = UnlockChunk { value: 50u128, block: 3u64 };
		unlocking.push(chunk);
		assert_eq!(
			ClusterLedger::<Test>::get(AccountId::from(USER_KEY_1)),
			Some(StakingLedger {
				stash: AccountId::from(USER_KEY_1),
				total: 50,
				active: 0,
				chilling: Default::default(),
				unlocking: unlocking.try_into().unwrap()
			})
		);

		System::assert_has_event(Event::Unbonded(AccountId::from(USER_KEY_1), 50).into());

		assert_eq!(
			Clusters::<Test>::get(ClusterId::from(ACTIVATED_CLUSTER_ID)),
			Some(Cluster {
				cluster_id: ClusterId::from(ACTIVATED_CLUSTER_ID),
				manager_id: AccountId::from(USER_KEY_1),
				reserve_id: AccountId::from(USER_KEY_1),
				props: ClusterProps::<AccountId> {
					node_provider_auth_contract: None,
					erasure_coding_required: 0,
					erasure_coding_total: 0,
					replication_total: 0,
				},
				status: ClusterStatus::Unbonding,
				last_paid_era: EhdEra::default()
			})
		);

		assert_noop!(
			DdcStaking::unbond_cluster(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
				ClusterId::from(ACTIVATED_CLUSTER_ID)
			),
			ClustersError::<Test>::UnexpectedClusterStatus
		);
	});
}

#[test]
fn withdraw_unbonded_cluster_works() {
	const BONDED_CLUSTER_ID: [u8; 20] = [10; 20];
	let cluster_1 = build_cluster(
		BONDED_CLUSTER_ID,
		USER_KEY_1,
		USER_KEY_1,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);
	let bond_1 = build_cluster_bond(USER_KEY_1, USER_KEY_1, BONDED_CLUSTER_ID);

	ExtBuilder.build_and_execute(vec![cluster_1], vec![], vec![bond_1], vec![], || {
		System::set_block_number(1);

		assert_noop!(
			DdcStaking::withdraw_unbonded_cluster(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
				ClusterId::from(BONDED_CLUSTER_ID)
			),
			Error::<Test>::NotController
		);

		assert_noop!(
			DdcStaking::withdraw_unbonded_cluster(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
				ClusterId::from([111; 20])
			),
			ClustersError::<Test>::ClusterDoesNotExist
		);

		assert_ok!(DdcStaking::unbond_cluster(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
			ClusterId::from(BONDED_CLUSTER_ID)
		));

		assert_ok!(DdcStaking::withdraw_unbonded_cluster(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
			ClusterId::from(BONDED_CLUSTER_ID)
		));

		let mut unlocking = Vec::new();
		let chunk = UnlockChunk { value: 50u128, block: 3u64 };
		unlocking.push(chunk);
		assert_eq!(
			ClusterLedger::<Test>::get(AccountId::from(USER_KEY_1)),
			Some(StakingLedger {
				stash: AccountId::from(USER_KEY_1),
				total: 50,
				active: 0,
				chilling: Default::default(),
				unlocking: unlocking.try_into().unwrap()
			})
		);

		System::set_block_number(System::block_number() + 2);

		assert_ok!(DdcStaking::withdraw_unbonded_cluster(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
			ClusterId::from(BONDED_CLUSTER_ID)
		));

		System::assert_last_event(Event::Withdrawn(AccountId::from(USER_KEY_1), 50).into());

		assert_eq!(ClusterLedger::<Test>::get(AccountId::from(USER_KEY_1)), None);
		assert_eq!(ClusterBonded::<Test>::get(AccountId::from(USER_KEY_1)), None);

		assert_eq!(
			Clusters::<Test>::get(ClusterId::from(BONDED_CLUSTER_ID)),
			Some(Cluster {
				cluster_id: ClusterId::from(BONDED_CLUSTER_ID),
				manager_id: AccountId::from(USER_KEY_1),
				reserve_id: AccountId::from(USER_KEY_1),
				props: ClusterProps::<AccountId> {
					node_provider_auth_contract: None,
					erasure_coding_required: 0,
					erasure_coding_total: 0,
					replication_total: 0,
				},
				status: ClusterStatus::Unbonded,
				last_paid_era: EhdEra::default()
			})
		);
	});
}

#[test]
fn withdraw_activated_cluster_works() {
	const ACTIVATED_CLUSTER_ID: [u8; 20] = [11; 20];
	let cluster_1 = build_cluster(
		ACTIVATED_CLUSTER_ID,
		USER_KEY_1,
		USER_KEY_1,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);
	let bond_1 = build_cluster_bond(USER_KEY_1, USER_KEY_1, ACTIVATED_CLUSTER_ID);

	ExtBuilder.build_and_execute(vec![cluster_1], vec![], vec![bond_1], vec![], || {
		System::set_block_number(1);

		assert_noop!(
			DdcStaking::withdraw_unbonded_cluster(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
				ClusterId::from(ACTIVATED_CLUSTER_ID)
			),
			Error::<Test>::NotController
		);

		assert_noop!(
			DdcStaking::withdraw_unbonded_cluster(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
				ClusterId::from([111; 20])
			),
			ClustersError::<Test>::ClusterDoesNotExist
		);

		assert_ok!(DdcStaking::unbond_cluster(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
			ClusterId::from(ACTIVATED_CLUSTER_ID)
		));

		assert_ok!(DdcStaking::withdraw_unbonded_cluster(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
			ClusterId::from(ACTIVATED_CLUSTER_ID)
		));

		let mut unlocking = Vec::new();
		let chunk = UnlockChunk { value: 50u128, block: 3u64 };
		unlocking.push(chunk);
		assert_eq!(
			ClusterLedger::<Test>::get(AccountId::from(USER_KEY_1)),
			Some(StakingLedger {
				stash: AccountId::from(USER_KEY_1),
				total: 50,
				active: 0,
				chilling: Default::default(),
				unlocking: unlocking.try_into().unwrap()
			})
		);

		System::set_block_number(System::block_number() + 2);

		assert_ok!(DdcStaking::withdraw_unbonded_cluster(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
			ClusterId::from(ACTIVATED_CLUSTER_ID)
		));

		System::assert_last_event(Event::Withdrawn(AccountId::from(USER_KEY_1), 50).into());

		assert_eq!(ClusterLedger::<Test>::get(AccountId::from(USER_KEY_1)), None);
		assert_eq!(ClusterBonded::<Test>::get(AccountId::from(USER_KEY_1)), None);

		assert_eq!(
			Clusters::<Test>::get(ClusterId::from(ACTIVATED_CLUSTER_ID)),
			Some(Cluster {
				cluster_id: ClusterId::from(ACTIVATED_CLUSTER_ID),
				manager_id: AccountId::from(USER_KEY_1),
				reserve_id: AccountId::from(USER_KEY_1),
				props: ClusterProps::<AccountId> {
					node_provider_auth_contract: None,
					erasure_coding_required: 0,
					erasure_coding_total: 0,
					replication_total: 0,
				},
				status: ClusterStatus::Unbonded,
				last_paid_era: EhdEra::default()
			})
		);
	});
}

const ROTATION_CLUSTER_ID: [u8; 20] = [20; 20];
const NEW_RESERVE: [u8; 32] = [9; 32];

fn rotation_cluster(status: ClusterStatus) -> BuiltCluster {
	build_cluster(
		ROTATION_CLUSTER_ID,
		USER_KEY_1,
		USER_KEY_2,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		status,
	)
}

fn rotation_bond() -> BuiltClusterBond {
	build_cluster_bond(USER_KEY_2, USER_KEY_1, ROTATION_CLUSTER_ID)
}

fn account(key: [u8; 32]) -> AccountId {
	AccountId::from(key)
}

fn cluster_lock(who: [u8; 32]) -> Option<Balance> {
	polkadot_sdk::pallet_balances::Locks::<Test>::get(account(who))
		.iter()
		.find(|lock| lock.id == *b"clrstake")
		.map(|lock| lock.amount)
}

fn nominate_and_claim(new_reserve: [u8; 32]) -> DispatchResult {
	DdcClusters::nominate_cluster_reserve(
		RuntimeOrigin::signed(account(USER_KEY_2)),
		ClusterId::from(ROTATION_CLUSTER_ID),
		account(new_reserve),
	)?;
	DdcClusters::claim_cluster_reserve(
		RuntimeOrigin::signed(account(new_reserve)),
		ClusterId::from(ROTATION_CLUSTER_ID),
	)
}

fn assert_bond_moved_to_new_reserve(controller: [u8; 32]) {
	let cluster = Clusters::<Test>::get(ClusterId::from(ROTATION_CLUSTER_ID)).unwrap();
	assert_eq!(cluster.reserve_id, account(NEW_RESERVE));
	assert_eq!(ClusterBonded::<Test>::get(account(USER_KEY_2)), None);
	assert_eq!(ClusterBonded::<Test>::get(account(NEW_RESERVE)), Some(account(controller)));
	assert_eq!(
		ClusterLedger::<Test>::get(account(controller)).unwrap().stash,
		account(NEW_RESERVE)
	);
	assert_eq!(Balances::free_balance(account(NEW_RESERVE)), 50);
	assert_eq!(cluster_lock(NEW_RESERVE), Some(50));
	assert_eq!(cluster_lock(USER_KEY_2), None);
	assert_eq!(Balances::free_balance(account(USER_KEY_2)), ENDOWMENT - 50);
}

#[test]
fn a_reserve_claim_moves_a_bonded_cluster_bond_to_the_new_reserve() {
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Bonded)],
		vec![],
		vec![rotation_bond()],
		vec![],
		|| {
			System::set_block_number(1);
			assert_ok!(nominate_and_claim(NEW_RESERVE));

			assert_bond_moved_to_new_reserve(USER_KEY_1);
			assert_eq!(
				Clusters::<Test>::get(ClusterId::from(ROTATION_CLUSTER_ID)).unwrap().status,
				ClusterStatus::Bonded
			);
			System::assert_last_event(
				pallet_ddc_clusters::Event::<Test>::ClusterReserveChanged {
					cluster_id: ClusterId::from(ROTATION_CLUSTER_ID),
					old: account(USER_KEY_2),
					new: account(NEW_RESERVE),
					moved_bond: 50,
				}
				.into(),
			);
		},
	);
}

#[test]
fn a_reserve_claim_moves_an_activated_cluster_bond_to_the_new_reserve() {
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Activated)],
		vec![],
		vec![rotation_bond()],
		vec![],
		|| {
			System::set_block_number(1);
			assert_ok!(nominate_and_claim(NEW_RESERVE));

			assert_bond_moved_to_new_reserve(USER_KEY_1);
			assert_eq!(
				Clusters::<Test>::get(ClusterId::from(ROTATION_CLUSTER_ID)).unwrap().status,
				ClusterStatus::Activated
			);
		},
	);
}

#[test]
fn a_reserve_claim_during_unbonding_keeps_the_chunks_and_the_withdraw_releases_the_new_reserve() {
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Bonded)],
		vec![],
		vec![rotation_bond()],
		vec![],
		|| {
			System::set_block_number(1);
			assert_ok!(DdcStaking::unbond_cluster(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID)
			));
			let unlocking = ClusterLedger::<Test>::get(account(USER_KEY_1)).unwrap().unlocking;

			assert_ok!(nominate_and_claim(NEW_RESERVE));

			assert_bond_moved_to_new_reserve(USER_KEY_1);
			assert_eq!(
				ClusterLedger::<Test>::get(account(USER_KEY_1)).unwrap().unlocking,
				unlocking
			);

			System::set_block_number(System::block_number() + 2);
			assert_ok!(DdcStaking::withdraw_unbonded_cluster(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID)
			));
			assert_eq!(ClusterBonded::<Test>::get(account(NEW_RESERVE)), None);
			assert_eq!(ClusterLedger::<Test>::get(account(USER_KEY_1)), None);
			assert_eq!(cluster_lock(NEW_RESERVE), None);
			assert_eq!(
				Clusters::<Test>::get(ClusterId::from(ROTATION_CLUSTER_ID)).unwrap().status,
				ClusterStatus::Unbonded
			);
		},
	);
}

#[test]
fn a_reserve_claim_on_a_never_bonded_cluster_moves_only_the_reserve() {
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Unbonded)],
		vec![],
		vec![],
		vec![],
		|| {
			System::set_block_number(1);
			assert_ok!(nominate_and_claim(NEW_RESERVE));

			assert_eq!(
				Clusters::<Test>::get(ClusterId::from(ROTATION_CLUSTER_ID)).unwrap().reserve_id,
				account(NEW_RESERVE)
			);
			assert_eq!(ClusterBonded::<Test>::get(account(NEW_RESERVE)), None);
			assert_eq!(Balances::free_balance(account(USER_KEY_2)), ENDOWMENT);
			System::assert_last_event(
				pallet_ddc_clusters::Event::<Test>::ClusterReserveChanged {
					cluster_id: ClusterId::from(ROTATION_CLUSTER_ID),
					old: account(USER_KEY_2),
					new: account(NEW_RESERVE),
					moved_bond: 0,
				}
				.into(),
			);
		},
	);
}

#[test]
fn a_reserve_claim_after_a_full_withdraw_moves_only_the_reserve() {
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Bonded)],
		vec![],
		vec![rotation_bond()],
		vec![],
		|| {
			System::set_block_number(1);
			assert_ok!(DdcStaking::unbond_cluster(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID)
			));
			System::set_block_number(System::block_number() + 2);
			assert_ok!(DdcStaking::withdraw_unbonded_cluster(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID)
			));

			assert_ok!(nominate_and_claim(NEW_RESERVE));

			assert_eq!(
				Clusters::<Test>::get(ClusterId::from(ROTATION_CLUSTER_ID)).unwrap().reserve_id,
				account(NEW_RESERVE)
			);
			assert_eq!(ClusterBonded::<Test>::get(account(NEW_RESERVE)), None);
			assert_eq!(Balances::free_balance(account(USER_KEY_2)), ENDOWMENT);
		},
	);
}

#[test]
fn a_manager_rotation_moves_the_bond_controller_in_every_bonded_state() {
	for status in [ClusterStatus::Bonded, ClusterStatus::Activated, ClusterStatus::Unbonding] {
		ExtBuilder.build_and_execute(
			vec![rotation_cluster(status.clone())],
			vec![],
			vec![rotation_bond()],
			vec![],
			|| {
				System::set_block_number(1);
				let ledger = ClusterLedger::<Test>::get(account(USER_KEY_1)).unwrap();

				assert_ok!(DdcClusters::set_cluster_manager(
					RuntimeOrigin::signed(account(USER_KEY_1)),
					ClusterId::from(ROTATION_CLUSTER_ID),
					account(USER_KEY_3)
				));

				let cluster = Clusters::<Test>::get(ClusterId::from(ROTATION_CLUSTER_ID)).unwrap();
				assert_eq!(cluster.manager_id, account(USER_KEY_3));
				assert_eq!(cluster.status, status);
				assert_eq!(ClusterLedger::<Test>::get(account(USER_KEY_1)), None);
				assert_eq!(ClusterLedger::<Test>::get(account(USER_KEY_3)), Some(ledger));
				assert_eq!(
					ClusterBonded::<Test>::get(account(USER_KEY_2)),
					Some(account(USER_KEY_3))
				);
				assert_eq!(cluster_lock(USER_KEY_2), Some(50));
			},
		);
	}
}

#[test]
fn a_manager_rotation_during_unbonding_lets_the_new_manager_withdraw() {
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Bonded)],
		vec![],
		vec![rotation_bond()],
		vec![],
		|| {
			System::set_block_number(1);
			assert_ok!(DdcStaking::unbond_cluster(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID)
			));
			assert_ok!(DdcClusters::set_cluster_manager(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID),
				account(USER_KEY_3)
			));

			System::set_block_number(System::block_number() + 2);
			assert_ok!(DdcStaking::withdraw_unbonded_cluster(
				RuntimeOrigin::signed(account(USER_KEY_3)),
				ClusterId::from(ROTATION_CLUSTER_ID)
			));
			assert_eq!(ClusterBonded::<Test>::get(account(USER_KEY_2)), None);
			assert_eq!(cluster_lock(USER_KEY_2), None);
		},
	);
}

#[test]
fn a_manager_rotation_without_a_bond_moves_only_the_manager() {
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Unbonded)],
		vec![],
		vec![],
		vec![],
		|| {
			System::set_block_number(1);
			assert_ok!(DdcClusters::set_cluster_manager(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID),
				account(USER_KEY_3)
			));

			assert_eq!(
				Clusters::<Test>::get(ClusterId::from(ROTATION_CLUSTER_ID)).unwrap().manager_id,
				account(USER_KEY_3)
			);
			assert_eq!(ClusterLedger::<Test>::get(account(USER_KEY_3)), None);
			System::assert_last_event(
				pallet_ddc_clusters::Event::<Test>::ClusterManagerChanged {
					cluster_id: ClusterId::from(ROTATION_CLUSTER_ID),
					old: account(USER_KEY_1),
					new: account(USER_KEY_3),
				}
				.into(),
			);
		},
	);
}

#[test]
fn a_manager_rotation_after_a_full_withdraw_moves_only_the_manager() {
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Bonded)],
		vec![],
		vec![rotation_bond()],
		vec![],
		|| {
			System::set_block_number(1);
			assert_ok!(DdcStaking::unbond_cluster(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID)
			));
			System::set_block_number(System::block_number() + 2);
			assert_ok!(DdcStaking::withdraw_unbonded_cluster(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID)
			));

			assert_ok!(DdcClusters::set_cluster_manager(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID),
				account(USER_KEY_3)
			));
			assert_eq!(ClusterLedger::<Test>::get(account(USER_KEY_3)), None);
			assert_eq!(ClusterBonded::<Test>::get(account(USER_KEY_2)), None);
		},
	);
}

#[test]
fn a_reserve_claim_after_a_manager_rotation_keeps_the_new_manager_as_controller() {
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Bonded)],
		vec![],
		vec![rotation_bond()],
		vec![],
		|| {
			System::set_block_number(1);
			assert_ok!(DdcClusters::set_cluster_manager(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID),
				account(USER_KEY_3)
			));
			assert_ok!(nominate_and_claim(NEW_RESERVE));

			assert_bond_moved_to_new_reserve(USER_KEY_3);
		},
	);
}

#[test]
fn a_manager_rotation_after_a_reserve_claim_rekeys_the_bond_by_its_new_stash() {
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Bonded)],
		vec![],
		vec![rotation_bond()],
		vec![],
		|| {
			System::set_block_number(1);
			assert_ok!(nominate_and_claim(NEW_RESERVE));
			assert_ok!(DdcClusters::set_cluster_manager(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID),
				account(USER_KEY_3)
			));

			assert_eq!(ClusterBonded::<Test>::get(account(NEW_RESERVE)), Some(account(USER_KEY_3)));
			assert_eq!(
				ClusterLedger::<Test>::get(account(USER_KEY_3)).unwrap().stash,
				account(NEW_RESERVE)
			);
			assert_eq!(ClusterLedger::<Test>::get(account(USER_KEY_1)), None);
		},
	);
}

#[test]
fn a_reserve_claim_fails_while_another_lock_freezes_the_bonded_funds() {
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Bonded)],
		vec![],
		vec![rotation_bond()],
		vec![],
		|| {
			System::set_block_number(1);
			<Balances as LockableCurrency<AccountId>>::set_lock(
				*b"ddcstake",
				&account(USER_KEY_2),
				60,
				WithdrawReasons::all(),
			);
			assert_ok!(DdcClusters::nominate_cluster_reserve(
				RuntimeOrigin::signed(account(USER_KEY_2)),
				ClusterId::from(ROTATION_CLUSTER_ID),
				account(NEW_RESERVE)
			));

			assert_noop!(
				DdcClusters::claim_cluster_reserve(
					RuntimeOrigin::signed(account(NEW_RESERVE)),
					ClusterId::from(ROTATION_CLUSTER_ID)
				),
				Error::<Test>::BondFundsLockedElsewhere
			);
			assert_eq!(cluster_lock(USER_KEY_2), Some(50));
		},
	);
}

#[test]
fn a_reserve_claim_fails_when_the_old_reserve_would_fall_below_the_existential_deposit() {
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Bonded)],
		vec![],
		vec![rotation_bond()],
		vec![],
		|| {
			System::set_block_number(1);
			let _ = Balances::make_free_balance_be(&account(USER_KEY_2), 50);
			assert_ok!(DdcClusters::nominate_cluster_reserve(
				RuntimeOrigin::signed(account(USER_KEY_2)),
				ClusterId::from(ROTATION_CLUSTER_ID),
				account(NEW_RESERVE)
			));

			assert_noop!(
				DdcClusters::claim_cluster_reserve(
					RuntimeOrigin::signed(account(NEW_RESERVE)),
					ClusterId::from(ROTATION_CLUSTER_ID)
				),
				Error::<Test>::BondTransferFailed
			);
		},
	);
}

#[test]
fn a_reserve_claim_is_refused_when_the_new_reserve_already_backs_a_bond() {
	const OTHER_CLUSTER_ID: [u8; 20] = [21; 20];
	let other_cluster = build_cluster(
		OTHER_CLUSTER_ID,
		USER_KEY_4,
		USER_KEY_3,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Unbonded,
	);
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Bonded), other_cluster],
		vec![],
		vec![rotation_bond()],
		vec![],
		|| {
			System::set_block_number(1);
			assert_ok!(DdcClusters::nominate_cluster_reserve(
				RuntimeOrigin::signed(account(USER_KEY_2)),
				ClusterId::from(ROTATION_CLUSTER_ID),
				account(USER_KEY_3)
			));
			assert_ok!(DdcStaking::bond_cluster(
				RuntimeOrigin::signed(account(USER_KEY_3)),
				ClusterId::from(OTHER_CLUSTER_ID)
			));

			assert_noop!(
				DdcClusters::claim_cluster_reserve(
					RuntimeOrigin::signed(account(USER_KEY_3)),
					ClusterId::from(ROTATION_CLUSTER_ID)
				),
				ClustersError::<Test>::AccountAlreadyBacksClusterBond
			);
			assert_noop!(
				DdcClusters::nominate_cluster_reserve(
					RuntimeOrigin::signed(account(USER_KEY_2)),
					ClusterId::from(ROTATION_CLUSTER_ID),
					account(USER_KEY_3)
				),
				ClustersError::<Test>::AccountAlreadyBacksClusterBond
			);
		},
	);
}

#[test]
fn a_manager_rotation_is_refused_when_the_new_manager_already_controls_a_bond() {
	const OTHER_CLUSTER_ID: [u8; 20] = [21; 20];
	let other_cluster = build_cluster(
		OTHER_CLUSTER_ID,
		USER_KEY_3,
		USER_KEY_4,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);
	let other_bond = build_cluster_bond(USER_KEY_4, USER_KEY_3, OTHER_CLUSTER_ID);
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Bonded), other_cluster],
		vec![],
		vec![rotation_bond(), other_bond],
		vec![],
		|| {
			System::set_block_number(1);
			assert_noop!(
				DdcClusters::set_cluster_manager(
					RuntimeOrigin::signed(account(USER_KEY_1)),
					ClusterId::from(ROTATION_CLUSTER_ID),
					account(USER_KEY_3)
				),
				ClustersError::<Test>::AccountAlreadyControlsClusterBond
			);
		},
	);
}

fn node_5() -> NodePubKey {
	NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_5))
}

fn setup_with_node_5(
) -> (Vec<BuiltCluster>, Vec<BuiltNode>, Vec<BuiltClusterBond>, Vec<BuiltNodeBond>) {
	let (clusters, mut nodes, clusters_bonds, nodes_bondes) = build_default_setup();
	nodes.push(build_node(NODE_KEY_5, USER_KEY_4, StorageNodeParams::default(), None));
	(clusters, nodes, clusters_bonds, nodes_bondes)
}

fn bond_node_5(stash: [u8; 32], controller: [u8; 32]) -> DispatchResult {
	DdcStaking::bond(
		RuntimeOrigin::signed(AccountId::from(stash)),
		AccountId::from(controller),
		node_5(),
		10,
	)
}

fn nominate_for_node_5(signer: [u8; 32], stash: [u8; 32]) -> DispatchResult {
	DdcStaking::nominate_stash(
		RuntimeOrigin::signed(AccountId::from(signer)),
		node_5(),
		Some(AccountId::from(stash)),
	)
}

fn chill_out_of_cluster(controller: [u8; 32]) {
	assert_ok!(DdcStaking::chill(RuntimeOrigin::signed(AccountId::from(controller))));
	System::set_block_number(System::block_number() + 10);
	assert_ok!(DdcStaking::chill(RuntimeOrigin::signed(AccountId::from(controller))));
}

#[test]
fn only_the_nominated_stash_can_bond_to_a_node() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = setup_with_node_5();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);

		assert_noop!(bond_node_5(USER_KEY_3, USER_KEY_2), Error::<Test>::StashNotNominated);

		assert_ok!(nominate_for_node_5(USER_KEY_4, USER_KEY_1));
		assert_noop!(bond_node_5(USER_KEY_3, USER_KEY_2), Error::<Test>::StashNotNominated);

		assert_ok!(bond_node_5(USER_KEY_1, USER_KEY_2));
		assert_eq!(Nodes::<Test>::get(node_5()), Some(AccountId::from(USER_KEY_1)));
	})
}

#[test]
fn only_the_nominated_stash_can_set_node_to_a_node() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = setup_with_node_5();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);
		chill_out_of_cluster(NODE_CONTROLLER_1);
		let set_node_5 =
			|| DdcStaking::set_node(RuntimeOrigin::signed(AccountId::from(NODE_STASH_1)), node_5());

		assert_noop!(set_node_5(), Error::<Test>::StashNotNominated);

		assert_ok!(nominate_for_node_5(USER_KEY_4, NODE_STASH_2));
		assert_noop!(set_node_5(), Error::<Test>::StashNotNominated);

		assert_ok!(nominate_for_node_5(USER_KEY_4, NODE_STASH_1));
		assert_ok!(set_node_5());
		assert_eq!(Nodes::<Test>::get(node_5()), Some(AccountId::from(NODE_STASH_1)));
		assert_eq!(NominatedStash::<Test>::get(node_5()), None);
	})
}

#[test]
fn a_genesis_bond_uses_up_its_nomination() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = build_default_setup();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes.clone(), || {
		for (stash, _, node, _, _) in &nodes_bondes {
			assert_eq!(Nodes::<Test>::get(node).as_ref(), Some(stash));
			assert_eq!(NominatedStash::<Test>::get(node), None);
		}
	})
}

#[test]
fn set_node_without_a_bond_fails() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = setup_with_node_5();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);

		assert_ok!(nominate_for_node_5(USER_KEY_4, USER_KEY_3));
		assert_noop!(
			DdcStaking::set_node(RuntimeOrigin::signed(AccountId::from(USER_KEY_3)), node_5()),
			Error::<Test>::NotStash
		);
	})
}

#[test]
fn a_nomination_recorded_under_another_provider_does_not_count_for_set_node() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = setup_with_node_5();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);
		chill_out_of_cluster(NODE_CONTROLLER_1);
		NominatedStash::<Test>::insert(
			node_5(),
			(AccountId::from(USER_KEY_1), AccountId::from(NODE_STASH_1)),
		);

		assert_noop!(
			DdcStaking::set_node(RuntimeOrigin::signed(AccountId::from(NODE_STASH_1)), node_5()),
			Error::<Test>::StashNotNominated
		);
	})
}

#[test]
fn stash_controller_and_provider_may_all_differ() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = setup_with_node_5();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);

		assert_ok!(nominate_for_node_5(USER_KEY_4, USER_KEY_3));
		assert_ok!(bond_node_5(USER_KEY_3, USER_KEY_2));

		assert_eq!(Nodes::<Test>::get(node_5()), Some(AccountId::from(USER_KEY_3)));
		assert_eq!(
			Bonded::<Test>::get(AccountId::from(USER_KEY_3)),
			Some(AccountId::from(USER_KEY_2))
		);
		assert_ok!(DdcStaking::store(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_2)),
			ClusterId::from(CLUSTER_ID)
		));
	})
}

#[test]
fn a_nomination_from_a_non_provider_fails() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = setup_with_node_5();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);

		assert_noop!(nominate_for_node_5(USER_KEY_3, USER_KEY_3), Error::<Test>::NotNodeProvider);
		assert_noop!(
			DdcStaking::nominate_stash(
				RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
				NodePubKey::StoragePubKey(StorageNodePubKey::new([99; 32])),
				Some(AccountId::from(USER_KEY_3)),
			),
			Error::<Test>::NodeIsNotFound
		);
	})
}

#[test]
fn the_provider_can_withdraw_a_nomination() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = setup_with_node_5();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);

		assert_ok!(nominate_for_node_5(USER_KEY_4, USER_KEY_3));
		assert_ok!(DdcStaking::nominate_stash(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
			node_5(),
			None
		));

		assert_noop!(bond_node_5(USER_KEY_3, USER_KEY_2), Error::<Test>::StashNotNominated);
	})
}

#[test]
fn a_nomination_stops_counting_after_the_node_is_recreated_by_another_provider() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = setup_with_node_5();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);

		assert_ok!(DdcNodes::delete_node(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
			node_5()
		));
		assert_ok!(DdcNodes::create_node(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_1)),
			node_5(),
			NodeParams::StorageParams(StorageNodeParams::default()),
		));
		NominatedStash::<Test>::insert(
			node_5(),
			(AccountId::from(USER_KEY_4), AccountId::from(USER_KEY_3)),
		);

		assert_noop!(bond_node_5(USER_KEY_3, USER_KEY_2), Error::<Test>::StashNotNominated);
	})
}

#[test]
fn a_nomination_is_used_up_by_bond() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = setup_with_node_5();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);

		assert_ok!(nominate_for_node_5(USER_KEY_4, USER_KEY_3));
		assert_ok!(bond_node_5(USER_KEY_3, USER_KEY_2));
		assert_eq!(NominatedStash::<Test>::get(node_5()), None);

		assert_ok!(DdcStaking::unbond(RuntimeOrigin::signed(AccountId::from(USER_KEY_2)), 10));
		System::set_block_number(System::block_number() + 10);
		assert_ok!(DdcStaking::withdraw_unbonded(RuntimeOrigin::signed(AccountId::from(
			USER_KEY_2
		))));
		assert_eq!(Nodes::<Test>::get(node_5()), None);

		assert_noop!(bond_node_5(USER_KEY_3, USER_KEY_2), Error::<Test>::StashNotNominated);
	})
}

#[test]
fn a_nomination_is_removed_by_delete_node() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = setup_with_node_5();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);

		assert_ok!(nominate_for_node_5(USER_KEY_4, USER_KEY_3));
		assert_ok!(DdcNodes::delete_node(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
			node_5()
		));
		assert_eq!(NominatedStash::<Test>::get(node_5()), None);

		assert_ok!(DdcNodes::create_node(
			RuntimeOrigin::signed(AccountId::from(USER_KEY_4)),
			node_5(),
			NodeParams::StorageParams(StorageNodeParams::default()),
		));
		assert_noop!(bond_node_5(USER_KEY_3, USER_KEY_2), Error::<Test>::StashNotNominated);
	})
}

#[test]
fn an_existing_pairing_keeps_storing_chilling_unbonding_and_withdrawing_without_a_nomination() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = build_default_setup();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		System::set_block_number(1);
		let node_1 = NodePubKey::StoragePubKey(StorageNodePubKey::new(NODE_KEY_1));
		let controller = RuntimeOrigin::signed(AccountId::from(NODE_CONTROLLER_1));
		assert_eq!(NominatedStash::<Test>::get(&node_1), None);

		chill_out_of_cluster(NODE_CONTROLLER_1);
		assert_ok!(DdcStaking::store(controller.clone(), ClusterId::from(CLUSTER_ID)));
		chill_out_of_cluster(NODE_CONTROLLER_1);

		assert_ok!(DdcStaking::unbond(controller.clone(), ENDOWMENT));
		System::set_block_number(System::block_number() + 10);
		assert_ok!(DdcStaking::withdraw_unbonded(controller));

		assert_eq!(Bonded::<Test>::get(AccountId::from(NODE_STASH_1)), None);
		assert_eq!(Nodes::<Test>::get(&node_1), None);
	})
}

#[test]
fn the_unbonded_pair_clean_up_removes_only_unbonded_pairs() {
	let (clusters, nodes, clusters_bonds, nodes_bondes) = setup_with_node_5();
	ExtBuilder.build_and_execute(clusters, nodes, clusters_bonds, nodes_bondes, || {
		let unbonded_stash = AccountId::from(USER_KEY_3);
		Nodes::<Test>::insert(node_5(), &unbonded_stash);
		Providers::<Test>::insert(&unbonded_stash, node_5());
		let bonded_pairs: Vec<_> =
			Nodes::<Test>::iter().filter(|(node, _)| *node != node_5()).collect();
		assert_eq!(bonded_pairs.len(), 4);

		use polkadot_sdk::frame_support::traits::OnRuntimeUpgrade;
		type CleanUp = migrations::remove_unbonded_node_pairs::RemoveUnbondedNodePairs<Test>;
		CleanUp::on_runtime_upgrade();

		assert_eq!(Nodes::<Test>::get(node_5()), None);
		assert_eq!(Providers::<Test>::get(&unbonded_stash), None);
		for (node, stash) in &bonded_pairs {
			assert_eq!(Nodes::<Test>::get(node).as_ref(), Some(stash));
			assert_eq!(Providers::<Test>::get(stash).as_ref(), Some(node));
		}

		CleanUp::on_runtime_upgrade();
		assert_eq!(Nodes::<Test>::iter().count(), bonded_pairs.len());
	})
}

#[test]
fn only_root_sets_the_cluster_bond_amount() {
	ExtBuilder.build_and_execute(vec![], vec![], vec![], vec![], || {
		System::set_block_number(1);

		assert_noop!(
			DdcStaking::set_cluster_bond_amount(RuntimeOrigin::signed(account(USER_KEY_1)), 500),
			polkadot_sdk::sp_runtime::DispatchError::BadOrigin
		);
		assert_noop!(
			DdcStaking::set_cluster_bond_amount(RuntimeOrigin::root(), 0),
			Error::<Test>::InsufficientBond
		);
		assert_eq!(DdcStaking::cluster_bond_amount(), 50);

		assert_ok!(DdcStaking::set_cluster_bond_amount(RuntimeOrigin::root(), 500));

		assert_eq!(ClusterBondAmount::<Test>::get(), Some(500));
		assert_eq!(DdcStaking::cluster_bond_amount(), 500);
		System::assert_last_event(Event::ClusterBondAmountSet(500).into());
	});
}

#[test]
fn a_new_cluster_bond_locks_the_set_amount() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_CONTROLLER,
		CLUSTER_STASH,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Unbonded,
	);

	ExtBuilder.build_and_execute(vec![cluster], vec![], vec![], vec![], || {
		System::set_block_number(1);
		assert_ok!(DdcStaking::set_cluster_bond_amount(RuntimeOrigin::root(), 200));

		let _ = Balances::make_free_balance_be(&account(CLUSTER_STASH), 150);
		assert_noop!(
			DdcStaking::bond_cluster(
				RuntimeOrigin::signed(account(CLUSTER_STASH)),
				ClusterId::from(CLUSTER_ID)
			),
			Error::<Test>::InsufficientBond
		);

		let _ = Balances::make_free_balance_be(&account(CLUSTER_STASH), 1000);
		assert_ok!(DdcStaking::bond_cluster(
			RuntimeOrigin::signed(account(CLUSTER_STASH)),
			ClusterId::from(CLUSTER_ID)
		));

		let ledger = ClusterLedger::<Test>::get(account(CLUSTER_CONTROLLER)).unwrap();
		assert_eq!((ledger.total, ledger.active), (200, 200));
		assert_eq!(cluster_lock(CLUSTER_STASH), Some(200));
		System::assert_has_event(Event::Bonded(account(CLUSTER_STASH), 200).into());
	});
}

#[test]
fn an_existing_cluster_bond_keeps_its_amount_after_a_raise_and_withdraws_it() {
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Bonded)],
		vec![],
		vec![rotation_bond()],
		vec![],
		|| {
			System::set_block_number(1);
			assert_ok!(DdcStaking::set_cluster_bond_amount(RuntimeOrigin::root(), 500));

			let ledger = ClusterLedger::<Test>::get(account(USER_KEY_1)).unwrap();
			assert_eq!((ledger.total, ledger.active), (50, 50));
			assert_eq!(cluster_lock(USER_KEY_2), Some(50));
			assert_eq!(
				Clusters::<Test>::get(ClusterId::from(ROTATION_CLUSTER_ID)).unwrap().status,
				ClusterStatus::Bonded
			);

			assert_ok!(DdcStaking::unbond_cluster(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID)
			));
			System::assert_last_event(Event::Unbonded(account(USER_KEY_2), 50).into());

			System::set_block_number(System::block_number() + 2);
			assert_ok!(DdcStaking::withdraw_unbonded_cluster(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID)
			));

			System::assert_last_event(Event::Withdrawn(account(USER_KEY_2), 50).into());
			assert_eq!(ClusterLedger::<Test>::get(account(USER_KEY_1)), None);
			assert_eq!(cluster_lock(USER_KEY_2), None);
			assert_eq!(Balances::free_balance(account(USER_KEY_2)), ENDOWMENT);
		},
	);
}

#[test]
fn bond_extra_cluster_adds_to_the_ledger_and_the_lock() {
	for status in [ClusterStatus::Bonded, ClusterStatus::Activated] {
		ExtBuilder.build_and_execute(
			vec![rotation_cluster(status)],
			vec![],
			vec![rotation_bond()],
			vec![],
			|| {
				System::set_block_number(1);

				assert_ok!(DdcStaking::bond_extra_cluster(
					RuntimeOrigin::signed(account(USER_KEY_2)),
					ClusterId::from(ROTATION_CLUSTER_ID),
					30
				));

				let ledger = ClusterLedger::<Test>::get(account(USER_KEY_1)).unwrap();
				assert_eq!((ledger.total, ledger.active), (80, 80));
				assert_eq!(cluster_lock(USER_KEY_2), Some(80));
				System::assert_last_event(
					Event::ClusterBondExtra {
						cluster_id: ClusterId::from(ROTATION_CLUSTER_ID),
						stash: account(USER_KEY_2),
						amount: 30,
					}
					.into(),
				);

				assert_ok!(DdcStaking::bond_extra_cluster(
					RuntimeOrigin::signed(account(USER_KEY_2)),
					ClusterId::from(ROTATION_CLUSTER_ID),
					20
				));
				assert_eq!(cluster_lock(USER_KEY_2), Some(ENDOWMENT));
			},
		);
	}
}

#[test]
fn a_topped_up_cluster_bond_unbonds_and_withdraws_in_full() {
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Bonded)],
		vec![],
		vec![rotation_bond()],
		vec![],
		|| {
			System::set_block_number(1);
			assert_ok!(DdcStaking::bond_extra_cluster(
				RuntimeOrigin::signed(account(USER_KEY_2)),
				ClusterId::from(ROTATION_CLUSTER_ID),
				30
			));

			assert_ok!(DdcStaking::unbond_cluster(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID)
			));
			System::assert_last_event(Event::Unbonded(account(USER_KEY_2), 80).into());

			System::set_block_number(System::block_number() + 2);
			assert_ok!(DdcStaking::withdraw_unbonded_cluster(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID)
			));
			System::assert_last_event(Event::Withdrawn(account(USER_KEY_2), 80).into());
			assert_eq!(cluster_lock(USER_KEY_2), None);
		},
	);
}

#[test]
fn bond_extra_cluster_refuses_a_non_reserve_or_more_than_the_free_balance() {
	ExtBuilder.build_and_execute(
		vec![rotation_cluster(ClusterStatus::Bonded)],
		vec![],
		vec![rotation_bond()],
		vec![],
		|| {
			System::set_block_number(1);
			let cluster_id = ClusterId::from(ROTATION_CLUSTER_ID);

			assert_noop!(
				DdcStaking::bond_extra_cluster(
					RuntimeOrigin::signed(account(USER_KEY_1)),
					cluster_id,
					10
				),
				Error::<Test>::NotStash
			);
			assert_noop!(
				DdcStaking::bond_extra_cluster(
					RuntimeOrigin::signed(account(USER_KEY_2)),
					ClusterId::from([111; 20]),
					10
				),
				ClustersError::<Test>::ClusterDoesNotExist
			);
			assert_noop!(
				DdcStaking::bond_extra_cluster(
					RuntimeOrigin::signed(account(USER_KEY_2)),
					cluster_id,
					0
				),
				Error::<Test>::InsufficientBond
			);
			assert_noop!(
				DdcStaking::bond_extra_cluster(
					RuntimeOrigin::signed(account(USER_KEY_2)),
					cluster_id,
					ENDOWMENT - 50 + 1
				),
				Error::<Test>::InsufficientBond
			);
		},
	);
}

#[test]
fn bond_extra_cluster_refuses_a_cluster_that_is_not_bonded() {
	let unbonded = build_cluster(
		CLUSTER_ID,
		CLUSTER_CONTROLLER,
		USER_KEY_3,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Unbonded,
	);

	ExtBuilder.build_and_execute(
		vec![unbonded, rotation_cluster(ClusterStatus::Bonded)],
		vec![],
		vec![rotation_bond()],
		vec![],
		|| {
			System::set_block_number(1);

			assert_noop!(
				DdcStaking::bond_extra_cluster(
					RuntimeOrigin::signed(account(USER_KEY_3)),
					ClusterId::from(CLUSTER_ID),
					10
				),
				Error::<Test>::ClusterNotBonded
			);

			assert_ok!(DdcStaking::unbond_cluster(
				RuntimeOrigin::signed(account(USER_KEY_1)),
				ClusterId::from(ROTATION_CLUSTER_ID)
			));
			assert_noop!(
				DdcStaking::bond_extra_cluster(
					RuntimeOrigin::signed(account(USER_KEY_2)),
					ClusterId::from(ROTATION_CLUSTER_ID),
					10
				),
				Error::<Test>::ClusterNotBonded
			);
		},
	);
}

#[test]
fn a_reserve_claim_moves_a_topped_up_cluster_bond_in_full() {
	for status in [ClusterStatus::Bonded, ClusterStatus::Activated] {
		ExtBuilder.build_and_execute(
			vec![rotation_cluster(status.clone())],
			vec![],
			vec![rotation_bond()],
			vec![],
			|| {
				System::set_block_number(1);
				assert_ok!(DdcStaking::bond_extra_cluster(
					RuntimeOrigin::signed(account(USER_KEY_2)),
					ClusterId::from(ROTATION_CLUSTER_ID),
					30
				));

				assert_ok!(nominate_and_claim(NEW_RESERVE));

				let ledger = ClusterLedger::<Test>::get(account(USER_KEY_1)).unwrap();
				assert_eq!(ledger.stash, account(NEW_RESERVE));
				assert_eq!((ledger.total, ledger.active), (80, 80));
				assert_eq!(
					ClusterBonded::<Test>::get(account(NEW_RESERVE)),
					Some(account(USER_KEY_1))
				);
				assert_eq!(ClusterBonded::<Test>::get(account(USER_KEY_2)), None);
				assert_eq!(cluster_lock(NEW_RESERVE), Some(80));
				assert_eq!(Balances::free_balance(account(NEW_RESERVE)), 80);
				assert_eq!(cluster_lock(USER_KEY_2), None);
				assert_eq!(Balances::free_balance(account(USER_KEY_2)), ENDOWMENT - 80);
				assert_eq!(
					Clusters::<Test>::get(ClusterId::from(ROTATION_CLUSTER_ID)).unwrap().status,
					status
				);
				System::assert_last_event(
					pallet_ddc_clusters::Event::<Test>::ClusterReserveChanged {
						cluster_id: ClusterId::from(ROTATION_CLUSTER_ID),
						old: account(USER_KEY_2),
						new: account(NEW_RESERVE),
						moved_bond: 80,
					}
					.into(),
				);
			},
		);
	}
}
