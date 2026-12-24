//! Corrects nomination pool 3's DelegatedStaking agent ledger on Mainnet and applies the slashes it never
//! recorded.
//!
//! The pool's September 2025 staking slashes reached the pool but not DelegatedStaking, so the agent ledger
//! overstates `unclaimed_withdrawals` and understates `pending_slash`. Of the ledger's fields only
//! `unclaimed_withdrawals` is historical (`U_TRUE`); the others follow from current state:
//! `total_delegated` is the sum of the agent's delegations and `pending_slash` is
//! `total_delegated - U_TRUE - bonded`. The migration writes that ledger, slashes every member by their
//! excess over their pool balance, then slashes the pool's keyless proxy delegator by whatever pending
//! slash is left, so `pending_slash` ends at 0 with `total_delegated - unclaimed - pending == bonded`.
//! All slashes go to the Treasury (no reporter).
//!
//! The result does not depend on whether Thursday's Root batch already wrote the ledger and applied the
//! member slashes: a recomputed ledger equal to the stored one is not rewritten, and a member with no
//! excess is not slashed. A second run writes nothing.
//!
//! Guarded, never panics: on any mismatch it logs an error and writes nothing. The writes and an exact
//! post-check run in one storage layer, so a failed check rolls every write back. Mainnet only (genesis
//! hash).
//!
//! `FixPool1AgentLedger` corrects pool 1's agent ledger, without moving any balance. `pending_slash` is
//! short by 1,999,999,874,906: a member's claim withdrawn before DelegatedStaking saw withdrawals was
//! later slashed to the Treasury and taken off `pending_slash`, though no staking slash caused it. And
//! `unclaimed_withdrawals` is 2 below the era-less sub-pool it pays out. It writes the two exact values
//! only when the ledger holds the exact values before; any other state is skipped.

use polkadot_sdk::frame_support::storage::with_storage_layer;
use polkadot_sdk::frame_support::traits::{fungible::InspectHold, OnRuntimeUpgrade};
use polkadot_sdk::pallet_delegated_staking::types::AgentLedger;
use polkadot_sdk::pallet_delegated_staking::{
	Agents, Delegators, HoldReason as DelegationHoldReason,
};
use polkadot_sdk::pallet_nomination_pools::{PoolMembers, SubPoolsStorage};
use polkadot_sdk::sp_staking::{Agent, Delegator};
use polkadot_sdk::sp_std::vec::Vec;

use super::*;

const LOG_TARGET: &str = "runtime::pool3-fix";

pub const MAINNET_GENESIS: [u8; 32] = [
	0x81, 0x44, 0x38, 0x36, 0xa9, 0xa2, 0x4c, 0xaa, 0xa2, 0x3f, 0x12, 0x41, 0x89, 0x7d, 0x12, 0x35,
	0x71, 0x75, 0x35, 0x71, 0x1d, 0x1d, 0x3f, 0xe2, 0x4e, 0xae, 0x4f, 0xdc, 0x94, 0x2c, 0x09, 0x2c,
];
pub const POOL_ID: u32 = 3;
/// `unclaimed_withdrawals` as the agent ledger holds it before any correction.
pub const U_0: Balance = 2_145_824_100_091_334;
/// The pool's true `unclaimed_withdrawals`: 1 CERE that left staking and was never released.
pub const U_TRUE: Balance = 10_000_000_000;
/// Bonded stake no member's points cover (points-to-balance rounding). It stays with the proxy.
pub const DUST_MAX: Balance = 1_000;

/// Pool 3's members.
pub const MEMBERS: [[u8; 32]; 5] = [
	// 6VDazoCQmYrLo4KmciNdMzA7XnZEVuHpWSJc4NbbZsE9enun
	[
		0xfc, 0x6b, 0xa0, 0x13, 0x12, 0xac, 0x80, 0x2b, 0xae, 0x39, 0x50, 0xb3, 0x1e, 0x37, 0x6b,
		0x29, 0x23, 0xe9, 0xef, 0x78, 0xb8, 0xd5, 0xaf, 0x84, 0xb3, 0x26, 0x26, 0xac, 0xac, 0x28,
		0x14, 0x6a,
	],
	// 6PhfzNW1oaNFKNievmrSSzga2PXZKCNjgZ7n7NFXg8xGwDFJ
	[
		0x08, 0x6d, 0xe7, 0x16, 0x2f, 0xbf, 0xa0, 0xb9, 0x1a, 0x67, 0xee, 0xe9, 0x4b, 0x69, 0x76,
		0x46, 0x02, 0x8e, 0xdc, 0xf4, 0x84, 0xae, 0x78, 0xfd, 0xc0, 0x62, 0x7e, 0x7e, 0xef, 0x1b,
		0x22, 0x47,
	],
	// 6RHENKrhCwpFN23GAibPZGger4k9PDVAJ1w1QcLt5HekHC8B
	[
		0x4e, 0x42, 0x3a, 0xf5, 0x84, 0x46, 0xa3, 0x4f, 0xcc, 0xea, 0x26, 0x5a, 0x9c, 0x5d, 0xde,
		0x2c, 0x3f, 0xdb, 0x98, 0x2d, 0x86, 0x35, 0x95, 0x5e, 0x98, 0x34, 0x2e, 0x26, 0x1a, 0x24,
		0x5c, 0x37,
	],
	// 6Po8bsVjm1gQ1csDW7V7pyABHCubeypjtzbwQFbzQjwScisx
	[
		0x0c, 0x97, 0xb6, 0xc2, 0xbe, 0xed, 0x62, 0xab, 0x5d, 0x6c, 0xe7, 0xd7, 0x36, 0xbb, 0x10,
		0x27, 0x3b, 0x11, 0x0b, 0x5a, 0x99, 0xda, 0x8b, 0xbf, 0x46, 0x99, 0xc3, 0xab, 0xa1, 0x8d,
		0x77, 0x08,
	],
	// 6Ux3qoPWuWnHqkPMRqDDaj9NekvBer1jF3tHDfadLRoejc9Q
	[
		0xf0, 0x92, 0x11, 0x17, 0x0c, 0xf8, 0xc5, 0xb5, 0x7a, 0xa4, 0x91, 0x48, 0xc5, 0x3f, 0x0d,
		0x1b, 0xec, 0x78, 0xe9, 0x97, 0xe7, 0x87, 0xa2, 0xaf, 0x7c, 0x12, 0x7a, 0x02, 0x49, 0x15,
		0x9a, 0x43,
	],
];

/// The pool's keyless DelegatedStaking proxy delegator (6UAjch92oFeMB7btwAkASwwMLsKrQe5o6QqCwiuJ5pFRHnsW).
pub const PROXY: [u8; 32] = [
	0xce, 0x02, 0xab, 0x5d, 0x32, 0x14, 0xa6, 0x01, 0xe2, 0xb0, 0xd6, 0xb8, 0xb0, 0x68, 0x50, 0xcb,
	0xc8, 0xf7, 0x33, 0x44, 0x84, 0xdb, 0x07, 0x81, 0x38, 0xb1, 0x77, 0xd9, 0x07, 0xa5, 0x7b, 0x61,
];

/// Reads behind one member's `total_balance`: BondedPools, SubPoolsStorage, staking Bonded and Ledger.
const READS_PER_POOL_BALANCE: u64 = 4;
/// Writes of one `do_slash`: Holds, Account, Delegators, Agents, the Treasury account.
const WRITES_PER_SLASH: u64 = 5;

pub fn agent() -> AccountId {
	pallet_nomination_pools::Pallet::<Runtime>::generate_bonded_account(POOL_ID)
}

fn delegation_hold(who: &AccountId) -> Balance {
	<Balances as InspectHold<AccountId>>::balance_on_hold(
		&RuntimeHoldReason::DelegatedStaking(DelegationHoldReason::StakingDelegation),
		who,
	)
}

fn delegation(who: &AccountId) -> Balance {
	Delegators::<Runtime>::get(who).map(|d| d.amount).unwrap_or_default()
}

#[cfg(any(test, feature = "try-runtime"))]
fn pool_balance(who: &AccountId) -> Balance {
	PoolMembers::<Runtime>::get(who).map(|m| m.total_balance()).unwrap_or_default()
}

/// What the guard read, and what the migration will do with it.
#[derive(Clone, Encode, Decode, RuntimeDebug)]
pub struct Plan {
	pub agent: AccountId,
	pub ledger: AgentLedger<Runtime>,
	/// The agent's staking ledger total.
	pub bonded: Balance,
	/// (member, delegation, pool balance).
	pub members: Vec<(AccountId, Balance, Balance)>,
	pub proxy: AccountId,
	pub proxy_delegation: Balance,
	pub dust: Balance,
}

impl Plan {
	pub fn delegated(&self) -> Balance {
		self.members
			.iter()
			.fold(self.proxy_delegation, |s, (_, a, _)| s.saturating_add(*a))
	}

	pub fn member_slashes(&self) -> Balance {
		self.members
			.iter()
			.fold(0, |s, (_, a, b)| s.saturating_add(a.saturating_sub(*b)))
	}

	/// The pending slash left for the proxy after the member slashes.
	pub fn proxy_slash(&self) -> Balance {
		self.proxy_delegation.saturating_sub(U_TRUE).saturating_sub(self.dust)
	}

	pub fn corrected_ledger(&self) -> AgentLedger<Runtime> {
		let delegated = self.delegated();
		AgentLedger {
			payee: self.ledger.payee.clone(),
			total_delegated: delegated,
			unclaimed_withdrawals: U_TRUE,
			pending_slash: delegated.saturating_sub(U_TRUE).saturating_sub(self.bonded),
		}
	}
}

#[derive(RuntimeDebug, PartialEq)]
pub enum Skip {
	NotMainnet,
	Mismatch(&'static str),
}

fn same_ledger(a: &AgentLedger<Runtime>, b: &AgentLedger<Runtime>) -> bool {
	a.encode() == b.encode()
}

/// The guard. Counts its reads into `reads`.
pub fn plan(reads: &mut u64) -> Result<Plan, Skip> {
	use Skip::Mismatch;

	*reads += 1;
	if frame_system::BlockHash::<Runtime>::get(0) != Hash::from(MAINNET_GENESIS) {
		return Err(Skip::NotMainnet);
	}
	let agent = agent();
	*reads += 1;
	let ledger = Agents::<Runtime>::get(&agent)
		.ok_or(Mismatch("pool 3's bonded account is not a DelegatedStaking agent"))?;
	if ledger.unclaimed_withdrawals != U_0 && ledger.unclaimed_withdrawals != U_TRUE {
		return Err(Mismatch(
			"unclaimed_withdrawals is neither the uncorrected nor the corrected value: a withdraw moved it",
		));
	}
	*reads += 2;
	let staking = pallet_staking::Bonded::<Runtime>::get(&agent)
		.and_then(pallet_staking::Ledger::<Runtime>::get)
		.ok_or(Mismatch("pool 3's bonded account has no staking ledger"))?;
	if !staking.unlocking.is_empty() {
		return Err(Mismatch("pool 3's staking ledger has unlocking chunks"));
	}
	let bonded = staking.total;

	let mut delegators: Vec<(AccountId, Balance)> = Vec::new();
	for (who, d) in Delegators::<Runtime>::iter() {
		*reads += 1;
		if d.agent == agent {
			delegators.push((who, d.amount));
		}
	}
	let proxy = AccountId::from(PROXY);
	let known: Vec<AccountId> =
		MEMBERS.iter().map(|k| AccountId::from(*k)).chain([proxy.clone()]).collect();
	if delegators.len() != known.len()
		|| !known.iter().all(|k| delegators.iter().any(|(w, _)| w == k))
	{
		return Err(Mismatch("pool 3's delegators are not exactly the 5 members and the proxy"));
	}
	let amount = |who: &AccountId| {
		delegators.iter().find(|(w, _)| w == who).map(|(_, a)| *a).unwrap_or_default()
	};

	let mut members = Vec::new();
	for who in known.iter().take(MEMBERS.len()) {
		*reads += 1 + READS_PER_POOL_BALANCE;
		let member = PoolMembers::<Runtime>::get(who)
			.ok_or(Mismatch("a known delegator is not a pool member"))?;
		if member.pool_id != POOL_ID {
			return Err(Mismatch("a known delegator is a member of another pool"));
		}
		let (a, b) = (amount(who), member.total_balance());
		if a < b {
			return Err(Mismatch("a member's delegation is below their pool balance"));
		}
		members.push((who.clone(), a, b));
	}
	let claimed = members.iter().fold(0u128, |s, (_, _, b)| s.saturating_add(*b));
	let dust = bonded
		.checked_sub(claimed)
		.ok_or(Mismatch("pool 3's members claim more than the pool has bonded"))?;
	if dust > DUST_MAX {
		return Err(Mismatch("bonded stake not covered by members' points is above DUST_MAX"));
	}
	let proxy_delegation = amount(&proxy);
	if proxy_delegation < U_TRUE.saturating_add(dust) {
		return Err(Mismatch("the proxy's delegation does not cover U_TRUE and the dust"));
	}
	let plan = Plan { agent, ledger, bonded, members, proxy, proxy_delegation, dust };

	for (who, a, b) in &plan.members {
		*reads += 1;
		if delegation_hold(who) < a.saturating_sub(*b) {
			return Err(Mismatch("a member's StakingDelegation hold is below their slash"));
		}
	}
	*reads += 1;
	if delegation_hold(&plan.proxy) < plan.proxy_slash() {
		return Err(Mismatch("the proxy's StakingDelegation hold is below its slash"));
	}
	Ok(plan)
}

fn slash(plan: &Plan, who: &AccountId, amount: Balance) -> Result<(), DispatchError> {
	let before = delegation(who);
	pallet_delegated_staking::Pallet::<Runtime>::do_slash(
		Agent::from(plan.agent.clone()),
		Delegator::from(who.clone()),
		amount,
		None,
	)?;
	// do_slash records only what the hold yielded; anything short is a failure here.
	if delegation(who) != before.saturating_sub(amount) {
		return Err(DispatchError::Other("a slash was not fully applied"));
	}
	Ok(())
}

/// The writes and the exact post-check. Call inside a storage layer. Returns the writes made.
pub fn apply(plan: &Plan) -> Result<u64, DispatchError> {
	let mut writes = 0u64;
	let corrected = plan.corrected_ledger();
	if !same_ledger(&corrected, &plan.ledger) {
		Agents::<Runtime>::insert(&plan.agent, corrected);
		writes += 1;
	}
	for (who, a, b) in &plan.members {
		let excess = a.saturating_sub(*b);
		if excess > 0 {
			slash(plan, who, excess)?;
			writes += WRITES_PER_SLASH;
		}
	}
	let residual = Agents::<Runtime>::get(&plan.agent)
		.ok_or(DispatchError::Other("agent ledger vanished"))?
		.pending_slash;
	if residual > plan.proxy_delegation.saturating_sub(U_TRUE) {
		return Err(DispatchError::Other(
			"the residual pending slash would take the proxy below U_TRUE",
		));
	}
	if residual > 0 {
		slash(plan, &plan.proxy, residual)?;
		writes += WRITES_PER_SLASH;
	}

	let ledger =
		Agents::<Runtime>::get(&plan.agent).ok_or(DispatchError::Other("agent ledger vanished"))?;
	let net = ledger
		.total_delegated
		.checked_sub(ledger.unclaimed_withdrawals)
		.and_then(|x| x.checked_sub(ledger.pending_slash));
	if net != Some(plan.bonded) || ledger.pending_slash != 0 {
		return Err(DispatchError::Other(
			"post-check: the ledger does not net to the bonded stake",
		));
	}
	let delegated = plan
		.members
		.iter()
		.map(|(w, _, _)| delegation(w))
		.fold(delegation(&plan.proxy), |s, x| s.saturating_add(x));
	if delegated != ledger.total_delegated {
		return Err(DispatchError::Other("post-check: delegations do not sum to total_delegated"));
	}
	if plan.members.iter().any(|(w, _, b)| delegation(w) != *b) {
		return Err(DispatchError::Other(
			"post-check: a member's delegation is not their pool balance",
		));
	}
	Ok(writes)
}

pub struct FixPool3AgentLedger;

impl OnRuntimeUpgrade for FixPool3AgentLedger {
	fn on_runtime_upgrade() -> Weight {
		let db = <Runtime as frame_system::Config>::DbWeight::get();
		let mut reads = 0u64;
		let plan = match plan(&mut reads) {
			Ok(plan) => plan,
			Err(Skip::NotMainnet) => {
				log::info!(target: LOG_TARGET, "not Mainnet; pool 3 left as is");
				return db.reads(reads);
			},
			Err(Skip::Mismatch(why)) => {
				log::error!(target: LOG_TARGET, "pool 3 ledger fix skipped, nothing written: {}", why);
				return db.reads(reads);
			},
		};
		match with_storage_layer::<u64, DispatchError, _>(|| apply(&plan)) {
			Ok(writes) => {
				log::info!(
					target: LOG_TARGET,
					"pool 3 fixed: members slashed {}, proxy slashed {}, dust {}, {} writes",
					plan.member_slashes(),
					plan.proxy_slash(),
					plan.dust,
					writes
				);
				// the post-check re-reads the ledger and the 6 delegations
				db.reads_writes(reads + 7, writes)
			},
			Err(e) => {
				log::error!(target: LOG_TARGET, "pool 3 ledger fix rolled back, nothing written: {:?}", e);
				db.reads(reads)
			},
		}
	}

	#[cfg(feature = "try-runtime")]
	fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::TryRuntimeError> {
		let mut reads = 0;
		match plan(&mut reads) {
			Err(Skip::NotMainnet) => Ok(Vec::new()),
			Err(Skip::Mismatch(why)) => Err(why.into()),
			Ok(plan) => {
				let treasury = Balances::free_balance(TreasuryAccount::get());
				let issuance = Balances::total_issuance();
				let tvl = pallet_nomination_pools::TotalValueLocked::<Runtime>::get();
				log::info!(
					target: LOG_TARGET,
					"pre_upgrade: members slash {}, proxy slash {}, dust {}",
					plan.member_slashes(),
					plan.proxy_slash(),
					plan.dust
				);
				Ok((plan, treasury, issuance, tvl).encode())
			},
		}
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(state: Vec<u8>) -> Result<(), polkadot_sdk::sp_runtime::TryRuntimeError> {
		use polkadot_sdk::frame_support::ensure;

		if state.is_empty() {
			return Ok(());
		}
		let (plan, treasury, issuance, tvl): (Plan, Balance, Balance, Balance) =
			Decode::decode(&mut &state[..]).map_err(|_| "pre_upgrade state does not decode")?;
		let ledger = Agents::<Runtime>::get(&plan.agent).ok_or("agent ledger missing")?;
		ensure!(ledger.unclaimed_withdrawals == U_TRUE, "unclaimed_withdrawals != U_TRUE");
		ensure!(ledger.pending_slash == 0, "pending_slash != 0");
		ensure!(ledger.payee == plan.ledger.payee, "payee changed");
		ensure!(
			ledger.total_delegated == plan.bonded + U_TRUE,
			"total_delegated != bonded + U_TRUE"
		);
		let staking = pallet_staking::Bonded::<Runtime>::get(&plan.agent)
			.and_then(pallet_staking::Ledger::<Runtime>::get)
			.ok_or("staking ledger missing")?;
		ensure!(staking.total == plan.bonded, "staking ledger changed");
		for (who, _, b) in &plan.members {
			ensure!(delegation(who) == *b, "a member's delegation is not their pool balance");
			ensure!(pool_balance(who) == *b, "a member's pool balance changed");
		}
		ensure!(
			delegation(&plan.proxy) == U_TRUE + plan.dust,
			"the proxy does not keep U_TRUE + dust"
		);
		let sum = Delegators::<Runtime>::iter()
			.filter(|(_, d)| d.agent == plan.agent)
			.fold(0u128, |s, (_, d)| s + d.amount);
		ensure!(sum == ledger.total_delegated, "delegations do not sum to total_delegated");
		ensure!(
			Balances::free_balance(TreasuryAccount::get())
				== treasury + plan.member_slashes() + plan.proxy_slash(),
			"the Treasury did not receive exactly the slashes"
		);
		ensure!(Balances::total_issuance() == issuance, "total issuance changed");
		ensure!(
			pallet_nomination_pools::TotalValueLocked::<Runtime>::get() == tvl,
			"pools TVL changed"
		);
		Ok(())
	}
}

pub const POOL_1_ID: u32 = 1;
/// Pool 1's agent ledger before the fix, and after it.
pub const POOL_1_PENDING_SLASH: Balance = 5_688_039_318_883_064;
pub const POOL_1_PENDING_SLASH_FIXED: Balance = 5_690_039_318_757_970;
pub const POOL_1_UNCLAIMED: Balance = 42_274_354_593_384_421;
pub const POOL_1_UNCLAIMED_FIXED: Balance = 42_274_354_593_384_423;
/// `total_delegated - unclaimed_withdrawals - pending_slash - bonded` before the fix, and after it: 6 planck a
/// non-member delegates less 4 planck of bonded stake no member's points cover.
pub const POOL_1_SURPLUS: Balance = 1_999_999_874_910;
pub const POOL_1_SURPLUS_FIXED: Balance = 2;

pub fn pool_1_agent() -> AccountId {
	pallet_nomination_pools::Pallet::<Runtime>::generate_bonded_account(POOL_1_ID)
}

/// `total_delegated - unclaimed_withdrawals - pending_slash - bonded`, if it does not underflow.
fn surplus(ledger: &AgentLedger<Runtime>, bonded: Balance) -> Option<Balance> {
	ledger
		.total_delegated
		.checked_sub(ledger.unclaimed_withdrawals)?
		.checked_sub(ledger.pending_slash)?
		.checked_sub(bonded)
}

/// The sum of the pending slashes of pool 1's members, as the pool computes them. Counts its reads.
fn pool_1_members_pending_slash(reads: &mut u64) -> Balance {
	let mut sum: Balance = 0;
	for (who, member) in PoolMembers::<Runtime>::iter() {
		*reads += 1;
		if member.pool_id == POOL_1_ID {
			*reads += 2 + READS_PER_POOL_BALANCE;
			sum = sum.saturating_add(
				pallet_nomination_pools::Pallet::<Runtime>::api_member_pending_slash(who),
			);
		}
	}
	sum
}

/// The sum of the delegations to `agent`. Counts its reads.
fn delegated_to(agent: &AccountId, reads: &mut u64) -> Balance {
	let mut sum: Balance = 0;
	for (_, d) in Delegators::<Runtime>::iter() {
		*reads += 1;
		if d.agent == *agent {
			sum = sum.saturating_add(d.amount);
		}
	}
	sum
}

#[derive(RuntimeDebug)]
pub enum Pool1 {
	/// The ledger holds the values before the fix and every check passed.
	Fix(AgentLedger<Runtime>),
	/// The ledger already holds the fixed values.
	Done,
}

/// The pool 1 guard. Counts its reads into `reads`.
pub fn pool_1_plan(reads: &mut u64) -> Result<Pool1, Skip> {
	use Skip::Mismatch;

	*reads += 1;
	if frame_system::BlockHash::<Runtime>::get(0) != Hash::from(MAINNET_GENESIS) {
		return Err(Skip::NotMainnet);
	}
	let agent = pool_1_agent();
	*reads += 1;
	let ledger = Agents::<Runtime>::get(&agent)
		.ok_or(Mismatch("pool 1's bonded account is not a DelegatedStaking agent"))?;
	match (ledger.unclaimed_withdrawals, ledger.pending_slash) {
		(POOL_1_UNCLAIMED_FIXED, POOL_1_PENDING_SLASH_FIXED) => return Ok(Pool1::Done),
		(POOL_1_UNCLAIMED, POOL_1_PENDING_SLASH) => {},
		_ => {
			return Err(Mismatch(
				"pool 1's unclaimed_withdrawals or pending_slash is not the value the fix expects",
			))
		},
	}
	*reads += 2;
	let bonded = pallet_staking::Bonded::<Runtime>::get(&agent)
		.and_then(pallet_staking::Ledger::<Runtime>::get)
		.ok_or(Mismatch("pool 1's bonded account has no staking ledger"))?
		.total;
	if surplus(&ledger, bonded) != Some(POOL_1_SURPLUS) {
		return Err(Mismatch(
			"pool 1's ledger does not exceed its bonded stake by the expected amount",
		));
	}
	*reads += 1;
	let no_era = SubPoolsStorage::<Runtime>::get(POOL_1_ID)
		.ok_or(Mismatch("pool 1 has no sub-pools"))?
		.no_era;
	if no_era.balance != POOL_1_UNCLAIMED_FIXED {
		return Err(Mismatch(
			"pool 1's era-less sub-pool does not hold the fixed unclaimed_withdrawals",
		));
	}
	if delegated_to(&agent, reads) != ledger.total_delegated {
		return Err(Mismatch("pool 1's delegations do not sum to total_delegated"));
	}
	if pool_1_members_pending_slash(reads) != POOL_1_PENDING_SLASH_FIXED {
		return Err(Mismatch(
			"pool 1's members' pending slashes do not sum to the fixed pending_slash",
		));
	}
	Ok(Pool1::Fix(AgentLedger {
		payee: ledger.payee,
		total_delegated: ledger.total_delegated,
		unclaimed_withdrawals: POOL_1_UNCLAIMED_FIXED,
		// The member's lost 199.999987491 CERE (6Q4PC7vf…, whose withdraw at #21,956,896 released 0) is
		// refunded by a standalone transfer, not by this migration.
		pending_slash: POOL_1_PENDING_SLASH_FIXED,
	}))
}

pub struct FixPool1AgentLedger;

impl OnRuntimeUpgrade for FixPool1AgentLedger {
	fn on_runtime_upgrade() -> Weight {
		let db = <Runtime as frame_system::Config>::DbWeight::get();
		let mut reads = 0u64;
		match pool_1_plan(&mut reads) {
			Ok(Pool1::Fix(fixed)) => {
				Agents::<Runtime>::insert(pool_1_agent(), fixed);
				log::info!(
					target: LOG_TARGET,
					"pool 1 fixed: pending_slash {} -> {}, unclaimed_withdrawals {} -> {}",
					POOL_1_PENDING_SLASH,
					POOL_1_PENDING_SLASH_FIXED,
					POOL_1_UNCLAIMED,
					POOL_1_UNCLAIMED_FIXED
				);
				db.reads_writes(reads, 1)
			},
			Ok(Pool1::Done) => {
				log::info!(target: LOG_TARGET, "pool 1 already fixed; nothing written");
				db.reads(reads)
			},
			Err(Skip::NotMainnet) => {
				log::info!(target: LOG_TARGET, "not Mainnet; pool 1 left as is");
				db.reads(reads)
			},
			Err(Skip::Mismatch(why)) => {
				log::error!(target: LOG_TARGET, "pool 1 ledger fix skipped, nothing written: {}", why);
				db.reads(reads)
			},
		}
	}

	#[cfg(feature = "try-runtime")]
	fn pre_upgrade() -> Result<Vec<u8>, polkadot_sdk::sp_runtime::TryRuntimeError> {
		match pool_1_plan(&mut 0) {
			Err(Skip::NotMainnet) => Ok(Vec::new()),
			Err(Skip::Mismatch(why)) => Err(why.into()),
			Ok(plan) => {
				let ledger =
					Agents::<Runtime>::get(pool_1_agent()).ok_or("agent ledger missing")?;
				log::info!(
					target: LOG_TARGET,
					"pre_upgrade: pool 1 {}",
					if matches!(plan, Pool1::Done) { "already fixed" } else { "will be fixed" }
				);
				Ok((ledger, Balances::total_issuance()).encode())
			},
		}
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(state: Vec<u8>) -> Result<(), polkadot_sdk::sp_runtime::TryRuntimeError> {
		use polkadot_sdk::frame_support::ensure;

		if state.is_empty() {
			return Ok(());
		}
		let (before, issuance): (AgentLedger<Runtime>, Balance) =
			Decode::decode(&mut &state[..]).map_err(|_| "pre_upgrade state does not decode")?;
		let agent = pool_1_agent();
		let ledger = Agents::<Runtime>::get(&agent).ok_or("agent ledger missing")?;
		ensure!(
			ledger.pending_slash == POOL_1_PENDING_SLASH_FIXED,
			"pool 1 pending_slash not fixed"
		);
		ensure!(
			ledger.unclaimed_withdrawals == POOL_1_UNCLAIMED_FIXED,
			"pool 1 unclaimed not fixed"
		);
		ensure!(ledger.total_delegated == before.total_delegated, "pool 1 total_delegated changed");
		ensure!(ledger.payee == before.payee, "pool 1 payee changed");
		let bonded = pallet_staking::Bonded::<Runtime>::get(&agent)
			.and_then(pallet_staking::Ledger::<Runtime>::get)
			.ok_or("pool 1 staking ledger missing")?
			.total;
		ensure!(
			surplus(&ledger, bonded) == Some(POOL_1_SURPLUS_FIXED),
			"pool 1: total_delegated - unclaimed - pending_slash - bonded != 2"
		);
		ensure!(
			delegated_to(&agent, &mut 0) == ledger.total_delegated,
			"pool 1's delegations do not sum to total_delegated"
		);
		ensure!(
			pool_1_members_pending_slash(&mut 0) == ledger.pending_slash,
			"pool 1's members' pending slashes are not covered by pending_slash"
		);
		ensure!(Balances::total_issuance() == issuance, "total issuance changed");
		log::info!(target: LOG_TARGET, "post_upgrade: pool 1 ledger fixed and consistent");
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use polkadot_sdk::frame_support::assert_noop;
	use polkadot_sdk::frame_support::traits::fungible::{Mutate, MutateHold};
	use polkadot_sdk::pallet_delegated_staking::types::Delegation;
	use polkadot_sdk::pallet_nomination_pools::{
		BondedPoolInner, BondedPools, Commission, PoolMember, PoolRoles, PoolState,
	};
	use polkadot_sdk::sp_io::TestExternalities;
	use polkadot_sdk::sp_runtime::{BuildStorage, StateVersion};

	use super::*;

	// Pool 3 on Mainnet at #28,504,532 (spec 73158).
	const D_0: Balance = 7_815_577_504_032_168;
	const P_0: Balance = 55_097_907_326_758;
	const BONDED: Balance = 7_291_290_715_759_602;
	const POOL_POINTS: Balance = 8_098_189_986_110_756;
	const PROXY_AMOUNT: Balance = 78_994_119_992_132;
	// (delegation, points, excess) in MEMBERS order
	const MEMBER_STATE: [(Balance, Balance, Balance); 5] = [
		(2_667_115_494_631_039, 2_940_057_911_249_982, 20_003_363_542_618),
		(46_624_472_953_497, 50_000_000_000_000, 1_606_445_911_251),
		(2_500_000_000_000, 2_500_006_865_181, 249_092_466_750),
		(3_975_955_222_297_163, 3_985_632_067_995_593, 387_449_377_947_791),
		(1_044_388_194_158_337, 1_120_000_000_000_000, 35_984_388_412_026),
	];
	const S: Balance = 445_292_668_280_436;
	const P_1: Balance = 78_984_119_992_130;
	const P_TRUE: Balance = 524_276_788_272_566;
	const DUST: Balance = 2;
	const PAD: Balance = 10 * U_TRUE;

	fn member(i: usize) -> AccountId {
		AccountId::from(MEMBERS[i])
	}

	fn proxy() -> AccountId {
		AccountId::from(PROXY)
	}

	fn treasury() -> AccountId {
		TreasuryAccount::get()
	}

	fn reason() -> RuntimeHoldReason {
		RuntimeHoldReason::DelegatedStaking(DelegationHoldReason::StakingDelegation)
	}

	fn delegate(who: &AccountId, amount: Balance) {
		Balances::set_balance(who, amount + PAD);
		Balances::hold(&reason(), who, amount).unwrap();
		Delegators::<Runtime>::insert(who, Delegation::<Runtime> { agent: agent(), amount });
	}

	fn mainnet() -> TestExternalities {
		let storage = frame_system::GenesisConfig::<Runtime>::default().build_storage().unwrap();
		let mut ext = TestExternalities::new(storage);
		ext.execute_with(|| {
			System::set_block_number(1);
			frame_system::BlockHash::<Runtime>::insert(0, Hash::from(MAINNET_GENESIS));
			let a = agent();
			Balances::set_balance(&treasury(), 1_000 * U_TRUE);
			Agents::<Runtime>::insert(
				&a,
				AgentLedger::<Runtime> {
					payee: pallet_nomination_pools::Pallet::<Runtime>::generate_reward_account(
						POOL_ID,
					),
					total_delegated: D_0,
					unclaimed_withdrawals: U_0,
					pending_slash: P_0,
				},
			);
			pallet_staking::Bonded::<Runtime>::insert(&a, &a);
			pallet_staking::Ledger::<Runtime>::insert(
				&a,
				pallet_staking::StakingLedger::<Runtime>::new(a.clone(), BONDED),
			);
			BondedPools::<Runtime>::insert(
				POOL_ID,
				BondedPoolInner::<Runtime> {
					commission: Commission::default(),
					member_counter: 5,
					points: POOL_POINTS,
					roles: PoolRoles {
						depositor: member(1),
						root: None,
						nominator: None,
						bouncer: None,
					},
					state: PoolState::Open,
				},
			);
			for (i, (amount, points, _)) in MEMBER_STATE.iter().enumerate() {
				delegate(&member(i), *amount);
				PoolMembers::<Runtime>::insert(
					member(i),
					PoolMember::<Runtime> {
						pool_id: POOL_ID,
						points: *points,
						..Default::default()
					},
				);
			}
			delegate(&proxy(), PROXY_AMOUNT);
		});
		ext
	}

	fn root() -> Vec<u8> {
		polkadot_sdk::sp_io::storage::root(StateVersion::V1)
	}

	fn treasury_free() -> Balance {
		Balances::free_balance(treasury())
	}

	fn thursday_ledger(total_delegated: Balance) {
		Agents::<Runtime>::mutate(agent(), |l| {
			let l = l.as_mut().unwrap();
			l.total_delegated = total_delegated;
			l.unclaimed_withdrawals = U_TRUE;
			l.pending_slash = total_delegated - U_TRUE - BONDED;
		});
	}

	fn apply_slash(by: &AccountId, i: usize) {
		pallet_nomination_pools::Pallet::<Runtime>::apply_slash(
			RuntimeOrigin::signed(by.clone()),
			member(i).into(),
		)
		.unwrap();
	}

	fn assert_fixed() {
		let l = Agents::<Runtime>::get(agent()).unwrap();
		assert_eq!(l.unclaimed_withdrawals, U_TRUE);
		assert_eq!(l.pending_slash, 0);
		assert_eq!(l.total_delegated, BONDED + U_TRUE);
		for (i, (amount, _, excess)) in MEMBER_STATE.iter().enumerate() {
			assert_eq!(delegation(&member(i)), amount - excess);
			assert_eq!(delegation(&member(i)), pool_balance(&member(i)));
			assert_eq!(delegation_hold(&member(i)), amount - excess);
			assert_eq!(
				pallet_nomination_pools::Pallet::<Runtime>::api_member_pending_slash(member(i)),
				0
			);
		}
		assert_eq!(delegation(&proxy()), U_TRUE + DUST);
		assert_eq!(delegation_hold(&proxy()), U_TRUE + DUST);
		let sum = Delegators::<Runtime>::iter().fold(0, |s, (_, d)| s + d.amount);
		assert_eq!(sum, l.total_delegated);
	}

	fn assert_skipped(why: &'static str) {
		let before = root();
		let mut reads = 0;
		assert_eq!(plan(&mut reads).unwrap_err(), Skip::Mismatch(why));
		FixPool3AgentLedger::on_runtime_upgrade();
		assert_eq!(root(), before);
	}

	#[test]
	fn mainnet_values_give_the_planned_slashes_and_dust() {
		mainnet().execute_with(|| {
			let p = plan(&mut 0).unwrap();
			assert_eq!(p.dust, DUST);
			assert_eq!(p.member_slashes(), S);
			assert_eq!(p.proxy_slash(), P_1);
			assert_eq!(p.corrected_ledger().pending_slash, P_TRUE);
			for (i, (_, _, excess)) in MEMBER_STATE.iter().enumerate() {
				assert_eq!(
					pallet_nomination_pools::Pallet::<Runtime>::api_member_pending_slash(member(i)),
					*excess
				);
			}
		});
	}

	#[test]
	fn fixes_pool_3_when_thursday_did_not_run() {
		mainnet().execute_with(|| {
			let (treasury, issuance) = (treasury_free(), Balances::total_issuance());
			FixPool3AgentLedger::on_runtime_upgrade();
			assert_fixed();
			assert_eq!(treasury_free(), treasury + P_TRUE);
			assert_eq!(Balances::total_issuance(), issuance);
		});
	}

	#[test]
	fn slashes_only_the_proxy_after_thursday_ran_in_full() {
		mainnet().execute_with(|| {
			thursday_ledger(D_0);
			for i in 0..5 {
				apply_slash(&treasury(), i);
			}
			let treasury = treasury_free();
			assert_eq!(Agents::<Runtime>::get(agent()).unwrap().pending_slash, P_1);
			FixPool3AgentLedger::on_runtime_upgrade();
			assert_fixed();
			assert_eq!(treasury_free(), treasury + P_1);
		});
	}

	#[test]
	fn completes_a_partial_thursday() {
		mainnet().execute_with(|| {
			thursday_ledger(D_0);
			for i in [0, 1, 2, 4] {
				apply_slash(&treasury(), i);
			}
			let treasury = treasury_free();
			FixPool3AgentLedger::on_runtime_upgrade();
			assert_fixed();
			assert_eq!(treasury_free(), treasury + MEMBER_STATE[3].2 + P_1);
		});
	}

	#[test]
	fn recomputes_after_a_third_party_slash_and_a_stale_thursday_ledger() {
		mainnet().execute_with(|| {
			let caller = AccountId::from([7u8; 32]);
			Balances::set_balance(&caller, PAD);
			// on chain the old pending slash saturates to 0 (a defensive log); here it is set to the excess so the
			// same end state is reached without the debug-build defensive panic
			Agents::<Runtime>::mutate(agent(), |l| {
				l.as_mut().unwrap().pending_slash = MEMBER_STATE[3].2
			});
			apply_slash(&caller, 3);
			assert_eq!(
				Agents::<Runtime>::get(agent()).unwrap().total_delegated,
				D_0 - MEMBER_STATE[3].2
			);
			assert_eq!(Agents::<Runtime>::get(agent()).unwrap().pending_slash, 0);
			thursday_ledger(D_0);
			for i in [0, 1, 2, 4] {
				apply_slash(&treasury(), i);
			}
			FixPool3AgentLedger::on_runtime_upgrade();
			assert_fixed();
		});
	}

	#[test]
	fn a_second_run_writes_nothing() {
		mainnet().execute_with(|| {
			FixPool3AgentLedger::on_runtime_upgrade();
			let before = root();
			let weight = FixPool3AgentLedger::on_runtime_upgrade();
			assert_eq!(root(), before);
			let mut reads = 0;
			plan(&mut reads).unwrap();
			assert_eq!(weight, <Runtime as frame_system::Config>::DbWeight::get().reads(reads + 7));
		});
	}

	#[test]
	fn does_nothing_off_mainnet() {
		mainnet().execute_with(|| {
			frame_system::BlockHash::<Runtime>::insert(0, Hash::repeat_byte(1));
			let before = root();
			assert_eq!(plan(&mut 0).unwrap_err(), Skip::NotMainnet);
			FixPool3AgentLedger::on_runtime_upgrade();
			assert_eq!(root(), before);
		});
	}

	#[test]
	fn skips_when_unclaimed_withdrawals_moved() {
		mainnet().execute_with(|| {
			Agents::<Runtime>::mutate(agent(), |l| l.as_mut().unwrap().unclaimed_withdrawals += 1);
			assert_skipped(
				"unclaimed_withdrawals is neither the uncorrected nor the corrected value: a withdraw moved it",
			);
		});
	}

	#[test]
	fn skips_when_the_dust_is_above_the_bound() {
		mainnet().execute_with(|| {
			PoolMembers::<Runtime>::mutate(member(3), |m| m.as_mut().unwrap().points -= 1_200);
			assert_skipped("bonded stake not covered by members' points is above DUST_MAX");
		});
	}

	#[test]
	fn skips_when_members_claim_more_than_is_bonded() {
		mainnet().execute_with(|| {
			PoolMembers::<Runtime>::mutate(member(3), |m| m.as_mut().unwrap().points += 10);
			assert_skipped("pool 3's members claim more than the pool has bonded");
		});
	}

	#[test]
	fn skips_when_the_pool_is_unlocking() {
		mainnet().execute_with(|| {
			pallet_staking::Ledger::<Runtime>::mutate(agent(), |l| {
				let l = l.as_mut().unwrap();
				l.unlocking
					.try_push(pallet_staking::UnlockChunk { value: 1, era: 2_030 })
					.unwrap();
			});
			assert_skipped("pool 3's staking ledger has unlocking chunks");
		});
	}

	#[test]
	fn skips_when_a_seventh_delegator_joined() {
		mainnet().execute_with(|| {
			delegate(&AccountId::from([9u8; 32]), U_TRUE);
			assert_skipped("pool 3's delegators are not exactly the 5 members and the proxy");
		});
	}

	#[test]
	fn reads_the_delegation_hold_by_its_reason() {
		mainnet().execute_with(|| {
			let who = member(4);
			let preimage = RuntimeHoldReason::Preimage(pallet_preimage::HoldReason::Preimage);
			Balances::set_balance(&who, Balances::free_balance(&who) + MEMBER_STATE[4].0);
			Balances::hold(&preimage, &who, MEMBER_STATE[4].0).unwrap();
			Balances::release(
				&reason(),
				&who,
				MEMBER_STATE[4].0 - MEMBER_STATE[4].2 + 1,
				polkadot_sdk::frame_support::traits::tokens::Precision::Exact,
			)
			.unwrap();
			assert_skipped("a member's StakingDelegation hold is below their slash");
		});
	}

	#[test]
	fn a_failure_after_three_slashes_rolls_everything_back() {
		mainnet().execute_with(|| {
			let mut p = plan(&mut 0).unwrap();
			p.members[3].1 = D_0;
			let before = root();
			assert!(with_storage_layer::<u64, DispatchError, _>(|| apply(&p)).is_err());
			assert_eq!(root(), before);
		});
	}

	#[test]
	fn apply_slash_has_nothing_to_take_after_the_fix() {
		mainnet().execute_with(|| {
			FixPool3AgentLedger::on_runtime_upgrade();
			assert_noop!(
				pallet_nomination_pools::Pallet::<Runtime>::apply_slash(
					RuntimeOrigin::signed(treasury()),
					member(3).into(),
				),
				pallet_nomination_pools::Error::<Runtime>::NothingToSlash
			);
		});
	}

	#[test]
	fn reports_the_counted_weight() {
		mainnet().execute_with(|| {
			let mut reads = 0;
			plan(&mut reads).unwrap();
			let weight = FixPool3AgentLedger::on_runtime_upgrade();
			// 1 ledger write, 5 member slashes and the proxy slash
			assert_eq!(
				weight,
				<Runtime as frame_system::Config>::DbWeight::get()
					.reads_writes(reads + 7, 1 + 6 * WRITES_PER_SLASH)
			);
		});
	}
}

#[cfg(test)]
mod pool_1_tests {
	use polkadot_sdk::frame_support::traits::fungible::{Mutate, MutateHold};
	use polkadot_sdk::pallet_delegated_staking::types::Delegation;
	use polkadot_sdk::pallet_nomination_pools::{
		BondedPoolInner, BondedPools, Commission, PoolMember, PoolRoles, PoolState, SubPools,
		UnbondPool,
	};
	use polkadot_sdk::sp_io::TestExternalities;
	use polkadot_sdk::sp_runtime::{BoundedBTreeMap, BuildStorage, StateVersion};
	use polkadot_sdk::sp_std::collections::btree_map::BTreeMap;

	use super::*;

	// Pool 1 on Mainnet at #28,513,398 (spec 73158).
	const D: Balance = 163_776_824_422_319_694;
	const BONDED: Balance = 115_812_430_510_177_299;
	// Written out independently of the code under test.
	const P_BEFORE: Balance = 5_688_039_318_883_064;
	const P_AFTER: Balance = 5_690_039_318_757_970;
	const U_BEFORE: Balance = 42_274_354_593_384_421;
	const U_AFTER: Balance = 42_274_354_593_384_423;
	const NON_MEMBER_AMOUNT: Balance = 2;
	const UNBONDING_ERA: u32 = 1_522;
	const PAD: Balance = 10_000_000_000;

	fn bonded_member() -> AccountId {
		AccountId::from([11u8; 32])
	}

	fn unbonding_member() -> AccountId {
		AccountId::from([12u8; 32])
	}

	fn non_member() -> AccountId {
		AccountId::from([13u8; 32])
	}

	fn delegate(who: &AccountId, amount: Balance) {
		let reason = RuntimeHoldReason::DelegatedStaking(DelegationHoldReason::StakingDelegation);
		Balances::set_balance(who, amount + PAD);
		Balances::hold(&reason, who, amount).unwrap();
		Delegators::<Runtime>::insert(who, Delegation::<Runtime> { agent: pool_1_agent(), amount });
	}

	// One member bonded with all the pool's points, one with an era-less claim, one non-member delegator:
	// the members' pending slashes sum to P_AFTER and the delegations to D.
	fn mainnet() -> TestExternalities {
		let storage = frame_system::GenesisConfig::<Runtime>::default().build_storage().unwrap();
		let mut ext = TestExternalities::new(storage);
		ext.execute_with(|| {
			System::set_block_number(1);
			frame_system::BlockHash::<Runtime>::insert(0, Hash::from(MAINNET_GENESIS));
			let a = pool_1_agent();
			Agents::<Runtime>::insert(
				&a,
				AgentLedger::<Runtime> {
					payee: pallet_nomination_pools::Pallet::<Runtime>::generate_reward_account(
						POOL_1_ID,
					),
					total_delegated: D,
					unclaimed_withdrawals: U_BEFORE,
					pending_slash: P_BEFORE,
				},
			);
			pallet_staking::Bonded::<Runtime>::insert(&a, &a);
			pallet_staking::Ledger::<Runtime>::insert(
				&a,
				pallet_staking::StakingLedger::<Runtime>::new(a.clone(), BONDED),
			);
			BondedPools::<Runtime>::insert(
				POOL_1_ID,
				BondedPoolInner::<Runtime> {
					commission: Commission::default(),
					member_counter: 2,
					points: BONDED,
					roles: PoolRoles {
						depositor: bonded_member(),
						root: None,
						nominator: None,
						bouncer: None,
					},
					state: PoolState::Open,
				},
			);
			PoolMembers::<Runtime>::insert(
				bonded_member(),
				PoolMember::<Runtime> { pool_id: POOL_1_ID, points: BONDED, ..Default::default() },
			);
			let unbonding: BoundedBTreeMap<_, _, _> =
				BTreeMap::from([(UNBONDING_ERA, U_AFTER)]).try_into().unwrap();
			PoolMembers::<Runtime>::insert(
				unbonding_member(),
				PoolMember::<Runtime> {
					pool_id: POOL_1_ID,
					points: 0,
					unbonding_eras: unbonding,
					..Default::default()
				},
			);
			SubPoolsStorage::<Runtime>::insert(
				POOL_1_ID,
				SubPools::<Runtime> {
					no_era: UnbondPool::<Runtime> { points: U_AFTER, balance: U_AFTER },
					with_era: Default::default(),
				},
			);
			delegate(&bonded_member(), BONDED + P_AFTER);
			delegate(&unbonding_member(), U_AFTER);
			delegate(&non_member(), NON_MEMBER_AMOUNT);
		});
		ext
	}

	fn root() -> Vec<u8> {
		polkadot_sdk::sp_io::storage::root(StateVersion::V1)
	}

	fn ledger() -> AgentLedger<Runtime> {
		Agents::<Runtime>::get(pool_1_agent()).unwrap()
	}

	fn assert_skipped(why: &'static str) {
		let before = root();
		assert_eq!(pool_1_plan(&mut 0).unwrap_err(), Skip::Mismatch(why));
		FixPool1AgentLedger::on_runtime_upgrade();
		assert_eq!(root(), before);
	}

	#[test]
	fn the_test_state_matches_mainnet() {
		mainnet().execute_with(|| {
			assert_eq!(BONDED + P_AFTER + U_AFTER + NON_MEMBER_AMOUNT, D);
			assert_eq!(D - U_BEFORE - P_BEFORE - BONDED, 1_999_999_874_910);
			assert_eq!(
				pallet_nomination_pools::Pallet::<Runtime>::api_member_pending_slash(
					bonded_member()
				),
				P_AFTER
			);
		});
	}

	#[test]
	fn fixes_pool_1_ledger_to_the_exact_values() {
		mainnet().execute_with(|| {
			let (payee, issuance) = (ledger().payee, Balances::total_issuance());
			FixPool1AgentLedger::on_runtime_upgrade();
			let l = ledger();
			assert_eq!(l.pending_slash, P_AFTER);
			assert_eq!(l.unclaimed_withdrawals, U_AFTER);
			assert_eq!(l.total_delegated, D);
			assert_eq!(l.payee, payee);
			assert_eq!(D - l.unclaimed_withdrawals - l.pending_slash - BONDED, 2);
			assert_eq!(Balances::total_issuance(), issuance);
		});
	}

	#[test]
	fn moves_no_balance() {
		mainnet().execute_with(|| {
			let who = [bonded_member(), unbonding_member(), non_member()];
			let before: Vec<_> =
				who.iter().map(|w| (Balances::free_balance(w), delegation_hold(w))).collect();
			FixPool1AgentLedger::on_runtime_upgrade();
			let after: Vec<_> =
				who.iter().map(|w| (Balances::free_balance(w), delegation_hold(w))).collect();
			assert_eq!(after, before);
		});
	}

	#[test]
	fn a_second_run_writes_nothing() {
		mainnet().execute_with(|| {
			FixPool1AgentLedger::on_runtime_upgrade();
			let before = root();
			assert!(matches!(pool_1_plan(&mut 0), Ok(Pool1::Done)));
			FixPool1AgentLedger::on_runtime_upgrade();
			assert_eq!(root(), before);
		});
	}

	#[test]
	fn does_nothing_off_mainnet() {
		mainnet().execute_with(|| {
			frame_system::BlockHash::<Runtime>::insert(0, Hash::repeat_byte(1));
			let before = root();
			assert_eq!(pool_1_plan(&mut 0).unwrap_err(), Skip::NotMainnet);
			FixPool1AgentLedger::on_runtime_upgrade();
			assert_eq!(root(), before);
		});
	}

	#[test]
	fn skips_when_pending_slash_moved() {
		mainnet().execute_with(|| {
			Agents::<Runtime>::mutate(pool_1_agent(), |l| l.as_mut().unwrap().pending_slash -= 1);
			assert_skipped(
				"pool 1's unclaimed_withdrawals or pending_slash is not the value the fix expects",
			);
		});
	}

	#[test]
	fn skips_when_unclaimed_withdrawals_moved() {
		mainnet().execute_with(|| {
			Agents::<Runtime>::mutate(pool_1_agent(), |l| {
				l.as_mut().unwrap().unclaimed_withdrawals += 1
			});
			assert_skipped(
				"pool 1's unclaimed_withdrawals or pending_slash is not the value the fix expects",
			);
		});
	}

	#[test]
	fn skips_when_only_one_of_the_two_values_is_fixed() {
		mainnet().execute_with(|| {
			Agents::<Runtime>::mutate(pool_1_agent(), |l| {
				l.as_mut().unwrap().unclaimed_withdrawals = U_AFTER
			});
			assert_skipped(
				"pool 1's unclaimed_withdrawals or pending_slash is not the value the fix expects",
			);
		});
	}

	#[test]
	fn skips_when_the_bonded_stake_changed() {
		mainnet().execute_with(|| {
			pallet_staking::Ledger::<Runtime>::mutate(pool_1_agent(), |l| {
				l.as_mut().unwrap().total += 1
			});
			assert_skipped(
				"pool 1's ledger does not exceed its bonded stake by the expected amount",
			);
		});
	}

	#[test]
	fn skips_when_the_era_less_sub_pool_differs() {
		mainnet().execute_with(|| {
			SubPoolsStorage::<Runtime>::mutate(POOL_1_ID, |s| {
				s.as_mut().unwrap().no_era.balance -= 1
			});
			assert_skipped(
				"pool 1's era-less sub-pool does not hold the fixed unclaimed_withdrawals",
			);
		});
	}

	#[test]
	fn skips_when_the_delegations_do_not_sum_to_total_delegated() {
		mainnet().execute_with(|| {
			delegate(&AccountId::from([14u8; 32]), 1);
			assert_skipped("pool 1's delegations do not sum to total_delegated");
		});
	}

	#[test]
	fn skips_when_the_members_pending_slashes_differ() {
		mainnet().execute_with(|| {
			BondedPools::<Runtime>::mutate(POOL_1_ID, |p| p.as_mut().unwrap().points += 1_000);
			assert_skipped(
				"pool 1's members' pending slashes do not sum to the fixed pending_slash",
			);
		});
	}

	#[test]
	fn reports_the_counted_weight() {
		mainnet().execute_with(|| {
			let mut reads = 0;
			pool_1_plan(&mut reads).unwrap();
			let weight = FixPool1AgentLedger::on_runtime_upgrade();
			assert_eq!(
				weight,
				<Runtime as frame_system::Config>::DbWeight::get().reads_writes(reads, 1)
			);
		});
	}

	#[cfg(feature = "try-runtime")]
	#[test]
	fn the_try_runtime_checks_pass_on_the_first_and_second_run() {
		mainnet().execute_with(|| {
			for _ in 0..2 {
				let state = FixPool1AgentLedger::pre_upgrade().unwrap();
				FixPool1AgentLedger::on_runtime_upgrade();
				FixPool1AgentLedger::post_upgrade(state).unwrap();
			}
		});
	}
}
