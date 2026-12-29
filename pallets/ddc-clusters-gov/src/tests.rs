//! Tests for the module.
#![allow(clippy::extra_unused_type_parameters)]

use ddc_primitives::{ClusterNodeKind, ClusterParams, ClusterProtocolParams, StorageNodeParams};
use pallet_ddc_clusters::Event::{ClusterActivated, ClusterProtocolParamsSet};
use polkadot_sdk::frame_support::{assert_noop, assert_ok};
use polkadot_sdk::pallet_conviction_voting::{AccountVote, Conviction, Vote};
use polkadot_sdk::pallet_referenda::ReferendumInfo;
use polkadot_sdk::sp_runtime::Perquintill;

use super::{mock_clusters_gov::*, *};
use crate::SubmissionDeposit as ReferendaSubmissionDeposit;

fn voters(seats: &[(AccountId, ClusterMember)]) -> Vec<AccountId> {
	seats.iter().map(|(account, _)| account.clone()).collect()
}

fn next_block() {
	System::set_block_number(System::block_number() + 1);
	Scheduler::on_initialize(System::block_number());
	Referenda::on_initialize(System::block_number());
}

fn fast_forward_to(n: u64) {
	while System::block_number() < n {
		next_block();
	}
}

pub(crate) fn default_cluster_protocol_params<T: Config>(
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
fn cluster_protocol_activation_proposal_initiated() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let not_cluster_manager = AccountId::from([0; 32]);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		assert_noop!(
			DdcClustersGov::propose_activate_cluster_protocol(
				RuntimeOrigin::signed(not_cluster_manager.clone()),
				cluster_id,
				cluster_protocol_params.clone()
			),
			Error::<Test>::NotClusterManager
		);

		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let not_cluster_id = ClusterId::from([0; 20]);
		assert_noop!(
			DdcClustersGov::propose_activate_cluster_protocol(
				RuntimeOrigin::signed(cluster_manager.clone()),
				not_cluster_id,
				cluster_protocol_params.clone()
			),
			Error::<Test>::NoCluster
		);

		assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone()
		));

		let proposal = ClusterProposal::<Test>::get(cluster_id);
		assert_eq!(
			proposal,
			Some(Proposal {
				author: cluster_manager.clone(),
				kind: ProposalKind::ActivateClusterProtocol,
				call: <Test as pallet::Config>::ClusterProposalCall::from(
					Call::<Test>::activate_cluster_protocol {
						cluster_id,
						cluster_protocol_params: cluster_protocol_params.clone(),
					}
				)
			})
		);

		let votes = ClusterProposalVoting::<Test>::get(cluster_id);
		let start = BlockNumber::from(1_u64);
		let end = start + <Test as pallet::Config>::ClusterProposalDuration::get();
		let seats = 4; // 3 validated nodes + 1 cluster manager
		let threshold = <Test as pallet::Config>::SeatsConsensus::get_threshold(seats);
		assert_eq!(votes, Some(Votes { seats, threshold, ayes: vec![], nays: vec![], start, end }));
		System::assert_last_event(
			Event::Proposed { account: cluster_manager, cluster_id, threshold }.into(),
		)
	})
}

#[test]
fn cluster_protocol_activation_proposal_fails_on_unexpected_state() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Unbonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		assert_noop!(
			DdcClustersGov::propose_activate_cluster_protocol(
				RuntimeOrigin::signed(cluster_manager.clone()),
				cluster_id,
				cluster_protocol_params.clone()
			),
			Error::<Test>::UnexpectedState
		);
	})
}

#[test]
fn cluster_protocol_activation_proposal_fails_if_there_are_not_enough_validated_nodes() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1], || {
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		assert_noop!(
			DdcClustersGov::propose_activate_cluster_protocol(
				RuntimeOrigin::signed(cluster_manager.clone()),
				cluster_id,
				cluster_protocol_params.clone()
			),
			Error::<Test>::NotEnoughValidatedNodes
		);
	})
}

#[test]
fn cluster_protocol_activation_proposal_fails_if_there_is_active_proposal() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone()
		));

		assert_noop!(
			DdcClustersGov::propose_activate_cluster_protocol(
				RuntimeOrigin::signed(cluster_manager.clone()),
				cluster_id,
				cluster_protocol_params.clone()
			),
			Error::<Test>::ActiveProposal
		);
	})
}

#[test]
fn cluster_protocol_activation_is_restricted_for_system_origins() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	ExtBuilder.build_and_execute(cluster, vec![], || {
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		assert_noop!(
			DdcClustersGov::activate_cluster_protocol(
				RuntimeOrigin::signed(cluster_manager.clone()),
				cluster_id,
				cluster_protocol_params.clone()
			),
			DispatchError::BadOrigin
		);

		assert_noop!(
			DdcClustersGov::activate_cluster_protocol(
				RuntimeOrigin::root(),
				cluster_id,
				cluster_protocol_params.clone()
			),
			DispatchError::BadOrigin
		);
	})
}

#[test]
fn cluster_protocol_activation_is_allowed_for_referenda_cluster_protocol_activator_track_origin() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	ExtBuilder.build_and_execute(cluster, vec![], || {
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_protocol_params = ClusterProtocolParams {
			treasury_share: Perquintill::from_float(0.05),
			validators_share: Perquintill::from_float(0.10),
			cluster_reserve_share: Perquintill::from_float(0.15),
			storage_bond_size: 10 * CERE,
			storage_chill_delay: 20,
			storage_unbonding_delay: 20,
			cost_per_mb_stored: 97656,
			cost_per_mb_streamed: 48828,
			cost_per_put_request: 10,
			cost_per_get_request: 5,
			cost_per_gpu_unit: 0,
			cost_per_cpu_unit: 0,
			cost_per_ram_unit: 0,
			customer_deposit_contract: AccountId::from(CLUSTER_CUSTOMER_DEPOSIT_CONTRACT),
			min_monthly_yield: 0,
		};
		let open_gov_activator = <Test as pallet::Config>::OpenGovActivatorTrackOrigin::get();
		assert_ok!(DdcClustersGov::activate_cluster_protocol(
			open_gov_activator,
			cluster_id,
			cluster_protocol_params.clone()
		));

		let cluster = pallet_ddc_clusters::Clusters::<Test>::get(cluster_id).unwrap();
		assert_eq!(cluster.status, ClusterStatus::Activated);

		let updated_cluster_protocol_params =
			pallet_ddc_clusters::ClustersGovParams::<Test>::get(cluster_id).unwrap();
		assert_eq!(cluster_protocol_params, updated_cluster_protocol_params);
		assert_eq!(System::events().len(), 2);
		System::assert_has_event(ClusterActivated { cluster_id }.into());
		System::assert_last_event(ClusterProtocolParamsSet { cluster_id }.into());
	})
}

#[test]
fn cluster_protocol_activation_proposal_can_be_retracted_by_its_author() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();
		let not_cluster_id = ClusterId::from([0; 20]);

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);

		assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone()
		));

		assert!(ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(ClusterProposalVoting::<Test>::contains_key(cluster_id));

		assert_noop!(
			DdcClustersGov::retract_proposal(
				RuntimeOrigin::signed(cluster_manager.clone()),
				not_cluster_id,
			),
			Error::<Test>::ProposalMissing
		);

		assert_noop!(
			DdcClustersGov::retract_proposal(
				RuntimeOrigin::signed(cluster_node_1_provider.clone()),
				cluster_id,
			),
			Error::<Test>::NotProposalAuthor
		);

		assert_ok!(DdcClustersGov::retract_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
		));

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));
		System::assert_last_event(Event::Removed { cluster_id }.into());
	})
}

#[test]
fn cluster_protocol_activation_proposal_cannot_be_initated_for_active_cluster() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();
		assert_noop!(
			DdcClustersGov::propose_activate_cluster_protocol(
				RuntimeOrigin::signed(cluster_manager.clone()),
				cluster_id,
				cluster_protocol_params.clone()
			),
			Error::<Test>::UnexpectedState
		);
	})
}

#[test]
fn cluster_protocol_update_proposal_initiated() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));
		let cluster_protocol_params = ClusterProtocolParams {
			treasury_share: Perquintill::from_float(0.05),
			validators_share: Perquintill::from_float(0.10),
			cluster_reserve_share: Perquintill::from_float(0.15),
			storage_bond_size: 10 * CERE,
			storage_chill_delay: 20,
			storage_unbonding_delay: 20,
			cost_per_mb_stored: 97656,
			cost_per_mb_streamed: 48828,
			cost_per_put_request: 10,
			cost_per_get_request: 5,
			cost_per_gpu_unit: 0,
			cost_per_cpu_unit: 0,
			cost_per_ram_unit: 0,
			customer_deposit_contract: AccountId::from(CLUSTER_CUSTOMER_DEPOSIT_CONTRACT),
			min_monthly_yield: 0,
		};

		let not_cluster_member = AccountId::from([0; 32]);
		let not_cluster_node_key =
			NodePubKey::StoragePubKey(AccountId::from(AccountId::from([128; 32])));
		assert_noop!(
			DdcClustersGov::propose_update_cluster_protocol(
				RuntimeOrigin::signed(not_cluster_member.clone()),
				cluster_id,
				cluster_protocol_params.clone(),
				ClusterMember::NodeProvider(not_cluster_node_key.clone())
			),
			Error::<Test>::NotValidatedNode
		);

		let not_cluster_id = ClusterId::from([0; 20]);
		assert_noop!(
			DdcClustersGov::propose_update_cluster_protocol(
				RuntimeOrigin::signed(cluster_node_1_provider.clone()),
				not_cluster_id,
				cluster_protocol_params.clone(),
				ClusterMember::NodeProvider(cluster_node_1_key.clone())
			),
			Error::<Test>::NotValidatedNode
		);

		assert_ok!(DdcClustersGov::propose_update_cluster_protocol(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
			ClusterMember::NodeProvider(cluster_node_1_key)
		));

		let proposal = ClusterProposal::<Test>::get(cluster_id);
		assert_eq!(
			proposal,
			Some(Proposal {
				author: cluster_node_1_provider.clone(),
				kind: ProposalKind::UpdateClusterProtocol,
				call: <Test as pallet::Config>::ClusterProposalCall::from(
					Call::<Test>::update_cluster_protocol {
						cluster_id,
						cluster_protocol_params: cluster_protocol_params.clone(),
					}
				)
			})
		);

		let votes = ClusterProposalVoting::<Test>::get(cluster_id);
		let start = BlockNumber::from(1_u64);
		let end = start + <Test as pallet::Config>::ClusterProposalDuration::get();
		let seats = 4; // 3 validated nodes + 1 cluster manager
		let threshold = <Test as pallet::Config>::SeatsConsensus::get_threshold(seats);
		assert_eq!(votes, Some(Votes { seats, threshold, ayes: vec![], nays: vec![], start, end }));
		System::assert_last_event(
			Event::Proposed { account: cluster_node_1_provider, cluster_id, threshold }.into(),
		)
	})
}

#[test]
fn cluster_protocol_update_proposal_fails_on_unexpected_state() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Unbonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		assert_noop!(
			DdcClustersGov::propose_update_cluster_protocol(
				RuntimeOrigin::signed(cluster_manager.clone()),
				cluster_id,
				cluster_protocol_params.clone(),
				ClusterMember::ClusterManager
			),
			Error::<Test>::UnexpectedState
		);
	})
}

#[test]
fn cluster_protocol_update_proposal_fails_if_there_are_not_enough_validated_nodes() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1], || {
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		assert_noop!(
			DdcClustersGov::propose_update_cluster_protocol(
				RuntimeOrigin::signed(cluster_manager.clone()),
				cluster_id,
				cluster_protocol_params.clone(),
				ClusterMember::ClusterManager
			),
			Error::<Test>::NotEnoughValidatedNodes
		);
	})
}

#[test]
fn cluster_protocol_update_proposal_fails_if_there_is_active_proposal() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		assert_ok!(DdcClustersGov::propose_update_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
			ClusterMember::ClusterManager
		));

		assert_noop!(
			DdcClustersGov::propose_update_cluster_protocol(
				RuntimeOrigin::signed(cluster_manager.clone()),
				cluster_id,
				cluster_protocol_params.clone(),
				ClusterMember::ClusterManager
			),
			Error::<Test>::ActiveProposal
		);
	})
}

#[test]
fn cluster_protocol_update_is_restricted_for_system_origins() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1], || {
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		assert_noop!(
			DdcClustersGov::update_cluster_protocol(
				RuntimeOrigin::signed(cluster_node_1_provider.clone()),
				cluster_id,
				cluster_protocol_params.clone(),
			),
			DispatchError::BadOrigin
		);

		assert_noop!(
			DdcClustersGov::update_cluster_protocol(
				RuntimeOrigin::root(),
				cluster_id,
				cluster_protocol_params.clone(),
			),
			DispatchError::BadOrigin
		);
	})
}

#[test]
fn cluster_protocol_update_is_allowed_for_referenda_cluster_protocol_updater_track_origin() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	ExtBuilder.build_and_execute(cluster, vec![], || {
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_protocol_params = ClusterProtocolParams {
			treasury_share: Perquintill::from_float(0.05),
			validators_share: Perquintill::from_float(0.10),
			cluster_reserve_share: Perquintill::from_float(0.15),
			storage_bond_size: 10 * CERE,
			storage_chill_delay: 20,
			storage_unbonding_delay: 20,
			cost_per_mb_stored: 97656,
			cost_per_mb_streamed: 48828,
			cost_per_put_request: 10,
			cost_per_get_request: 5,
			cost_per_gpu_unit: 0,
			cost_per_cpu_unit: 0,
			cost_per_ram_unit: 0,
			customer_deposit_contract: AccountId::from(CLUSTER_CUSTOMER_DEPOSIT_CONTRACT),
			min_monthly_yield: 0,
		};
		let open_gov_updater = <Test as pallet::Config>::OpenGovUpdaterTrackOrigin::get();
		assert_ok!(DdcClustersGov::update_cluster_protocol(
			open_gov_updater,
			cluster_id,
			cluster_protocol_params.clone()
		));

		let updated_cluster_protocol_params =
			pallet_ddc_clusters::ClustersGovParams::<Test>::get(cluster_id).unwrap();
		assert_eq!(cluster_protocol_params, updated_cluster_protocol_params);
		assert_eq!(System::events().len(), 1);
		System::assert_last_event(ClusterProtocolParamsSet { cluster_id }.into());
	})
}

#[test]
fn cluster_protocol_update_proposal_can_be_retracted_by_its_author() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();
		let not_cluster_id = ClusterId::from([0; 20]);

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		assert_ok!(DdcClustersGov::propose_update_cluster_protocol(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
			ClusterMember::NodeProvider(cluster_node_1_key)
		));

		assert!(ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(ClusterProposalVoting::<Test>::contains_key(cluster_id));

		assert_noop!(
			DdcClustersGov::retract_proposal(
				RuntimeOrigin::signed(cluster_node_1_provider.clone()),
				not_cluster_id,
			),
			Error::<Test>::ProposalMissing
		);

		assert_noop!(
			DdcClustersGov::retract_proposal(
				RuntimeOrigin::signed(cluster_manager.clone()),
				cluster_id,
			),
			Error::<Test>::NotProposalAuthor
		);

		assert_ok!(DdcClustersGov::retract_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
		));

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));
		System::assert_last_event(Event::Removed { cluster_id }.into());
	})
}

#[test]
fn cluster_protocol_activation_proposal_early_approved_with_supermajority_consensus_and_prime_default_vote(
) {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::PrimeDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Supermajority,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		let cluster_node_2_provider = AccountId::from(NODE_PROVIDER_ID_2);
		let cluster_node_2_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_2));

		let cluster_node_3_provider = AccountId::from(NODE_PROVIDER_ID_3);
		let cluster_node_3_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_3));

		assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone()
		));
		let seats = 4; // 3 validated nodes + 1 cluster manager
		let threshold = <Test as pallet::Config>::SeatsConsensus::get_threshold(seats);
		System::assert_last_event(
			Event::Proposed { account: cluster_manager.clone(), cluster_id, threshold }.into(),
		);

		let not_cluster_manager = AccountId::from([0; 32]);
		assert_noop!(
			DdcClustersGov::vote_proposal(
				RuntimeOrigin::signed(not_cluster_manager.clone()),
				cluster_id,
				true,
				ClusterMember::ClusterManager,
			),
			Error::<Test>::NotClusterManager
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(voters(&votes.ayes), vec![cluster_manager.clone()]);
		System::assert_last_event(
			Event::Voted {
				account: cluster_manager.clone(),
				cluster_id,
				voted: true,
				yes: 1,
				no: 0,
			}
			.into(),
		);

		let not_node_provider = AccountId::from([128; 32]);
		let not_cluster_node_key = NodePubKey::StoragePubKey(AccountId::from([128; 32]));
		assert_noop!(
			DdcClustersGov::vote_proposal(
				RuntimeOrigin::signed(cluster_node_1_provider.clone()),
				cluster_id,
				true,
				ClusterMember::NodeProvider(not_cluster_node_key.clone()),
			),
			Error::<Test>::NoClusterNode
		);

		assert_noop!(
			DdcClustersGov::vote_proposal(
				RuntimeOrigin::signed(not_node_provider.clone()),
				cluster_id,
				true,
				ClusterMember::NodeProvider(cluster_node_1_key.clone()),
			),
			Error::<Test>::NotNodeProvider
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_1_key.clone()),
		));
		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(
			voters(&votes.ayes),
			vec![cluster_manager.clone(), cluster_node_1_provider.clone()]
		);
		System::assert_last_event(
			Event::Voted {
				account: cluster_node_1_provider.clone(),
				cluster_id,
				voted: true,
				yes: 2,
				no: 0,
			}
			.into(),
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_2_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_2_key),
		));
		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(
			voters(&votes.ayes),
			vec![
				cluster_manager.clone(),
				cluster_node_1_provider.clone(),
				cluster_node_2_provider.clone()
			]
		);
		System::assert_last_event(
			Event::Voted {
				account: cluster_node_2_provider.clone(),
				cluster_id,
				voted: true,
				yes: 3,
				no: 0,
			}
			.into(),
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_3_key),
		));
		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(
			voters(&votes.ayes),
			vec![
				cluster_manager.clone(),
				cluster_node_1_provider.clone(),
				cluster_node_2_provider.clone(),
				cluster_node_3_provider.clone()
			]
		);
		System::assert_last_event(
			Event::Voted {
				account: cluster_node_3_provider.clone(),
				cluster_id,
				voted: true,
				yes: 4,
				no: 0,
			}
			.into(),
		);

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(not_cluster_manager.clone()),
				cluster_id,
				ClusterMember::ClusterManager,
			),
			Error::<Test>::NotClusterManager
		);

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(cluster_node_1_provider.clone()),
				cluster_id,
				ClusterMember::NodeProvider(not_cluster_node_key.clone()),
			),
			Error::<Test>::NotValidatedNode
		);

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(not_node_provider.clone()),
				cluster_id,
				ClusterMember::NodeProvider(cluster_node_1_key.clone()),
			),
			Error::<Test>::NotNodeProvider
		);

		let balance_before_submission_deposit = Balances::free_balance(cluster_manager.clone());
		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			ClusterMember::ClusterManager,
		));

		let referenda_count = polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get();
		assert_eq!(referenda_count, 1);
		let referenda_index = referenda_count - 1;

		let submission_deposit_amount =
			<Test as polkadot_sdk::pallet_referenda::Config>::SubmissionDeposit::get()
				.saturated_into::<u128>();

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		assert_eq!(
			SubmissionDeposits::<Test>::get(referenda_index),
			Some(ReferendaSubmissionDeposit {
				depositor: cluster_manager.clone(),
				amount: submission_deposit_amount
			})
		);

		let balance_after_submission_deposit = Balances::free_balance(cluster_manager.clone());
		assert_eq!(
			balance_before_submission_deposit.saturating_sub(submission_deposit_amount),
			balance_after_submission_deposit
		);

		System::assert_has_event(Event::Closed { cluster_id, yes: 4, no: 0 }.into());
		System::assert_has_event(Event::Approved { cluster_id }.into());
		System::assert_has_event(Event::ReferendumSubmitted { cluster_id }.into());
		System::assert_has_event(
			Event::SubmissionDepositRetained {
				referenda_index,
				depositor: cluster_manager.clone(),
				amount: submission_deposit_amount,
			}
			.into(),
		);
		System::assert_has_event(Event::Removed { cluster_id }.into());

		// OpenGov

		let balance_before_decision_deposit = Balances::free_balance(cluster_manager.clone());
		assert_ok!(Referenda::place_decision_deposit(
			RuntimeOrigin::signed(cluster_manager.clone()),
			referenda_index,
		));
		let balance_after_decision_deposit = Balances::free_balance(cluster_manager.clone());
		assert_eq!(
			balance_before_decision_deposit
				.saturating_sub(CLUSTER_PROTOCOL_ACTIVATOR_DECISION_DEPOSIT),
			balance_after_decision_deposit
		);

		let referendum =
			polkadot_sdk::pallet_referenda::ReferendumInfoFor::<Test>::get(referenda_index)
				.unwrap();
		assert!(matches!(referendum, ReferendumInfo::Ongoing(..)));

		assert_ok!(ConvictionVoting::vote(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			referenda_index,
			AccountVote::Standard {
				vote: Vote { aye: true, conviction: Conviction::Locked6x },
				balance: Balances::free_balance(cluster_node_1_provider.clone())
			}
		));

		assert_ok!(Referenda::nudge_referendum(RuntimeOrigin::root(), referenda_index));
		fast_forward_to(3);
		assert_ok!(Referenda::nudge_referendum(RuntimeOrigin::root(), referenda_index));

		let referendum =
			polkadot_sdk::pallet_referenda::ReferendumInfoFor::<Test>::get(referenda_index)
				.unwrap();
		assert!(matches!(referendum, ReferendumInfo::Approved(..)));

		let balance_before_submission_deposit_refund =
			Balances::free_balance(cluster_manager.clone());
		assert_ok!(DdcClustersGov::refund_submission_deposit(
			RuntimeOrigin::signed(cluster_manager.clone()),
			referenda_index,
		));
		let balance_after_submission_deposit_refund =
			Balances::free_balance(cluster_manager.clone());

		assert_eq!(
			balance_before_submission_deposit_refund.saturating_add(submission_deposit_amount),
			balance_after_submission_deposit_refund
		);
		System::assert_last_event(
			Event::SubmissionDepositRefunded {
				referenda_index,
				depositor: cluster_manager.clone(),
				amount: submission_deposit_amount,
			}
			.into(),
		);

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_activation_proposal_approved_with_supermajority_consensus_and_prime_default_vote(
) {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::PrimeDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Supermajority,
		});

		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			false,
			ClusterMember::NodeProvider(cluster_node_1_key.clone()),
		));

		let start = BlockNumber::from(1_u64);
		let end = start + <Test as pallet::Config>::ClusterProposalDuration::get();
		fast_forward_to(end + 1);

		let balance_before_submission_deposit = Balances::free_balance(cluster_manager.clone());
		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			ClusterMember::ClusterManager,
		));

		let referenda_count = polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get();
		assert_eq!(referenda_count, 1);
		let referenda_index = referenda_count - 1;

		let submission_deposit_amount =
			<Test as polkadot_sdk::pallet_referenda::Config>::SubmissionDeposit::get()
				.saturated_into::<u128>();

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		assert_eq!(
			SubmissionDeposits::<Test>::get(referenda_index),
			Some(ReferendaSubmissionDeposit {
				depositor: cluster_manager.clone(),
				amount: submission_deposit_amount
			})
		);

		let balance_after_submission_deposit = Balances::free_balance(cluster_manager.clone());
		assert_eq!(
			balance_before_submission_deposit.saturating_sub(submission_deposit_amount),
			balance_after_submission_deposit
		);

		System::assert_has_event(Event::Closed { cluster_id, yes: 3, no: 1 }.into());
		System::assert_has_event(Event::Approved { cluster_id }.into());
		System::assert_has_event(Event::ReferendumSubmitted { cluster_id }.into());
		System::assert_has_event(
			Event::SubmissionDepositRetained {
				referenda_index,
				depositor: cluster_manager.clone(),
				amount: submission_deposit_amount,
			}
			.into(),
		);
		System::assert_has_event(Event::Removed { cluster_id }.into());

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_activation_proposal_early_disapproved_with_supermajority_consensus_and_prime_default_vote(
) {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::PrimeDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Supermajority,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		let cluster_node_2_provider = AccountId::from(NODE_PROVIDER_ID_2);
		let cluster_node_2_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_2));

		let cluster_node_3_provider = AccountId::from(NODE_PROVIDER_ID_3);
		let cluster_node_3_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_3));

		assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			false,
			ClusterMember::NodeProvider(cluster_node_1_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_2_provider.clone()),
			cluster_id,
			false,
			ClusterMember::NodeProvider(cluster_node_2_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			cluster_id,
			false,
			ClusterMember::NodeProvider(cluster_node_3_key),
		));

		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			ClusterMember::ClusterManager,
		));

		// As the quorum is not reached, the proposal gets rejected and no referenda is created
		assert_eq!(polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get(), 0);

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		System::assert_has_event(Event::Closed { cluster_id, yes: 1, no: 3 }.into());
		System::assert_has_event(Event::Disapproved { cluster_id }.into());
		System::assert_has_event(Event::Removed { cluster_id }.into());

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_activation_proposal_disapproved_with_supermajority_consensus_and_prime_default_vote(
) {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::PrimeDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Supermajority,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone()
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			false,
			ClusterMember::ClusterManager,
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_1_key.clone()),
		));

		let start = BlockNumber::from(1_u64);
		let end = start + <Test as pallet::Config>::ClusterProposalDuration::get();
		fast_forward_to(end + 1);

		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			ClusterMember::ClusterManager,
		));

		// As the quorum is not reached, the proposal gets rejected and no referenda is created
		assert_eq!(polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get(), 0);

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		System::assert_has_event(Event::Closed { cluster_id, yes: 1, no: 3 }.into());
		System::assert_has_event(Event::Disapproved { cluster_id }.into());
		System::assert_has_event(Event::Removed { cluster_id }.into());

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_activation_proposal_cannot_be_closed_if_threshold_is_not_reached_with_supermajority_consensus_and_prime_default_vote(
) {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::PrimeDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Supermajority,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone()
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(cluster_manager.clone()),
				cluster_id,
				ClusterMember::ClusterManager,
			),
			Error::<Test>::TooEarly
		);

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_activation_proposal_early_approved_with_unanimous_consensus_and_nay_default_vote(
) {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::NayAsDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Unanimous,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		let cluster_node_2_provider = AccountId::from(NODE_PROVIDER_ID_2);
		let cluster_node_2_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_2));

		let cluster_node_3_provider = AccountId::from(NODE_PROVIDER_ID_3);
		let cluster_node_3_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_3));

		assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone()
		));
		let seats = 4; // 3 validated nodes + 1 cluster manager
		let threshold = <Test as pallet::Config>::SeatsConsensus::get_threshold(seats);
		System::assert_last_event(
			Event::Proposed { account: cluster_manager.clone(), cluster_id, threshold }.into(),
		);

		let not_cluster_manager = AccountId::from([0; 32]);
		assert_noop!(
			DdcClustersGov::vote_proposal(
				RuntimeOrigin::signed(not_cluster_manager.clone()),
				cluster_id,
				true,
				ClusterMember::ClusterManager,
			),
			Error::<Test>::NotClusterManager
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(voters(&votes.ayes), vec![cluster_manager.clone()]);
		System::assert_last_event(
			Event::Voted {
				account: cluster_manager.clone(),
				cluster_id,
				voted: true,
				yes: 1,
				no: 0,
			}
			.into(),
		);

		let not_node_provider = AccountId::from([128; 32]);
		let not_cluster_node_key = NodePubKey::StoragePubKey(AccountId::from([128; 32]));
		assert_noop!(
			DdcClustersGov::vote_proposal(
				RuntimeOrigin::signed(cluster_node_1_provider.clone()),
				cluster_id,
				true,
				ClusterMember::NodeProvider(not_cluster_node_key.clone()),
			),
			Error::<Test>::NoClusterNode
		);

		assert_noop!(
			DdcClustersGov::vote_proposal(
				RuntimeOrigin::signed(not_node_provider.clone()),
				cluster_id,
				true,
				ClusterMember::NodeProvider(cluster_node_1_key.clone()),
			),
			Error::<Test>::NotNodeProvider
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_1_key.clone()),
		));
		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(
			voters(&votes.ayes),
			vec![cluster_manager.clone(), cluster_node_1_provider.clone()]
		);
		System::assert_last_event(
			Event::Voted {
				account: cluster_node_1_provider.clone(),
				cluster_id,
				voted: true,
				yes: 2,
				no: 0,
			}
			.into(),
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_2_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_2_key),
		));
		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(
			voters(&votes.ayes),
			vec![
				cluster_manager.clone(),
				cluster_node_1_provider.clone(),
				cluster_node_2_provider.clone()
			]
		);
		System::assert_last_event(
			Event::Voted {
				account: cluster_node_2_provider.clone(),
				cluster_id,
				voted: true,
				yes: 3,
				no: 0,
			}
			.into(),
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_3_key),
		));
		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(
			voters(&votes.ayes),
			vec![
				cluster_manager.clone(),
				cluster_node_1_provider.clone(),
				cluster_node_2_provider.clone(),
				cluster_node_3_provider.clone()
			]
		);
		System::assert_last_event(
			Event::Voted {
				account: cluster_node_3_provider.clone(),
				cluster_id,
				voted: true,
				yes: 4,
				no: 0,
			}
			.into(),
		);

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(not_cluster_manager.clone()),
				cluster_id,
				ClusterMember::ClusterManager,
			),
			Error::<Test>::NotClusterManager
		);

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(cluster_node_1_provider.clone()),
				cluster_id,
				ClusterMember::NodeProvider(not_cluster_node_key.clone()),
			),
			Error::<Test>::NotValidatedNode
		);

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(not_node_provider.clone()),
				cluster_id,
				ClusterMember::NodeProvider(cluster_node_1_key.clone()),
			),
			Error::<Test>::NotNodeProvider
		);

		let balance_before_submission_deposit = Balances::free_balance(cluster_manager.clone());
		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			ClusterMember::ClusterManager,
		));

		let referenda_count = polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get();
		assert_eq!(referenda_count, 1);
		let referenda_index = referenda_count - 1;

		let submission_deposit_amount =
			<Test as polkadot_sdk::pallet_referenda::Config>::SubmissionDeposit::get()
				.saturated_into::<u128>();

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		assert_eq!(
			SubmissionDeposits::<Test>::get(referenda_index),
			Some(ReferendaSubmissionDeposit {
				depositor: cluster_manager.clone(),
				amount: submission_deposit_amount
			})
		);

		let balance_after_submission_deposit = Balances::free_balance(cluster_manager.clone());
		assert_eq!(
			balance_before_submission_deposit.saturating_sub(submission_deposit_amount),
			balance_after_submission_deposit
		);

		System::assert_has_event(Event::Closed { cluster_id, yes: 4, no: 0 }.into());
		System::assert_has_event(Event::Approved { cluster_id }.into());
		System::assert_has_event(Event::ReferendumSubmitted { cluster_id }.into());
		System::assert_has_event(
			Event::SubmissionDepositRetained {
				referenda_index,
				depositor: cluster_manager.clone(),
				amount: submission_deposit_amount,
			}
			.into(),
		);
		System::assert_has_event(Event::Removed { cluster_id }.into());

		// OpenGov

		let balance_before_decision_deposit = Balances::free_balance(cluster_manager.clone());
		assert_ok!(Referenda::place_decision_deposit(
			RuntimeOrigin::signed(cluster_manager.clone()),
			referenda_index,
		));
		let balance_after_decision_deposit = Balances::free_balance(cluster_manager.clone());
		assert_eq!(
			balance_before_decision_deposit
				.saturating_sub(CLUSTER_PROTOCOL_ACTIVATOR_DECISION_DEPOSIT),
			balance_after_decision_deposit
		);

		let referendum =
			polkadot_sdk::pallet_referenda::ReferendumInfoFor::<Test>::get(referenda_index)
				.unwrap();
		assert!(matches!(referendum, ReferendumInfo::Ongoing(..)));

		assert_ok!(ConvictionVoting::vote(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			referenda_index,
			AccountVote::Standard {
				vote: Vote { aye: true, conviction: Conviction::Locked6x },
				balance: Balances::free_balance(cluster_node_1_provider.clone())
			}
		));

		assert_ok!(Referenda::nudge_referendum(RuntimeOrigin::root(), referenda_index));
		fast_forward_to(3);
		assert_ok!(Referenda::nudge_referendum(RuntimeOrigin::root(), referenda_index));

		let referendum =
			polkadot_sdk::pallet_referenda::ReferendumInfoFor::<Test>::get(referenda_index)
				.unwrap();
		assert!(matches!(referendum, ReferendumInfo::Approved(..)));

		let balance_before_submission_deposit_refund =
			Balances::free_balance(cluster_manager.clone());
		assert_ok!(DdcClustersGov::refund_submission_deposit(
			RuntimeOrigin::signed(cluster_manager.clone()),
			referenda_index,
		));
		let balance_after_submission_deposit_refund =
			Balances::free_balance(cluster_manager.clone());

		assert_eq!(
			balance_before_submission_deposit_refund.saturating_add(submission_deposit_amount),
			balance_after_submission_deposit_refund
		);
		System::assert_last_event(
			Event::SubmissionDepositRefunded {
				referenda_index,
				depositor: cluster_manager.clone(),
				amount: submission_deposit_amount,
			}
			.into(),
		);

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_activation_proposal_approved_with_unanimous_consensus_and_nay_default_vote() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::NayAsDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Unanimous,
		});

		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		let cluster_node_2_provider = AccountId::from(NODE_PROVIDER_ID_2);
		let cluster_node_2_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_2));

		let cluster_node_3_provider = AccountId::from(NODE_PROVIDER_ID_3);
		let cluster_node_3_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_3));

		assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_1_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_2_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_2_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_3_key.clone()),
		));

		let start = BlockNumber::from(1_u64);
		let end = start + <Test as pallet::Config>::ClusterProposalDuration::get();
		fast_forward_to(end + 1);

		let balance_before_submission_deposit = Balances::free_balance(cluster_manager.clone());
		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			ClusterMember::ClusterManager,
		));

		let referenda_count = polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get();
		assert_eq!(referenda_count, 1);
		let referenda_index = referenda_count - 1;

		let submission_deposit_amount =
			<Test as polkadot_sdk::pallet_referenda::Config>::SubmissionDeposit::get()
				.saturated_into::<u128>();

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		assert_eq!(
			SubmissionDeposits::<Test>::get(referenda_index),
			Some(ReferendaSubmissionDeposit {
				depositor: cluster_manager.clone(),
				amount: submission_deposit_amount
			})
		);

		let balance_after_submission_deposit = Balances::free_balance(cluster_manager.clone());
		assert_eq!(
			balance_before_submission_deposit.saturating_sub(submission_deposit_amount),
			balance_after_submission_deposit
		);

		System::assert_has_event(Event::Closed { cluster_id, yes: 4, no: 0 }.into());
		System::assert_has_event(Event::Approved { cluster_id }.into());
		System::assert_has_event(Event::ReferendumSubmitted { cluster_id }.into());
		System::assert_has_event(
			Event::SubmissionDepositRetained {
				referenda_index,
				depositor: cluster_manager.clone(),
				amount: submission_deposit_amount,
			}
			.into(),
		);
		System::assert_has_event(Event::Removed { cluster_id }.into());

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_activation_proposal_early_disapproved_with_unanimous_consensus_and_nay_default_vote(
) {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::NayAsDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Unanimous,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		let cluster_node_2_provider = AccountId::from(NODE_PROVIDER_ID_2);
		let cluster_node_2_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_2));

		let cluster_node_3_provider = AccountId::from(NODE_PROVIDER_ID_3);
		let cluster_node_3_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_3));

		assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_1_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_2_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_2_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			cluster_id,
			false,
			ClusterMember::NodeProvider(cluster_node_3_key),
		));

		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			ClusterMember::ClusterManager,
		));

		// As the quorum is not reached, the proposal gets rejected and no referenda is created
		assert_eq!(polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get(), 0);

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		System::assert_has_event(Event::Closed { cluster_id, yes: 3, no: 1 }.into());
		System::assert_has_event(Event::Disapproved { cluster_id }.into());
		System::assert_has_event(Event::Removed { cluster_id }.into());

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_activation_proposal_disapproved_with_unanimous_consensus_and_nay_default_vote()
{
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::NayAsDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Unanimous,
		});

		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		let cluster_node_2_provider = AccountId::from(NODE_PROVIDER_ID_2);
		let cluster_node_2_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_2));

		assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone()
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_1_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_2_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_2_key.clone()),
		));

		let start = BlockNumber::from(1_u64);
		let end = start + <Test as pallet::Config>::ClusterProposalDuration::get();
		fast_forward_to(end + 1);

		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			ClusterMember::ClusterManager,
		));

		// As the quorum is not reached, the proposal gets rejected and no referenda is created
		assert_eq!(polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get(), 0);

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		System::assert_has_event(Event::Closed { cluster_id, yes: 3, no: 1 }.into());
		System::assert_has_event(Event::Disapproved { cluster_id }.into());
		System::assert_has_event(Event::Removed { cluster_id }.into());

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_activation_proposal_cannot_be_closed_if_threshold_is_not_reached_with_unanimous_consensus_and_nay_default_vote(
) {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::NayAsDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Unanimous,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		let cluster_node_2_provider = AccountId::from(NODE_PROVIDER_ID_2);
		let cluster_node_2_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_2));

		assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone()
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_1_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_2_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_2_key.clone()),
		));

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(cluster_manager.clone()),
				cluster_id,
				ClusterMember::ClusterManager,
			),
			Error::<Test>::TooEarly
		);

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_update_proposal_early_approved_with_supermajority_consensus_and_prime_default_vote(
) {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::PrimeDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Supermajority,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		let cluster_node_2_provider = AccountId::from(NODE_PROVIDER_ID_2);
		let cluster_node_2_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_2));

		let cluster_node_3_provider = AccountId::from(NODE_PROVIDER_ID_3);
		let cluster_node_3_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_3));

		assert_ok!(DdcClustersGov::propose_update_cluster_protocol(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
			ClusterMember::NodeProvider(cluster_node_3_key.clone()),
		));
		let seats = 4; // 3 validated nodes + 1 cluster manager
		let threshold = <Test as pallet::Config>::SeatsConsensus::get_threshold(seats);
		System::assert_last_event(
			Event::Proposed { account: cluster_node_3_provider.clone(), cluster_id, threshold }
				.into(),
		);

		let not_cluster_manager = AccountId::from([0; 32]);
		assert_noop!(
			DdcClustersGov::vote_proposal(
				RuntimeOrigin::signed(not_cluster_manager.clone()),
				cluster_id,
				true,
				ClusterMember::ClusterManager,
			),
			Error::<Test>::NotClusterManager
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(voters(&votes.ayes), vec![cluster_manager.clone()]);
		System::assert_last_event(
			Event::Voted {
				account: cluster_manager.clone(),
				cluster_id,
				voted: true,
				yes: 1,
				no: 0,
			}
			.into(),
		);

		let not_node_provider = AccountId::from([128; 32]);
		let not_cluster_node_key = NodePubKey::StoragePubKey(AccountId::from([128; 32]));
		assert_noop!(
			DdcClustersGov::vote_proposal(
				RuntimeOrigin::signed(cluster_node_1_provider.clone()),
				cluster_id,
				true,
				ClusterMember::NodeProvider(not_cluster_node_key.clone()),
			),
			Error::<Test>::NoClusterNode
		);

		assert_noop!(
			DdcClustersGov::vote_proposal(
				RuntimeOrigin::signed(not_node_provider.clone()),
				cluster_id,
				true,
				ClusterMember::NodeProvider(cluster_node_1_key.clone()),
			),
			Error::<Test>::NotNodeProvider
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_1_key.clone()),
		));
		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(
			voters(&votes.ayes),
			vec![cluster_manager.clone(), cluster_node_1_provider.clone()]
		);
		System::assert_last_event(
			Event::Voted {
				account: cluster_node_1_provider.clone(),
				cluster_id,
				voted: true,
				yes: 2,
				no: 0,
			}
			.into(),
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_2_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_2_key),
		));
		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(
			voters(&votes.ayes),
			vec![
				cluster_manager.clone(),
				cluster_node_1_provider.clone(),
				cluster_node_2_provider.clone()
			]
		);
		System::assert_last_event(
			Event::Voted {
				account: cluster_node_2_provider.clone(),
				cluster_id,
				voted: true,
				yes: 3,
				no: 0,
			}
			.into(),
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_3_key.clone()),
		));
		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(
			voters(&votes.ayes),
			vec![
				cluster_manager.clone(),
				cluster_node_1_provider.clone(),
				cluster_node_2_provider.clone(),
				cluster_node_3_provider.clone()
			]
		);
		System::assert_last_event(
			Event::Voted {
				account: cluster_node_3_provider.clone(),
				cluster_id,
				voted: true,
				yes: 4,
				no: 0,
			}
			.into(),
		);

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(not_cluster_manager.clone()),
				cluster_id,
				ClusterMember::ClusterManager,
			),
			Error::<Test>::NotClusterManager
		);

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(cluster_node_1_provider.clone()),
				cluster_id,
				ClusterMember::NodeProvider(not_cluster_node_key.clone()),
			),
			Error::<Test>::NotValidatedNode
		);

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(not_node_provider.clone()),
				cluster_id,
				ClusterMember::NodeProvider(cluster_node_1_key.clone()),
			),
			Error::<Test>::NotNodeProvider
		);

		let balance_before_submission_deposit = Balances::free_balance(cluster_manager.clone());
		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			cluster_id,
			ClusterMember::NodeProvider(cluster_node_3_key.clone()),
		));

		let referenda_count = polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get();
		assert_eq!(referenda_count, 1);
		let referenda_index = referenda_count - 1;

		let submission_deposit_amount =
			<Test as polkadot_sdk::pallet_referenda::Config>::SubmissionDeposit::get()
				.saturated_into::<u128>();

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		assert_eq!(
			SubmissionDeposits::<Test>::get(referenda_index),
			Some(ReferendaSubmissionDeposit {
				depositor: cluster_node_3_provider.clone(),
				amount: submission_deposit_amount
			})
		);

		let balance_after_submission_deposit =
			Balances::free_balance(cluster_node_3_provider.clone());
		assert_eq!(
			balance_before_submission_deposit.saturating_sub(submission_deposit_amount),
			balance_after_submission_deposit
		);

		System::assert_has_event(Event::Closed { cluster_id, yes: 4, no: 0 }.into());
		System::assert_has_event(Event::Approved { cluster_id }.into());
		System::assert_has_event(Event::ReferendumSubmitted { cluster_id }.into());
		System::assert_has_event(
			Event::SubmissionDepositRetained {
				referenda_index,
				depositor: cluster_node_3_provider.clone(),
				amount: submission_deposit_amount,
			}
			.into(),
		);
		System::assert_has_event(Event::Removed { cluster_id }.into());

		// OpenGov

		let balance_before_decision_deposit =
			Balances::free_balance(cluster_node_3_provider.clone());
		assert_ok!(Referenda::place_decision_deposit(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			referenda_index,
		));
		let balance_after_decision_deposit =
			Balances::free_balance(cluster_node_3_provider.clone());
		assert_eq!(
			balance_before_decision_deposit
				.saturating_sub(CLUSTER_PROTOCOL_UPDATER_DECISION_DEPOSIT),
			balance_after_decision_deposit
		);

		let referendum =
			polkadot_sdk::pallet_referenda::ReferendumInfoFor::<Test>::get(referenda_index)
				.unwrap();
		assert!(matches!(referendum, ReferendumInfo::Ongoing(..)));

		assert_ok!(ConvictionVoting::vote(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			referenda_index,
			AccountVote::Standard {
				vote: Vote { aye: true, conviction: Conviction::Locked6x },
				balance: Balances::free_balance(cluster_node_1_provider.clone())
			}
		));

		assert_ok!(Referenda::nudge_referendum(RuntimeOrigin::root(), referenda_index));
		fast_forward_to(3);
		assert_ok!(Referenda::nudge_referendum(RuntimeOrigin::root(), referenda_index));

		let referendum =
			polkadot_sdk::pallet_referenda::ReferendumInfoFor::<Test>::get(referenda_index)
				.unwrap();
		assert!(matches!(referendum, ReferendumInfo::Approved(..)));

		let balance_before_submission_deposit_refund =
			Balances::free_balance(cluster_node_3_provider.clone());
		assert_ok!(DdcClustersGov::refund_submission_deposit(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			referenda_index,
		));
		let balance_after_submission_deposit_refund =
			Balances::free_balance(cluster_node_3_provider.clone());

		assert_eq!(
			balance_before_submission_deposit_refund.saturating_add(submission_deposit_amount),
			balance_after_submission_deposit_refund
		);
		System::assert_last_event(
			Event::SubmissionDepositRefunded {
				referenda_index,
				depositor: cluster_node_3_provider.clone(),
				amount: submission_deposit_amount,
			}
			.into(),
		);

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_update_proposal_approved_with_supermajority_consensus_and_prime_default_vote() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::PrimeDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Supermajority,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		let cluster_node_2_provider = AccountId::from(NODE_PROVIDER_ID_2);
		let cluster_node_2_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_2));

		assert_ok!(DdcClustersGov::propose_update_cluster_protocol(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
			ClusterMember::NodeProvider(cluster_node_1_key.clone())
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_2_provider.clone()),
			cluster_id,
			false,
			ClusterMember::NodeProvider(cluster_node_2_key.clone()),
		));

		let start = BlockNumber::from(1_u64);
		let end = start + <Test as pallet::Config>::ClusterProposalDuration::get();
		fast_forward_to(end + 1);

		let balance_before_submission_deposit = Balances::free_balance(cluster_manager.clone());
		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			ClusterMember::ClusterManager,
		));

		let referenda_count = polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get();
		assert_eq!(referenda_count, 1);
		let referenda_index = referenda_count - 1;

		let submission_deposit_amount =
			<Test as polkadot_sdk::pallet_referenda::Config>::SubmissionDeposit::get()
				.saturated_into::<u128>();

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		assert_eq!(
			SubmissionDeposits::<Test>::get(referenda_index),
			Some(ReferendaSubmissionDeposit {
				depositor: cluster_manager.clone(),
				amount: submission_deposit_amount
			})
		);

		let balance_after_submission_deposit = Balances::free_balance(cluster_manager.clone());
		assert_eq!(
			balance_before_submission_deposit.saturating_sub(submission_deposit_amount),
			balance_after_submission_deposit
		);

		System::assert_has_event(Event::Closed { cluster_id, yes: 3, no: 1 }.into());
		System::assert_has_event(Event::Approved { cluster_id }.into());
		System::assert_has_event(Event::ReferendumSubmitted { cluster_id }.into());
		System::assert_has_event(
			Event::SubmissionDepositRetained {
				referenda_index,
				depositor: cluster_manager.clone(),
				amount: submission_deposit_amount,
			}
			.into(),
		);
		System::assert_has_event(Event::Removed { cluster_id }.into());

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_update_proposal_early_disapproved_with_supermajority_consensus_and_prime_default_vote(
) {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::PrimeDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Supermajority,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		let cluster_node_2_provider = AccountId::from(NODE_PROVIDER_ID_2);
		let cluster_node_2_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_2));

		let cluster_node_3_provider = AccountId::from(NODE_PROVIDER_ID_3);
		let cluster_node_3_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_3));

		assert_ok!(DdcClustersGov::propose_update_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
			ClusterMember::ClusterManager
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			false,
			ClusterMember::NodeProvider(cluster_node_1_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_2_provider.clone()),
			cluster_id,
			false,
			ClusterMember::NodeProvider(cluster_node_2_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			cluster_id,
			false,
			ClusterMember::NodeProvider(cluster_node_3_key),
		));

		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			ClusterMember::ClusterManager,
		));

		// As the quorum is not reached, the proposal gets rejected and no referenda is created
		assert_eq!(polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get(), 0);

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		System::assert_has_event(Event::Closed { cluster_id, yes: 1, no: 3 }.into());
		System::assert_has_event(Event::Disapproved { cluster_id }.into());
		System::assert_has_event(Event::Removed { cluster_id }.into());

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_update_proposal_disapproved_with_supermajority_consensus_and_prime_default_vote(
) {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::PrimeDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Supermajority,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		assert_ok!(DdcClustersGov::propose_update_cluster_protocol(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
			ClusterMember::NodeProvider(cluster_node_1_key.clone())
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			false,
			ClusterMember::ClusterManager
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_1_key.clone())
		));

		let start = BlockNumber::from(1_u64);
		let end = start + <Test as pallet::Config>::ClusterProposalDuration::get();
		fast_forward_to(end + 1);

		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			ClusterMember::NodeProvider(cluster_node_1_key.clone())
		));

		// As the quorum is not reached, the proposal gets rejected and no referenda is created
		assert_eq!(polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get(), 0);

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		System::assert_has_event(Event::Closed { cluster_id, yes: 1, no: 3 }.into());
		System::assert_has_event(Event::Disapproved { cluster_id }.into());
		System::assert_has_event(Event::Removed { cluster_id }.into());

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_update_proposal_cannot_be_closed_if_threshold_is_not_reached_with_supermajority_consensus_and_prime_default_vote(
) {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::PrimeDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Supermajority,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		assert_ok!(DdcClustersGov::propose_update_cluster_protocol(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
			ClusterMember::NodeProvider(cluster_node_1_key.clone())
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_1_key.clone())
		));

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(cluster_node_1_provider.clone()),
				cluster_id,
				ClusterMember::NodeProvider(cluster_node_1_key)
			),
			Error::<Test>::TooEarly
		);

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_update_proposal_early_approved_with_unanimous_consensus_and_nay_default_vote() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::NayAsDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Unanimous,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		let cluster_node_2_provider = AccountId::from(NODE_PROVIDER_ID_2);
		let cluster_node_2_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_2));

		let cluster_node_3_provider = AccountId::from(NODE_PROVIDER_ID_3);
		let cluster_node_3_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_3));

		assert_ok!(DdcClustersGov::propose_update_cluster_protocol(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
			ClusterMember::NodeProvider(cluster_node_3_key.clone()),
		));
		let seats = 4; // 3 validated nodes + 1 cluster manager
		let threshold = <Test as pallet::Config>::SeatsConsensus::get_threshold(seats);
		System::assert_last_event(
			Event::Proposed { account: cluster_node_3_provider.clone(), cluster_id, threshold }
				.into(),
		);

		let not_cluster_manager = AccountId::from([0; 32]);
		assert_noop!(
			DdcClustersGov::vote_proposal(
				RuntimeOrigin::signed(not_cluster_manager.clone()),
				cluster_id,
				true,
				ClusterMember::ClusterManager,
			),
			Error::<Test>::NotClusterManager
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(voters(&votes.ayes), vec![cluster_manager.clone()]);
		System::assert_last_event(
			Event::Voted {
				account: cluster_manager.clone(),
				cluster_id,
				voted: true,
				yes: 1,
				no: 0,
			}
			.into(),
		);

		let not_node_provider = AccountId::from([128; 32]);
		let not_cluster_node_key = NodePubKey::StoragePubKey(AccountId::from([128; 32]));
		assert_noop!(
			DdcClustersGov::vote_proposal(
				RuntimeOrigin::signed(cluster_node_1_provider.clone()),
				cluster_id,
				true,
				ClusterMember::NodeProvider(not_cluster_node_key.clone()),
			),
			Error::<Test>::NoClusterNode
		);

		assert_noop!(
			DdcClustersGov::vote_proposal(
				RuntimeOrigin::signed(not_node_provider.clone()),
				cluster_id,
				true,
				ClusterMember::NodeProvider(cluster_node_1_key.clone()),
			),
			Error::<Test>::NotNodeProvider
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_1_key.clone()),
		));
		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(
			voters(&votes.ayes),
			vec![cluster_manager.clone(), cluster_node_1_provider.clone()]
		);
		System::assert_last_event(
			Event::Voted {
				account: cluster_node_1_provider.clone(),
				cluster_id,
				voted: true,
				yes: 2,
				no: 0,
			}
			.into(),
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_2_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_2_key),
		));
		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(
			voters(&votes.ayes),
			vec![
				cluster_manager.clone(),
				cluster_node_1_provider.clone(),
				cluster_node_2_provider.clone()
			]
		);
		System::assert_last_event(
			Event::Voted {
				account: cluster_node_2_provider.clone(),
				cluster_id,
				voted: true,
				yes: 3,
				no: 0,
			}
			.into(),
		);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_3_key.clone()),
		));
		let votes = ClusterProposalVoting::<Test>::get(cluster_id).unwrap();
		assert_eq!(
			voters(&votes.ayes),
			vec![
				cluster_manager.clone(),
				cluster_node_1_provider.clone(),
				cluster_node_2_provider.clone(),
				cluster_node_3_provider.clone()
			]
		);
		System::assert_last_event(
			Event::Voted {
				account: cluster_node_3_provider.clone(),
				cluster_id,
				voted: true,
				yes: 4,
				no: 0,
			}
			.into(),
		);

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(not_cluster_manager.clone()),
				cluster_id,
				ClusterMember::ClusterManager,
			),
			Error::<Test>::NotClusterManager
		);

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(cluster_node_1_provider.clone()),
				cluster_id,
				ClusterMember::NodeProvider(not_cluster_node_key.clone()),
			),
			Error::<Test>::NotValidatedNode
		);

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(not_node_provider.clone()),
				cluster_id,
				ClusterMember::NodeProvider(cluster_node_1_key.clone()),
			),
			Error::<Test>::NotNodeProvider
		);

		let balance_before_submission_deposit = Balances::free_balance(cluster_manager.clone());
		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			cluster_id,
			ClusterMember::NodeProvider(cluster_node_3_key.clone()),
		));

		let referenda_count = polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get();
		assert_eq!(referenda_count, 1);
		let referenda_index = referenda_count - 1;

		let submission_deposit_amount =
			<Test as polkadot_sdk::pallet_referenda::Config>::SubmissionDeposit::get()
				.saturated_into::<u128>();

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		assert_eq!(
			SubmissionDeposits::<Test>::get(referenda_index),
			Some(ReferendaSubmissionDeposit {
				depositor: cluster_node_3_provider.clone(),
				amount: submission_deposit_amount
			})
		);

		let balance_after_submission_deposit =
			Balances::free_balance(cluster_node_3_provider.clone());
		assert_eq!(
			balance_before_submission_deposit.saturating_sub(submission_deposit_amount),
			balance_after_submission_deposit
		);

		System::assert_has_event(Event::Closed { cluster_id, yes: 4, no: 0 }.into());
		System::assert_has_event(Event::Approved { cluster_id }.into());
		System::assert_has_event(Event::ReferendumSubmitted { cluster_id }.into());
		System::assert_has_event(
			Event::SubmissionDepositRetained {
				referenda_index,
				depositor: cluster_node_3_provider.clone(),
				amount: submission_deposit_amount,
			}
			.into(),
		);
		System::assert_has_event(Event::Removed { cluster_id }.into());

		// OpenGov

		let balance_before_decision_deposit =
			Balances::free_balance(cluster_node_3_provider.clone());
		assert_ok!(Referenda::place_decision_deposit(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			referenda_index,
		));
		let balance_after_decision_deposit =
			Balances::free_balance(cluster_node_3_provider.clone());
		assert_eq!(
			balance_before_decision_deposit
				.saturating_sub(CLUSTER_PROTOCOL_UPDATER_DECISION_DEPOSIT),
			balance_after_decision_deposit
		);

		let referendum =
			polkadot_sdk::pallet_referenda::ReferendumInfoFor::<Test>::get(referenda_index)
				.unwrap();
		assert!(matches!(referendum, ReferendumInfo::Ongoing(..)));

		assert_ok!(ConvictionVoting::vote(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			referenda_index,
			AccountVote::Standard {
				vote: Vote { aye: true, conviction: Conviction::Locked6x },
				balance: Balances::free_balance(cluster_node_1_provider.clone())
			}
		));

		assert_ok!(Referenda::nudge_referendum(RuntimeOrigin::root(), referenda_index));
		fast_forward_to(3);
		assert_ok!(Referenda::nudge_referendum(RuntimeOrigin::root(), referenda_index));

		let referendum =
			polkadot_sdk::pallet_referenda::ReferendumInfoFor::<Test>::get(referenda_index)
				.unwrap();
		assert!(matches!(referendum, ReferendumInfo::Approved(..)));

		let balance_before_submission_deposit_refund =
			Balances::free_balance(cluster_node_3_provider.clone());
		assert_ok!(DdcClustersGov::refund_submission_deposit(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			referenda_index,
		));
		let balance_after_submission_deposit_refund =
			Balances::free_balance(cluster_node_3_provider.clone());

		assert_eq!(
			balance_before_submission_deposit_refund.saturating_add(submission_deposit_amount),
			balance_after_submission_deposit_refund
		);
		System::assert_last_event(
			Event::SubmissionDepositRefunded {
				referenda_index,
				depositor: cluster_node_3_provider.clone(),
				amount: submission_deposit_amount,
			}
			.into(),
		);

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_update_proposal_approved_with_unanimous_consensus_and_nay_default_vote() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::NayAsDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Unanimous,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		let cluster_node_2_provider = AccountId::from(NODE_PROVIDER_ID_2);
		let cluster_node_2_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_2));

		let cluster_node_3_provider = AccountId::from(NODE_PROVIDER_ID_3);
		let cluster_node_3_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_3));

		assert_ok!(DdcClustersGov::propose_update_cluster_protocol(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
			ClusterMember::NodeProvider(cluster_node_1_key.clone())
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_1_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_2_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_2_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_3_key.clone()),
		));

		let start = BlockNumber::from(1_u64);
		let end = start + <Test as pallet::Config>::ClusterProposalDuration::get();
		fast_forward_to(end + 1);

		let balance_before_submission_deposit = Balances::free_balance(cluster_manager.clone());
		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			ClusterMember::ClusterManager,
		));

		let referenda_count = polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get();
		assert_eq!(referenda_count, 1);
		let referenda_index = referenda_count - 1;

		let submission_deposit_amount =
			<Test as polkadot_sdk::pallet_referenda::Config>::SubmissionDeposit::get()
				.saturated_into::<u128>();

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		assert_eq!(
			SubmissionDeposits::<Test>::get(referenda_index),
			Some(ReferendaSubmissionDeposit {
				depositor: cluster_manager.clone(),
				amount: submission_deposit_amount
			})
		);

		let balance_after_submission_deposit = Balances::free_balance(cluster_manager.clone());
		assert_eq!(
			balance_before_submission_deposit.saturating_sub(submission_deposit_amount),
			balance_after_submission_deposit
		);

		System::assert_has_event(Event::Closed { cluster_id, yes: 4, no: 0 }.into());
		System::assert_has_event(Event::Approved { cluster_id }.into());
		System::assert_has_event(Event::ReferendumSubmitted { cluster_id }.into());
		System::assert_has_event(
			Event::SubmissionDepositRetained {
				referenda_index,
				depositor: cluster_manager.clone(),
				amount: submission_deposit_amount,
			}
			.into(),
		);
		System::assert_has_event(Event::Removed { cluster_id }.into());

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_update_proposal_early_disapproved_with_unanimous_consensus_and_nay_default_vote(
) {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::NayAsDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Unanimous,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		let cluster_node_2_provider = AccountId::from(NODE_PROVIDER_ID_2);
		let cluster_node_2_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_2));

		let cluster_node_3_provider = AccountId::from(NODE_PROVIDER_ID_3);
		let cluster_node_3_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_3));

		assert_ok!(DdcClustersGov::propose_update_cluster_protocol(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
			ClusterMember::ClusterManager
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_1_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_2_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_2_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			cluster_id,
			false,
			ClusterMember::NodeProvider(cluster_node_3_key),
		));

		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			ClusterMember::ClusterManager,
		));

		// As the quorum is not reached, the proposal gets rejected and no referenda is created
		assert_eq!(polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get(), 0);

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		System::assert_has_event(Event::Closed { cluster_id, yes: 3, no: 1 }.into());
		System::assert_has_event(Event::Disapproved { cluster_id }.into());
		System::assert_has_event(Event::Removed { cluster_id }.into());

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_update_proposal_disapproved_with_unanimous_consensus_and_nay_default_vote() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::NayAsDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Unanimous,
		});

		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_manager = AccountId::from(CLUSTER_MANAGER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		let cluster_node_2_provider = AccountId::from(NODE_PROVIDER_ID_2);
		let cluster_node_2_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_2));

		assert_ok!(DdcClustersGov::propose_update_cluster_protocol(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
			ClusterMember::NodeProvider(cluster_node_1_key.clone())
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_1_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_2_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_2_key.clone()),
		));

		let start = BlockNumber::from(1_u64);
		let end = start + <Test as pallet::Config>::ClusterProposalDuration::get();
		fast_forward_to(end + 1);

		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(cluster_manager.clone()),
			cluster_id,
			ClusterMember::ClusterManager,
		));

		// As the quorum is not reached, the proposal gets rejected and no referenda is created
		assert_eq!(polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get(), 0);

		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert!(!ClusterProposalVoting::<Test>::contains_key(cluster_id));

		System::assert_has_event(Event::Closed { cluster_id, yes: 3, no: 1 }.into());
		System::assert_has_event(Event::Disapproved { cluster_id }.into());
		System::assert_has_event(Event::Removed { cluster_id }.into());

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

#[test]
fn cluster_protocol_update_proposal_cannot_be_closed_if_threshold_is_not_reached_with_unanimous_consensus_and_nay_default_vote(
) {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Activated,
	);

	let node_1 = build_cluster_node(
		NODE_PUB_KEY_1,
		NODE_PROVIDER_ID_1,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_2 = build_cluster_node(
		NODE_PUB_KEY_2,
		NODE_PROVIDER_ID_2,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	let node_3 = build_cluster_node(
		NODE_PUB_KEY_3,
		NODE_PROVIDER_ID_3,
		StorageNodeParams::default(),
		CLUSTER_ID,
		ClusterNodeStatus::ValidationSucceeded,
		ClusterNodeKind::Genesis,
	);

	ExtBuilder.build_and_execute(cluster, vec![node_1, node_2, node_3], || {
		let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::NayAsDefaultVote,
		});
		let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Unanimous,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let cluster_protocol_params = default_cluster_protocol_params::<Test>();

		let cluster_node_1_provider = AccountId::from(NODE_PROVIDER_ID_1);
		let cluster_node_1_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_1));

		let cluster_node_2_provider = AccountId::from(NODE_PROVIDER_ID_2);
		let cluster_node_2_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_2));

		let cluster_node_3_provider = AccountId::from(NODE_PROVIDER_ID_3);
		let cluster_node_3_key = NodePubKey::StoragePubKey(AccountId::from(NODE_PUB_KEY_3));

		assert_ok!(DdcClustersGov::propose_update_cluster_protocol(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			cluster_protocol_params.clone(),
			ClusterMember::NodeProvider(cluster_node_1_key.clone())
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_1_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_1_key.clone())
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_2_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_2_key.clone()),
		));

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(cluster_node_3_provider.clone()),
			cluster_id,
			true,
			ClusterMember::NodeProvider(cluster_node_3_key),
		));

		assert_noop!(
			DdcClustersGov::close_proposal(
				RuntimeOrigin::signed(cluster_node_1_provider.clone()),
				cluster_id,
				ClusterMember::NodeProvider(cluster_node_1_key)
			),
			Error::<Test>::TooEarly
		);

		MockedDefaultVote::reset_and_release_lock(lock1);
		MockedSeatsConsensus::reset_and_release_lock(lock2);
	})
}

fn unanimous_cluster_with_providers(providers: [[u8; 32]; 3]) -> (BuiltCluster, Vec<BuiltNode>) {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);
	let nodes = [NODE_PUB_KEY_1, NODE_PUB_KEY_2, NODE_PUB_KEY_3]
		.into_iter()
		.zip(providers)
		.map(|(key, provider)| {
			build_cluster_node(
				key,
				provider,
				StorageNodeParams::default(),
				CLUSTER_ID,
				ClusterNodeStatus::ValidationSucceeded,
				ClusterNodeKind::Genesis,
			)
		})
		.collect();
	(cluster, nodes)
}

fn vote_as(account: [u8; 32], member: ClusterMember) -> DispatchResult {
	DdcClustersGov::vote_proposal(
		RuntimeOrigin::signed(AccountId::from(account)),
		ClusterId::from(CLUSTER_ID),
		true,
		member,
	)
}

fn node_member(key: [u8; 32]) -> ClusterMember {
	ClusterMember::NodeProvider(NodePubKey::StoragePubKey(AccountId::from(key)))
}

fn propose_unanimous_activation_and_vote_every_seat(seats: Vec<([u8; 32], ClusterMember)>) {
	let lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
		strategy: DefaultVoteVariant::NayAsDefaultVote,
	});
	let lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
		consensus: ConsensusVariant::Unanimous,
	});
	fast_forward_to(1);
	let cluster_id = ClusterId::from(CLUSTER_ID);
	assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
		RuntimeOrigin::signed(AccountId::from(CLUSTER_MANAGER_ID)),
		cluster_id,
		default_cluster_protocol_params::<Test>()
	));
	fast_forward_to(2);

	for (account, member) in seats {
		assert_ok!(vote_as(account, member));
	}
	assert_eq!(ClusterProposalVoting::<Test>::get(cluster_id).unwrap().ayes.len(), 4);

	assert_ok!(DdcClustersGov::close_proposal(
		RuntimeOrigin::signed(AccountId::from(CLUSTER_MANAGER_ID)),
		cluster_id,
		ClusterMember::ClusterManager,
	));
	assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
	System::assert_has_event(Event::Approved { cluster_id }.into());

	MockedDefaultVote::reset_and_release_lock(lock1);
	MockedSeatsConsensus::reset_and_release_lock(lock2);
}

#[test]
fn a_provider_with_two_nodes_votes_both_seats_and_a_unanimous_proposal_passes() {
	let (cluster, nodes) = unanimous_cluster_with_providers([
		NODE_PROVIDER_ID_1,
		NODE_PROVIDER_ID_1,
		NODE_PROVIDER_ID_3,
	]);
	ExtBuilder.build_and_execute(cluster, nodes, || {
		propose_unanimous_activation_and_vote_every_seat(vec![
			(CLUSTER_MANAGER_ID, ClusterMember::ClusterManager),
			(NODE_PROVIDER_ID_1, node_member(NODE_PUB_KEY_1)),
			(NODE_PROVIDER_ID_1, node_member(NODE_PUB_KEY_2)),
			(NODE_PROVIDER_ID_3, node_member(NODE_PUB_KEY_3)),
		]);
	})
}

#[test]
fn a_cluster_manager_providing_a_node_votes_both_seats_and_a_unanimous_proposal_passes() {
	let (cluster, nodes) = unanimous_cluster_with_providers([
		CLUSTER_MANAGER_ID,
		NODE_PROVIDER_ID_2,
		NODE_PROVIDER_ID_3,
	]);
	ExtBuilder.build_and_execute(cluster, nodes, || {
		propose_unanimous_activation_and_vote_every_seat(vec![
			(CLUSTER_MANAGER_ID, ClusterMember::ClusterManager),
			(CLUSTER_MANAGER_ID, node_member(NODE_PUB_KEY_1)),
			(NODE_PROVIDER_ID_2, node_member(NODE_PUB_KEY_2)),
			(NODE_PROVIDER_ID_3, node_member(NODE_PUB_KEY_3)),
		]);
	})
}

#[test]
fn the_same_seat_cannot_vote_twice() {
	let (cluster, nodes) = unanimous_cluster_with_providers([
		NODE_PROVIDER_ID_1,
		NODE_PROVIDER_ID_1,
		NODE_PROVIDER_ID_3,
	]);
	ExtBuilder.build_and_execute(cluster, nodes, || {
		fast_forward_to(1);
		assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
			RuntimeOrigin::signed(AccountId::from(CLUSTER_MANAGER_ID)),
			ClusterId::from(CLUSTER_ID),
			default_cluster_protocol_params::<Test>()
		));
		fast_forward_to(2);

		assert_ok!(vote_as(NODE_PROVIDER_ID_1, node_member(NODE_PUB_KEY_1)));
		assert_noop!(
			vote_as(NODE_PROVIDER_ID_1, node_member(NODE_PUB_KEY_1)),
			Error::<Test>::DuplicateVote
		);
	})
}

#[test]
fn a_manager_rotation_is_refused_while_a_cluster_proposal_is_open_or_its_referendum_is_ongoing() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);
	let nodes = [
		(NODE_PUB_KEY_1, NODE_PROVIDER_ID_1),
		(NODE_PUB_KEY_2, NODE_PROVIDER_ID_2),
		(NODE_PUB_KEY_3, NODE_PROVIDER_ID_3),
	]
	.map(|(key, provider)| {
		build_cluster_node(
			key,
			provider,
			StorageNodeParams::default(),
			CLUSTER_ID,
			ClusterNodeStatus::ValidationSucceeded,
			ClusterNodeKind::Genesis,
		)
	});

	ExtBuilder.build_and_execute(cluster, nodes.to_vec(), || {
		let _lock1 = MockedDefaultVote::set_and_hold_lock(MockDefaultVote {
			strategy: DefaultVoteVariant::PrimeDefaultVote,
		});
		let _lock2 = MockedSeatsConsensus::set_and_hold_lock(MockSeatsConsensus {
			consensus: ConsensusVariant::Supermajority,
		});
		fast_forward_to(1);

		let cluster_id = ClusterId::from(CLUSTER_ID);
		let manager = AccountId::from(CLUSTER_MANAGER_ID);
		let new_manager = AccountId::from([77; 32]);
		let _ = Balances::make_free_balance_be(&new_manager, ENDOWMENT);
		let rotate = || {
			pallet_ddc_clusters::Pallet::<Test>::set_cluster_manager(
				RuntimeOrigin::signed(manager.clone()),
				cluster_id,
				new_manager.clone(),
			)
		};

		assert_ok!(DdcClustersGov::propose_activate_cluster_protocol(
			RuntimeOrigin::signed(manager.clone()),
			cluster_id,
			default_cluster_protocol_params::<Test>()
		));
		assert!(DdcClustersGov::is_governance_ongoing(&cluster_id));
		assert_noop!(rotate(), pallet_ddc_clusters::Error::<Test>::ClusterGovernanceOngoing);

		assert_ok!(DdcClustersGov::vote_proposal(
			RuntimeOrigin::signed(manager.clone()),
			cluster_id,
			true,
			ClusterMember::ClusterManager,
		));
		for (key, provider) in [
			(NODE_PUB_KEY_1, NODE_PROVIDER_ID_1),
			(NODE_PUB_KEY_2, NODE_PROVIDER_ID_2),
			(NODE_PUB_KEY_3, NODE_PROVIDER_ID_3),
		] {
			assert_ok!(DdcClustersGov::vote_proposal(
				RuntimeOrigin::signed(AccountId::from(provider)),
				cluster_id,
				true,
				ClusterMember::NodeProvider(NodePubKey::StoragePubKey(AccountId::from(key))),
			));
		}
		assert_ok!(DdcClustersGov::close_proposal(
			RuntimeOrigin::signed(manager.clone()),
			cluster_id,
			ClusterMember::ClusterManager,
		));

		let referendum = polkadot_sdk::pallet_referenda::ReferendumCount::<Test>::get() - 1;
		assert!(!ClusterProposal::<Test>::contains_key(cluster_id));
		assert_eq!(ClusterReferendum::<Test>::get(cluster_id), Some(referendum));
		assert!(matches!(
			polkadot_sdk::pallet_referenda::ReferendumInfoFor::<Test>::get(referendum),
			Some(ReferendumInfo::Ongoing(_))
		));
		assert!(DdcClustersGov::is_governance_ongoing(&cluster_id));
		assert_noop!(rotate(), pallet_ddc_clusters::Error::<Test>::ClusterGovernanceOngoing);

		assert_ok!(Referenda::cancel(RuntimeOrigin::root(), referendum));
		assert!(!matches!(
			polkadot_sdk::pallet_referenda::ReferendumInfoFor::<Test>::get(referendum),
			Some(ReferendumInfo::Ongoing(_))
		));
		assert!(!DdcClustersGov::is_governance_ongoing(&cluster_id));
		assert_ok!(rotate());
	});
}

fn protocol_params_over_100_percent() -> ClusterProtocolParams<Balance, BlockNumber, AccountId> {
	ClusterProtocolParams {
		treasury_share: Perquintill::from_percent(50),
		validators_share: Perquintill::from_percent(30),
		cluster_reserve_share: Perquintill::from_percent(21),
		..default_cluster_protocol_params::<Test>()
	}
}

#[test]
fn a_cluster_protocol_activation_with_shares_over_100_percent_is_refused() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	ExtBuilder.build_and_execute(cluster, vec![], || {
		fast_forward_to(1);
		let cluster_id = ClusterId::from(CLUSTER_ID);
		let stored = pallet_ddc_clusters::ClustersGovParams::<Test>::get(cluster_id);

		assert_noop!(
			DdcClustersGov::activate_cluster_protocol(
				<Test as pallet::Config>::OpenGovActivatorTrackOrigin::get(),
				cluster_id,
				protocol_params_over_100_percent()
			),
			pallet_ddc_clusters::Error::<Test>::ProtocolSharesExceed100Percent
		);
		assert_eq!(
			pallet_ddc_clusters::Clusters::<Test>::get(cluster_id).unwrap().status,
			ClusterStatus::Bonded
		);
		assert_eq!(pallet_ddc_clusters::ClustersGovParams::<Test>::get(cluster_id), stored);
	})
}

#[test]
fn a_cluster_protocol_update_with_shares_over_100_percent_is_refused() {
	let cluster = build_cluster(
		CLUSTER_ID,
		CLUSTER_MANAGER_ID,
		CLUSTER_RESERVE_ID,
		ClusterParams::default(),
		default_cluster_protocol_params::<Test>(),
		ClusterStatus::Bonded,
	);

	ExtBuilder.build_and_execute(cluster, vec![], || {
		fast_forward_to(1);
		let cluster_id = ClusterId::from(CLUSTER_ID);
		let stored = pallet_ddc_clusters::ClustersGovParams::<Test>::get(cluster_id);

		assert_noop!(
			DdcClustersGov::update_cluster_protocol(
				<Test as pallet::Config>::OpenGovUpdaterTrackOrigin::get(),
				cluster_id,
				protocol_params_over_100_percent()
			),
			pallet_ddc_clusters::Error::<Test>::ProtocolSharesExceed100Percent
		);
		assert_eq!(pallet_ddc_clusters::ClustersGovParams::<Test>::get(cluster_id), stored);
	})
}
