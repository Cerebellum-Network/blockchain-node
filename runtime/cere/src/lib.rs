// This file is part of Substrate.

// Copyright (C) 2018-2022 Parity Technologies (UK) Ltd.
// SPDX-License-Identifier: GPL-3.0-or-later WITH Classpath-exception-2.0

// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.

// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
// GNU General Public License for more details.

// You should have received a copy of the GNU General Public License
// along with this program. If not, see <https://www.gnu.org/licenses/>.

//! The Substrate runtime. This can be compiled with `#[no_std]`, ready for Wasm.

#![cfg_attr(not(feature = "std"), no_std)]
// `construct_runtime!` does a lot of recursion and requires us to increase the limit to 256.
#![recursion_limit = "512"]
// Bring all polkadot-sdk sub-crates (frame_support, frame_system, sp_*, pallet_*) into scope so
// that `#[frame_support::pallet]`/`construct_runtime!`/etc. macro expansions can resolve their
// unqualified `frame_support::…` / `frame_system::…` references through the umbrella crate.
use polkadot_sdk::*;

use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use ddc_primitives::{
	traits::pallet::{GetDdcOrigin, PalletVisitor},
	AccountIndex, Balance, BlockNumber, Hash, Moment, Nonce,
};
pub use ddc_primitives::{AccountId, Signature};
use polkadot_sdk::frame_election_provider_support::{
	bounds::ElectionBoundsBuilder, onchain, BalancingConfig, SequentialPhragmen, VoteWeight,
};
use polkadot_sdk::pallet_balances::WeightInfo;
extern crate alloc;
pub use pallet_chainbridge;
use polkadot_sdk::frame_support::traits::fungible::Balanced;
use polkadot_sdk::frame_support::traits::tokens::Precision;
use polkadot_sdk::frame_support::{
	derive_impl,
	dispatch::DispatchClass,
	genesis_builder_helper::{build_state, get_preset},
	pallet_prelude::Get,
	parameter_types,
	traits::{
		fungible::{Credit, Debt, HoldConsideration},
		tokens::{
			imbalance::ResolveTo, Fortitude, PayFromAccount, Preservation,
			UnityAssetBalanceConversion,
		},
		ConstBool, ConstU128, ConstU16, ConstU32, ConstU64, ConstU8, Currency, EitherOf,
		EitherOfDiverse, EqualPrivilegeOnly, Imbalance, InstanceFilter, KeyOwnerProofSystem,
		LinearStoragePrice, Nothing, OnUnbalanced, VariantCountOf, WithdrawReasons,
	},
	weights::{
		constants::{
			BlockExecutionWeight, ExtrinsicBaseWeight, RocksDbWeight, WEIGHT_REF_TIME_PER_SECOND,
		},
		ConstantMultiplier, IdentityFee, Weight,
	},
	PalletId,
};
#[cfg(any(feature = "std", test))]
pub use polkadot_sdk::frame_system::Call as SystemCall;
use polkadot_sdk::frame_system::{
	limits::{BlockLength, BlockWeights},
	EnsureRoot, EnsureSigned,
};
#[cfg(any(feature = "std", test))]
pub use polkadot_sdk::pallet_balances::Call as BalancesCall;
use polkadot_sdk::pallet_contracts::{
	chain_extension::{ChainExtension, Environment, Ext, InitState, RetVal},
	Determinism,
};
use polkadot_sdk::pallet_election_provider_multi_phase::SolutionAccuracyOf;
use polkadot_sdk::pallet_grandpa::{
	fg_primitives, AuthorityId as GrandpaId, AuthorityList as GrandpaAuthorityList,
};
//use polkadot_sdk::pallet_treasury::{NegativeImbalanceOf, PositiveImbalanceOf};
use polkadot_sdk::pallet_im_online::sr25519::AuthorityId as ImOnlineId;
use polkadot_sdk::pallet_session::historical::{self as pallet_session_historical};
pub use polkadot_sdk::pallet_staking::StakerStatus;
#[cfg(any(feature = "std", test))]
pub use polkadot_sdk::pallet_sudo::Call as SudoCall;
use polkadot_sdk::pallet_transaction_payment::{FeeDetails, RuntimeDispatchInfo};
pub use polkadot_sdk::pallet_transaction_payment::{
	FungibleAdapter, Multiplier, TargetedFeeAdjustment,
};
use polkadot_sdk::pallet_treasury::TreasuryAccountId;
use polkadot_sdk::sp_api::impl_runtime_apis;
use polkadot_sdk::sp_authority_discovery::AuthorityId as AuthorityDiscoveryId;
use polkadot_sdk::sp_core::{
	crypto::{AccountId32, KeyTypeId},
	OpaqueMetadata,
};
use polkadot_sdk::sp_inherents::{CheckInherentsResult, InherentData};
use polkadot_sdk::sp_io::hashing::blake2_128;
#[cfg(any(feature = "std", test))]
pub use polkadot_sdk::sp_runtime::BuildStorage;
use polkadot_sdk::sp_runtime::{
	curve::PiecewiseLinear,
	generic, impl_opaque_keys,
	traits::{
		self, AccountIdConversion, BlakeTwo256, Block as BlockT, Bounded, Convert, ConvertInto,
		Identity as IdentityConvert, IdentityLookup, NumberFor, OpaqueKeys, SaturatedConversion,
		StaticLookup, Verify,
	},
	transaction_validity::{TransactionPriority, TransactionSource, TransactionValidity},
	ApplyExtrinsicResult, DispatchError, FixedPointNumber, FixedU128, Perbill, Percent, Permill,
	Perquintill, RuntimeDebug,
};
use polkadot_sdk::sp_std::prelude::*;
#[cfg(any(feature = "std", test))]
use polkadot_sdk::sp_version::NativeVersion;
use polkadot_sdk::sp_version::RuntimeVersion;
use static_assertions::const_assert;
pub mod hold_reindex;
/// Implementations of some helper traits passed into runtime modules as associated types.
pub mod impls;
pub mod legacy_billing;
pub mod mainnet_switch;
pub mod scheduler_cleanup;
pub mod session_keys;
/// Constant values used within the runtime.
use cere_runtime_common::{
	constants::{currency::*, time::*},
	CurrencyToVote,
};
use polkadot_sdk::pallet_identity::legacy::IdentityInfo;
use polkadot_sdk::sp_runtime::generic::Era;
use polkadot_sdk::sp_std::marker::PhantomData;

// Governance configurations.
pub mod governance;
use governance::{
	ClusterProtocolActivator, ClusterProtocolUpdater, GeneralAdmin, StakingAdmin, Treasurer,
	TreasurySpender,
};
mod hyperbridge_ismp;
/// Generated voter bag information.
mod voter_bags;
mod weights;

use ismp::{
	consensus::{ConsensusClientId, StateMachineHeight, StateMachineId},
	host::StateMachine,
	router::{GetResponse, Request},
};

// Make the WASM binary available.
#[cfg(feature = "std")]
include!(concat!(env!("OUT_DIR"), "/wasm_binary.rs"));

/// Wasm binary unwrapped. If built with `SKIP_WASM_BUILD`, the function panics.
#[cfg(feature = "std")]
pub fn wasm_binary_unwrap() -> &'static [u8] {
	WASM_BINARY.expect(
		"Development wasm binary is not available. This means the client is built with \
		 `SKIP_WASM_BUILD` flag and it is only usable for production chains. Please rebuild with \
		 the flag disabled.",
	)
}

/// Runtime version.
#[polkadot_sdk::sp_version::runtime_version]
pub const VERSION: RuntimeVersion = RuntimeVersion {
	spec_name: alloc::borrow::Cow::Borrowed("node"),
	impl_name: alloc::borrow::Cow::Borrowed("substrate-node"),
	authoring_version: 10,
	// Per convention: if the runtime behavior changes, increment spec_version
	// and set impl_version to 0. If only runtime
	// implementation changes and behavior does not, then leave spec_version as
	// is and increment impl_version.
	spec_version: 80800,
	impl_version: 0,
	apis: RUNTIME_API_VERSIONS,
	transaction_version: 28,
	system_version: 0,
};

/// The BABE epoch configuration at genesis.
pub const BABE_GENESIS_EPOCH_CONFIG: polkadot_sdk::sp_consensus_babe::BabeEpochConfiguration =
	polkadot_sdk::sp_consensus_babe::BabeEpochConfiguration {
		c: PRIMARY_PROBABILITY,
		allowed_slots: polkadot_sdk::sp_consensus_babe::AllowedSlots::PrimaryAndSecondaryPlainSlots,
	};

/// Native version.
#[cfg(any(feature = "std", test))]
pub fn native_version() -> NativeVersion {
	NativeVersion { runtime_version: VERSION, can_author_with: Default::default() }
}

type NegativeImbalance = <Balances as Currency<AccountId>>::NegativeImbalance;

/// Logic for the author to get a portion of fees.
pub struct ToAuthor<R>(core::marker::PhantomData<R>);
impl<R> OnUnbalanced<Credit<R::AccountId, polkadot_sdk::pallet_balances::Pallet<R>>> for ToAuthor<R>
where
	R: polkadot_sdk::pallet_balances::Config + polkadot_sdk::pallet_authorship::Config,
	<R as polkadot_sdk::frame_system::Config>::AccountId: From<AccountId>,
	<R as polkadot_sdk::frame_system::Config>::AccountId: Into<AccountId>,
{
	fn on_nonzero_unbalanced(
		amount: Credit<
			<R as polkadot_sdk::frame_system::Config>::AccountId,
			polkadot_sdk::pallet_balances::Pallet<R>,
		>,
	) {
		if let Some(author) = <polkadot_sdk::pallet_authorship::Pallet<R>>::author() {
			let _ = <polkadot_sdk::pallet_balances::Pallet<R>>::resolve(&author, amount);
		}
	}
}

pub struct DealWithFees<R>(core::marker::PhantomData<R>);
impl<R> OnUnbalanced<Credit<R::AccountId, polkadot_sdk::pallet_balances::Pallet<R>>>
	for DealWithFees<R>
where
	R: polkadot_sdk::pallet_balances::Config
		+ polkadot_sdk::pallet_authorship::Config
		+ polkadot_sdk::pallet_treasury::Config,
	<R as polkadot_sdk::frame_system::Config>::AccountId: From<AccountId>,
	<R as polkadot_sdk::frame_system::Config>::AccountId: Into<AccountId>,
{
	fn on_unbalanceds(
		mut fees_then_tips: impl Iterator<
			Item = Credit<R::AccountId, polkadot_sdk::pallet_balances::Pallet<R>>,
		>,
	) {
		if let Some(fees) = fees_then_tips.next() {
			// for fees, 50% to treasury, 50% to author
			let mut split = fees.ration(50, 50);
			if let Some(tips) = fees_then_tips.next() {
				// for tips, if any, 50% to author and 50% to treasury
				tips.ration_merge_into(50, 50, &mut split);
			}
			ResolveTo::<TreasuryAccountId<R>, polkadot_sdk::pallet_balances::Pallet<R>>::on_unbalanced(split.0);
			<ToAuthor<R> as OnUnbalanced<_>>::on_unbalanced(split.1);
		}
	}
}

/// We assume that ~10% of the block weight is consumed by `on_initialize` handlers.
/// This is used to limit the maximal weight of a single extrinsic.
const AVERAGE_ON_INITIALIZE_RATIO: Perbill = Perbill::from_percent(10);
/// We allow `Normal` extrinsics to fill up the block up to 75%, the rest can be used
/// by  Operational  extrinsics.
const NORMAL_DISPATCH_RATIO: Perbill = Perbill::from_percent(85);
/// We allow for 2 seconds of compute with a 6 second average block time, with maximum proof size.
const MAXIMUM_BLOCK_WEIGHT: Weight =
	Weight::from_parts(WEIGHT_REF_TIME_PER_SECOND.saturating_mul(2), u64::MAX);

parameter_types! {
	pub const BlockHashCount: BlockNumber = 2400;
	pub const Version: RuntimeVersion = VERSION;
	pub RuntimeBlockLength: BlockLength =
		BlockLength::max_with_normal_ratio(8 * 1024 * 1024, NORMAL_DISPATCH_RATIO);
	pub RuntimeBlockWeights: BlockWeights = BlockWeights::builder()
		.base_block(BlockExecutionWeight::get())
		.for_class(DispatchClass::all(), |weights| {
			weights.base_extrinsic = ExtrinsicBaseWeight::get();
		})
		.for_class(DispatchClass::Normal, |weights| {
			weights.max_total = Some(NORMAL_DISPATCH_RATIO * MAXIMUM_BLOCK_WEIGHT);
		})
		.for_class(DispatchClass::Operational, |weights| {
			weights.max_total = Some(MAXIMUM_BLOCK_WEIGHT);
			// Operational transactions have some extra reserved space, so that they
			// are included even if block reached `MAXIMUM_BLOCK_WEIGHT`.
			weights.reserved = Some(
				MAXIMUM_BLOCK_WEIGHT - NORMAL_DISPATCH_RATIO * MAXIMUM_BLOCK_WEIGHT
			);
		})
		.avg_block_initialization(AVERAGE_ON_INITIALIZE_RATIO)
		.build_or_panic();
	pub MaxCollectivesProposalWeight: Weight = Perbill::from_percent(50) * RuntimeBlockWeights::get().max_block;
}

const_assert!(NORMAL_DISPATCH_RATIO.deconstruct() >= AVERAGE_ON_INITIALIZE_RATIO.deconstruct());

#[derive_impl(frame_system::config_preludes::SolochainDefaultConfig)]
impl polkadot_sdk::frame_system::Config for Runtime {
	type BlockWeights = RuntimeBlockWeights;
	type BlockLength = RuntimeBlockLength;
	type DbWeight = RocksDbWeight;
	type RuntimeTask = RuntimeTask;
	type Nonce = Nonce;
	type Hash = Hash;
	type AccountId = AccountId;
	type Lookup = Indices;
	type Block = Block;
	type BlockHashCount = BlockHashCount;
	type Version = Version;
	type AccountData = polkadot_sdk::pallet_balances::AccountData<Balance>;
	type SS58Prefix = ConstU16<54>;
	type MaxConsumers = ConstU32<16>;
	type MultiBlockMigrator = MultiBlockMigrations;
}

impl polkadot_sdk::pallet_insecure_randomness_collective_flip::Config for Runtime {}

impl polkadot_sdk::pallet_utility::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type RuntimeCall = RuntimeCall;
	type PalletsOrigin = OriginCaller;
	type WeightInfo = polkadot_sdk::pallet_utility::weights::SubstrateWeight<Runtime>;
}

parameter_types! {
	// One storage item; key size is 32; value is size 4+4+16+32 bytes = 56 bytes.
	pub const DepositBase: Balance = deposit(1, 88);
	// Additional storage item size of 32 bytes.
	pub const DepositFactor: Balance = deposit(0, 32);
	pub const MaxSignatories: u32 = 100;
}

impl polkadot_sdk::pallet_multisig::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type RuntimeCall = RuntimeCall;
	type Currency = Balances;
	type DepositBase = DepositBase;
	type DepositFactor = DepositFactor;
	type MaxSignatories = MaxSignatories;
	type WeightInfo = polkadot_sdk::pallet_multisig::weights::SubstrateWeight<Runtime>;
	type BlockNumberProvider = polkadot_sdk::frame_system::Pallet<Runtime>;
}

parameter_types! {
	// One storage item; key size 32, value size 8; .
	pub const ProxyDepositBase: Balance = deposit(1, 8);
	// Additional storage item size of 33 bytes.
	pub const ProxyDepositFactor: Balance = deposit(0, 33);
	pub const AnnouncementDepositBase: Balance = deposit(1, 8);
	pub const AnnouncementDepositFactor: Balance = deposit(0, 66);
}

/// The type used to represent the kinds of proxying allowed.
#[derive(
	Copy,
	Clone,
	Eq,
	PartialEq,
	Ord,
	PartialOrd,
	Encode,
	Decode,
	DecodeWithMemTracking,
	RuntimeDebug,
	MaxEncodedLen,
	scale_info::TypeInfo,
	Default,
)]
pub enum ProxyType {
	#[default]
	Any,
	NonTransfer,
	Governance,
	Staking,
}
impl InstanceFilter<RuntimeCall> for ProxyType {
	fn filter(&self, c: &RuntimeCall) -> bool {
		match self {
			ProxyType::Any => true,
			ProxyType::NonTransfer => !matches!(
				c,
				RuntimeCall::Balances(..)
					| RuntimeCall::Vesting(
						polkadot_sdk::pallet_vesting::Call::vested_transfer { .. }
					) | RuntimeCall::Indices(polkadot_sdk::pallet_indices::Call::transfer { .. })
					| RuntimeCall::NominationPools(..)
					| RuntimeCall::ConvictionVoting(..)
					| RuntimeCall::Referenda(..)
					| RuntimeCall::Whitelist(..)
			),
			ProxyType::Governance => matches!(
				c,
				RuntimeCall::Treasury(..)
					| RuntimeCall::ConvictionVoting(..)
					| RuntimeCall::Referenda(..)
					| RuntimeCall::Whitelist(..)
			),
			ProxyType::Staking => matches!(c, RuntimeCall::Staking(..)),
		}
	}
	fn is_superset(&self, o: &Self) -> bool {
		match (self, o) {
			(x, y) if x == y => true,
			(ProxyType::Any, _) => true,
			(_, ProxyType::Any) => false,
			(ProxyType::NonTransfer, _) => true,
			_ => false,
		}
	}
}

impl polkadot_sdk::pallet_proxy::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type RuntimeCall = RuntimeCall;
	type Currency = Balances;
	type ProxyType = ProxyType;
	type ProxyDepositBase = ProxyDepositBase;
	type ProxyDepositFactor = ProxyDepositFactor;
	type MaxProxies = ConstU32<32>;
	type WeightInfo = polkadot_sdk::pallet_proxy::weights::SubstrateWeight<Runtime>;
	type MaxPending = ConstU32<32>;
	type CallHasher = BlakeTwo256;
	type AnnouncementDepositBase = AnnouncementDepositBase;
	type AnnouncementDepositFactor = AnnouncementDepositFactor;
	type BlockNumberProvider = polkadot_sdk::frame_system::Pallet<Runtime>;
}

parameter_types! {
	pub const PreimageMaxSize: u32 = 4096 * 1024;
	pub const PreimageBaseDeposit: Balance = deposit(2, 64);
	pub const PreimageByteDeposit: Balance = deposit(0, 1);
	pub const PreimageHoldReason: RuntimeHoldReason = RuntimeHoldReason::Preimage(polkadot_sdk::pallet_preimage::HoldReason::Preimage);
}

impl polkadot_sdk::pallet_preimage::Config for Runtime {
	type WeightInfo = polkadot_sdk::pallet_preimage::weights::SubstrateWeight<Runtime>;
	type RuntimeEvent = RuntimeEvent;
	type Currency = Balances;
	type ManagerOrigin = EnsureRoot<AccountId>;
	type Consideration = HoldConsideration<
		AccountId,
		Balances,
		PreimageHoldReason,
		LinearStoragePrice<PreimageBaseDeposit, PreimageByteDeposit, Balance>,
	>;
}

parameter_types! {
	pub MaximumSchedulerWeight: Weight = Perbill::from_percent(80) *
		RuntimeBlockWeights::get().max_block;
}

impl polkadot_sdk::pallet_scheduler::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type RuntimeOrigin = RuntimeOrigin;
	type PalletsOrigin = OriginCaller;
	type RuntimeCall = RuntimeCall;
	type MaximumWeight = MaximumSchedulerWeight;
	type ScheduleOrigin = EitherOf<EnsureRoot<AccountId>, Treasurer>;
	type MaxScheduledPerBlock = ConstU32<512>;
	type WeightInfo = polkadot_sdk::pallet_scheduler::weights::SubstrateWeight<Runtime>;
	type OriginPrivilegeCmp = EqualPrivilegeOnly;
	type Preimages = Preimage;
	type BlockNumberProvider = polkadot_sdk::frame_system::Pallet<Runtime>;
}

parameter_types! {
	// NOTE: Currently it is not possible to change the epoch duration after the chain has started.
	//       Attempting to do so will brick block production.
	pub const EpochDuration: u64 = EPOCH_DURATION_IN_SLOTS;
	pub const ExpectedBlockTime: Moment = MILLISECS_PER_BLOCK;
	pub const ReportLongevity: u64 =
		BondingDuration::get() as u64 * SessionsPerEra::get() as u64 * EpochDuration::get();
}

impl polkadot_sdk::pallet_babe::Config for Runtime {
	type EpochDuration = EpochDuration;
	type ExpectedBlockTime = ExpectedBlockTime;
	type EpochChangeTrigger = polkadot_sdk::pallet_babe::ExternalTrigger;
	type DisabledValidators = Session;
	type MaxNominators = MaxNominatorRewardedPerValidator;

	type KeyOwnerProof = polkadot_sdk::sp_session::MembershipProof;

	type EquivocationReportSystem = polkadot_sdk::pallet_babe::EquivocationReportSystem<
		Self,
		Offences,
		Historical,
		ReportLongevity,
	>;

	type WeightInfo = ();
	type MaxAuthorities = MaxAuthorities;
}

parameter_types! {
	pub const IndexDeposit: Balance = 10 * DOLLARS;
}

impl polkadot_sdk::pallet_indices::Config for Runtime {
	type AccountIndex = AccountIndex;
	type Currency = Balances;
	type Deposit = IndexDeposit;
	type RuntimeEvent = RuntimeEvent;
	type WeightInfo = polkadot_sdk::pallet_indices::weights::SubstrateWeight<Runtime>;
}

parameter_types! {
	pub const ExistentialDeposit: Balance = DOLLARS;
	// For weight estimation, we assume that the most locks on an individual account will be 50.
	// This number may need to be adjusted in the future if this assumption no longer holds true.
	pub const MaxLocks: u32 = 50;
	pub const MaxReserves: u32 = 50;
}

pub struct DustToTreasury;
impl OnUnbalanced<Credit<AccountId, Balances>> for DustToTreasury {
	fn on_unbalanced(amount: Credit<AccountId, Balances>) {
		let _ = Balances::deposit_creating(&TreasuryAccount::get(), amount.peek());
	}
}

impl polkadot_sdk::pallet_balances::Config for Runtime {
	type MaxLocks = MaxLocks;
	type MaxReserves = MaxReserves;
	type ReserveIdentifier = [u8; 8];
	type Balance = Balance;
	type DustRemoval = DustToTreasury;
	type RuntimeEvent = RuntimeEvent;
	type ExistentialDeposit = ExistentialDeposit;
	type AccountStore = polkadot_sdk::frame_system::Pallet<Runtime>;
	type WeightInfo = polkadot_sdk::pallet_balances::weights::SubstrateWeight<Runtime>;
	type FreezeIdentifier = RuntimeFreezeReason;
	type RuntimeFreezeReason = RuntimeFreezeReason;
	type MaxFreezes = VariantCountOf<RuntimeFreezeReason>;
	type RuntimeHoldReason = RuntimeHoldReason;
	type DoneSlashHandler = ();
}

parameter_types! {
	pub const TransactionByteFee: Balance = 10 * MILLICENTS;
	pub const OperationalFeeMultiplier: u8 = 5;
	pub const TargetBlockFullness: Perquintill = Perquintill::from_percent(25);
	pub AdjustmentVariable: Multiplier = Multiplier::saturating_from_rational(1, 100_000);
	pub MinimumMultiplier: Multiplier = Multiplier::saturating_from_rational(1, 1_000_000_000u128);
	pub MaximumMultiplier: Multiplier = Bounded::max_value();
}

// Can't use `FungibleAdapter` here until Treasury pallet migrates to fungibles
// <https://github.com/paritytech/polkadot-sdk/issues/226>
impl polkadot_sdk::pallet_transaction_payment::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type OnChargeTransaction = FungibleAdapter<Balances, DealWithFees<Runtime>>;
	type OperationalFeeMultiplier = OperationalFeeMultiplier;
	type WeightToFee = IdentityFee<Balance>;
	type LengthToFee = ConstantMultiplier<Balance, TransactionByteFee>;
	type FeeMultiplierUpdate = TargetedFeeAdjustment<
		Self,
		TargetBlockFullness,
		AdjustmentVariable,
		MinimumMultiplier,
		MaximumMultiplier,
	>;
	type WeightInfo = polkadot_sdk::pallet_transaction_payment::weights::SubstrateWeight<Runtime>;
}

parameter_types! {
	pub const MinimumPeriod: Moment = SLOT_DURATION / 2;
}

impl polkadot_sdk::pallet_timestamp::Config for Runtime {
	type Moment = Moment;
	type OnTimestampSet = Babe;
	type MinimumPeriod = MinimumPeriod;
	type WeightInfo = polkadot_sdk::pallet_timestamp::weights::SubstrateWeight<Runtime>;
}

impl polkadot_sdk::pallet_authorship::Config for Runtime {
	type FindAuthor = polkadot_sdk::pallet_session::FindAccountFromAuthorIndex<Self, Babe>;
	type EventHandler = (Staking, ImOnline);
}

impl_opaque_keys! {
	pub struct OldSessionKeys {
		pub grandpa: Grandpa,
		pub babe: Babe,
		pub im_online: ImOnline,
		pub authority_discovery: AuthorityDiscovery,
	}
}

impl_opaque_keys! {
	pub struct SessionKeys {
		pub grandpa: Grandpa,
		pub babe: Babe,
		pub im_online: ImOnline,
		pub authority_discovery: AuthorityDiscovery,
		pub ddc_verification: DdcVerification,
	}
}

fn transform_session_keys(v: AccountId, old: OldSessionKeys) -> SessionKeys {
	SessionKeys {
		grandpa: old.grandpa,
		babe: old.babe,
		im_online: old.im_online,
		authority_discovery: old.authority_discovery,
		ddc_verification: {
			let mut id: ddc_primitives::sr25519::AuthorityId =
				polkadot_sdk::sp_core::sr25519::Public::from_raw([0u8; 32]).into();
			let id_raw: &mut [u8] = id.as_mut();
			id_raw[0..32].copy_from_slice(v.as_ref());
			id_raw[0..4].copy_from_slice(b"cer!");
			id
		},
	}
}

impl polkadot_sdk::pallet_session::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type ValidatorId = <Self as polkadot_sdk::frame_system::Config>::AccountId;
	type ValidatorIdOf = ConvertInto;
	type ShouldEndSession = Babe;
	type NextSessionRotation = Babe;
	type SessionManager =
		polkadot_sdk::pallet_session::historical::NoteHistoricalRoot<Self, Staking>;
	type SessionHandler = <SessionKeys as OpaqueKeys>::KeyTypeIdProviders;
	type Keys = SessionKeys;
	type DisablingStrategy = polkadot_sdk::pallet_session::disabling::UpToLimitDisablingStrategy;
	type WeightInfo = polkadot_sdk::pallet_session::weights::SubstrateWeight<Runtime>;
	type Currency = Balances;
	type KeyDeposit = ConstU128<0>;
}

impl polkadot_sdk::pallet_session::historical::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type FullIdentification = polkadot_sdk::pallet_staking::Exposure<AccountId, Balance>;
	#[allow(deprecated)]
	type FullIdentificationOf = polkadot_sdk::pallet_staking::ExposureOf<Self>;
}

polkadot_sdk::pallet_staking_reward_curve::build! {
	const REWARD_CURVE: PiecewiseLinear<'static> = curve!(
		min_inflation: 0_000_100,
		max_inflation: 0_050_000,
		ideal_stake: 0_200_000,
		falloff: 0_050_000,
		max_piece_count: 100,
		test_precision: 0_050_000,
	);
}

parameter_types! {
	pub const SessionsPerEra: polkadot_sdk::sp_staking::SessionIndex = 6;
	pub const BondingDuration: polkadot_sdk::sp_staking::EraIndex = 3;
	pub const SlashDeferDuration: polkadot_sdk::sp_staking::EraIndex = 2;
	pub const RewardCurve: &'static PiecewiseLinear<'static> = &REWARD_CURVE;
	pub const MaxExposurePageSize: u32 = 512;
	pub const MaxNominatorRewardedPerValidator: u32 = 512;
	pub OffchainRepeat: BlockNumber = 5;
	pub HistoryDepth: u32 = 84;
	// 16
	pub const MaxNominations: u32 = <NposSolution16 as polkadot_sdk::frame_election_provider_support::NposSolution>::LIMIT as u32;
	pub const MaxControllersInDeprecationBatch: u32 = 5900;

}

pub struct StakingBenchmarkingConfig;
impl polkadot_sdk::pallet_staking::BenchmarkingConfig for StakingBenchmarkingConfig {
	type MaxNominators = ConstU32<1000>;
	type MaxValidators = ConstU32<5000>;
}

type PositiveImbalanceOf<T> = Debt<
	<T as polkadot_sdk::frame_system::Config>::AccountId,
	<T as polkadot_sdk::pallet_staking::Config>::Currency,
>;
pub type NegativeImbalanceOf<T> = Credit<
	<T as polkadot_sdk::frame_system::Config>::AccountId,
	<T as polkadot_sdk::pallet_staking::Config>::Currency,
>;

pub struct BurnSource;

impl OnUnbalanced<NegativeImbalanceOf<Runtime>> for BurnSource {
	fn on_unbalanced(amount: NegativeImbalanceOf<Runtime>) {
		// Burn the tokens (decrease total issuance)
		drop(amount);
	}
}

pub struct RewardSource;

impl OnUnbalanced<PositiveImbalanceOf<Runtime>> for RewardSource {
	fn on_unbalanced(amount: PositiveImbalanceOf<Runtime>) {
		let fee_pot_pallet_account: AccountId = FeeHandlerPalletId::get().into_account_truncating();

		if let Ok(remaining_balance) =
			<polkadot_sdk::pallet_balances::Pallet<Runtime> as Balanced<AccountId>>::withdraw(
				&fee_pot_pallet_account,
				amount.peek(),
				Precision::Exact,
				Preservation::Expendable,
				Fortitude::Force,
			) {
			// Handle the successful withdrawal (burn)
			let _ = remaining_balance;
		} else {
			// Log an error
			log::error!("Failed to burn rewards from custom pallet account.");
		}
	}
}

impl polkadot_sdk::pallet_staking::Config for Runtime {
	type OldCurrency = Balances;
	type Currency = Balances;
	type CurrencyBalance = Balance;
	type UnixTime = Timestamp;
	type CurrencyToVote = CurrencyToVote;
	type RewardRemainder = BurnSource;
	type RuntimeEvent = RuntimeEvent;
	type RuntimeHoldReason = RuntimeHoldReason;
	type Slash = ResolveTo<TreasuryAccount, Balances>; // send the slashed funds to the treasury.
	type Reward = RewardSource; // rewards are minted from the void
	type SessionsPerEra = SessionsPerEra;
	type BondingDuration = BondingDuration;
	type SlashDeferDuration = SlashDeferDuration;
	type AdminOrigin = EitherOf<EnsureRoot<Self::AccountId>, StakingAdmin>;
	type SessionInterface = Self;
	type EraPayout = polkadot_sdk::pallet_staking::ConvertCurve<RewardCurve>;
	type MaxExposurePageSize = MaxExposurePageSize;
	type NextNewSession = Session;
	type ElectionProvider = ElectionProviderMultiPhase;
	type GenesisElectionProvider = onchain::OnChainExecution<OnChainSeqPhragmen>;
	type VoterList = VoterList;
	type TargetList = polkadot_sdk::pallet_staking::UseValidatorsMap<Self>;
	type MaxUnlockingChunks = ConstU32<32>;
	type MaxControllersInDeprecationBatch = MaxControllersInDeprecationBatch;
	type HistoryDepth = HistoryDepth;
	type EventListeners = (NominationPools, DelegatedStaking);
	type WeightInfo = polkadot_sdk::pallet_staking::weights::SubstrateWeight<Runtime>;
	type BenchmarkingConfig = StakingBenchmarkingConfig;
	type NominationsQuota =
		polkadot_sdk::pallet_staking::FixedNominationsQuota<{ MaxNominations::get() }>;
	type Filter = Nothing;
	type MaxValidatorSet = ConstU32<1000>;
}

impl polkadot_sdk::pallet_fast_unstake::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type ControlOrigin = EnsureRoot<AccountId>;
	type Deposit = ConstU128<{ DOLLARS }>;
	type Currency = Balances;
	type BatchSize = polkadot_sdk::frame_support::traits::ConstU32<64>;
	type Staking = Staking;
	type MaxErasToCheckPerBlock = ConstU32<1>;
	type WeightInfo = ();
}

parameter_types! {
	// phase durations. 1/4 of the last session for each.
	pub const SignedPhase: u32 = EPOCH_DURATION_IN_BLOCKS / 4;
	pub const UnsignedPhase: u32 = EPOCH_DURATION_IN_BLOCKS / 4;

	// signed config
	pub const SignedRewardBase: Balance = DOLLARS;
	pub const SignedDepositByte: Balance = CENTS;


	// miner configs
	pub const MultiPhaseUnsignedPriority: TransactionPriority = StakingUnsignedPriority::get() - 1u64;
	pub MinerMaxWeight: Weight = RuntimeBlockWeights::get()
		.get(DispatchClass::Normal)
		.max_extrinsic.expect("Normal extrinsics have a weight limit configured; qed")
		.saturating_sub(BlockExecutionWeight::get());
	// Solution can occupy 90% of normal block size
	pub MinerMaxLength: u32 = Perbill::from_rational(9u32, 10) *
		*RuntimeBlockLength::get()
		.max
		.get(DispatchClass::Normal);

	/// We take the top 10000 nominators as electing voters..
	pub const MaxElectingVoters: u32 = 10_000;
	pub MaxElectingVotersSolution: u32 = 40_000;
	/// ... and all of the validators as electable targets. Whilst this is the case, we cannot and
	/// shall not increase the size of the validator intentions.
	pub const MaxElectableTargets: u16 = u16::MAX;
	/// Setup election pallet to support maximum winners upto 1000, the same as staking's
	/// `MaxValidatorSet`, so an election never outputs more winners than staking can hold.
	pub const MaxActiveValidators: u32 = 1000;
	/// We take the top 22500 nominators as electing voters and all of the validators as electable
	/// targets. Whilst this is the case, we cannot and shall not increase the size of the
	/// validator intentions.
	pub ElectionBounds: polkadot_sdk::frame_election_provider_support::bounds::ElectionBounds =
		ElectionBoundsBuilder::default().voters_count(MaxElectingVoters::get().into()).build();
}

polkadot_sdk::frame_election_provider_support::generate_solution_type!(
	#[compact]
	pub struct NposSolution16::<
		VoterIndex = u32,
		TargetIndex = u16,
		Accuracy = polkadot_sdk::sp_runtime::PerU16,
		MaxVoters = MaxElectingVoters,
	>(16)
);

/// The numbers configured here could always be more than the the maximum limits of staking pallet
/// to ensure election snapshot will not run out of memory. For now, we set them to smaller values
/// since the staking is bounded and the weight pipeline takes hours for this single pallet.
pub struct ElectionProviderBenchmarkConfig;
impl polkadot_sdk::pallet_election_provider_multi_phase::BenchmarkingConfig
	for ElectionProviderBenchmarkConfig
{
	const VOTERS: [u32; 2] = [1000, 2000];
	const TARGETS: [u32; 2] = [500, 1000];
	const ACTIVE_VOTERS: [u32; 2] = [500, 800];
	const DESIRED_TARGETS: [u32; 2] = [200, 400];
	const SNAPSHOT_MAXIMUM_VOTERS: u32 = 1000;
	const MINER_MAXIMUM_VOTERS: u32 = 1000;
	const MAXIMUM_TARGETS: u32 = 300;
}

/// Maximum number of iterations for balancing that will be executed in the embedded OCW
/// miner of election provider multi phase.
pub const MINER_MAX_ITERATIONS: u32 = 10;

/// A source of random balance for NposSolver, which is meant to be run by the OCW election miner.
pub struct OffchainRandomBalancing;
impl Get<Option<BalancingConfig>> for OffchainRandomBalancing {
	fn get() -> Option<BalancingConfig> {
		use polkadot_sdk::sp_runtime::traits::TrailingZeroInput;
		let iterations = match MINER_MAX_ITERATIONS {
			0 => 0,
			max => {
				let seed = polkadot_sdk::sp_io::offchain::random_seed();
				let random = <u32>::decode(&mut TrailingZeroInput::new(&seed))
					.expect("input is padded with zeroes; qed")
					% max.saturating_add(1);
				random as usize
			},
		};

		let config = BalancingConfig { iterations, tolerance: 0 };
		Some(config)
	}
}
pub struct OnChainSeqPhragmen;
impl onchain::Config for OnChainSeqPhragmen {
	type Sort = ConstBool<true>;
	type System = Runtime;
	type Solver = SequentialPhragmen<AccountId, SolutionAccuracyOf<Runtime>>;
	type DataProvider = Staking;
	type WeightInfo =
		polkadot_sdk::frame_election_provider_support::weights::SubstrateWeight<Runtime>;
	type Bounds = ElectionBounds;
	type MaxBackersPerWinner = MaxElectingVotersSolution;
	type MaxWinnersPerPage = MaxActiveValidators;
}

impl polkadot_sdk::pallet_election_provider_multi_phase::MinerConfig for Runtime {
	type AccountId = AccountId;
	type MaxLength = MinerMaxLength;
	type MaxWeight = MinerMaxWeight;
	type Solution = NposSolution16;
	type MaxVotesPerVoter = <
	<Self as polkadot_sdk::pallet_election_provider_multi_phase::Config>::DataProvider
	as
	polkadot_sdk::frame_election_provider_support::ElectionDataProvider
	>::MaxVotesPerVoter;
	type MaxWinners = MaxActiveValidators;
	type MaxBackersPerWinner = MaxElectingVotersSolution;

	// The unsigned submissions have to respect the weight of the submit_unsigned call, thus their
	// weight estimate function is wired to this call's weight.
	fn solution_weight(v: u32, t: u32, a: u32, d: u32) -> Weight {
		<
		<Self as polkadot_sdk::pallet_election_provider_multi_phase::Config>::WeightInfo
		as
		polkadot_sdk::pallet_election_provider_multi_phase::WeightInfo
		>::submit_unsigned(v, t, a, d)
	}
}

/// Returning a fixed value to respect the initial logic.
/// This could depend on the length of the solution.
pub struct FixedSignedDepositBase;
impl Convert<usize, u128> for FixedSignedDepositBase {
	fn convert(_: usize) -> u128 {
		DOLLARS
	}
}

impl polkadot_sdk::pallet_election_provider_multi_phase::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type Currency = Balances;
	type EstimateCallFee = TransactionPayment;
	type SignedPhase = SignedPhase;
	type UnsignedPhase = UnsignedPhase;
	type BetterSignedThreshold = ();
	type OffchainRepeat = OffchainRepeat;
	type MinerTxPriority = MultiPhaseUnsignedPriority;
	type SignedMaxWeight =
		<Self::MinerConfig as polkadot_sdk::pallet_election_provider_multi_phase::MinerConfig>::MaxWeight;
	type MinerConfig = Self;
	type SignedMaxSubmissions = ConstU32<10>;
	type SignedRewardBase = SignedRewardBase;
	type SignedDepositBase = FixedSignedDepositBase;
	type SignedDepositByte = SignedDepositByte;
	type SignedMaxRefunds = ConstU32<3>;
	type SignedDepositWeight = ();
	type SlashHandler = (); // burn slashes
	type RewardHandler = (); // nothing to do upon rewards
	type DataProvider = Staking;
	type Fallback = onchain::OnChainExecution<OnChainSeqPhragmen>;
	type GovernanceFallback = onchain::OnChainExecution<OnChainSeqPhragmen>;
	type Solver = SequentialPhragmen<AccountId, SolutionAccuracyOf<Self>, OffchainRandomBalancing>;
	type ForceOrigin = EitherOf<EnsureRoot<Self::AccountId>, StakingAdmin>;
	type BenchmarkingConfig = ElectionProviderBenchmarkConfig;
	type WeightInfo =
		polkadot_sdk::pallet_election_provider_multi_phase::weights::SubstrateWeight<Self>;
	type MaxWinners = MaxActiveValidators;
	type ElectionBounds = ElectionBounds;
	type MaxBackersPerWinner = MaxElectingVotersSolution;
}

parameter_types! {
	pub const BagThresholds: &'static [u64] = &voter_bags::THRESHOLDS;
}

type VoterBagsListInstance = polkadot_sdk::pallet_bags_list::Instance1;
impl polkadot_sdk::pallet_bags_list::Config<VoterBagsListInstance> for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type ScoreProvider = Staking;
	type WeightInfo = polkadot_sdk::pallet_bags_list::weights::SubstrateWeight<Runtime>;
	type BagThresholds = BagThresholds;
	type Score = VoteWeight;
	type MaxAutoRebagPerBlock = ConstU32<0>;
}

parameter_types! {
	pub const ProposalBond: Permill = Permill::from_percent(5);
	pub const ProposalBondMinimum: Balance = 50_000 * DOLLARS;
	pub const SpendPeriod: BlockNumber = DAYS;
	pub const Burn: Permill = Permill::from_parts(0);
	pub const TipCountdown: BlockNumber = DAYS;
	pub const TipFindersFee: Percent = Percent::from_percent(20);
	pub const TipReportDepositBase: Balance = 50_000 * DOLLARS;
	pub const DataDepositPerByte: Balance = DOLLARS;
	pub const TreasuryPalletId: PalletId = PalletId(*b"py/trsry");
	pub const MaximumReasonLength: u32 = 16384;
	pub const MaxApprovals: u32 = 100;
}

parameter_types! {
	pub TreasuryAccount: AccountId = Treasury::account_id();
}

impl polkadot_sdk::pallet_treasury::Config for Runtime {
	type PalletId = TreasuryPalletId;
	type Currency = Balances;
	type RejectOrigin = EitherOfDiverse<EnsureRoot<AccountId>, Treasurer>;
	type RuntimeEvent = RuntimeEvent;
	type SpendPeriod = SpendPeriod;
	type Burn = Burn;
	type BurnDestination = ();
	type SpendFunds = Bounties;
	type WeightInfo = polkadot_sdk::pallet_treasury::weights::SubstrateWeight<Runtime>;
	type MaxApprovals = MaxApprovals;
	type SpendOrigin = TreasurySpender;
	type AssetKind = ();
	type Beneficiary = Self::AccountId;
	type BeneficiaryLookup = IdentityLookup<Self::Beneficiary>;
	type Paymaster = PayFromAccount<Balances, TreasuryAccount>;
	type BalanceConverter = UnityAssetBalanceConversion;
	type PayoutPeriod = ConstU32<10>;
	type BlockNumberProvider = System;
	#[cfg(feature = "runtime-benchmarks")]
	type BenchmarkHelper = ();
}

parameter_types! {
	pub const BountyCuratorDeposit: Permill = Permill::from_percent(50);
	pub const BountyValueMinimum: Balance = 10 * DOLLARS;
	pub const BountyDepositBase: Balance = 50_000 * DOLLARS;
	pub const CuratorDepositMultiplier: Permill = Permill::from_percent(50);
	pub const CuratorDepositMin: Balance = DOLLARS;
	pub const CuratorDepositMax: Balance = 100 * DOLLARS;
	pub const BountyDepositPayoutDelay: BlockNumber = 8 * DAYS;
	pub const BountyUpdatePeriod: BlockNumber = 90 * DAYS;
}

impl polkadot_sdk::pallet_bounties::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type BountyDepositBase = BountyDepositBase;
	type BountyDepositPayoutDelay = BountyDepositPayoutDelay;
	type BountyUpdatePeriod = BountyUpdatePeriod;
	type CuratorDepositMultiplier = CuratorDepositMultiplier;
	type CuratorDepositMin = CuratorDepositMin;
	type CuratorDepositMax = CuratorDepositMax;
	type BountyValueMinimum = BountyValueMinimum;
	type DataDepositPerByte = DataDepositPerByte;
	type MaximumReasonLength = MaximumReasonLength;
	type WeightInfo = polkadot_sdk::pallet_bounties::weights::SubstrateWeight<Runtime>;
	type ChildBountyManager = ChildBounties;
	type OnSlash = Treasury;
}

parameter_types! {
	pub const ChildBountyValueMinimum: Balance = DOLLARS;
}

impl polkadot_sdk::pallet_child_bounties::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type MaxActiveChildBountyCount = ConstU32<5>;
	type ChildBountyValueMinimum = ChildBountyValueMinimum;
	type WeightInfo = polkadot_sdk::pallet_child_bounties::weights::SubstrateWeight<Runtime>;
}

parameter_types! {
	pub const DepositPerItem: Balance = deposit(1, 0);
	pub const DepositPerByte: Balance = deposit(0, 1);
	pub const DefaultDepositLimit: Balance = deposit(1024, 1024 * 1024);
	pub const MaxValueSize: u32 = 16 * 1024;
	// The lazy deletion runs inside on_initialize.
	pub DeletionWeightLimit: Weight = RuntimeBlockWeights::get()
		.per_class
		.get(DispatchClass::Normal)
		.max_total
		.unwrap_or(RuntimeBlockWeights::get().max_block);
	pub Schedule: polkadot_sdk::pallet_contracts::Schedule<Runtime> = Default::default();
	pub UnsafeUnstableInterface: bool = false;
	pub const CodeHashLockupDepositPercent: Perbill = Perbill::from_percent(0);
	pub const MaxDelegateDependencies: u32 = 32;
}

impl polkadot_sdk::pallet_contracts::Config for Runtime {
	type Time = Timestamp;
	type Randomness = RandomnessCollectiveFlip;
	type Currency = Balances;
	type RuntimeEvent = RuntimeEvent;
	type RuntimeCall = RuntimeCall;
	/// The safest default is to allow no calls at all.
	///
	/// Runtimes should whitelist dispatchables that are allowed to be called from contracts
	/// and make sure they are stable. Dispatchables exposed to contracts are not allowed to
	/// change because that would break already deployed contracts. The `Call` structure itself
	/// is not allowed to change the indices of existing pallets, too.
	type CallFilter = Nothing;
	type DepositPerItem = DepositPerItem;
	type DepositPerByte = DepositPerByte;
	type DefaultDepositLimit = DefaultDepositLimit;
	type CallStack = [polkadot_sdk::pallet_contracts::Frame<Self>; 5];
	type WeightPrice = polkadot_sdk::pallet_transaction_payment::Pallet<Self>;
	type WeightInfo = polkadot_sdk::pallet_contracts::weights::SubstrateWeight<Self>;
	type ChainExtension = CereChainExtension;
	type Schedule = Schedule;
	type AddressGenerator = polkadot_sdk::pallet_contracts::DefaultAddressGenerator;
	type MaxCodeLen = ConstU32<{ 123 * 1024 }>;
	type MaxStorageKeyLen = ConstU32<128>;
	type UnsafeUnstableInterface = ConstBool<false>;
	type MaxDebugBufferLen = ConstU32<{ 2 * 1024 * 1024 }>;
	type CodeHashLockupDepositPercent = CodeHashLockupDepositPercent;
	type MaxTransientStorageSize = ConstU32<{ 1024 * 1024 }>;
	type MaxDelegateDependencies = MaxDelegateDependencies;
	type RuntimeHoldReason = RuntimeHoldReason;
	type UploadOrigin = EnsureSigned<Self::AccountId>;
	type InstantiateOrigin = EnsureSigned<Self::AccountId>;
	type Debug = ();
	type Environment = ();
	type Migrations = ();
	type ApiVersion = ();
	type Xcm = ();
}

#[derive(Default)]
pub struct CereChainExtension;
impl ChainExtension<Runtime> for CereChainExtension {
	fn call<E: Ext>(&mut self, env: Environment<E, InitState>) -> Result<RetVal, DispatchError> {
		let func_id = env.func_id();
		let ext_id = env.ext_id();
		log::debug!("CereChainExtension called with ext_id: {} func_id: {}", ext_id, func_id);
		match func_id {
			1 => {
				use ddc_primitives::contracts::types::ClusterId as ClusterId20;

				let mut env = env.buf_in_buf_out();
				let _cluster_id: ClusterId20 = env.read_as_unbounded(env.in_len())?;
				let payouts_pallet_id = DdcPayouts::pallet_account_id();

				env.write(&payouts_pallet_id.encode(), false, None).map_err(|_| {
					DispatchError::Other(
						"ChainExtension failed to call `get_payouts_origin_id` function",
					)
				})?;

				Ok(RetVal::Converging(0))
			},
			_ => Err(DispatchError::Other("Unsupported function in CereChainExtension")),
		}
	}
}

impl polkadot_sdk::pallet_sudo::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type RuntimeCall = RuntimeCall;
	type WeightInfo = polkadot_sdk::pallet_sudo::weights::SubstrateWeight<Runtime>;
}

parameter_types! {
	pub const ImOnlineUnsignedPriority: TransactionPriority = TransactionPriority::MAX;
	/// We prioritize im-online heartbeats over election solution submission.
	pub const StakingUnsignedPriority: TransactionPriority = TransactionPriority::MAX / 2;
	pub const MaxAuthorities: u32 = 100;
	pub const MaxKeys: u32 = 10_000;
	pub const MaxPeerInHeartbeats: u32 = 10_000;
}

impl<LocalCall> polkadot_sdk::frame_system::offchain::CreateTransaction<LocalCall> for Runtime
where
	RuntimeCall: From<LocalCall>,
{
	type Extension = TxExtension;

	fn create_transaction(call: RuntimeCall, extension: TxExtension) -> UncheckedExtrinsic {
		UncheckedExtrinsic::new_transaction(call, extension)
	}
}

impl<LocalCall> polkadot_sdk::frame_system::offchain::CreateSignedTransaction<LocalCall> for Runtime
where
	RuntimeCall: From<LocalCall>,
{
	fn create_signed_transaction<
		C: polkadot_sdk::frame_system::offchain::AppCrypto<Self::Public, Self::Signature>,
	>(
		call: RuntimeCall,
		public: <Signature as traits::Verify>::Signer,
		account: AccountId,
		nonce: Nonce,
	) -> Option<UncheckedExtrinsic> {
		let tip = 0;
		// take the biggest period possible.
		let period =
			BlockHashCount::get().checked_next_power_of_two().map(|c| c / 2).unwrap_or(2) as u64;
		let current_block = System::block_number()
			.saturated_into::<u64>()
			// The `System::block_number` is initialized with `n+1`,
			// so the actual block number is `n`.
			.saturating_sub(1);
		let era = Era::mortal(period, current_block);
		let tx_ext: TxExtension = (
			polkadot_sdk::frame_system::AuthorizeCall::<Runtime>::new(),
			polkadot_sdk::frame_system::CheckNonZeroSender::<Runtime>::new(),
			polkadot_sdk::frame_system::CheckSpecVersion::<Runtime>::new(),
			polkadot_sdk::frame_system::CheckTxVersion::<Runtime>::new(),
			polkadot_sdk::frame_system::CheckGenesis::<Runtime>::new(),
			polkadot_sdk::frame_system::CheckEra::<Runtime>::from(era),
			polkadot_sdk::frame_system::CheckNonce::<Runtime>::from(nonce),
			polkadot_sdk::frame_system::CheckWeight::<Runtime>::new(),
			polkadot_sdk::pallet_transaction_payment::ChargeTransactionPayment::<Runtime>::from(
				tip,
			),
			polkadot_sdk::frame_metadata_hash_extension::CheckMetadataHash::<Runtime>::new(false),
			polkadot_sdk::frame_system::WeightReclaim::<Runtime>::new(),
		);
		let raw_payload = SignedPayload::new(call, tx_ext)
			.map_err(|e| {
				log::warn!("Unable to create signed payload: {:?}", e);
			})
			.ok()?;
		let signature = raw_payload.using_encoded(|payload| C::sign(payload, public))?;
		let address = Indices::unlookup(account);
		let (call, tx_ext, _) = raw_payload.deconstruct();
		let transaction = UncheckedExtrinsic::new_signed(call, address, signature, tx_ext);
		Some(transaction)
	}
}

impl<LocalCall> polkadot_sdk::frame_system::offchain::CreateBare<LocalCall> for Runtime
where
	RuntimeCall: From<LocalCall>,
{
	fn create_bare(call: RuntimeCall) -> UncheckedExtrinsic {
		UncheckedExtrinsic::new_bare(call)
	}
}

impl polkadot_sdk::frame_system::offchain::SigningTypes for Runtime {
	type Public = <Signature as traits::Verify>::Signer;
	type Signature = Signature;
}

impl<C> polkadot_sdk::frame_system::offchain::CreateTransactionBase<C> for Runtime
where
	RuntimeCall: From<C>,
{
	type Extrinsic = UncheckedExtrinsic;
	type RuntimeCall = RuntimeCall;
}

impl polkadot_sdk::pallet_im_online::Config for Runtime {
	type AuthorityId = ImOnlineId;
	type RuntimeEvent = RuntimeEvent;
	type NextSessionRotation = Babe;
	type ValidatorSet = Historical;
	type ReportUnresponsiveness = Offences;
	type UnsignedPriority = ImOnlineUnsignedPriority;
	type WeightInfo = polkadot_sdk::pallet_im_online::weights::SubstrateWeight<Runtime>;
	type MaxKeys = MaxKeys;
	type MaxPeerInHeartbeats = MaxPeerInHeartbeats;
}

impl polkadot_sdk::pallet_offences::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type IdentificationTuple = polkadot_sdk::pallet_session::historical::IdentificationTuple<Self>;
	type OnOffenceHandler = Staking;
}

impl polkadot_sdk::pallet_authority_discovery::Config for Runtime {
	type MaxAuthorities = MaxAuthorities;
}

parameter_types! {
	pub MaxSetIdSessionEntries: u32 = BondingDuration::get() * SessionsPerEra::get();
}

impl polkadot_sdk::pallet_grandpa::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;

	type KeyOwnerProof = polkadot_sdk::sp_session::MembershipProof;

	type EquivocationReportSystem = polkadot_sdk::pallet_grandpa::EquivocationReportSystem<
		Self,
		Offences,
		Historical,
		ReportLongevity,
	>;

	type WeightInfo = ();
	type MaxAuthorities = MaxAuthorities;
	type MaxSetIdSessionEntries = MaxSetIdSessionEntries;
	type MaxNominators = MaxNominatorRewardedPerValidator;
}

parameter_types! {
	pub const BasicDeposit: Balance = 10 * DOLLARS;       // 258 bytes on-chain
	pub const ByteDeposit: Balance = deposit(0, 1);
	pub const UsernameDeposit: Balance = deposit(0, 32);
	pub const SubAccountDeposit: Balance = 2 * DOLLARS;   // 53 bytes on-chain
	pub const MaxSubAccounts: u32 = 100;
	pub const MaxAdditionalFields: u32 = 100;
	pub const MaxRegistrars: u32 = 20;
}

impl polkadot_sdk::pallet_identity::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type Currency = Balances;
	type BasicDeposit = BasicDeposit;
	type ByteDeposit = ByteDeposit;
	type UsernameDeposit = UsernameDeposit;
	type SubAccountDeposit = SubAccountDeposit;
	type MaxSubAccounts = MaxSubAccounts;
	type IdentityInformation = IdentityInfo<MaxAdditionalFields>;
	type MaxRegistrars = MaxRegistrars;
	type Slashed = Treasury;
	type ForceOrigin = EitherOf<EnsureRoot<Self::AccountId>, GeneralAdmin>;
	#[cfg(feature = "runtime-benchmarks")]
	type BenchmarkHelper = ();
	type RegistrarOrigin = EitherOf<EnsureRoot<Self::AccountId>, GeneralAdmin>;
	type OffchainSignature = Signature;
	type SigningPublicKey = <Signature as Verify>::Signer;
	type UsernameAuthorityOrigin = EitherOf<EnsureRoot<Self::AccountId>, GeneralAdmin>;
	type PendingUsernameExpiration = ConstU32<{ 7 * DAYS }>;
	type UsernameGracePeriod = ConstU32<{ 30 * DAYS }>;
	type MaxSuffixLength = ConstU32<7>;
	type MaxUsernameLength = ConstU32<32>;
	type WeightInfo = polkadot_sdk::pallet_identity::weights::SubstrateWeight<Runtime>;
}

parameter_types! {
	pub const ConfigDepositBase: Balance = 5 * DOLLARS;
	pub const FriendDepositFactor: Balance = 50 * CENTS;
	pub const MaxFriends: u16 = 9;
	pub const RecoveryDeposit: Balance = 5 * DOLLARS;
}

impl polkadot_sdk::pallet_recovery::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type WeightInfo = polkadot_sdk::pallet_recovery::weights::SubstrateWeight<Runtime>;
	type RuntimeCall = RuntimeCall;
	type Currency = Balances;
	type ConfigDepositBase = ConfigDepositBase;
	type FriendDepositFactor = FriendDepositFactor;
	type MaxFriends = MaxFriends;
	type RecoveryDeposit = RecoveryDeposit;
	type BlockNumberProvider = System;
}

parameter_types! {
	pub const MinVestedTransfer: Balance = DOLLARS;
	pub UnvestedFundsAllowedWithdrawReasons: WithdrawReasons =
		WithdrawReasons::except(WithdrawReasons::TRANSFER | WithdrawReasons::RESERVE);
}

impl polkadot_sdk::pallet_vesting::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type Currency = Balances;
	type BlockNumberToBalance = ConvertInto;
	type MinVestedTransfer = MinVestedTransfer;
	type WeightInfo = polkadot_sdk::pallet_vesting::weights::SubstrateWeight<Runtime>;
	type UnvestedFundsAllowedWithdrawReasons = UnvestedFundsAllowedWithdrawReasons;
	type BlockNumberProvider = System;
	// `VestingInfo` encode length is 36bytes. 28 schedules gets encoded as 1009 bytes, which is the
	// highest number of schedules that encodes less than 2^10.
	const MAX_VESTING_SCHEDULES: u32 = 28;
}

parameter_types! {
	pub const ChainId: u8 = 1;
	pub const ProposalLifetime: BlockNumber = 1000;
	pub BridgeAccountId: AccountId = AccountIdConversion::<AccountId>::into_account_truncating(&pallet_chainbridge::MODULE_ID);
}

/// Configure the send data pallet
impl pallet_chainbridge::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type AdminOrigin = polkadot_sdk::frame_system::EnsureRoot<Self::AccountId>;
	type Proposal = RuntimeCall;
	type ChainIdentity = ChainId;
	type ProposalLifetime = ProposalLifetime;
	type BridgeAccountId = BridgeAccountId;
	type WeightInfo = pallet_chainbridge::weights::SubstrateWeight<Runtime>;
}

parameter_types! {
	pub HashId: pallet_chainbridge::ResourceId = pallet_chainbridge::derive_resource_id(1, &blake2_128(b"hash"));
	// Note: Chain ID is 0 indicating this is native to another chain
	pub NativeTokenId: pallet_chainbridge::ResourceId = pallet_chainbridge::derive_resource_id(0, &blake2_128(b"DAV"));

	pub NFTTokenId: pallet_chainbridge::ResourceId = pallet_chainbridge::derive_resource_id(1, &blake2_128(b"NFT"));
}

impl pallet_erc721::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type Identifier = NFTTokenId;
	type WeightInfo = pallet_erc721::weights::SubstrateWeight<Runtime>;
}

impl pallet_erc20::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type BridgeOrigin = pallet_chainbridge::EnsureBridge<Runtime>;
	type Currency = polkadot_sdk::pallet_balances::Pallet<Runtime>;
	type HashId = HashId;
	type NativeTokenId = NativeTokenId;
	type Erc721Id = NFTTokenId;
	type WeightInfo = pallet_erc20::weights::SubstrateWeight<Runtime>;
}

parameter_types! {
	pub const DelegatedStakingPalletId: PalletId = PalletId(*b"py/dlstk");
	pub const SlashRewardFraction: Perbill = Perbill::from_percent(1);
}

impl polkadot_sdk::pallet_delegated_staking::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type PalletId = DelegatedStakingPalletId;
	type Currency = Balances;
	type OnSlash = ResolveTo<TreasuryAccount, Balances>;
	type SlashRewardFraction = SlashRewardFraction;
	type RuntimeHoldReason = RuntimeHoldReason;
	type CoreStaking = Staking;
}

parameter_types! {
	pub const PoolsPalletId: PalletId = PalletId(*b"py/nopls");
	// Allow pools that got slashed up to 90% to remain operational.
	pub const MaxPointsToBalance: u8 = 10;
}

impl polkadot_sdk::pallet_nomination_pools::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type Currency = Balances;
	type RuntimeFreezeReason = RuntimeFreezeReason;
	type RewardCounter = FixedU128;
	type BalanceToU256 = cere_runtime_common::BalanceToU256;
	type U256ToBalance = cere_runtime_common::U256ToBalance;
	type PostUnbondingPoolsWindow = polkadot_sdk::frame_support::traits::ConstU32<4>;
	type MaxMetadataLen = polkadot_sdk::frame_support::traits::ConstU32<256>;
	// we use the same number of allowed unlocking chunks as with staking.
	type MaxUnbonding = <Self as polkadot_sdk::pallet_staking::Config>::MaxUnlockingChunks;
	type BlockNumberProvider = System;
	type Filter = Nothing;
	type PalletId = PoolsPalletId;
	type MaxPointsToBalance = MaxPointsToBalance;
	type WeightInfo = ();
	type AdminOrigin = polkadot_sdk::frame_system::EnsureRoot<Self::AccountId>;
	type StakeAdapter = polkadot_sdk::pallet_nomination_pools::adapter::DelegateStake<
		Self,
		Staking,
		DelegatedStaking,
	>;
}

parameter_types! {
	pub const DdcCustomersPalletId: PalletId = PalletId(*b"accounts"); // DDC maintainer's stake
}

impl pallet_ddc_customers::Config for Runtime {
	type Currency = Balances;
	type PalletId = DdcCustomersPalletId;
	type RuntimeEvent = RuntimeEvent;
	type ClusterProtocol = pallet_ddc_clusters::Pallet<Runtime>;
	type ClusterCreator = pallet_ddc_clusters::Pallet<Runtime>;
	type WeightInfo = pallet_ddc_customers::weights::SubstrateWeight<Runtime>;
	type ContractMigrator = pallet_ddc_customers::Pallet<Runtime>;
}

impl pallet_ddc_clusters::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type NodeRepository = pallet_ddc_nodes::Pallet<Runtime>;
	type StakingVisitor = pallet_ddc_staking::Pallet<Runtime>;
	type StakerCreator = pallet_ddc_staking::Pallet<Runtime>;
	type Currency = Balances;
	type WeightInfo = pallet_ddc_clusters::weights::SubstrateWeight<Runtime>;
	type MinErasureCodingRequiredLimit = ConstU32<4>;
	type MinErasureCodingTotalLimit = ConstU32<6>;
	type MinReplicationTotalLimit = ConstU32<3>;
	type BondController = pallet_ddc_staking::Pallet<Runtime>;
	type GovQuery = pallet_ddc_clusters_gov::Pallet<Runtime>;
	type MinManagerFreeBalance = MinManagerFreeBalance;
	type ReserveNominationTtl = ReserveNominationTtl;
}

parameter_types! {
	pub const MinManagerFreeBalance: Balance = pallet_ddc_payouts::APPROX_GAS_FEE;
	pub const ReserveNominationTtl: BlockNumber = 7 * DAYS;
}

impl pallet_ddc_nodes::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type StakingVisitor = pallet_ddc_staking::Pallet<Runtime>;
	type OnNodeDeleted = pallet_ddc_staking::Pallet<Runtime>;
	type WeightInfo = pallet_ddc_nodes::weights::SubstrateWeight<Runtime>;
}

parameter_types! {
	pub const PayoutsPalletId: PalletId = PalletId(*b"payouts_");
}

pub struct TreasuryWrapper;
impl<T: polkadot_sdk::frame_system::Config> PalletVisitor<T> for TreasuryWrapper {
	fn get_account_id() -> T::AccountId {
		TreasuryPalletId::get().into_account_truncating()
	}
}

parameter_types! {
	/// Wasmtime tunables for the dac.wasm executor used by ddc-payouts and
	/// ddc-verification OCWs. Each field is runtime-upgrade tunable; see
	/// `ddc_dac_host::DacExecConfig` for field semantics.
	///
	/// Comfortable headroom over wasmtime defaults without committing
	/// huge resources on small validator hosts:
	///   * 5-min per-invoke deadline — only fires on genuine runaway
	///     loops; healthy single-invoke ops complete in milliseconds.
	///   * 2 GiB linear-memory hard cap — dac.wasm declares no memory
	///     maximum, so this limiter is its only ceiling; covers decode and
	///     verify of the largest input the runtime can pass (32 MiB).
	///   * 4 GiB virtual reservation — wasmtime-typical, no physical
	///     RAM until pages are touched. Stays safe on 8 GiB hosts.
	///   * 4 MiB wasm stack — bounds runaway recursion without
	///     affecting normal depths.
	/// Diagnostics fully ON — on a dac.wasm trap, the host writes a
	/// WasmCoreDump to /data/dac-coredumps/ for post-mortem analysis
	/// via `wasmtime explore`, DWARF debug info is preserved through
	/// Cranelift, and trap backtraces include source-level detail.
	/// Can be flipped off via runtime upgrade once the system stabilises.
	pub DacExecConfigConst: ddc_dac_host::DacExecConfig = ddc_dac_host::DacExecConfig {
		invoke_deadline_ms: 600_000,
		epoch_tick_ms: 250,
		fuel_per_invoke: None,
		max_wasm_stack_bytes: 4 * 1024 * 1024,
		max_memory_bytes: 2 * 1024 * 1024 * 1024,
		memory_guard_size: 2 * 1024 * 1024,
		memory_reservation: 4 * 1024 * 1024 * 1024,
		memory_init_cow: true,
		cranelift_opt_level: ddc_dac_host::CraneliftOptLevel::Speed,
		parallel_compilation: true,
		coredump_on_trap: true,
		wasm_backtrace: true,
		wasm_backtrace_details: true,
		debug_info: true,
	};
}

/// The keys settlement accepts an inspection receipt or an assignment table
/// from: the current validator set and those ddc-verification retains.
pub struct DdcPermittedInspectors;

impl pallet_ddc_payouts::PermittedInspectors for DdcPermittedInspectors {
	fn permitted_inspector_keys() -> Vec<Vec<u8>> {
		DdcVerification::permitted_inspector_keys()
	}

	// The very value ddc-verification builds every assignment table with:
	// settlement refuses a table below it, so a second constant that drifted
	// from it would refuse every honest era.
	fn min_inspection_redundancy_factor() -> u8 {
		<Runtime as pallet_ddc_verification::Config>::MinInspRedundancyFactor::get()
	}
}

impl pallet_ddc_payouts::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	// USD-denominated pricing (ADR-001). Cluster protocol params are quoted in
	// atto-USD; the rate below converts each emitted amount into CERE.
	type PriceOracle = CereUsdRate;
	type GovernanceOrigin = EnsureRoot<AccountId>;
	type EpochLength = RateEpochLength;
	type HistoryDepth = RateHistoryDepth;
	type TimeProvider = Timestamp;
	type MaxRateAge = MaxRateAge;
	// Bounds one force_clear_payout_fingerprints call; more are cleared by calling again.
	type MaxFingerprintsPerClear = ConstU32<16>;
	type WeightInfo = pallet_ddc_payouts::weights::SubstrateWeight<Runtime>;
	type PalletId = PayoutsPalletId;
	type Currency = Balances;
	type CustomerBalanceSource = pallet_ddc_payouts::CustomerBalanceContract<Runtime>;
	type BucketManager = DdcCustomers;
	type ClusterProtocol = DdcClusters;
	type TreasuryVisitor = TreasuryWrapper;
	type NominatorsAndValidatorsList =
		polkadot_sdk::pallet_staking::UseNominatorsAndValidatorsMap<Self>;
	type VoteScoreToU64 = IdentityConvert;
	type InspectorAuthority = DdcVerification;
	type NodeManager = DdcNodes;
	type AccountIdConverter = AccountId32;
	type Hasher = BlakeTwo256;
	type ClusterValidator = DdcClusters;
	type ClusterManager = DdcClusters;
	type OffchainIdentifierId = ddc_primitives::crypto::OffchainIdentifierId;
	type UnsignedPriority = ConstU64<500_000_000>;
	type DacExecConfig = DacExecConfigConst;
	type PermittedInspectors = DdcPermittedInspectors;
	type FeeHandler = FeeHandler;
	type ForcePayoutOrigin = EnsureRootOrDacAuthorityForForcePayout;

	#[cfg(feature = "runtime-benchmarks")]
	type ClusterCreator = DdcClusters;
	#[cfg(feature = "runtime-benchmarks")]
	type WPublic = <Signature as Verify>::Signer;
	#[cfg(feature = "runtime-benchmarks")]
	type WSignature = Signature;

	const MAX_PAYOUT_BATCH_SIZE: u16 = 100;
	const MAX_PAYOUT_BATCH_COUNT: u16 = 1000;
	const OCW_INTERVAL: u16 = 1; // every block
	const OCW_LOCK_TTL_MILLIS: u64 = 2 * 60 * 60 * 1_000; // 2h
	const OCW_CLUSTER_QUARANTINE_MILLIS: u64 = 60 * 60 * 1_000; // 1h

	// A cluster is quarantined when at least OCW_CLUSTER_UNREACHABLE_MIN_WALKS lookups found none
	// of its collectors AND at least OCW_CLUSTER_UNREACHABLE_TOLERANCE_MILLIS has passed since the
	// first of them. One lookup runs per OCW pass (about OCW_INTERVAL x 6s), so at interval 1 the
	// 3 walks take about 12s and the 180s tolerance decides.
	const OCW_CLUSTER_UNREACHABLE_MIN_WALKS: u32 = 3;
	const OCW_CLUSTER_UNREACHABLE_TOLERANCE_MILLIS: u64 = 3 * 60 * 1_000; // 180s
	const OCW_CLUSTER_UNREACHABLE_QUARANTINE_MILLIS: u64 = 10 * 60 * 1_000; // 10m
	const OCW_CLUSTER_PAYOUT_BUDGET_MILLIS: u64 = 30_000; // 30s
	const OCW_MAX_JOB_AGE_MILLIS: u64 = 5 * 60 * 1_000; // 5m
	const EHD_COLLECTOR_DISCOVERY_TIMEOUT_MILLIS: u64 = 5_000; // 5s
}

parameter_types! {
	pub const ClusterBondingAmount: Balance = 100 * GRAND;
	pub const ClusterUnboningDelay: BlockNumber = 28 * DAYS;
}

impl pallet_ddc_staking::Config for Runtime {
	type Currency = Balances;
	type RuntimeEvent = RuntimeEvent;
	type WeightInfo = pallet_ddc_staking::weights::SubstrateWeight<Runtime>;
	type ClusterProtocol = pallet_ddc_clusters::Pallet<Runtime>;
	type ClusterCreator = pallet_ddc_clusters::Pallet<Runtime>;
	type ClusterManager = pallet_ddc_clusters::Pallet<Runtime>;
	type NodeManager = pallet_ddc_nodes::Pallet<Runtime>;
	type ClusterBondingAmount = ClusterBondingAmount;
	type ClusterUnboningDelay = ClusterUnboningDelay;
}

parameter_types! {
	pub const TechnicalMotionDuration: BlockNumber = 5 * DAYS;
	pub const TechnicalMaxProposals: u32 = 100;
	pub const TechnicalMaxMembers: u32 = 100;
}

type TechCommCollective = polkadot_sdk::pallet_collective::Instance3;
impl polkadot_sdk::pallet_collective::Config<TechCommCollective> for Runtime {
	type RuntimeOrigin = RuntimeOrigin;
	type Proposal = RuntimeCall;
	type RuntimeEvent = RuntimeEvent;
	type MotionDuration = TechnicalMotionDuration;
	type MaxProposals = TechnicalMaxProposals;
	type MaxMembers = TechnicalMaxMembers;
	type SetMembersOrigin = EnsureRoot<AccountId>;
	type DefaultVote = polkadot_sdk::pallet_collective::PrimeDefaultVote;
	type WeightInfo = polkadot_sdk::pallet_collective::weights::SubstrateWeight<Runtime>;
	type MaxProposalWeight = MaxCollectivesProposalWeight;
	type DisapproveOrigin = EnsureRoot<Self::AccountId>;
	type KillOrigin = EnsureRoot<Self::AccountId>;
	type Consideration = ();
}

parameter_types! {
	pub const ClustersGovPalletId: PalletId = PalletId(*b"clustgov");
	pub const ClusterProposalDuration: BlockNumber = 7 * DAYS;
	pub const MinValidatedNodesCount: u16 = 3;
	pub ClusterProtocolActivatorTrackOrigin: RuntimeOrigin = pallet_origins::Origin::ClusterProtocolActivator.into();
	pub ClusterProtocolUpdaterTrackOrigin: RuntimeOrigin = pallet_origins::Origin::ClusterProtocolUpdater.into();
	pub const ReferendumEnactmentDuration: BlockNumber = 1;
}

impl pallet_ddc_clusters_gov::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type PalletId = ClustersGovPalletId;
	type Currency = Balances;
	type WeightInfo = pallet_ddc_clusters_gov::weights::SubstrateWeight<Runtime>;
	type OpenGovActivatorTrackOrigin = DdcOriginAsNative<ClusterProtocolActivatorTrackOrigin, Self>;
	type OpenGovActivatorOrigin = EitherOf<EnsureRoot<Self::AccountId>, ClusterProtocolActivator>;
	type OpenGovUpdaterTrackOrigin = DdcOriginAsNative<ClusterProtocolUpdaterTrackOrigin, Self>;
	type OpenGovUpdaterOrigin = EitherOf<EnsureRoot<Self::AccountId>, ClusterProtocolUpdater>;
	type ClusterProposalCall = RuntimeCall;
	type ClusterProposalDuration = ClusterProposalDuration;
	type ClusterManager = pallet_ddc_clusters::Pallet<Runtime>;
	type ClusterCreator = pallet_ddc_clusters::Pallet<Runtime>;
	type ClusterProtocol = pallet_ddc_clusters::Pallet<Runtime>;
	type NodeManager = pallet_ddc_nodes::Pallet<Runtime>;
	type SeatsConsensus = pallet_ddc_clusters_gov::Unanimous;
	type DefaultVote = pallet_ddc_clusters_gov::NayAsDefaultVote;
	type MinValidatedNodesCount = MinValidatedNodesCount;
	type ReferendumEnactmentDuration = ReferendumEnactmentDuration;
	#[cfg(feature = "runtime-benchmarks")]
	type StakerCreator = pallet_ddc_staking::Pallet<Runtime>;
}

pub struct ClustersGovWrapper;
impl<T: polkadot_sdk::frame_system::Config> PalletVisitor<T> for ClustersGovWrapper {
	fn get_account_id() -> T::AccountId {
		ClustersGovPalletId::get().into_account_truncating()
	}
}

pub struct DdcOriginAsNative<DdcOrigin, RuntimeOrigin>(PhantomData<(DdcOrigin, RuntimeOrigin)>);
impl<DdcOrigin: Get<T::RuntimeOrigin>, T: polkadot_sdk::frame_system::Config> GetDdcOrigin<T>
	for DdcOriginAsNative<DdcOrigin, T>
{
	fn get() -> T::RuntimeOrigin {
		DdcOrigin::get()
	}
}

/// Root, or the DDC verification `DacAuthority` acting as Root.
pub struct EnsureRootOrDacAuthorityForForcePayout;

impl polkadot_sdk::frame_support::traits::EnsureOrigin<RuntimeOrigin>
	for EnsureRootOrDacAuthorityForForcePayout
{
	type Success = pallet_ddc_payouts::ForcePayoutOriginResult<AccountId>;

	fn try_origin(origin: RuntimeOrigin) -> Result<Self::Success, RuntimeOrigin> {
		pallet_ddc_verification::EnsureRootOrDacAuthority::<Runtime>::try_origin(origin)
			.map(|()| pallet_ddc_payouts::ForcePayoutOriginResult::Root)
	}

	#[cfg(feature = "runtime-benchmarks")]
	fn try_successful_origin() -> Result<RuntimeOrigin, ()> {
		Ok(RuntimeOrigin::root())
	}
}

/// The ddcVerification keys of the session's validators: active, queued and next.
pub struct DdcVerificationSessionKeys;

impl pallet_ddc_verification::SessionInspectorKeys<AccountId> for DdcVerificationSessionKeys {
	fn session_inspector_keys() -> Vec<AccountId> {
		let to_account = |key: &ddc_primitives::sr25519::AuthorityId| {
			AccountId::from(Into::<polkadot_sdk::sp_core::sr25519::Public>::into(key.clone()).0)
		};
		use polkadot_sdk::sp_std::collections::btree_set::BTreeSet;
		let mut validators: BTreeSet<AccountId> =
			polkadot_sdk::pallet_session::Validators::<Runtime>::get().into_iter().collect();
		let mut keys = BTreeSet::new();
		for (validator, session_keys) in polkadot_sdk::pallet_session::QueuedKeys::<Runtime>::get()
		{
			keys.insert(to_account(&session_keys.ddc_verification));
			validators.insert(validator);
		}
		for validator in validators {
			if let Some(next) = polkadot_sdk::pallet_session::NextKeys::<Runtime>::get(&validator) {
				keys.insert(to_account(&next.ddc_verification));
			}
		}
		keys.into_iter().collect()
	}

	#[cfg(feature = "runtime-benchmarks")]
	fn add_session_inspector_key(key: AccountId) {
		use polkadot_sdk::sp_runtime::traits::TrailingZeroInput;
		let mut session_keys = SessionKeys::decode(&mut TrailingZeroInput::zeroes())
			.expect("all-zero session keys decode");
		session_keys.ddc_verification =
			polkadot_sdk::sp_core::sr25519::Public::from_raw(key.clone().into()).into();
		polkadot_sdk::pallet_session::QueuedKeys::<Runtime>::mutate(|queued| {
			queued.push((key, session_keys))
		});
	}
}

parameter_types! {
	pub const VerificationPalletId: PalletId = PalletId(*b"verifypa");
	pub DdcDacParams: pallet_ddc_verification::DacParams = pallet_ddc_verification::DacParams {
		irf: pallet_ddc_verification::Redundancy::Percent { percent: Percent::from_percent(10), min: 3 },
		backups: pallet_ddc_verification::Redundancy::Percent { percent: Percent::from_percent(10), min: 3 },
		tca_inspection_step: 0,
		target_share_permille: 900,
		max_era_paths: 20_000,
		light_fraction_permille: 100,
		give_up_distance: 24, // 24h at 1h eras
		backup_block_delay: 900, // 1.5 h at 6 s blocks
		prefetch_window_paths: 4,
		payout_quorum: pallet_ddc_verification::Redundancy::Percent { percent: Percent::from_percent(67), min: 0 },
	};
	pub const MaxWhitelistedInspectors: u32 = 256;
	// The validator sets retained for checking inspection receipts and
	// assignment tables: the bonding window, 18 sessions of 4 hours, 72 hours.
	pub ValidatorSetWindow: u32 = BondingDuration::get() * SessionsPerEra::get();
}

impl pallet_ddc_verification::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type PalletId = VerificationPalletId;
	type WeightInfo = pallet_ddc_verification::weights::SubstrateWeight<Runtime>;
	type ClusterProtocol = DdcClusters;
	type ClusterManager = DdcClusters;
	type ClusterValidator = DdcClusters;
	type NodeManager = DdcNodes;
	type AuthorityId = ddc_primitives::sr25519::AuthorityId;
	type OffchainIdentifierId = ddc_primitives::crypto::OffchainIdentifierId;
	type Hasher = BlakeTwo256;
	type ValidatorStaking = polkadot_sdk::pallet_staking::Pallet<Runtime>;
	type Currency = Balances;
	type CustomerVisitor = DdcCustomers;
	type BucketManager = DdcCustomers;

	type MinInspRedundancyFactor = ConstU8<3>;
	type DefaultDacParams = DdcDacParams;
	type MaxWhitelistedInspectors = MaxWhitelistedInspectors;
	type SessionKeys = DdcVerificationSessionKeys;
	type MaxSessionValidators = MaxActiveValidators;
	type ValidatorSetWindow = ValidatorSetWindow;
	type DacExecConfig = DacExecConfigConst;
	type TimeProvider = Timestamp;

	const OCW_INTERVAL: u16 = 1; // every block
	const OCW_LOCK_TTL_MILLIS: u64 = 2 * 60 * 60 * 1_000; // 2h
	const OCW_CLUSTER_QUARANTINE_MILLIS: u64 = 60 * 60 * 1_000; // 1h

	// A cluster is quarantined when at least OCW_CLUSTER_UNREACHABLE_MIN_WALKS lookups found none
	// of its collectors AND at least OCW_CLUSTER_UNREACHABLE_TOLERANCE_MILLIS has passed since the
	// first of them. One lookup runs per OCW pass (about OCW_INTERVAL x 6s), so at interval 1 the
	// 3 walks take about 12s and the 180s tolerance decides.
	const OCW_CLUSTER_UNREACHABLE_MIN_WALKS: u32 = 3;
	const OCW_CLUSTER_UNREACHABLE_TOLERANCE_MILLIS: u64 = 3 * 60 * 1_000; // 180s
	const OCW_CLUSTER_UNREACHABLE_QUARANTINE_MILLIS: u64 = 10 * 60 * 1_000; // 10m
	const OCW_MAX_JOB_AGE_MILLIS: u64 = 5 * 60 * 1_000; // 5m
	const EHD_COLLECTOR_DISCOVERY_TIMEOUT_MILLIS: u64 = 5_000; // 5s
}

parameter_types! {
	pub MbmServiceWeight: Weight = Perbill::from_percent(80) * RuntimeBlockWeights::get().max_block;
}

impl polkadot_sdk::pallet_migrations::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	#[cfg(not(feature = "runtime-benchmarks"))]
	type Migrations = ();
	// type Migrations = pallet_ddc_customers::migrations::v5_mbm::LazyMigrationV4ToV5<Runtime>; // enable after migrating Cluster Gov Params
	// Benchmarks need mocked migrations to guarantee that they succeed.
	#[cfg(feature = "runtime-benchmarks")]
	type Migrations = polkadot_sdk::pallet_migrations::mock_helpers::MockedMigrations;
	type CursorMaxLen = ConstU32<65_536>;
	type IdentifierMaxLen = ConstU32<256>;
	type MigrationStatusHandler = ();
	type FailedMigrationHandler =
		polkadot_sdk::frame_support::migrations::FreezeChainOnFailedMigration;
	type MaxServiceWeight = MbmServiceWeight;
	type WeightInfo = polkadot_sdk::pallet_migrations::weights::SubstrateWeight<Runtime>;
}

parameter_types! {
	pub const FeeHandlerPalletId: PalletId = PalletId(*b"feehandl");
}

impl pallet_fee_handler::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type Currency = Balances;
	type GovernanceOrigin = EnsureRoot<AccountId>;
	type PalletId = FeeHandlerPalletId;
	type TreasuryPalletId = TreasuryPalletId;
	type WeightInfo = pallet_fee_handler::weights::SubstrateWeight<Runtime>;
}

impl pallet_pool_withdrawal_fix::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type Currency = Balances;
	type DelegationPalletConnector = DelegatedStaking;
	type GovernanceOrigin = EnsureRoot<AccountId>;
	type WeightInfo = ();
}

parameter_types! {
	pub const PriceOraclePalletId: PalletId = PalletId(*b"cereorcl");
	pub PriceOracleRootOperator: AccountId = PriceOraclePalletId::get().into_account_truncating();
}

/// Membership instance holding the price-oracle operator set. Governance adds
/// and removes feeders here; ADR-001 §2 makes that the path to decentralising
/// the feed without a runtime upgrade.
///
/// Instance markers are scoped to a single pallet, so any of them would be
/// technically safe. `Instance4` is picked so the markers used in this runtime
/// stay unique as a set — `Instance1` is `VoterList` (bags-list) and
/// `Instance3` is `TechComm` (collective) — and a reader does not have to know
/// the scoping rule to see that nothing is shared.
pub type PriceOracleMembershipInstance = polkadot_sdk::pallet_membership::Instance4;

impl polkadot_sdk::pallet_membership::Config<PriceOracleMembershipInstance> for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type AddOrigin = EnsureRoot<AccountId>;
	type RemoveOrigin = EnsureRoot<AccountId>;
	type SwapOrigin = EnsureRoot<AccountId>;
	type ResetOrigin = EnsureRoot<AccountId>;
	type PrimeOrigin = EnsureRoot<AccountId>;
	// orml-oracle implements ChangeMembers but not InitializeMembers, so only
	// the change hook is wired. That is the one that matters: it prunes a
	// removed operator's submitted value. Authorisation itself reads the
	// membership set live through `Members`, and no members are seeded at
	// genesis (ADR-001 §2 puts the set under governance).
	type MembershipInitialized = ();
	type MembershipChanged = PriceOracle;
	type MaxMembers = ConstU32<16>;
	type WeightInfo = polkadot_sdk::pallet_membership::weights::SubstrateWeight<Runtime>;
}

/// Key space of the price oracle. A typed key rather than a bare integer so a
/// second pair can be added later without reinterpreting existing storage.
#[derive(
	Clone,
	Copy,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Debug,
	codec::Encode,
	codec::Decode,
	codec::DecodeWithMemTracking,
	codec::MaxEncodedLen,
	scale_info::TypeInfo,
)]
pub enum PriceKey {
	/// USD per CERE, scaled by 10^18 (atto-USD per CERE).
	CereUsd,
}

impl orml_oracle::Config for Runtime {
	type OnNewData = ();
	// Median over unexpired operator submissions. Below MinimumCount fresh
	// values the previous median is kept rather than stalling.
	//
	// MinimumCount is 1 while the feeder set is being stood up, against
	// ADR-001's 2-of-3. At 2 a lone operator submits successfully and still
	// produces no median at all -- `combine_data` returns the previous value,
	// `Values` is never written, and the oracle reads empty forever. Setting 1
	// now means oracle-operator works the day it starts rather than needing a
	// second runtime upgrade. Raise to 2 once three feeders are live; that is a
	// runtime change, so it wants doing before the oracle is load-bearing.
	//
	// Inert while rates are set by governance through `force_set_rate`, which
	// does not consult the oracle at all. ExpiresIn stays 3h; it only bites once
	// a feeder actually runs.
	type CombineData =
		orml_oracle::DefaultCombineData<Runtime, ConstU32<1>, ConstU64<10_800_000>, ()>;
	type Time = Timestamp;
	type OracleKey = PriceKey;
	type OracleValue = u128;
	type RootOperatorAccountId = PriceOracleRootOperator;
	type Members = PriceOracleMembership;
	// Provisional, not benchmarked — see the module header. Upstream's default
	// impl is non-zero but was benchmarked on 2021 Acala hardware.
	type WeightInfo = weights::orml_oracle::WeightInfo<Runtime>;
	// Three operators plus the root operator, with headroom.
	type MaxHasDispatchedSize = ConstU32<8>;
	// One key, so one pair per submission.
	type MaxFeedValues = ConstU32<1>;
	#[cfg(feature = "runtime-benchmarks")]
	type BenchmarkHelper = ();
}

parameter_types! {
	/// How often the payouts pallet samples the oracle median into its ring.
	/// Ten minutes: short enough that an era is priced close to the rate that
	/// held while it ran, long enough that the ring spans days rather than hours.
	pub const RateEpochLength: BlockNumber = 10 * MINUTES;
	/// 4320 entries at ten minutes apart is 30 days of history. ADR-001 requires
	/// `HistoryDepth x EpochLength` to exceed the worst-case payout lag, so that
	/// an era retried long after the fact can still find the rate that applied
	/// when it ran instead of halting.
	///
	/// Inert while rates are being forced by governance -- a forced rate is
	/// appended about once a year, so even a 288-ring would hold centuries. It
	/// earns its place the moment a feeder starts filling the ring every ten
	/// minutes: at 288 the ring wraps every 48 hours, so retrying an era from
	/// last week finds no entry effective at or before it and halts regardless
	/// of how generous `MaxRateAge` is. 4320 costs roughly 100 KB.
	pub const RateHistoryDepth: u32 = 4320;
	/// One year.
	///
	/// The bound exists so a stalled feed halts payouts instead of billing
	/// against a rate nobody is still vouching for. While the rate is set by
	/// governance through `force_set_rate` there is no staleness to detect -- a
	/// manual set is a deliberate act -- and a three-hour bound would halt every
	/// era three hours afterwards.
	///
	/// This is the wrong value once a feeder is live: at a year, a feed that
	/// died in January still prices eras in December. Shorten it to hours in the
	/// same change that raises MinimumCount to 2.
	pub const MaxRateAge: u64 = 31_536_000_000;
}

/// Exposes the oracle's combined CERE/USD median to the payouts pallet.
///
/// The pallet deliberately does not depend on orml: it declares its own
/// `PriceProvider` boundary and this adapter is the only place the two meet.
/// Read here is the aggregate the oracle already combined -- median of unexpired
/// operator submissions -- not a raw feed.
pub struct CereUsdRate;
impl pallet_ddc_payouts::PriceProvider for CereUsdRate {
	fn current_rate() -> Option<(u128, u64)> {
		// The observation time travels with the rate. orml writes its combined
		// value only on a feed and never expires it, so once the feeders fall
		// silent this keeps returning the last median -- and the payouts pallet
		// needs the timestamp to tell a frozen answer from a fresh one.
		PriceOracle::get(&PriceKey::CereUsd)
			.map(|timestamped| (timestamped.value, timestamped.timestamp))
	}
}

#[polkadot_sdk::frame_support::runtime]
mod runtime {
	#[runtime::runtime]
	#[runtime::derive(
		RuntimeCall,
		RuntimeEvent,
		RuntimeError,
		RuntimeOrigin,
		RuntimeFreezeReason,
		RuntimeHoldReason,
		RuntimeSlashReason,
		RuntimeLockId,
		RuntimeTask
	)]
	pub struct Runtime;

	#[runtime::pallet_index(0)]
	pub type System = polkadot_sdk::frame_system::Pallet<Runtime>;

	#[runtime::pallet_index(1)]
	pub type Utility = polkadot_sdk::pallet_utility::Pallet<Runtime>;

	#[runtime::pallet_index(2)]
	pub type Babe = polkadot_sdk::pallet_babe::Pallet<Runtime>;

	#[runtime::pallet_index(3)]
	pub type Timestamp = polkadot_sdk::pallet_timestamp::Pallet<Runtime>;

	// Authorship must be before session in order to note author in the correct session and era
	// for im-online and staking.
	#[runtime::pallet_index(4)]
	pub type Authorship = polkadot_sdk::pallet_authorship::Pallet<Runtime>;

	#[runtime::pallet_index(5)]
	pub type Indices = polkadot_sdk::pallet_indices::Pallet<Runtime>;

	#[runtime::pallet_index(6)]
	pub type Balances = polkadot_sdk::pallet_balances::Pallet<Runtime>;

	#[runtime::pallet_index(7)]
	pub type TransactionPayment = polkadot_sdk::pallet_transaction_payment::Pallet<Runtime>;

	#[runtime::pallet_index(8)]
	pub type ElectionProviderMultiPhase =
		polkadot_sdk::pallet_election_provider_multi_phase::Pallet<Runtime>;

	#[runtime::pallet_index(9)]
	pub type Staking = polkadot_sdk::pallet_staking::Pallet<Runtime>;

	#[runtime::pallet_index(10)]
	pub type Session = polkadot_sdk::pallet_session::Pallet<Runtime>;

	#[runtime::pallet_index(11)]
	pub type Grandpa = polkadot_sdk::pallet_grandpa::Pallet<Runtime>;

	#[runtime::pallet_index(12)]
	pub type Treasury = polkadot_sdk::pallet_treasury::Pallet<Runtime>;

	#[runtime::pallet_index(13)]
	pub type Contracts = polkadot_sdk::pallet_contracts::Pallet<Runtime>;

	#[runtime::pallet_index(14)]
	pub type Sudo = polkadot_sdk::pallet_sudo::Pallet<Runtime>;

	#[runtime::pallet_index(15)]
	pub type ImOnline = polkadot_sdk::pallet_im_online::Pallet<Runtime>;

	#[runtime::pallet_index(16)]
	pub type AuthorityDiscovery = polkadot_sdk::pallet_authority_discovery::Pallet<Runtime>;

	#[runtime::pallet_index(17)]
	pub type Offences = polkadot_sdk::pallet_offences::Pallet<Runtime>;

	#[runtime::pallet_index(18)]
	pub type Historical = pallet_session_historical::Pallet<Runtime>;

	#[runtime::pallet_index(19)]
	pub type RandomnessCollectiveFlip =
		polkadot_sdk::pallet_insecure_randomness_collective_flip::Pallet<Runtime>;

	#[runtime::pallet_index(20)]
	pub type Identity = polkadot_sdk::pallet_identity::Pallet<Runtime>;

	#[runtime::pallet_index(21)]
	pub type Recovery = polkadot_sdk::pallet_recovery::Pallet<Runtime>;

	#[runtime::pallet_index(22)]
	pub type Vesting = polkadot_sdk::pallet_vesting::Pallet<Runtime>;

	#[runtime::pallet_index(23)]
	pub type Preimage = polkadot_sdk::pallet_preimage::Pallet<Runtime>;

	#[runtime::pallet_index(24)]
	pub type Scheduler = polkadot_sdk::pallet_scheduler::Pallet<Runtime>;

	#[runtime::pallet_index(25)]
	pub type Proxy = polkadot_sdk::pallet_proxy::Pallet<Runtime>;

	#[runtime::pallet_index(26)]
	pub type Multisig = polkadot_sdk::pallet_multisig::Pallet<Runtime>;

	#[runtime::pallet_index(27)]
	pub type Bounties = polkadot_sdk::pallet_bounties::Pallet<Runtime>;

	#[runtime::pallet_index(28)]
	pub type VoterList = polkadot_sdk::pallet_bags_list::Pallet<Runtime, Instance1>;

	#[runtime::pallet_index(29)]
	pub type ChildBounties = polkadot_sdk::pallet_child_bounties::Pallet<Runtime>;

	#[runtime::pallet_index(30)]
	pub type NominationPools = polkadot_sdk::pallet_nomination_pools::Pallet<Runtime>;

	#[runtime::pallet_index(31)]
	pub type FastUnstake = polkadot_sdk::pallet_fast_unstake::Pallet<Runtime>;

	#[runtime::pallet_index(32)]
	pub type ChainBridge = pallet_chainbridge::Pallet<Runtime>;

	#[runtime::pallet_index(33)]
	pub type Erc721 = pallet_erc721::Pallet<Runtime>;

	#[runtime::pallet_index(34)]
	pub type Erc20 = pallet_erc20::Pallet<Runtime>;

	#[runtime::pallet_index(35)]
	pub type DdcStaking = pallet_ddc_staking::Pallet<Runtime>;

	#[runtime::pallet_index(36)]
	pub type DdcCustomers = pallet_ddc_customers::Pallet<Runtime>;

	#[runtime::pallet_index(37)]
	pub type DdcNodes = pallet_ddc_nodes::Pallet<Runtime>;

	#[runtime::pallet_index(38)]
	pub type DdcClusters = pallet_ddc_clusters::Pallet<Runtime>;

	#[runtime::pallet_index(39)]
	pub type DdcPayouts = pallet_ddc_payouts::Pallet<Runtime>;

	#[runtime::pallet_index(40)]
	pub type DdcVerification = pallet_ddc_verification::Pallet<Runtime>;

	// Start OpenGov.
	#[runtime::pallet_index(41)]
	pub type ConvictionVoting = polkadot_sdk::pallet_conviction_voting::Pallet<Runtime>;

	#[runtime::pallet_index(42)]
	pub type Referenda = polkadot_sdk::pallet_referenda::Pallet<Runtime>;

	#[runtime::pallet_index(43)]
	pub type Origins = pallet_origins::Pallet<Runtime>;

	#[runtime::pallet_index(44)]
	pub type Whitelist = polkadot_sdk::pallet_whitelist::Pallet<Runtime>;

	// End OpenGov.
	#[runtime::pallet_index(45)]
	pub type TechComm = polkadot_sdk::pallet_collective::Pallet<Runtime, Instance3>;

	#[runtime::pallet_index(46)]
	pub type DdcClustersGov = pallet_ddc_clusters_gov::Pallet<Runtime>;

	#[runtime::pallet_index(47)]
	pub type Ismp = pallet_ismp::Pallet<Runtime>;

	#[runtime::pallet_index(48)]
	pub type IsmpGrandpa = ismp_grandpa::Pallet<Runtime>;

	#[runtime::pallet_index(50)]
	pub type TokenGateway = pallet_hyper_fungible_token::Pallet<Runtime>;

	// Migrations pallet
	#[runtime::pallet_index(51)]
	pub type MultiBlockMigrations = pallet_migrations;

	#[runtime::pallet_index(52)]
	pub type FeeHandler = pallet_fee_handler::Pallet<Runtime>;

	#[runtime::pallet_index(53)]
	pub type DelegatedStaking = pallet_delegated_staking;

	#[runtime::pallet_index(54)]
	pub type PoolWithdrawalFix = pallet_pool_withdrawal_fix::Pallet<Runtime>;

	#[runtime::pallet_index(55)]
	pub type PriceOracle = orml_oracle::Pallet<Runtime>;

	#[runtime::pallet_index(56)]
	pub type PriceOracleMembership = polkadot_sdk::pallet_membership::Pallet<Runtime, Instance4>;
}

/// The address format for describing accounts.
pub type Address = polkadot_sdk::sp_runtime::MultiAddress<AccountId, AccountIndex>;
/// Block header type as expected by this runtime.
pub type Header = generic::Header<BlockNumber, BlakeTwo256>;
/// Block type as expected by this runtime.
pub type Block = generic::Block<Header, UncheckedExtrinsic>;
/// A Block signed with a Justification
pub type SignedBlock = generic::SignedBlock<Block>;
/// BlockId type as expected by this runtime.
pub type BlockId = generic::BlockId<Block>;
/// The SignedExtension to the basic transaction logic.
///
/// When you change this, you **MUST** modify [`sign`] in `bin/node/testing/src/keyring.rs`!
///
/// [`sign`]: <../../testing/src/keyring.rs.html>
pub type TxExtension = (
	polkadot_sdk::frame_system::AuthorizeCall<Runtime>,
	polkadot_sdk::frame_system::CheckNonZeroSender<Runtime>,
	polkadot_sdk::frame_system::CheckSpecVersion<Runtime>,
	polkadot_sdk::frame_system::CheckTxVersion<Runtime>,
	polkadot_sdk::frame_system::CheckGenesis<Runtime>,
	polkadot_sdk::frame_system::CheckEra<Runtime>,
	polkadot_sdk::frame_system::CheckNonce<Runtime>,
	polkadot_sdk::frame_system::CheckWeight<Runtime>,
	polkadot_sdk::pallet_transaction_payment::ChargeTransactionPayment<Runtime>,
	polkadot_sdk::frame_metadata_hash_extension::CheckMetadataHash<Runtime>,
	polkadot_sdk::frame_system::WeightReclaim<Runtime>,
);

/// Unchecked extrinsic type as expected by this runtime.
pub type UncheckedExtrinsic =
	generic::UncheckedExtrinsic<Address, RuntimeCall, Signature, TxExtension>;
/// The payload being signed in transactions.
pub type SignedPayload = generic::SignedPayload<RuntimeCall, TxExtension>;
/// Extrinsic type that has already been checked.
pub type CheckedExtrinsic = generic::CheckedExtrinsic<AccountId, RuntimeCall, TxExtension>;
// const IDENTITY_MIGRATION_KEY_LIMIT: u64 = u64::MAX; // for `pallet_identity` migration below

// /// Migrations for FRAME pallets, unreleased to MAINNET
// type Migrations = (
// 	polkadot_sdk::pallet_nomination_pools::migration::unversioned::DelegationStakeMigration<
// 		Runtime,
// 		MaxPoolsToMigrate,
// 	>,
// );

/// Mainnet: the session keys upgrade (chain-safe on its own), then the Mainnet-only steps behind one
/// pre-switch check, then clusters-gov v1 (it decodes clusters and nodes in their current layout, so it
/// runs after the switch), then the storage versions of the pallets new on Mainnet, then the migrations
/// staging carries: ddc-verification v4 (version-gated on 3: a no-op after InitNewPallets wrote 4) and the
/// ddc-staking unbonded node pair cleanup (idempotent).
type Migrations = (
	session_keys::UpgradeSessionKeys<session_keys::DdcVerificationKeyMap>,
	mainnet_switch::MainnetSwitch,
	pallet_ddc_clusters_gov::migrations::v1::MigrateToV1<Runtime>,
	mainnet_switch::InitNewPallets,
	pallet_ddc_verification::migrations::v4::MigrateToV4<Runtime>,
	pallet_ddc_staking::migrations::remove_unbonded_node_pairs::RemoveUnbondedNodePairs<Runtime>,
);

parameter_types! {
	pub BalanceTransferAllowDeath: Weight = weights::pallet_balances_balances::WeightInfo::<Runtime>::transfer_allow_death();
	pub const MaxPoolsToMigrate: u32 = 250;
}

/// Migrations for DDC pallets, unreleased to MAINNET
pub mod migrations {
	use super::*;

	/// When this is removed, should also remove `OldSessionKeys`.
	pub struct UpgradeSessionKeys;
	impl polkadot_sdk::frame_support::traits::OnRuntimeUpgrade for UpgradeSessionKeys {
		fn on_runtime_upgrade() -> Weight {
			Session::upgrade_keys::<OldSessionKeys, _>(transform_session_keys);
			Perbill::from_percent(50) * RuntimeBlockWeights::get().max_block
		}
	}

	pub type Unreleased = (
		// pallet_ddc_customers::migrations::v2::MigrateToV2<Runtime>, // ignore the addition of
		// `total_customers_usage` field as it was never deployed on MAINNET
		pallet_ddc_clusters::migrations::v3::MigrateToV3<Runtime>,
		// pallet_ddc_nodes::migrations::v1::MigrateToV1<Runtime>, // ignore the addition of
		// `total_usage` field as it was never deployed on MAINNET
		UpgradeSessionKeys,
		// pallet_ddc_verification::migrations::v1::MigrateToV1<Runtime>, // ignore as the
		// `ddc-verification` pallet was never deployed on MAINNET
		pallet_ddc_payouts::migrations::v1::MigrateToV1<Runtime>,
		pallet_ddc_payouts::migrations::v2::MigrateToV2<Runtime>,
		pallet_ddc_payouts::migrations::v3::MigrateToV3<Runtime>,
		// pallet_ddc_verification::migrations::v2::MigrateToV2<Runtime>, // ignore as the
		// `ddc-verification` pallet was never deployed on MAINNET
		pallet_ddc_payouts::migrations::v4::MigrateToV4<Runtime>,
		pallet_ddc_payouts::migrations::v5::MigrateToV5<Runtime>,
		// pallet_ddc_customers::migrations::v3_mbm::LazyMigrationV2ToV3<Runtime>, // ingore the
		// removal of `total_customers_usage` field as it was never deployed on MAINNET
		// pallet_ddc_nodes::migrations::v2_mbm::LazyMigrationV1ToV2<Runtime>, // ignore the
		// removal of `total_usage` field as it was never deployed on MAINNET
		// pallet_ddc_verification::migrations::v3::MigrateToV3<Runtime>, // ignore as the
		// `ddc-verification` pallet was never deployed on MAINNET
		// pallet_ddc_nodes::migrations::v0_v2::MigrateFromV0ToV2<Runtime>,
		pallet_ddc_clusters::migrations::v4::MigrateToV4<Runtime>,
		pallet_ddc_clusters::migrations::v5::MigrateToV5<Runtime>,
		pallet_ddc_clusters::migrations::v6::MigrateToV6<Runtime>,
	);

	pub type UnreleasedMultiblock = (
		pallet_ddc_customers::migrations::v4_mbm::LazyMigrationV3ToV4<Runtime>,
		pallet_ddc_payouts::migrations::v6::MigrateToV6<Runtime>,
		pallet_ddc_payouts::migrations::v7::MigrateToV7<Runtime>,
	);
}

/// Executive: handles dispatch to the various modules.
pub type Executive = polkadot_sdk::frame_executive::Executive<
	Runtime,
	Block,
	polkadot_sdk::frame_system::ChainContext<Runtime>,
	Runtime,
	AllPalletsWithSystem,
	Migrations,
>;

type EventRecord = polkadot_sdk::frame_system::EventRecord<
	<Runtime as polkadot_sdk::frame_system::Config>::RuntimeEvent,
	<Runtime as polkadot_sdk::frame_system::Config>::Hash,
>;

#[cfg(feature = "runtime-benchmarks")]
mod benches {
	polkadot_sdk::frame_benchmarking::define_benchmarks!(
		[frame_benchmarking, BaselineBench::<Runtime>]
		[orml_oracle, PriceOracle]
		[pallet_membership, PriceOracleMembership]
		[pallet_babe, Babe]
		[pallet_bags_list, VoterList]
		[pallet_balances, Balances]
		[pallet_bounties, Bounties]
		[pallet_child_bounties, ChildBounties]
		[pallet_contracts, Contracts]
		[pallet_ddc_customers, DdcCustomers]
		[pallet_ddc_clusters, DdcClusters]
		[pallet_ddc_staking, DdcStaking]
		[pallet_ddc_nodes, DdcNodes]
		[pallet_election_provider_multi_phase, ElectionProviderMultiPhase]
		[pallet_election_provider_support_benchmarking, EPSBench::<Runtime>]
		[pallet_fast_unstake, FastUnstake]
		[pallet_grandpa, Grandpa]
		[pallet_identity, Identity]
		[pallet_im_online, ImOnline]
		[pallet_indices, Indices]
		[pallet_multisig, Multisig]
		[pallet_nomination_pools, NominationPoolsBench::<Runtime>]
		[pallet_offences, OffencesBench::<Runtime>]
		[pallet_proxy, Proxy]
		[pallet_preimage, Preimage]
		[pallet_scheduler, Scheduler]
		[pallet_session, SessionBench::<Runtime>]
		[pallet_staking, Staking]
		[frame_system, SystemBench::<Runtime>]
		[pallet_timestamp, Timestamp]
		[pallet_treasury, Treasury]
		[pallet_utility, Utility]
		[pallet_vesting, Vesting]
		[pallet_conviction_voting, ConvictionVoting]
		[pallet_referenda, Referenda]
		[pallet_whitelist, Whitelist]
		[pallet_collective, TechComm]
		[pallet_ddc_clusters_gov, DdcClustersGov]
		[pallet_ddc_payouts, DdcPayouts]
		/* [pallet_hyper_fungible_token, TokenGateway] - 2512.0.0 lacks Benchmarking impl */
		[pallet_migrations, MultiBlockMigrations]
		[pallet_fee_handler, FeeHandler]
	);
}

impl_runtime_apis! {
	impl polkadot_sdk::sp_genesis_builder::GenesisBuilder<Block> for Runtime {

		fn get_preset(id: &Option<polkadot_sdk::sp_genesis_builder::PresetId>) -> Option<Vec<u8>> {
			get_preset::<RuntimeGenesisConfig>(id, |_| None)
		}

		fn preset_names() -> Vec<polkadot_sdk::sp_genesis_builder::PresetId> {
			vec![]
		}

		fn build_state(config: Vec<u8>) -> polkadot_sdk::sp_genesis_builder::Result {
			build_state::<RuntimeGenesisConfig>(config)
		}
	}
	impl polkadot_sdk::sp_api::Core<Block> for Runtime {
		fn version() -> RuntimeVersion {
			VERSION
		}

		fn execute_block(block: <Block as BlockT>::LazyBlock) {
			Executive::execute_block(block);
		}

		fn initialize_block(header: &<Block as BlockT>::Header)-> polkadot_sdk::sp_runtime::ExtrinsicInclusionMode {
			Executive::initialize_block(header)
		}
	}

	impl polkadot_sdk::sp_api::Metadata<Block> for Runtime {
		fn metadata() -> OpaqueMetadata {
			OpaqueMetadata::new(Runtime::metadata().into())
		}

		fn metadata_at_version(version: u32) -> Option<OpaqueMetadata> {
			Runtime::metadata_at_version(version)
		}

		fn metadata_versions() -> polkadot_sdk::sp_std::vec::Vec<u32> {
			Runtime::metadata_versions()
		}
	}

	impl polkadot_sdk::frame_support::view_functions::runtime_api::RuntimeViewFunction<Block> for Runtime {
		#[allow(unconditional_recursion)]
		fn execute_view_function(id: polkadot_sdk::frame_support::view_functions::ViewFunctionId, input: Vec<u8>) -> Result<Vec<u8>, polkadot_sdk::frame_support::view_functions::ViewFunctionDispatchError> {
			Runtime::execute_view_function(id, input)
		}
	}


	impl polkadot_sdk::sp_block_builder::BlockBuilder<Block> for Runtime {
		fn apply_extrinsic(extrinsic: <Block as BlockT>::Extrinsic) -> ApplyExtrinsicResult {
			Executive::apply_extrinsic(extrinsic)
		}

		fn finalize_block() -> <Block as BlockT>::Header {
			Executive::finalize_block()
		}

		fn inherent_extrinsics(data: InherentData) -> Vec<<Block as BlockT>::Extrinsic> {
			data.create_extrinsics()
		}

		fn check_inherents(block: <Block as BlockT>::LazyBlock, data: InherentData) -> CheckInherentsResult {
			data.check_extrinsics(&block)
		}
	}

	impl polkadot_sdk::sp_transaction_pool::runtime_api::TaggedTransactionQueue<Block> for Runtime {
		fn validate_transaction(
			source: TransactionSource,
			tx: <Block as BlockT>::Extrinsic,
			block_hash: <Block as BlockT>::Hash,
		) -> TransactionValidity {
			Executive::validate_transaction(source, tx, block_hash)
		}
	}

	impl polkadot_sdk::sp_offchain::OffchainWorkerApi<Block> for Runtime {
		fn offchain_worker(header: &<Block as BlockT>::Header) {
			Executive::offchain_worker(header)
		}
	}

	impl fg_primitives::GrandpaApi<Block> for Runtime {
		fn grandpa_authorities() -> GrandpaAuthorityList {
			Grandpa::grandpa_authorities()
		}

		fn current_set_id() -> fg_primitives::SetId {
			polkadot_sdk::pallet_grandpa::CurrentSetId::<Runtime>::get()
		}

		fn submit_report_equivocation_unsigned_extrinsic(
			equivocation_proof: fg_primitives::EquivocationProof<
				<Block as BlockT>::Hash,
				NumberFor<Block>,
			>,
			key_owner_proof: fg_primitives::OpaqueKeyOwnershipProof,
		) -> Option<()> {
			let key_owner_proof = key_owner_proof.decode()?;

			Grandpa::submit_unsigned_equivocation_report(
				equivocation_proof,
				key_owner_proof,
			)
		}

		fn generate_key_ownership_proof(
			_set_id: fg_primitives::SetId,
			authority_id: GrandpaId,
		) -> Option<fg_primitives::OpaqueKeyOwnershipProof> {
			use codec::Encode;

			Historical::prove((fg_primitives::KEY_TYPE, authority_id))
				.map(|p| p.encode())
				.map(fg_primitives::OpaqueKeyOwnershipProof::new)
		}
	}

	impl polkadot_sdk::sp_consensus_babe::BabeApi<Block> for Runtime {
		fn configuration() -> polkadot_sdk::sp_consensus_babe::BabeConfiguration {
			let epoch_config = Babe::epoch_config().unwrap_or(BABE_GENESIS_EPOCH_CONFIG);
			polkadot_sdk::sp_consensus_babe::BabeConfiguration {
				slot_duration: Babe::slot_duration(),
				epoch_length: EpochDuration::get(),
				c: epoch_config.c,
				authorities: Babe::authorities().to_vec(),
				randomness: Babe::randomness(),
				allowed_slots: epoch_config.allowed_slots,
			}
		}

		fn current_epoch_start() -> polkadot_sdk::sp_consensus_babe::Slot {
			Babe::current_epoch_start()
		}

		fn current_epoch() -> polkadot_sdk::sp_consensus_babe::Epoch {
			Babe::current_epoch()
		}

		fn next_epoch() -> polkadot_sdk::sp_consensus_babe::Epoch {
			Babe::next_epoch()
		}

		fn generate_key_ownership_proof(
			_slot: polkadot_sdk::sp_consensus_babe::Slot,
			authority_id: polkadot_sdk::sp_consensus_babe::AuthorityId,
		) -> Option<polkadot_sdk::sp_consensus_babe::OpaqueKeyOwnershipProof> {
			use codec::Encode;

			Historical::prove((polkadot_sdk::sp_consensus_babe::KEY_TYPE, authority_id))
				.map(|p| p.encode())
				.map(polkadot_sdk::sp_consensus_babe::OpaqueKeyOwnershipProof::new)
		}

		fn submit_report_equivocation_unsigned_extrinsic(
			equivocation_proof: polkadot_sdk::sp_consensus_babe::EquivocationProof<<Block as BlockT>::Header>,
			key_owner_proof: polkadot_sdk::sp_consensus_babe::OpaqueKeyOwnershipProof,
		) -> Option<()> {
			let key_owner_proof = key_owner_proof.decode()?;

			Babe::submit_unsigned_equivocation_report(
				equivocation_proof,
				key_owner_proof,
			)
		}
	}

	impl polkadot_sdk::sp_authority_discovery::AuthorityDiscoveryApi<Block> for Runtime {
		fn authorities() -> Vec<AuthorityDiscoveryId> {
			AuthorityDiscovery::authorities()
		}
	}

	impl polkadot_sdk::frame_system_rpc_runtime_api::AccountNonceApi<Block, AccountId, Nonce> for Runtime {
		fn account_nonce(account: AccountId) -> Nonce {
			System::account_nonce(account)
		}
	}

	impl polkadot_sdk::pallet_contracts::ContractsApi<Block, AccountId, Balance, BlockNumber, Hash, EventRecord> for Runtime
	{
		fn call(
			origin: AccountId,
			dest: AccountId,
			value: Balance,
			gas_limit: Option<Weight>,
			storage_deposit_limit: Option<Balance>,
			input_data: Vec<u8>,
		) -> polkadot_sdk::pallet_contracts::ContractExecResult<Balance, EventRecord> {
			let gas_limit = gas_limit.unwrap_or(RuntimeBlockWeights::get().max_block);
			Contracts::bare_call(
				origin,
				dest,
				value,
				gas_limit,
				storage_deposit_limit,
				input_data,
				polkadot_sdk::pallet_contracts::DebugInfo::Skip,
				polkadot_sdk::pallet_contracts::CollectEvents::Skip,
				polkadot_sdk::pallet_contracts::Determinism::Enforced,
			)
		}

		fn instantiate(
			origin: AccountId,
			value: Balance,
			gas_limit: Option<Weight>,
			storage_deposit_limit: Option<Balance>,
			code: polkadot_sdk::pallet_contracts::Code<Hash>,
			data: Vec<u8>,
			salt: Vec<u8>,
		) -> polkadot_sdk::pallet_contracts::ContractInstantiateResult<AccountId, Balance, EventRecord>
		{
			let gas_limit = gas_limit.unwrap_or(RuntimeBlockWeights::get().max_block);
			Contracts::bare_instantiate(
				origin,
				value,
				gas_limit,
				storage_deposit_limit,
				code,
				data,
				salt,
				polkadot_sdk::pallet_contracts::DebugInfo::Skip,
				polkadot_sdk::pallet_contracts::CollectEvents::Skip
			)
		}

		fn upload_code(
			origin: AccountId,
			code: Vec<u8>,
			storage_deposit_limit: Option<Balance>,
			determinism: Determinism
		) -> polkadot_sdk::pallet_contracts::CodeUploadResult<Hash, Balance>
		{
			Contracts::bare_upload_code(origin, code, storage_deposit_limit, determinism)
		}

		fn get_storage(
			address: AccountId,
			key: Vec<u8>,
		) -> polkadot_sdk::pallet_contracts::GetStorageResult {
			Contracts::get_storage(address, key)
		}
	}

	impl pallet_ismp_runtime_api::IsmpRuntimeApi<Block, <Block as BlockT>::Hash> for Runtime {
		fn host_state_machine() -> StateMachine {
			<Runtime as pallet_ismp::Config>::HostStateMachine::get()
		}

		fn challenge_period(id: StateMachineId) -> Option<u64> {
			pallet_ismp::Pallet::<Runtime>::challenge_period(id)
		}

		fn block_events() -> Vec<ismp::events::Event> {
			pallet_ismp::Pallet::<Runtime>::block_events()
		}

		fn block_events_with_metadata() -> Vec<(ismp::events::Event, Option<u32>)> {
			pallet_ismp::Pallet::<Runtime>::block_events_with_metadata()
		}

		fn consensus_state(id: ConsensusClientId) -> Option<Vec<u8>> {
			pallet_ismp::Pallet::<Runtime>::consensus_states(id)
		}

		fn state_machine_update_time(height: StateMachineHeight) -> Option<u64> {
			pallet_ismp::Pallet::<Runtime>::state_machine_update_time(height)
		}

		fn latest_state_machine_height(id: StateMachineId) -> Option<u64> {
			pallet_ismp::Pallet::<Runtime>::latest_state_machine_height(id)
		}

		fn requests(commitments: Vec<polkadot_sdk::sp_core::H256>) -> Vec<Request> {
			pallet_ismp::Pallet::<Runtime>::requests(commitments)
		}

		fn responses(commitments: Vec<polkadot_sdk::sp_core::H256>) -> Vec<GetResponse> {
			pallet_ismp::Pallet::<Runtime>::responses(commitments)
		}
	}

	impl polkadot_sdk::pallet_transaction_payment_rpc_runtime_api::TransactionPaymentApi<
		Block,
		Balance,
	> for Runtime {
		fn query_info(uxt: <Block as BlockT>::Extrinsic, len: u32) -> RuntimeDispatchInfo<Balance> {
			TransactionPayment::query_info(uxt, len)
		}
		fn query_fee_details(uxt: <Block as BlockT>::Extrinsic, len: u32) -> FeeDetails<Balance> {
			TransactionPayment::query_fee_details(uxt, len)
		}
		fn query_weight_to_fee(weight: Weight) -> Balance {
			TransactionPayment::weight_to_fee(weight)
		}
		fn query_length_to_fee(length: u32) -> Balance {
			TransactionPayment::length_to_fee(length)
		}
	}

	impl polkadot_sdk::pallet_transaction_payment_rpc_runtime_api::TransactionPaymentCallApi<Block, Balance, RuntimeCall>
		for Runtime
	{
		fn query_call_info(call: RuntimeCall, len: u32) -> RuntimeDispatchInfo<Balance> {
			TransactionPayment::query_call_info(call, len)
		}
		fn query_call_fee_details(call: RuntimeCall, len: u32) -> FeeDetails<Balance> {
			TransactionPayment::query_call_fee_details(call, len)
		}
		fn query_weight_to_fee(weight: Weight) -> Balance {
			TransactionPayment::weight_to_fee(weight)
		}
		fn query_length_to_fee(length: u32) -> Balance {
			TransactionPayment::length_to_fee(length)
		}
	}

	impl polkadot_sdk::sp_session::SessionKeys<Block> for Runtime {
		fn generate_session_keys(seed: Option<Vec<u8>>) -> Vec<u8> {
			SessionKeys::generate(seed)
		}

		fn decode_session_keys(
			encoded: Vec<u8>,
		) -> Option<Vec<(Vec<u8>, KeyTypeId)>> {
			SessionKeys::decode_into_raw_public_keys(&encoded)
		}
	}

	impl polkadot_sdk::pallet_nomination_pools_runtime_api::NominationPoolsApi<
		Block,
		AccountId,
		Balance,
	> for Runtime {
		fn pending_rewards(member: AccountId) -> Balance {
			NominationPools::api_pending_rewards(member).unwrap_or_default()
		}

		fn points_to_balance(pool_id: polkadot_sdk::pallet_nomination_pools::PoolId, points: Balance) -> Balance {
			NominationPools::api_points_to_balance(pool_id, points)
		}

		fn balance_to_points(pool_id: polkadot_sdk::pallet_nomination_pools::PoolId, new_funds: Balance) -> Balance {
			NominationPools::api_balance_to_points(pool_id, new_funds)
		}
		fn pool_pending_slash(pool_id: polkadot_sdk::pallet_nomination_pools::PoolId) -> Balance {
			NominationPools::api_pool_pending_slash(pool_id)
		}

		fn member_pending_slash(member: AccountId) -> Balance {
			NominationPools::api_member_pending_slash(member)
		}

		fn pool_needs_delegate_migration(pool_id: polkadot_sdk::pallet_nomination_pools::PoolId) -> bool {
			NominationPools::api_pool_needs_delegate_migration(pool_id)
		}

		fn member_needs_delegate_migration(member: AccountId) -> bool {
			NominationPools::api_member_needs_delegate_migration(member)
		}

		fn member_total_balance(member: AccountId) -> Balance {
			NominationPools::api_member_total_balance(member)
		}
		fn pool_balance(pool_id: polkadot_sdk::pallet_nomination_pools::PoolId) -> Balance {
			NominationPools::api_pool_balance(pool_id)
		}
		fn pool_accounts(pool_id: polkadot_sdk::pallet_nomination_pools::PoolId) -> (AccountId, AccountId) {
			NominationPools::api_pool_accounts(pool_id)
		}
	}

	#[cfg(feature = "try-runtime")]
	impl polkadot_sdk::frame_try_runtime::TryRuntime<Block> for Runtime {
		fn on_runtime_upgrade(checks: polkadot_sdk::frame_try_runtime::UpgradeCheckSelect) -> (Weight, Weight) {
			log::info!("try-runtime::on_runtime_upgrade cere.");
			let weight = Executive::try_runtime_upgrade(checks).unwrap();
			(weight, RuntimeBlockWeights::get().max_block)
		}

		fn execute_block(
			block: <Block as BlockT>::LazyBlock,
			state_root_check: bool,
			signature_check: bool,
			select: polkadot_sdk::frame_try_runtime::TryStateSelect,
		) -> Weight {
			// NOTE: intentional unwrap: we don't want to propagate the error backwards, and want to
			// have a backtrace here.
			Executive::try_execute_block(block, state_root_check, signature_check, select).unwrap()
		}
	}


	#[cfg(feature = "runtime-benchmarks")]
	impl polkadot_sdk::frame_benchmarking::Benchmark<Block> for Runtime {
		fn benchmark_metadata(extra: bool) -> (
			Vec<polkadot_sdk::frame_benchmarking::BenchmarkList>,
			Vec<polkadot_sdk::frame_support::traits::StorageInfo>,
		) {
			use polkadot_sdk::frame_benchmarking::{baseline, BenchmarkList};
			use polkadot_sdk::frame_support::traits::StorageInfoTrait;

			// Trying to add benchmarks directly to the Session Pallet caused cyclic dependency
			// issues. To get around that, we separated the Session benchmarks into its own crate,
			// which is why we need these two lines below.
			use pallet_session_benchmarking::Pallet as SessionBench;
			use pallet_offences_benchmarking::Pallet as OffencesBench;
			use pallet_election_provider_support_benchmarking::Pallet as EPSBench;
			use polkadot_sdk::pallet_nomination_pools_benchmarking::Pallet as NominationPoolsBench;
			use polkadot_sdk::frame_system_benchmarking::Pallet as SystemBench;
			use baseline::Pallet as BaselineBench;

			let mut list = Vec::<BenchmarkList>::new();
			list_benchmarks!(list, extra);

			let storage_info = AllPalletsWithSystem::storage_info();

			(list, storage_info)
		}

		#[allow(non_local_definitions)]
		fn dispatch_benchmark(
			config: polkadot_sdk::frame_benchmarking::BenchmarkConfig
		) -> Result<Vec<polkadot_sdk::frame_benchmarking::BenchmarkBatch>, alloc::string::String> {
			use polkadot_sdk::frame_benchmarking::{baseline, BenchmarkBatch};
			use polkadot_sdk::sp_storage::TrackedStorageKey;

			// Trying to add benchmarks directly to the Session Pallet caused cyclic dependency
			// issues. To get around that, we separated the Session benchmarks into its own crate,
			// which is why we need these two lines below.
			use pallet_session_benchmarking::Pallet as SessionBench;
			use pallet_offences_benchmarking::Pallet as OffencesBench;
			use pallet_election_provider_support_benchmarking::Pallet as EPSBench;
			use polkadot_sdk::pallet_nomination_pools_benchmarking::Pallet as NominationPoolsBench;
			use polkadot_sdk::frame_system_benchmarking::Pallet as SystemBench;
			use baseline::Pallet as BaselineBench;

			impl pallet_session_benchmarking::Config for Runtime {}
			impl pallet_offences_benchmarking::Config for Runtime {}
			impl pallet_election_provider_support_benchmarking::Config for Runtime {}
			impl polkadot_sdk::frame_system_benchmarking::Config for Runtime {}
			impl baseline::Config for Runtime {}
			impl polkadot_sdk::pallet_nomination_pools_benchmarking::Config for Runtime {}

			let whitelist: Vec<TrackedStorageKey> = vec![
				// Block Number
				hex_literal::hex!("26aa394eea5630e07c48ae0c9558cef702a5c1b19ab7a04f536c519aca4983ac").to_vec().into(),
				// Total Issuance
				hex_literal::hex!("c2261276cc9d1f8598ea4b6a74b15c2f57c875e4cff74148e4628f264b974c80").to_vec().into(),
				// Execution Phase
				hex_literal::hex!("26aa394eea5630e07c48ae0c9558cef7ff553b5a9862a516939d82b3d3d8661a").to_vec().into(),
				// Event Count
				hex_literal::hex!("26aa394eea5630e07c48ae0c9558cef70a98fdbe9ce6c55837576c60c7af3850").to_vec().into(),
				// System Events
				hex_literal::hex!("26aa394eea5630e07c48ae0c9558cef780d41e5e16056765bc8461851072c9d7").to_vec().into(),
				// System BlockWeight
				hex_literal::hex!("26aa394eea5630e07c48ae0c9558cef734abf5cb34d6244378cddbf18e849d96").to_vec().into(),
				// Treasury Account
				hex_literal::hex!("26aa394eea5630e07c48ae0c9558cef7b99d880ec681799c0cf30e8886371da95ecffd7b6c0f78751baa9d281e0bfa3a6d6f646c70792f74727372790000000000000000000000000000000000000000").to_vec().into(),
			];

			let mut batches = Vec::<BenchmarkBatch>::new();
			let params = (&config, &whitelist);
			add_benchmarks!(params, batches);

			Ok(batches)
		}
	}
}

#[cfg(test)]
mod tests {
	use polkadot_sdk::frame_election_provider_support::NposSolution;
	use polkadot_sdk::frame_system::offchain::CreateSignedTransaction;
	use polkadot_sdk::sp_runtime::UpperOf;

	use super::*;

	#[test]
	fn validate_transaction_submitter_bounds() {
		fn is_submit_signed_transaction<T>()
		where
			T: CreateSignedTransaction<RuntimeCall>,
		{
		}

		is_submit_signed_transaction::<Runtime>();
	}

	#[test]
	fn election_winners_fit_the_staking_validator_set() {
		let max_validators: u32 = polkadot_sdk::pallet_staking::MaxWinnersOf::<Runtime>::get();
		let max_winners_per_page: u32 = polkadot_sdk::pallet_staking::MaxWinnersPerPageOf::<
			<Runtime as polkadot_sdk::pallet_staking::Config>::ElectionProvider,
		>::get();
		assert!(
			max_validators >= max_winners_per_page,
			"{max_validators} < {max_winners_per_page}"
		);
	}

	#[cfg(feature = "try-runtime")]
	#[test]
	fn staking_try_state_passes_on_a_fresh_era() {
		use polkadot_sdk::frame_support::traits::{TryState, TryStateSelect};
		polkadot_sdk::sp_io::TestExternalities::new_empty().execute_with(|| {
			polkadot_sdk::pallet_staking::ActiveEra::<Runtime>::put(
				polkadot_sdk::pallet_staking::ActiveEraInfo { index: 0, start: None },
			);
			<Staking as TryState<BlockNumber>>::try_state(0, TryStateSelect::All)
				.expect("staking try_state");
		});
	}

	#[test]
	fn perbill_as_onchain_accuracy() {
		type OnChainAccuracy =
		<<Runtime as polkadot_sdk::pallet_election_provider_multi_phase::MinerConfig>::Solution as NposSolution>::Accuracy;
		let maximum_chain_accuracy: Vec<UpperOf<OnChainAccuracy>> = (0..MaxNominations::get())
			.map(|_| <UpperOf<OnChainAccuracy>>::from(OnChainAccuracy::one().deconstruct()))
			.collect();
		let _: UpperOf<OnChainAccuracy> =
			maximum_chain_accuracy.iter().fold(0, |acc, x| acc.checked_add(*x).unwrap());
	}

	#[test]
	fn customers_are_charged_through_the_deposit_contract() {
		use core::any::TypeId;

		assert_eq!(
			TypeId::of::<<Runtime as pallet_ddc_payouts::Config>::CustomerBalanceSource>(),
			TypeId::of::<pallet_ddc_payouts::CustomerBalanceContract<Runtime>>()
		);
	}

	#[test]
	fn the_minimum_irf_is_in_metadata_for_the_storage_nodes() {
		let constant = pallet_ddc_verification::Pallet::<Runtime>::pallet_constants_metadata()
			.into_iter()
			.find(|c| c.name == "MinInspRedundancyFactor")
			.expect("DdcVerification exposes MinInspRedundancyFactor");

		assert_eq!(constant.value, codec::Encode::encode(&3u8));
	}

	#[test]
	fn the_dac_params_defaults_are_the_values_this_runtime_had_as_constants() {
		use pallet_ddc_verification::{DacParams, Redundancy};
		assert_eq!(
			DdcDacParams::get(),
			DacParams {
				irf: Redundancy::Percent { percent: Percent::from_percent(10), min: 3 },
				backups: Redundancy::Percent { percent: Percent::from_percent(10), min: 3 },
				tca_inspection_step: 0,
				target_share_permille: 900,
				max_era_paths: 20_000,
				light_fraction_permille: 100,
				give_up_distance: 24,
				backup_block_delay: 900,
				prefetch_window_paths: 4,
				payout_quorum: Redundancy::Percent { percent: Percent::from_percent(67), min: 0 },
			}
		);
	}

	#[test]
	fn a_whitelist_needs_the_default_main_and_backup_floors() {
		use polkadot_sdk::frame_support::{assert_noop, BoundedBTreeSet};
		polkadot_sdk::sp_io::TestExternalities::default().execute_with(|| {
			assert_eq!(pallet_ddc_verification::Pallet::<Runtime>::min_whitelisted_inspectors(), 6);
			let keys = |count: u8| {
				BoundedBTreeSet::try_from(
					(1..=count)
						.map(|i| AccountId::from([i; 32]))
						.collect::<polkadot_sdk::sp_std::collections::btree_set::BTreeSet<_>>(),
				)
				.unwrap()
			};
			assert_noop!(
				DdcVerification::set_inspector_whitelist(RuntimeOrigin::root(), keys(6 - 1)),
				pallet_ddc_verification::Error::<Runtime>::WhitelistTooSmall
			);
			assert_noop!(
				DdcVerification::set_inspector_whitelist(RuntimeOrigin::root(), keys(6)),
				pallet_ddc_verification::Error::<Runtime>::NotASessionKey
			);
		});
	}

	#[test]
	fn the_defaults_fit_a_minimum_size_whitelist() {
		let defaults = DdcDacParams::get();
		let minimum = usize::from(defaults.irf.min()) + usize::from(defaults.backups.min());
		assert_eq!(minimum, 6);
		assert_eq!(pallet_ddc_verification::dac_params::validate(&defaults, minimum, 3), Ok(()));
	}

	#[test]
	fn the_dac_authority_may_force_skip_an_era_as_root_until_it_is_cleared() {
		use polkadot_sdk::frame_support::traits::EnsureOrigin;
		polkadot_sdk::sp_io::TestExternalities::default().execute_with(|| {
			let authority = AccountId::from([1u8; 32]);
			let other = AccountId::from([2u8; 32]);
			assert_eq!(
				EnsureRootOrDacAuthorityForForcePayout::try_origin(RuntimeOrigin::root()).ok(),
				Some(pallet_ddc_payouts::ForcePayoutOriginResult::Root)
			);

			pallet_ddc_verification::DacAuthority::<Runtime>::put(authority.clone());
			assert_eq!(
				EnsureRootOrDacAuthorityForForcePayout::try_origin(RuntimeOrigin::signed(
					authority.clone()
				))
				.ok(),
				Some(pallet_ddc_payouts::ForcePayoutOriginResult::Root)
			);
			assert!(EnsureRootOrDacAuthorityForForcePayout::try_origin(RuntimeOrigin::signed(
				other
			))
			.is_err());

			pallet_ddc_verification::DacAuthority::<Runtime>::kill();
			assert_ne!(
				EnsureRootOrDacAuthorityForForcePayout::try_origin(RuntimeOrigin::signed(
					authority
				))
				.ok(),
				Some(pallet_ddc_payouts::ForcePayoutOriginResult::Root)
			);
		});
	}

	#[test]
	fn call_size() {
		let size = core::mem::size_of::<RuntimeCall>();
		assert!(
			size <= 512,
			"size of RuntimeCall {} is more than 256 bytes: some calls have too big arguments, use Box to reduce the
			size of RuntimeCall.
			If the limit is too strong, maybe consider increase the limit to 300.",
			size,
		);
	}

	#[test]
	fn a_cluster_join_fits_in_a_block() {
		use polkadot_sdk::frame_support::dispatch::GetDispatchInfo;

		let call = RuntimeCall::DdcClusters(pallet_ddc_clusters::Call::join_cluster {
			cluster_id: Default::default(),
			node_pub_key: ddc_primitives::NodePubKey::StoragePubKey(AccountId::new([0; 32])),
		});
		let max_extrinsic = RuntimeBlockWeights::get()
			.get(DispatchClass::Normal)
			.max_extrinsic
			.expect("the normal class has a per-extrinsic limit");

		assert!(call.get_dispatch_info().call_weight.all_lte(max_extrinsic));
	}
}
