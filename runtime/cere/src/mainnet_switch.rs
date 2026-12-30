//! The Mainnet-only migrations, run once and in a fixed order.
//!
//! `pre_switch` is "DdcNodes' on-chain storage version is 0", a state only a not-yet-switched Mainnet has.
//! It is read ONCE, before any step runs, because the last step (DdcNodes v0 -> v3) is the one that changes
//! it. Every step keeps its own version or presence guard, so a second run is a no-op either way. On any
//! other chain (Testnet) none of the steps runs.

use polkadot_sdk::frame_support::traits::{
	GetStorageVersion, OnRuntimeUpgrade, PalletInfoAccess, StorageVersion,
};

use super::*;

const LOG_TARGET: &str = "runtime::mainnet-switch";

type Bn3 = pallet_ddc_clusters::migrations::v2_v7::MigrateV2ToV7<Runtime>;
type Bn4 = pallet_ddc_customers::migrations::v1_v5::BumpV1ToV5<Runtime>;
type Bn5 = crate::legacy_billing::PruneLegacyBilling<DdcPayouts>;
type Bn6 = crate::hold_reindex::ReindexDelegatedStakingHolds;
type Bn7 = crate::scheduler_cleanup::RemoveStaleAgenda;
type Bn2 = pallet_ddc_nodes::migrations::v0_v3::MigrateV0ToV3<Runtime>;
type Pool3 = crate::pool3_fix::FixPool3AgentLedger;
type Pool1 = crate::pool3_fix::FixPool1AgentLedger;

/// The steps in the order they run. DdcNodes v0 -> v3 changes the predicate, which is read before any step,
/// so the pool fixes after it still run on the switch and never on a later upgrade.
pub type Steps = (Bn3, Bn4, Bn5, Bn6, Bn7, Bn2, Pool3, Pool1);

pub fn pre_switch() -> bool {
	DdcNodes::on_chain_storage_version() == StorageVersion::new(0)
}

pub struct MainnetSwitch;

impl OnRuntimeUpgrade for MainnetSwitch {
	fn on_runtime_upgrade() -> Weight {
		let db = <Runtime as frame_system::Config>::DbWeight::get();
		if !pre_switch() {
			log::info!(target: LOG_TARGET, "DdcNodes is past version 0: not a pre-switch Mainnet, no step runs");
			return db.reads(1);
		}
		log::info!(target: LOG_TARGET, "pre-switch Mainnet: running the Mainnet migrations");
		db.reads(1).saturating_add(<Steps as OnRuntimeUpgrade>::on_runtime_upgrade())
	}

	/// Under try-runtime the steps run through the tuple's own try_on_runtime_upgrade, which calls each
	/// step's pre_upgrade -> on_runtime_upgrade -> post_upgrade (a tuple refuses pre/post_upgrade).
	#[cfg(feature = "try-runtime")]
	fn try_on_runtime_upgrade(
		checks: bool,
	) -> Result<Weight, polkadot_sdk::sp_runtime::TryRuntimeError> {
		use polkadot_sdk::frame_support::ensure;

		let db = <Runtime as frame_system::Config>::DbWeight::get();
		let switch = pre_switch();
		log::info!(target: LOG_TARGET, "try-runtime: pre_switch = {}", switch);
		if !switch {
			return Ok(db.reads(1));
		}
		let weight = <Steps as OnRuntimeUpgrade>::try_on_runtime_upgrade(checks)?;
		if checks {
			ensure!(switched(), "a Mainnet step did not reach its storage version");
		}
		Ok(db.reads(1).saturating_add(weight))
	}
}

/// Every Mainnet step has reached its storage version.
pub fn switched() -> bool {
	DdcNodes::on_chain_storage_version() == StorageVersion::new(3)
		&& DdcClusters::on_chain_storage_version() == StorageVersion::new(7)
		&& DdcCustomers::on_chain_storage_version() == StorageVersion::new(5)
		&& DdcPayouts::on_chain_storage_version() == StorageVersion::new(8)
}

/// Writes the in-code storage version of a pallet that is new on this chain, only if its key is absent.
pub struct InitStorageVersionIfAbsent<P>(polkadot_sdk::sp_std::marker::PhantomData<P>);

impl<P: GetStorageVersion<InCodeStorageVersion = StorageVersion> + PalletInfoAccess>
	OnRuntimeUpgrade for InitStorageVersionIfAbsent<P>
{
	fn on_runtime_upgrade() -> Weight {
		let db = <Runtime as frame_system::Config>::DbWeight::get();
		if StorageVersion::exists::<P>() {
			return db.reads(1);
		}
		P::in_code_storage_version().put::<P>();
		log::info!(
			target: LOG_TARGET,
			"{}: storage version set to {:?}",
			P::name(),
			P::in_code_storage_version()
		);
		db.reads_writes(1, 1)
	}
}

/// The pallets new on Mainnet that declare a storage version: their keys are absent there and present on
/// Testnet. `PriceOracle` declares none, so its version must stay absent (read as 0).
pub type InitNewPallets = (
	InitStorageVersionIfAbsent<DdcVerification>,
	InitStorageVersionIfAbsent<PriceOracleMembership>,
);

#[cfg(test)]
mod tests {
	use codec::{Compact, Encode};
	use polkadot_sdk::frame_support::storage::{storage_prefix, unhashed};
	use polkadot_sdk::sp_core::H160;
	use polkadot_sdk::sp_io::TestExternalities;
	use polkadot_sdk::sp_runtime::{AccountId32, Perquintill};

	use super::*;

	// Written out independently of the code under test.
	const STALE_AGENDA_BLOCK: BlockNumber = 19_376_163;
	const MAINNET_DELEGATED_STAKING: u8 = 52;
	const NEW_DELEGATED_STAKING: u8 = 53;
	const LEGACY_BILLING_ITEM: &[u8] = b"AuthorisedCaller";

	fn node_key() -> AccountId32 {
		AccountId32::from([7; 32])
	}

	fn cluster_id() -> H160 {
		H160::from([5; 20])
	}

	fn holder() -> AccountId32 {
		AccountId32::from([9; 32])
	}

	fn hold_value(pallet: u8) -> Vec<u8> {
		let mut v = Compact(1u32).encode();
		v.extend([pallet, 0]);
		v.extend(1_000u128.to_le_bytes());
		v
	}

	fn holds_key() -> Vec<u8> {
		pallet_balances::Holds::<Runtime>::hashed_key_for(holder())
	}

	fn agenda_key() -> Vec<u8> {
		polkadot_sdk::pallet_scheduler::Agenda::<Runtime>::hashed_key_for(STALE_AGENDA_BLOCK)
	}

	fn legacy_billing_key() -> [u8; 32] {
		storage_prefix(b"DdcPayouts", LEGACY_BILLING_ITEM)
	}

	/// Mainnet before the switch: DdcNodes and DdcPayouts never wrote a version, DdcClusters is at 2, DdcCustomers
	/// at 1, with one value in each layout a step changes.
	fn mainnet_state() -> TestExternalities {
		use pallet_ddc_clusters::migrations::{v2, v3};
		use pallet_ddc_nodes::migrations::{v0, StorageNodeMode, StorageNodeProps};

		let mut ext = TestExternalities::new_empty();
		ext.execute_with(|| {
			let node = v0::StorageNode::<Runtime> {
				pub_key: node_key(),
				provider_id: AccountId32::from([8; 32]),
				cluster_id: Some(cluster_id()),
				props: StorageNodeProps {
					host: b"10.0.0.1".to_vec().try_into().unwrap(),
					domain: b"node.example".to_vec().try_into().unwrap(),
					ssl: true,
					http_port: 8080,
					grpc_port: 9090,
					p2p_port: 9070,
					mode: StorageNodeMode::Storage,
				},
			};
			unhashed::put_raw(
				&pallet_ddc_nodes::StorageNodes::<Runtime>::hashed_key_for(node_key()),
				&node.encode(),
			);

			StorageVersion::new(2).put::<DdcClusters>();
			let cluster = v2::Cluster::<AccountId32> {
				cluster_id: cluster_id(),
				manager_id: AccountId32::from([1; 32]),
				reserve_id: AccountId32::from([2; 32]),
				props: v2::ClusterProps {
					node_provider_auth_contract: None,
					erasure_coding_required: 4,
					erasure_coding_total: 12,
					replication_total: 20,
				},
				status: ddc_primitives::ClusterStatus::Activated,
			};
			unhashed::put_raw(
				&pallet_ddc_clusters::Clusters::<Runtime>::hashed_key_for(cluster_id()),
				&cluster.encode(),
			);
			let params = v3::ClusterProtocolParams::<Balance, BlockNumber> {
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
			};
			unhashed::put_raw(
				&pallet_ddc_clusters::ClustersGovParams::<Runtime>::hashed_key_for(cluster_id()),
				&params.encode(),
			);

			StorageVersion::new(1).put::<DdcCustomers>();
			unhashed::put_raw(&legacy_billing_key(), &[3; 32]);
			unhashed::put_raw(&holds_key(), &hold_value(MAINNET_DELEGATED_STAKING));
			unhashed::put_raw(&agenda_key(), &[0xff; 5]);
		});
		ext
	}

	/// Testnet: every pallet already at its target version. A 52-reason hold and the agenda key are planted on
	/// purpose: no step may touch them here.
	fn testnet_state() -> TestExternalities {
		let mut ext = TestExternalities::new_empty();
		ext.execute_with(|| {
			StorageVersion::new(3).put::<DdcNodes>();
			StorageVersion::new(7).put::<DdcClusters>();
			StorageVersion::new(5).put::<DdcCustomers>();
			StorageVersion::new(8).put::<DdcPayouts>();
			unhashed::put_raw(&legacy_billing_key(), &[3; 32]);
			unhashed::put_raw(&holds_key(), &hold_value(MAINNET_DELEGATED_STAKING));
			unhashed::put_raw(&agenda_key(), &[0xff; 5]);
		});
		ext
	}

	fn root() -> Vec<u8> {
		polkadot_sdk::sp_io::storage::root(Default::default())
	}

	fn assert_every_step_ran() {
		assert_eq!(DdcClusters::on_chain_storage_version(), StorageVersion::new(7), "BN-3");
		assert!(
			pallet_ddc_clusters::Clusters::<Runtime>::get(cluster_id()).is_some(),
			"BN-3 cluster"
		);
		assert_eq!(DdcCustomers::on_chain_storage_version(), StorageVersion::new(5), "BN-4");
		assert_eq!(DdcPayouts::on_chain_storage_version(), StorageVersion::new(8), "BN-5");
		assert!(unhashed::get_raw(&legacy_billing_key()).is_none(), "BN-5 prune");
		assert_eq!(
			unhashed::get_raw(&holds_key()),
			Some(hold_value(NEW_DELEGATED_STAKING)),
			"BN-6"
		);
		assert!(unhashed::get_raw(&agenda_key()).is_none(), "BN-7");
		assert_eq!(DdcNodes::on_chain_storage_version(), StorageVersion::new(3), "BN-2");
		assert!(pallet_ddc_nodes::StorageNodes::<Runtime>::get(node_key()).is_some(), "BN-2 node");
	}

	#[test]
	fn on_a_pre_switch_mainnet_every_step_runs() {
		mainnet_state().execute_with(|| {
			assert!(pre_switch());
			MainnetSwitch::on_runtime_upgrade();
			assert_every_step_ran();
			assert!(switched());
		});
	}

	#[test]
	fn on_testnet_no_step_runs_and_no_hold_changes() {
		testnet_state().execute_with(|| {
			assert!(!pre_switch());
			let before = root();
			MainnetSwitch::on_runtime_upgrade();
			assert_eq!(root(), before);
			assert_eq!(
				unhashed::get_raw(&holds_key()),
				Some(hold_value(MAINNET_DELEGATED_STAKING))
			);
		});
	}

	#[test]
	fn a_second_run_changes_nothing() {
		mainnet_state().execute_with(|| {
			MainnetSwitch::on_runtime_upgrade();
			let after_first = root();
			MainnetSwitch::on_runtime_upgrade();
			assert_eq!(root(), after_first);
		});
	}

	/// The layout the switch replaces: the predicate re-checked before each step, with DdcNodes v0 -> v3 first.
	struct RecheckedPerStep<M>(polkadot_sdk::sp_std::marker::PhantomData<M>);
	impl<M: OnRuntimeUpgrade> OnRuntimeUpgrade for RecheckedPerStep<M> {
		fn on_runtime_upgrade() -> Weight {
			if pre_switch() {
				M::on_runtime_upgrade()
			} else {
				Weight::zero()
			}
		}
	}

	#[test]
	fn a_predicate_rechecked_per_step_with_ddc_nodes_first_skips_the_later_steps() {
		mainnet_state().execute_with(|| {
			<(
				RecheckedPerStep<Bn2>,
				RecheckedPerStep<Bn3>,
				RecheckedPerStep<Bn4>,
				RecheckedPerStep<Bn5>,
				RecheckedPerStep<Bn6>,
				RecheckedPerStep<Bn7>,
			) as OnRuntimeUpgrade>::on_runtime_upgrade();
			assert_eq!(DdcNodes::on_chain_storage_version(), StorageVersion::new(3));
			assert_eq!(DdcClusters::on_chain_storage_version(), StorageVersion::new(2));
			assert!(!switched());
		});
	}

	#[test]
	fn the_steps_run_in_the_specified_order() {
		use core::any::TypeId;
		assert_eq!(
			TypeId::of::<Steps>(),
			TypeId::of::<(
				pallet_ddc_clusters::migrations::v2_v7::MigrateV2ToV7<Runtime>,
				pallet_ddc_customers::migrations::v1_v5::BumpV1ToV5<Runtime>,
				crate::legacy_billing::PruneLegacyBilling<DdcPayouts>,
				crate::hold_reindex::ReindexDelegatedStakingHolds,
				crate::scheduler_cleanup::RemoveStaleAgenda,
				pallet_ddc_nodes::migrations::v0_v3::MigrateV0ToV3<Runtime>,
				crate::pool3_fix::FixPool3AgentLedger,
				crate::pool3_fix::FixPool1AgentLedger,
			)>()
		);
	}

	#[test]
	fn new_pallets_get_their_version_only_when_absent() {
		TestExternalities::new_empty().execute_with(|| {
			assert!(!StorageVersion::exists::<DdcVerification>());
			<InitNewPallets as OnRuntimeUpgrade>::on_runtime_upgrade();
			assert_eq!(
				DdcVerification::on_chain_storage_version(),
				DdcVerification::in_code_storage_version()
			);
			assert!(!StorageVersion::exists::<PriceOracle>());
			assert_eq!(
				PriceOracleMembership::on_chain_storage_version(),
				PriceOracleMembership::in_code_storage_version()
			);
		});
	}

	#[test]
	fn new_pallets_with_a_version_key_present_are_left_alone() {
		TestExternalities::new_empty().execute_with(|| {
			StorageVersion::new(0).put::<DdcVerification>();
			StorageVersion::new(0).put::<PriceOracleMembership>();
			let before = root();
			<InitNewPallets as OnRuntimeUpgrade>::on_runtime_upgrade();
			assert_eq!(root(), before);
		});
	}

	#[cfg(feature = "try-runtime")]
	#[test]
	fn try_runtime_runs_every_step_with_checks_on_mainnet_and_none_on_testnet() {
		mainnet_state().execute_with(|| {
			MainnetSwitch::try_on_runtime_upgrade(true).unwrap();
			assert_every_step_ran();
		});
		testnet_state().execute_with(|| {
			let before = root();
			MainnetSwitch::try_on_runtime_upgrade(true).unwrap();
			assert_eq!(root(), before);
		});
	}
}
