//! # DDC Nodes Pallet
//!
//! The DDC Clusters pallet is used to manage DDC Clusters
//!
//! - [`Config`]
//! - [`Call`]
//! - [`Pallet`]
//!
//! ## GenesisConfig
//!
//! The DDC Clusters pallet depends on the [`GenesisConfig`]. The
//! `GenesisConfig` is optional and allow to set some initial nodes in DDC.
#![cfg_attr(not(feature = "std"), no_std)]
#![recursion_limit = "256"]
#![allow(clippy::manual_inspect)]
pub mod weights;
use crate::weights::WeightInfo;
#[cfg(feature = "runtime-benchmarks")]
pub mod benchmarking;
#[cfg(any(feature = "runtime-benchmarks", test))]
pub mod testing_utils;

#[cfg(test)]
pub(crate) mod mock;
#[cfg(test)]
mod tests;

pub mod migrations;
const LOG_TARGET: &str = "runtime::ddc-clusters";

use ddc_primitives::{
	traits::{
		cluster::{ClusterCreator, ClusterProtocol, ClusterQuery, ClusterValidator},
		cluster_gov::ClusterGovQuery,
		staking::{ClusterBondController, StakerCreator, StakingVisitor, StakingVisitorError},
	},
	ClusterBondingParams, ClusterFeesParams, ClusterId, ClusterNodeKind, ClusterNodeState,
	ClusterNodeStatus, ClusterNodesStats, ClusterParams, ClusterPricingParams,
	ClusterProtocolParams, ClusterStatus, EhdEra, NodePubKey, NodeType,
};
pub use pallet::*;
use pallet_ddc_nodes::{NodeRepository, NodeTrait};
use polkadot_sdk::frame_support::{
	assert_ok,
	dispatch::{DispatchResultWithPostInfo, WithPostDispatchInfo},
	pallet_prelude::*,
	traits::{Currency, LockableCurrency, WithdrawReasons},
};
use polkadot_sdk::frame_system::pallet_prelude::*;
use polkadot_sdk::sp_core::crypto::UncheckedFrom;
use polkadot_sdk::sp_runtime::{
	traits::{CheckedSub, Saturating},
	Perquintill, SaturatedConversion,
};
use polkadot_sdk::sp_std::prelude::*;

use crate::{
	cluster::Cluster,
	node_provider_auth::{
		NodeProviderAuthContract, NodeProviderAuthContractError, EXTENSION_CALL_GAS_LIMIT,
	},
};

pub mod cluster;
mod node_provider_auth;

/// The balance type of this pallet.
pub type BalanceOf<T> = <<T as Config>::Currency as Currency<
	<T as polkadot_sdk::frame_system::Config>::AccountId,
>>::Balance;

#[polkadot_sdk::frame_support::pallet]
pub mod pallet {
	use ddc_primitives::traits::cluster::ClusterManager;

	use super::*;

	/// The current storage version.
	const STORAGE_VERSION: polkadot_sdk::frame_support::traits::StorageVersion =
		polkadot_sdk::frame_support::traits::StorageVersion::new(8);

	#[pallet::pallet]
	#[pallet::storage_version(STORAGE_VERSION)]
	#[pallet::without_storage_info]
	pub struct Pallet<T>(_);

	#[pallet::config]
	pub trait Config:
		polkadot_sdk::frame_system::Config + polkadot_sdk::pallet_contracts::Config
	{
		#[allow(deprecated)]
		type RuntimeEvent: From<Event<Self>>
			+ IsType<<Self as polkadot_sdk::frame_system::Config>::RuntimeEvent>;
		type NodeRepository: NodeRepository<Self>; // todo: get rid of tight coupling with nodes-pallet
		type StakingVisitor: StakingVisitor<Self>;
		type StakerCreator: StakerCreator<Self, BalanceOf<Self>>;
		type Currency: LockableCurrency<Self::AccountId, Moment = BlockNumberFor<Self>>;
		type WeightInfo: WeightInfo;
		#[pallet::constant]
		type MinErasureCodingRequiredLimit: Get<u32>;
		#[pallet::constant]
		type MinErasureCodingTotalLimit: Get<u32>;
		#[pallet::constant]
		type MinReplicationTotalLimit: Get<u32>;
		type BondController: ClusterBondController<Self, BalanceOf<Self>>;
		type GovQuery: ClusterGovQuery;
		/// The spendable balance a new cluster manager must hold to pay the payouts gas fee.
		#[pallet::constant]
		type MinManagerFreeBalance: Get<BalanceOf<Self>>;
		/// How long a reserve nomination can be claimed, in blocks.
		#[pallet::constant]
		type ReserveNominationTtl: Get<BlockNumberFor<Self>>;
	}

	#[pallet::event]
	#[pallet::generate_deposit(pub(crate) fn deposit_event)]
	pub enum Event<T: Config> {
		ClusterCreated {
			cluster_id: ClusterId,
		},
		ClusterNodeAdded {
			cluster_id: ClusterId,
			node_pub_key: NodePubKey,
		},
		ClusterNodeRemoved {
			cluster_id: ClusterId,
			node_pub_key: NodePubKey,
		},
		ClusterParamsSet {
			cluster_id: ClusterId,
		},
		ClusterProtocolParamsSet {
			cluster_id: ClusterId,
		},
		ClusterActivated {
			cluster_id: ClusterId,
		},
		ClusterBonded {
			cluster_id: ClusterId,
		},
		ClusterUnbonding {
			cluster_id: ClusterId,
		},
		ClusterUnbonded {
			cluster_id: ClusterId,
		},
		#[codec(index = 10)]
		ClusterEraPaid {
			cluster_id: ClusterId,
			era_id: EhdEra,
		},
		#[codec(index = 11)]
		ClusterManagerChanged {
			cluster_id: ClusterId,
			old: T::AccountId,
			new: T::AccountId,
		},
		#[codec(index = 12)]
		ClusterReserveNominated {
			cluster_id: ClusterId,
			from: T::AccountId,
			to: T::AccountId,
			expires_at: BlockNumberFor<T>,
		},
		#[codec(index = 13)]
		ClusterReserveChanged {
			cluster_id: ClusterId,
			old: T::AccountId,
			new: T::AccountId,
			moved_bond: BalanceOf<T>,
		},
		#[codec(index = 14)]
		ClusterReserveNominationRevoked {
			cluster_id: ClusterId,
			nominee: T::AccountId,
		},
	}

	#[pallet::error]
	pub enum Error<T> {
		ClusterAlreadyExists,
		ClusterDoesNotExist,
		ClusterParamsExceedsLimit,
		AttemptToAddNonExistentNode,
		AttemptToAddAlreadyAssignedNode,
		AttemptToRemoveNonExistentNode,
		AttemptToRemoveNotAssignedNode,
		OnlyClusterManager,
		OnlyNodeProvider,
		NodeIsNotAuthorized,
		NodeHasNoActivatedStake,
		NodeStakeIsInvalid,
		NodeChillingIsProhibited,
		NodeAuthContractCallFailed,
		NodeAuthContractDeployFailed,
		NodeAuthNodeAuthorizationNotSuccessful,
		ErasureCodingRequiredDidNotMeetMinimum,
		ErasureCodingTotalNotMeetMinimum,
		ReplicationTotalDidNotMeetMinimum,
		ClusterAlreadyActivated,
		UnexpectedClusterStatus,
		AttemptToValidateNotAssignedNode,
		ClusterProtocolParamsNotSet,
		ArithmeticOverflow,
		NodeIsNotAssignedToCluster,
		ControllerDoesNotExist,
		OnlyClusterReserve,
		SameAccount,
		ClusterGovernanceOngoing,
		AccountAlreadyControlsClusterBond,
		AccountAlreadyBacksClusterBond,
		NewManagerUnderfunded,
		NoReserveNomination,
		ReserveNominationExpired,
		NotNominatedReserve,
		NotNominationParty,
		/// The treasury, validators and cluster reserve shares add up to more than 100%.
		ProtocolSharesExceed100Percent,
	}

	#[pallet::storage]
	pub type Clusters<T: Config> =
		StorageMap<_, Blake2_128Concat, ClusterId, Cluster<T::AccountId>>;

	#[pallet::storage]
	pub type ClustersGovParams<T: Config> = StorageMap<
		_,
		Twox64Concat,
		ClusterId,
		ClusterProtocolParams<BalanceOf<T>, BlockNumberFor<T>, T::AccountId>,
	>;

	#[pallet::storage]
	pub type ClustersNodes<T: Config> = StorageDoubleMap<
		_,
		Blake2_128Concat,
		ClusterId,
		Blake2_128Concat,
		NodePubKey,
		ClusterNodeState<BlockNumberFor<T>>,
		OptionQuery,
	>;

	#[pallet::storage]
	pub type ClustersNodesStats<T: Config> =
		StorageMap<_, Twox64Concat, ClusterId, ClusterNodesStats>;

	/// The account a cluster's reserve nominated to take over, and the last block it can claim.
	#[pallet::storage]
	pub type ClusterReserveNominations<T: Config> =
		StorageMap<_, Blake2_128Concat, ClusterId, (T::AccountId, BlockNumberFor<T>)>;

	#[pallet::genesis_config]
	pub struct GenesisConfig<T: Config> {
		pub clusters: Vec<Cluster<T::AccountId>>,
		#[allow(clippy::type_complexity)]
		pub clusters_protocol_params:
			Vec<(ClusterId, ClusterProtocolParams<BalanceOf<T>, BlockNumberFor<T>, T::AccountId>)>,
		#[allow(clippy::type_complexity)]
		pub clusters_nodes: Vec<(ClusterId, Vec<(NodePubKey, ClusterNodeKind, ClusterNodeStatus)>)>,
	}

	impl<T: Config> Default for GenesisConfig<T> {
		fn default() -> Self {
			GenesisConfig {
				clusters: Default::default(),
				clusters_protocol_params: Default::default(),
				clusters_nodes: Default::default(),
			}
		}
	}

	#[pallet::genesis_build]
	impl<T: Config> BuildGenesisConfig for GenesisConfig<T>
	where
		T::AccountId: UncheckedFrom<T::Hash> + AsRef<[u8]>,
	{
		fn build(&self) {
			for cluster in &self.clusters {
				assert_ok!(Pallet::<T>::create_cluster(
					polkadot_sdk::frame_system::Origin::<T>::Signed(cluster.manager_id.clone())
						.into(),
					cluster.cluster_id,
					cluster.reserve_id.clone(),
					ClusterParams::<T::AccountId> {
						node_provider_auth_contract: cluster
							.props
							.node_provider_auth_contract
							.clone(),
						erasure_coding_required: cluster.props.erasure_coding_required,
						erasure_coding_total: cluster.props.erasure_coding_total,
						replication_total: cluster.props.replication_total,
					},
					self.clusters_protocol_params
						.iter()
						.find(|(id, _)| id == &cluster.cluster_id)
						.unwrap()
						.1
						.clone(),
				));

				Clusters::<T>::mutate(cluster.cluster_id, |value| {
					if let Some(clust) = value {
						clust.status = cluster.status.clone();
					};
				});

				for (cluster_id, nodes) in &self.clusters_nodes {
					let mut stats = ClusterNodesStats {
						await_validation: 0,
						validation_succeeded: 0,
						validation_failed: 0,
					};

					for (node_pub_key, kind, status) in nodes {
						<ClustersNodes<T>>::insert(
							cluster_id,
							node_pub_key,
							ClusterNodeState {
								kind: kind.clone(),
								status: status.clone(),
								added_at: polkadot_sdk::frame_system::Pallet::<T>::block_number(),
							},
						);
						match status {
							ClusterNodeStatus::AwaitsValidation => {
								stats.await_validation = stats.await_validation.saturating_add(1);
							},
							ClusterNodeStatus::ValidationSucceeded => {
								stats.validation_succeeded =
									stats.validation_succeeded.saturating_add(1);
							},
							ClusterNodeStatus::ValidationFailed => {
								stats.validation_failed = stats.validation_failed.saturating_add(1);
							},
						}
					}

					<ClustersNodesStats<T>>::insert(cluster.cluster_id, stats);
				}
			}
		}
	}

	#[pallet::call]
	impl<T: Config> Pallet<T>
	where
		T::AccountId: UncheckedFrom<T::Hash> + AsRef<[u8]>,
	{
		#[pallet::call_index(0)]
		#[pallet::weight(<T as pallet::Config>::WeightInfo::create_cluster())]
		pub fn create_cluster(
			origin: OriginFor<T>,
			cluster_id: ClusterId,
			cluster_reserve_id: T::AccountId,
			cluster_params: ClusterParams<T::AccountId>,
			initial_protocol_params: ClusterProtocolParams<
				BalanceOf<T>,
				BlockNumberFor<T>,
				T::AccountId,
			>,
		) -> DispatchResult {
			let cluster_manager_id = ensure_signed(origin)?;
			Self::do_create_cluster(
				cluster_id,
				cluster_manager_id,
				cluster_reserve_id,
				cluster_params,
				initial_protocol_params,
			)
		}

		#[pallet::call_index(1)]
		#[pallet::weight(<T as pallet::Config>::WeightInfo::add_node())]
		pub fn add_node(
			origin: OriginFor<T>,
			cluster_id: ClusterId,
			node_pub_key: NodePubKey,
			node_kind: ClusterNodeKind,
		) -> DispatchResult {
			let caller_id = ensure_signed(origin)?;
			let cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;

			ensure!(cluster.manager_id == caller_id, Error::<T>::OnlyClusterManager);

			// Sufficient funds are locked at the DDC Staking module.
			let has_activated_stake =
				T::StakingVisitor::has_activated_stake(&node_pub_key, &cluster_id)
					.map_err(Into::<Error<T>>::into)?;
			ensure!(has_activated_stake, Error::<T>::NodeHasNoActivatedStake);

			// Candidate is not planning to pause operations any time soon.
			let has_chilling_attempt = T::StakingVisitor::has_chilling_attempt(&node_pub_key)
				.map_err(Into::<Error<T>>::into)?;
			ensure!(!has_chilling_attempt, Error::<T>::NodeChillingIsProhibited);

			// Node with this node with this public key exists.
			T::NodeRepository::get(node_pub_key.clone())
				.map_err(|_| Error::<T>::AttemptToAddNonExistentNode)?;

			Self::do_add_node(cluster, node_pub_key, node_kind)
		}

		#[pallet::call_index(2)]
		#[pallet::weight(<T as pallet::Config>::WeightInfo::remove_node())]
		pub fn remove_node(
			origin: OriginFor<T>,
			cluster_id: ClusterId,
			node_pub_key: NodePubKey,
		) -> DispatchResult {
			let caller_id = ensure_signed(origin)?;
			let cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;

			ensure!(cluster.manager_id == caller_id, Error::<T>::OnlyClusterManager);

			Self::do_remove_node(cluster, node_pub_key)
		}

		// Sets Governance non-sensetive parameters only
		#[pallet::call_index(3)]
		#[pallet::weight(<T as pallet::Config>::WeightInfo::set_cluster_params())]
		pub fn set_cluster_params(
			origin: OriginFor<T>,
			cluster_id: ClusterId,
			cluster_params: ClusterParams<T::AccountId>,
		) -> DispatchResult {
			let caller_id = ensure_signed(origin)?;
			let mut cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			ensure!(cluster.manager_id == caller_id, Error::<T>::OnlyClusterManager);
			ensure!(
				cluster_params.erasure_coding_required >= T::MinErasureCodingRequiredLimit::get(),
				Error::<T>::ErasureCodingRequiredDidNotMeetMinimum
			);
			ensure!(
				cluster_params.erasure_coding_total >= T::MinErasureCodingTotalLimit::get(),
				Error::<T>::ErasureCodingTotalNotMeetMinimum
			);
			ensure!(
				cluster_params.replication_total >= T::MinReplicationTotalLimit::get(),
				Error::<T>::ReplicationTotalDidNotMeetMinimum
			);
			cluster.set_params(cluster_params);
			Clusters::<T>::insert(cluster_id, cluster);
			Self::deposit_event(Event::<T>::ClusterParamsSet { cluster_id });

			Ok(())
		}

		/// Declares the auth contract call's gas limit on top of the benchmarked weight, and
		/// charges the gas the call actually consumed.
		#[pallet::call_index(5)]
		#[pallet::weight(
			<T as pallet::Config>::WeightInfo::join_cluster().saturating_add(EXTENSION_CALL_GAS_LIMIT)
		)]
		pub fn join_cluster(
			origin: OriginFor<T>,
			cluster_id: ClusterId,
			node_pub_key: NodePubKey,
		) -> DispatchResultWithPostInfo {
			let caller_id = ensure_signed(origin)?;
			let base_weight = <T as pallet::Config>::WeightInfo::join_cluster();

			let (cluster, node, auth_contract_address) =
				Self::check_join_cluster(&caller_id, cluster_id, &node_pub_key)
					.map_err(|error| error.with_weight(base_weight))?;

			// Cluster auth smart contract allows joining.
			let auth_contract =
				NodeProviderAuthContract::<T>::new(auth_contract_address, caller_id);

			let (is_authorized, gas_consumed) = auth_contract.is_authorized(
				node.get_provider_id().to_owned(),
				node.get_pub_key(),
				node.get_type(),
			);
			let actual_weight =
				base_weight.saturating_add(gas_consumed.min(EXTENSION_CALL_GAS_LIMIT));

			let is_authorized = is_authorized
				.map_err(|error| Error::<T>::from(error).with_weight(actual_weight))?;
			ensure!(is_authorized, Error::<T>::NodeIsNotAuthorized.with_weight(actual_weight));

			Self::do_join_cluster(cluster, node_pub_key)
				.map_err(|error| error.with_weight(actual_weight))?;

			Ok(Some(actual_weight).into())
		}

		/// Hands the cluster to a new manager. The cluster bond's controller moves with it.
		#[pallet::call_index(9)]
		#[pallet::weight(<T as pallet::Config>::WeightInfo::set_cluster_manager())]
		pub fn set_cluster_manager(
			origin: OriginFor<T>,
			cluster_id: ClusterId,
			new_manager: T::AccountId,
		) -> DispatchResult {
			let caller_id = ensure_signed(origin)?;
			let mut cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			ensure!(cluster.manager_id == caller_id, Error::<T>::OnlyClusterManager);
			ensure!(new_manager != caller_id, Error::<T>::SameAccount);
			ensure!(
				!T::GovQuery::is_governance_ongoing(&cluster_id),
				Error::<T>::ClusterGovernanceOngoing
			);
			ensure!(
				!T::BondController::controls_cluster_bond(&new_manager),
				Error::<T>::AccountAlreadyControlsClusterBond
			);
			ensure!(Self::can_pay_gas(&new_manager), Error::<T>::NewManagerUnderfunded);

			T::BondController::rekey_cluster_controller(&caller_id, &new_manager)?;
			cluster.manager_id = new_manager.clone();
			Clusters::<T>::insert(cluster_id, cluster);
			Self::deposit_event(Event::<T>::ClusterManagerChanged {
				cluster_id,
				old: caller_id,
				new: new_manager,
			});

			Ok(())
		}

		/// Nominates the account the cluster's reserve, and its bond, should move to. A new
		/// nomination replaces the previous one.
		#[pallet::call_index(6)]
		#[pallet::weight(<T as pallet::Config>::WeightInfo::nominate_cluster_reserve())]
		pub fn nominate_cluster_reserve(
			origin: OriginFor<T>,
			cluster_id: ClusterId,
			new_reserve: T::AccountId,
		) -> DispatchResult {
			let caller_id = ensure_signed(origin)?;
			let cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			ensure!(cluster.reserve_id == caller_id, Error::<T>::OnlyClusterReserve);
			ensure!(new_reserve != caller_id, Error::<T>::SameAccount);
			ensure!(
				!T::BondController::backs_cluster_bond(&new_reserve),
				Error::<T>::AccountAlreadyBacksClusterBond
			);

			let expires_at = polkadot_sdk::frame_system::Pallet::<T>::block_number()
				.saturating_add(T::ReserveNominationTtl::get());
			ClusterReserveNominations::<T>::insert(cluster_id, (new_reserve.clone(), expires_at));
			Self::deposit_event(Event::<T>::ClusterReserveNominated {
				cluster_id,
				from: caller_id,
				to: new_reserve,
				expires_at,
			});

			Ok(())
		}

		/// Takes over as the cluster's reserve. The bond moves from the old reserve to the caller.
		#[pallet::call_index(7)]
		#[pallet::weight(<T as pallet::Config>::WeightInfo::claim_cluster_reserve())]
		pub fn claim_cluster_reserve(
			origin: OriginFor<T>,
			cluster_id: ClusterId,
		) -> DispatchResult {
			let caller_id = ensure_signed(origin)?;
			let mut cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			let (nominee, expires_at) = ClusterReserveNominations::<T>::get(cluster_id)
				.ok_or(Error::<T>::NoReserveNomination)?;
			ensure!(nominee == caller_id, Error::<T>::NotNominatedReserve);
			ensure!(
				polkadot_sdk::frame_system::Pallet::<T>::block_number() <= expires_at,
				Error::<T>::ReserveNominationExpired
			);
			ensure!(
				!T::BondController::backs_cluster_bond(&caller_id),
				Error::<T>::AccountAlreadyBacksClusterBond
			);

			let old_reserve = cluster.reserve_id.clone();
			let moved_bond = T::BondController::move_cluster_bond(&old_reserve, &caller_id)?;
			cluster.reserve_id = caller_id.clone();
			Clusters::<T>::insert(cluster_id, cluster);
			ClusterReserveNominations::<T>::remove(cluster_id);
			Self::deposit_event(Event::<T>::ClusterReserveChanged {
				cluster_id,
				old: old_reserve,
				new: caller_id,
				moved_bond,
			});

			Ok(())
		}

		/// Withdraws a reserve nomination, by the current reserve or by the nominated account.
		#[pallet::call_index(8)]
		#[pallet::weight(<T as pallet::Config>::WeightInfo::revoke_cluster_reserve_nomination())]
		pub fn revoke_cluster_reserve_nomination(
			origin: OriginFor<T>,
			cluster_id: ClusterId,
		) -> DispatchResult {
			let caller_id = ensure_signed(origin)?;
			let cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			let (nominee, _) = ClusterReserveNominations::<T>::get(cluster_id)
				.ok_or(Error::<T>::NoReserveNomination)?;
			ensure!(
				caller_id == cluster.reserve_id || caller_id == nominee,
				Error::<T>::NotNominationParty
			);

			ClusterReserveNominations::<T>::remove(cluster_id);
			Self::deposit_event(Event::<T>::ClusterReserveNominationRevoked {
				cluster_id,
				nominee,
			});

			Ok(())
		}
	}

	impl<T: Config> Pallet<T> {
		/// Whether `who` can spend `MinManagerFreeBalance`: funds frozen by a lock do not count.
		fn can_pay_gas(who: &T::AccountId) -> bool {
			let required = T::MinManagerFreeBalance::get();
			let free = <T as Config>::Currency::free_balance(who);
			free.checked_sub(&required).is_some_and(|remaining| {
				<T as Config>::Currency::ensure_can_withdraw(
					who,
					required,
					WithdrawReasons::TRANSFER,
					remaining,
				)
				.is_ok()
			})
		}

		fn do_create_cluster(
			cluster_id: ClusterId,
			cluster_manager_id: T::AccountId,
			cluster_reserve_id: T::AccountId,
			cluster_params: ClusterParams<T::AccountId>,
			initial_protocol_params: ClusterProtocolParams<
				BalanceOf<T>,
				BlockNumberFor<T>,
				T::AccountId,
			>,
		) -> DispatchResult {
			ensure!(!Clusters::<T>::contains_key(cluster_id), Error::<T>::ClusterAlreadyExists);

			ensure!(
				cluster_params.erasure_coding_required >= T::MinErasureCodingRequiredLimit::get(),
				Error::<T>::ErasureCodingRequiredDidNotMeetMinimum
			);
			ensure!(
				cluster_params.erasure_coding_total >= T::MinErasureCodingTotalLimit::get(),
				Error::<T>::ErasureCodingTotalNotMeetMinimum
			);
			ensure!(
				cluster_params.replication_total >= T::MinReplicationTotalLimit::get(),
				Error::<T>::ReplicationTotalDidNotMeetMinimum
			);

			ensure!(!Clusters::<T>::contains_key(cluster_id), Error::<T>::ClusterAlreadyExists);
			Self::ensure_protocol_shares_within_100_percent(&initial_protocol_params)?;
			let cluster =
				Cluster::new(cluster_id, cluster_manager_id, cluster_reserve_id, cluster_params);

			Clusters::<T>::insert(cluster_id, cluster);
			Self::deposit_event(Event::<T>::ClusterCreated { cluster_id });
			ClustersGovParams::<T>::insert(cluster_id, initial_protocol_params);
			Self::deposit_event(Event::<T>::ClusterProtocolParamsSet { cluster_id });
			ClustersNodesStats::<T>::insert(cluster_id, ClusterNodesStats::default());

			Ok(())
		}

		/// The treasury, validators and cluster reserve shares must leave the providers a
		/// non-negative share: their sum may be at most 100%.
		fn ensure_protocol_shares_within_100_percent(
			params: &ClusterProtocolParams<BalanceOf<T>, BlockNumberFor<T>, T::AccountId>,
		) -> DispatchResult {
			let sum = u128::from(params.treasury_share.deconstruct())
				+ u128::from(params.validators_share.deconstruct())
				+ u128::from(params.cluster_reserve_share.deconstruct());
			ensure!(
				sum <= u128::from(Perquintill::one().deconstruct()),
				Error::<T>::ProtocolSharesExceed100Percent
			);
			Ok(())
		}

		fn do_bond_cluster(cluster_id: &ClusterId) -> DispatchResult {
			let mut cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			ensure!(cluster.status == ClusterStatus::Unbonded, Error::<T>::UnexpectedClusterStatus);

			cluster.set_status(ClusterStatus::Bonded);
			Clusters::<T>::insert(cluster_id, cluster);
			Self::deposit_event(Event::<T>::ClusterBonded { cluster_id: *cluster_id });

			Ok(())
		}

		fn do_activate_cluster_protocol(cluster_id: &ClusterId) -> DispatchResult {
			let mut cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			ensure!(cluster.status == ClusterStatus::Bonded, Error::<T>::UnexpectedClusterStatus);

			cluster.set_status(ClusterStatus::Activated);
			Clusters::<T>::insert(cluster_id, cluster);
			Self::deposit_event(Event::<T>::ClusterActivated { cluster_id: *cluster_id });

			Ok(())
		}

		fn do_start_unbond_cluster(cluster_id: &ClusterId) -> DispatchResult {
			let mut cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			ensure!(Self::can_unbond_cluster(cluster_id), Error::<T>::UnexpectedClusterStatus);

			cluster.set_status(ClusterStatus::Unbonding);
			Clusters::<T>::insert(cluster_id, cluster);
			Self::deposit_event(Event::<T>::ClusterUnbonding { cluster_id: *cluster_id });

			Ok(())
		}

		fn do_end_unbond_cluster(cluster_id: &ClusterId) -> DispatchResult {
			let mut cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			ensure!(
				cluster.status == ClusterStatus::Unbonding,
				Error::<T>::UnexpectedClusterStatus
			);

			cluster.set_status(ClusterStatus::Unbonded);
			Clusters::<T>::insert(cluster_id, cluster);
			Self::deposit_event(Event::<T>::ClusterUnbonded { cluster_id: *cluster_id });

			Ok(())
		}

		fn do_update_cluster_protocol(
			cluster_id: &ClusterId,
			cluster_protocol_params: ClusterProtocolParams<
				BalanceOf<T>,
				BlockNumberFor<T>,
				T::AccountId,
			>,
		) -> DispatchResult {
			ensure!(
				ClustersGovParams::<T>::contains_key(cluster_id),
				Error::<T>::ClusterProtocolParamsNotSet
			);
			Self::ensure_protocol_shares_within_100_percent(&cluster_protocol_params)?;

			ClustersGovParams::<T>::insert(cluster_id, cluster_protocol_params);
			Self::deposit_event(Event::<T>::ClusterProtocolParamsSet { cluster_id: *cluster_id });

			Ok(())
		}

		fn do_add_node(
			cluster: Cluster<T::AccountId>,
			node_pub_key: NodePubKey,
			node_kind: ClusterNodeKind,
		) -> DispatchResult {
			ensure!(cluster.can_manage_nodes(), Error::<T>::UnexpectedClusterStatus);

			let mut node: pallet_ddc_nodes::Node<T> = T::NodeRepository::get(node_pub_key.clone())
				.map_err(|_| Error::<T>::AttemptToAddNonExistentNode)?;

			ensure!(node.get_cluster_id().is_none(), Error::<T>::AttemptToAddAlreadyAssignedNode);
			node.set_cluster_id(Some(cluster.cluster_id));
			T::NodeRepository::update(node).map_err(|_| Error::<T>::AttemptToAddNonExistentNode)?;

			ClustersNodes::<T>::insert(
				cluster.cluster_id,
				node_pub_key.clone(),
				ClusterNodeState {
					kind: node_kind.clone(),
					status: ClusterNodeStatus::ValidationSucceeded,
					added_at: polkadot_sdk::frame_system::Pallet::<T>::block_number(),
				},
			);
			Self::deposit_event(Event::<T>::ClusterNodeAdded {
				cluster_id: cluster.cluster_id,
				node_pub_key,
			});

			let mut current_stats = ClustersNodesStats::<T>::try_get(cluster.cluster_id)
				.map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			current_stats.validation_succeeded = current_stats
				.validation_succeeded
				.checked_add(1)
				.ok_or(Error::<T>::ArithmeticOverflow)?;

			ClustersNodesStats::<T>::insert(cluster.cluster_id, current_stats);

			Ok(())
		}

		/// Everything `join_cluster` checks before it calls the cluster's auth contract. Returns the
		/// cluster, the node and the auth contract's address.
		#[allow(clippy::type_complexity)]
		fn check_join_cluster(
			caller_id: &T::AccountId,
			cluster_id: ClusterId,
			node_pub_key: &NodePubKey,
		) -> Result<(Cluster<T::AccountId>, pallet_ddc_nodes::Node<T>, T::AccountId), DispatchError>
		{
			// Cluster with a given id exists and has an auth smart contract.
			let cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			let node_provider_auth_contract_address = cluster
				.props
				.node_provider_auth_contract
				.clone()
				.ok_or(Error::<T>::NodeIsNotAuthorized)?;

			// Node with this public key exists and belongs to the caller.
			let node = T::NodeRepository::get(node_pub_key.clone())
				.map_err(|_| Error::<T>::AttemptToAddNonExistentNode)?;
			ensure!(node.get_provider_id() == caller_id, Error::<T>::OnlyNodeProvider);

			// Sufficient funds are locked at the DDC Staking module.
			let has_activated_stake =
				T::StakingVisitor::has_activated_stake(node_pub_key, &cluster_id)
					.map_err(Into::<Error<T>>::into)?;
			ensure!(has_activated_stake, Error::<T>::NodeHasNoActivatedStake);

			// Candidate is not planning to pause operations any time soon.
			let has_chilling_attempt = T::StakingVisitor::has_chilling_attempt(node_pub_key)
				.map_err(Into::<Error<T>>::into)?;
			ensure!(!has_chilling_attempt, Error::<T>::NodeChillingIsProhibited);

			Ok((cluster, node, node_provider_auth_contract_address))
		}

		fn do_join_cluster(
			cluster: Cluster<T::AccountId>,
			node_pub_key: NodePubKey,
		) -> DispatchResult {
			ensure!(cluster.can_manage_nodes(), Error::<T>::UnexpectedClusterStatus);

			let mut node: pallet_ddc_nodes::Node<T> = T::NodeRepository::get(node_pub_key.clone())
				.map_err(|_| Error::<T>::AttemptToAddNonExistentNode)?;
			ensure!(node.get_cluster_id().is_none(), Error::<T>::AttemptToAddAlreadyAssignedNode);

			node.set_cluster_id(Some(cluster.cluster_id));
			T::NodeRepository::update(node).map_err(|_| Error::<T>::AttemptToAddNonExistentNode)?;

			ClustersNodes::<T>::insert(
				cluster.cluster_id,
				node_pub_key.clone(),
				ClusterNodeState {
					kind: ClusterNodeKind::External,
					status: ClusterNodeStatus::ValidationSucceeded,
					added_at: polkadot_sdk::frame_system::Pallet::<T>::block_number(),
				},
			);
			Self::deposit_event(Event::<T>::ClusterNodeAdded {
				cluster_id: cluster.cluster_id,
				node_pub_key,
			});

			let mut current_stats = ClustersNodesStats::<T>::try_get(cluster.cluster_id)
				.map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			current_stats.validation_succeeded = current_stats
				.validation_succeeded
				.checked_add(1)
				.ok_or(Error::<T>::ArithmeticOverflow)?;
			ClustersNodesStats::<T>::insert(cluster.cluster_id, current_stats);

			Ok(())
		}

		fn do_remove_node(
			cluster: Cluster<T::AccountId>,
			node_pub_key: NodePubKey,
		) -> DispatchResult {
			ensure!(cluster.can_manage_nodes(), Error::<T>::UnexpectedClusterStatus);

			let mut node = T::NodeRepository::get(node_pub_key.clone())
				.map_err(|_| Error::<T>::AttemptToRemoveNonExistentNode)?;

			ensure!(
				node.get_cluster_id() == &Some(cluster.cluster_id),
				Error::<T>::AttemptToRemoveNotAssignedNode
			);

			node.set_cluster_id(None);
			T::NodeRepository::update(node)
				.map_err(|_| Error::<T>::AttemptToRemoveNonExistentNode)?;

			let current_node_state =
				ClustersNodes::<T>::take(cluster.cluster_id, node_pub_key.clone())
					.ok_or(Error::<T>::AttemptToRemoveNotAssignedNode)?;
			Self::deposit_event(Event::<T>::ClusterNodeRemoved {
				cluster_id: cluster.cluster_id,
				node_pub_key,
			});

			let mut current_stats = ClustersNodesStats::<T>::try_get(cluster.cluster_id)
				.map_err(|_| Error::<T>::ClusterDoesNotExist)?;

			let updated_stats = match current_node_state.status {
				ClusterNodeStatus::AwaitsValidation => {
					current_stats.await_validation = current_stats
						.await_validation
						.checked_sub(1)
						.ok_or(Error::<T>::ArithmeticOverflow)?;
					current_stats
				},
				ClusterNodeStatus::ValidationSucceeded => {
					current_stats.validation_succeeded = current_stats
						.validation_succeeded
						.checked_sub(1)
						.ok_or(Error::<T>::ArithmeticOverflow)?;
					current_stats
				},
				ClusterNodeStatus::ValidationFailed => {
					current_stats.validation_failed = current_stats
						.validation_failed
						.checked_sub(1)
						.ok_or(Error::<T>::ArithmeticOverflow)?;
					current_stats
				},
			};

			ClustersNodesStats::<T>::insert(cluster.cluster_id, updated_stats);

			Ok(())
		}

		fn can_unbond_cluster(cluster_id: &ClusterId) -> bool {
			let cluster = match Clusters::<T>::get(cluster_id) {
				Some(cluster) => cluster,
				None => return false,
			};

			let is_empty_nodes = ClustersNodesStats::<T>::try_get(cluster_id)
				.map(|status| {
					status.await_validation + status.validation_succeeded + status.validation_failed
						== 0
				})
				.unwrap_or(false);

			is_empty_nodes
				&& matches!(cluster.status, ClusterStatus::Bonded | ClusterStatus::Activated)
		}
	}

	impl<T: Config> ClusterQuery<T::AccountId> for Pallet<T> {
		fn cluster_exists(cluster_id: &ClusterId) -> bool {
			Clusters::<T>::contains_key(cluster_id)
		}

		fn get_cluster_status(cluster_id: &ClusterId) -> Result<ClusterStatus, DispatchError> {
			let cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			Ok(cluster.status)
		}

		fn get_manager_and_reserve_id(
			cluster_id: &ClusterId,
		) -> Result<(T::AccountId, T::AccountId), DispatchError> {
			let cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			Ok((cluster.manager_id, cluster.reserve_id))
		}
	}

	impl<T: Config> ClusterProtocol<T::AccountId, BlockNumberFor<T>, BalanceOf<T>> for Pallet<T>
	where
		T::AccountId: UncheckedFrom<T::Hash> + AsRef<[u8]>,
	{
		fn get_bond_size(
			cluster_id: &ClusterId,
			node_type: NodeType,
		) -> Result<u128, DispatchError> {
			let cluster_protocol_params = ClustersGovParams::<T>::try_get(cluster_id)
				.map_err(|_| Error::<T>::ClusterProtocolParamsNotSet)?;
			match node_type {
				NodeType::Storage => {
					Ok(cluster_protocol_params.storage_bond_size.saturated_into::<u128>())
				},
			}
		}

		fn get_pricing_params(
			cluster_id: &ClusterId,
		) -> Result<ClusterPricingParams, DispatchError> {
			let cluster_protocol_params = ClustersGovParams::<T>::try_get(cluster_id)
				.map_err(|_| Error::<T>::ClusterProtocolParamsNotSet)?;
			Ok(ClusterPricingParams {
				cost_per_mb_stored: cluster_protocol_params.cost_per_mb_stored,
				cost_per_mb_streamed: cluster_protocol_params.cost_per_mb_streamed,
				cost_per_put_request: cluster_protocol_params.cost_per_put_request,
				cost_per_get_request: cluster_protocol_params.cost_per_get_request,
				cost_per_gpu_unit: cluster_protocol_params.cost_per_gpu_unit,
				cost_per_cpu_unit: cluster_protocol_params.cost_per_cpu_unit,
				cost_per_ram_unit: cluster_protocol_params.cost_per_ram_unit,
			})
		}

		fn get_fees_params(cluster_id: &ClusterId) -> Result<ClusterFeesParams, DispatchError> {
			let cluster_protocol_params = ClustersGovParams::<T>::try_get(cluster_id)
				.map_err(|_| Error::<T>::ClusterProtocolParamsNotSet)?;

			Ok(ClusterFeesParams {
				treasury_share: cluster_protocol_params.treasury_share,
				validators_share: cluster_protocol_params.validators_share,
				cluster_reserve_share: cluster_protocol_params.cluster_reserve_share,
			})
		}

		fn get_chill_delay(
			cluster_id: &ClusterId,
			node_type: NodeType,
		) -> Result<BlockNumberFor<T>, DispatchError> {
			let cluster_protocol_params = ClustersGovParams::<T>::try_get(cluster_id)
				.map_err(|_| Error::<T>::ClusterProtocolParamsNotSet)?;
			match node_type {
				NodeType::Storage => Ok(cluster_protocol_params.storage_chill_delay),
			}
		}

		fn get_unbonding_delay(
			cluster_id: &ClusterId,
			node_type: NodeType,
		) -> Result<BlockNumberFor<T>, DispatchError> {
			let cluster_protocol_params = ClustersGovParams::<T>::try_get(cluster_id)
				.map_err(|_| Error::<T>::ClusterProtocolParamsNotSet)?;
			match node_type {
				NodeType::Storage => Ok(cluster_protocol_params.storage_unbonding_delay),
			}
		}

		fn get_bonding_params(
			cluster_id: &ClusterId,
		) -> Result<ClusterBondingParams<BlockNumberFor<T>>, DispatchError> {
			let cluster_protocol_params = ClustersGovParams::<T>::try_get(cluster_id)
				.map_err(|_| Error::<T>::ClusterProtocolParamsNotSet)?;
			Ok(ClusterBondingParams {
				storage_bond_size: cluster_protocol_params
					.storage_bond_size
					.saturated_into::<u128>(),
				storage_chill_delay: cluster_protocol_params.storage_chill_delay,
				storage_unbonding_delay: cluster_protocol_params.storage_unbonding_delay,
			})
		}

		fn get_reserve_account_id(cluster_id: &ClusterId) -> Result<T::AccountId, DispatchError> {
			let cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			Ok(cluster.reserve_id)
		}

		fn get_customer_deposit_contract(
			cluster_id: &ClusterId,
		) -> Result<T::AccountId, DispatchError> {
			let cluster_protocol_params = ClustersGovParams::<T>::try_get(cluster_id)
				.map_err(|_| Error::<T>::ClusterProtocolParamsNotSet)?;
			Ok(cluster_protocol_params.customer_deposit_contract.clone())
		}

		fn activate_cluster_protocol(cluster_id: &ClusterId) -> DispatchResult {
			Self::do_activate_cluster_protocol(cluster_id)
		}

		fn update_cluster_protocol(
			cluster_id: &ClusterId,
			cluster_protocol_params: ClusterProtocolParams<
				BalanceOf<T>,
				BlockNumberFor<T>,
				T::AccountId,
			>,
		) -> DispatchResult {
			Self::do_update_cluster_protocol(cluster_id, cluster_protocol_params)
		}

		fn bond_cluster(cluster_id: &ClusterId) -> DispatchResult {
			Self::do_bond_cluster(cluster_id)
		}

		fn start_unbond_cluster(cluster_id: &ClusterId) -> DispatchResult {
			Self::do_start_unbond_cluster(cluster_id)
		}

		fn end_unbond_cluster(cluster_id: &ClusterId) -> DispatchResult {
			Self::do_end_unbond_cluster(cluster_id)
		}
	}

	impl<T: Config> ClusterValidator for Pallet<T> {
		fn set_last_paid_era(cluster_id: &ClusterId, era_id: EhdEra) -> Result<(), DispatchError> {
			let mut cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;

			cluster.last_paid_era = era_id;
			Clusters::<T>::insert(cluster_id, cluster);
			Self::deposit_event(Event::<T>::ClusterEraPaid { cluster_id: *cluster_id, era_id });

			Ok(())
		}

		fn get_last_paid_era(cluster_id: &ClusterId) -> Result<EhdEra, DispatchError> {
			let cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;

			Ok(cluster.last_paid_era)
		}
	}

	impl<T: Config> ClusterManager<T::AccountId, BlockNumberFor<T>> for Pallet<T> {
		fn get_manager_account_id(cluster_id: &ClusterId) -> Result<T::AccountId, DispatchError> {
			let cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			Ok(cluster.manager_id)
		}

		fn get_nodes(cluster_id: &ClusterId) -> Result<Vec<NodePubKey>, DispatchError> {
			let mut nodes = Vec::new();

			// Iterate through all nodes associated with the cluster_id
			for (node_pubkey, _) in ClustersNodes::<T>::iter_prefix(cluster_id) {
				nodes.push(node_pubkey);
			}

			Ok(nodes)
		}

		fn contains_node(
			cluster_id: &ClusterId,
			node_pub_key: &NodePubKey,
			validation_status: Option<ClusterNodeStatus>,
		) -> bool {
			match validation_status {
				Some(status) => ClustersNodes::<T>::try_get(cluster_id, node_pub_key)
					.map(|n| n.status == status)
					.unwrap_or(false),
				None => ClustersNodes::<T>::get(cluster_id, node_pub_key).is_some(),
			}
		}

		fn add_node(
			cluster_id: &ClusterId,
			node_pub_key: &NodePubKey,
			node_kind: &ClusterNodeKind,
		) -> Result<(), DispatchError> {
			let cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			Self::do_add_node(cluster, node_pub_key.clone(), node_kind.clone())
		}

		fn remove_node(
			cluster_id: &ClusterId,
			node_pub_key: &NodePubKey,
		) -> Result<(), DispatchError> {
			let cluster =
				Clusters::<T>::try_get(cluster_id).map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			Self::do_remove_node(cluster, node_pub_key.clone())
		}

		fn get_node_state(
			cluster_id: &ClusterId,
			node_pub_key: &NodePubKey,
		) -> Result<ClusterNodeState<BlockNumberFor<T>>, DispatchError> {
			let node_state = ClustersNodes::<T>::try_get(cluster_id, node_pub_key)
				.map_err(|_| Error::<T>::NodeIsNotAssignedToCluster)?;
			Ok(node_state)
		}

		fn get_nodes_stats(cluster_id: &ClusterId) -> Result<ClusterNodesStats, DispatchError> {
			let current_stats = ClustersNodesStats::<T>::try_get(cluster_id)
				.map_err(|_| Error::<T>::ClusterDoesNotExist)?;
			Ok(current_stats)
		}

		fn get_clusters(status: ClusterStatus) -> Result<Vec<ClusterId>, DispatchError> {
			let mut clusters_ids = Vec::new();
			for (cluster_id, cluster) in <Clusters<T>>::iter() {
				if cluster.status == status {
					clusters_ids.push(cluster_id);
				}
			}
			Ok(clusters_ids)
		}
	}

	impl<T: Config> ClusterCreator<T::AccountId, BlockNumberFor<T>, BalanceOf<T>> for Pallet<T>
	where
		T::AccountId: UncheckedFrom<T::Hash> + AsRef<[u8]>,
	{
		fn create_cluster(
			cluster_id: ClusterId,
			cluster_manager_id: T::AccountId,
			cluster_reserve_id: T::AccountId,
			cluster_params: ClusterParams<T::AccountId>,
			initial_protocol_params: ClusterProtocolParams<
				BalanceOf<T>,
				BlockNumberFor<T>,
				T::AccountId,
			>,
		) -> DispatchResult {
			Self::do_create_cluster(
				cluster_id,
				cluster_manager_id,
				cluster_reserve_id,
				cluster_params,
				initial_protocol_params,
			)
		}
	}

	impl<T> From<StakingVisitorError> for Error<T> {
		fn from(error: StakingVisitorError) -> Self {
			match error {
				StakingVisitorError::NodeStakeDoesNotExist => Error::<T>::NodeHasNoActivatedStake,
				StakingVisitorError::NodeStakeIsInBadState => Error::<T>::NodeStakeIsInvalid,
				StakingVisitorError::ControllerDoesNotExist => Error::<T>::ControllerDoesNotExist,
			}
		}
	}

	impl<T> From<NodeProviderAuthContractError> for Error<T> {
		fn from(error: NodeProviderAuthContractError) -> Self {
			match error {
				NodeProviderAuthContractError::ContractCallFailed => {
					Error::<T>::NodeAuthContractCallFailed
				},
				NodeProviderAuthContractError::ContractDeployFailed => {
					Error::<T>::NodeAuthContractDeployFailed
				},
				NodeProviderAuthContractError::NodeAuthorizationNotSuccessful => {
					Error::<T>::NodeAuthNodeAuthorizationNotSuccessful
				},
			}
		}
	}
}
