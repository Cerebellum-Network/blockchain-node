//! Corrects nomination pools 3 and 1's DelegatedStaking agent ledgers on Mainnet. Both run as steps of the
//! Mainnet switch, so they run once, on the switch, and never on a later upgrade.
//!
//! Pool 3's September 2025 staking slashes reached the pool but not DelegatedStaking. Thursday's Root batch
//! corrected the agent ledger and slashed the members; what is left is the pending slash its keyless proxy
//! delegator holds. The migration recomputes `pending_slash` as `total_delegated - unclaimed - bonded`, slashes
//! every delegator whose delegation exceeds their pool balance by that excess (rounding only, at most
//! `ROUNDING_MAX`), then slashes the proxy by the residual pending slash, so `pending_slash` ends at 0 with
//! `total_delegated - unclaimed == bonded`. The proxy keeps `U_TRUE`, the stake no member's points cover, and
//! whatever members' floored balances exceed their delegations by. All slashes go to the Treasury (no reporter).
//!
//! Pool 1's `pending_slash` is short by `POOL_1_MISSING_SLASH`: a member's claim withdrawn before DelegatedStaking
//! saw withdrawals was later slashed to the Treasury and taken off `pending_slash`, though no staking slash caused
//! it. And `unclaimed_withdrawals` is `POOL_1_SUB_POOL_SURPLUS` below the sub-pools it pays out. The guard matches
//! the gaps between the ledger and the pool, which ordinary pool activity leaves unchanged apart from members'
//! rounding, and the write adds the missing amounts without moving any balance.
//!
//! Guarded, never panics: on any mismatch it logs an error and writes nothing. Pool 3's writes and an exact
//! post-check run in one storage layer, so a failed check rolls every write back. Mainnet only (genesis hash).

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
/// `unclaimed_withdrawals` as the agent ledger held it before Thursday's correction.
pub const U_0: Balance = 2_145_824_100_091_334;
/// The pool's true `unclaimed_withdrawals`: 1 CERE that left staking and was never released.
pub const U_TRUE: Balance = 10_000_000_000;
/// Bonded stake no member's points cover (points-to-balance rounding). It stays with the proxy.
pub const DUST_MAX: Balance = 1_000;
/// The most a delegator's delegation may differ from their floored pool balance by: each join and unbond moves a
/// member's balance by a planck or two.
pub const ROUNDING_MAX: Balance = 1_000;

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
	/// (delegator, delegation, pool balance) of every pool member that delegates to the agent.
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

	/// What the members' delegations exceed their pool balances by: slashed.
	pub fn member_slashes(&self) -> Balance {
		self.members
			.iter()
			.fold(0, |s, (_, a, b)| s.saturating_add(a.saturating_sub(*b)))
	}

	/// What the members' pool balances exceed their delegations by: backed by the proxy.
	pub fn members_shortfall(&self) -> Balance {
		self.members
			.iter()
			.fold(0, |s, (_, a, b)| s.saturating_add(b.saturating_sub(*a)))
	}

	/// What the proxy keeps.
	pub fn proxy_keeps(&self) -> Balance {
		U_TRUE.saturating_add(self.dust).saturating_add(self.members_shortfall())
	}

	/// The pending slash left for the proxy after the member slashes.
	pub fn proxy_slash(&self) -> Balance {
		self.proxy_delegation.saturating_sub(self.proxy_keeps())
	}

	pub fn corrected_ledger(&self) -> AgentLedger<Runtime> {
		let delegated = self.delegated();
		let unclaimed = self.ledger.unclaimed_withdrawals;
		AgentLedger {
			payee: self.ledger.payee.clone(),
			total_delegated: delegated,
			unclaimed_withdrawals: unclaimed,
			pending_slash: delegated.saturating_sub(unclaimed).saturating_sub(self.bonded),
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

fn is_mainnet(reads: &mut u64) -> bool {
	*reads += 1;
	frame_system::BlockHash::<Runtime>::get(0) == Hash::from(MAINNET_GENESIS)
}

/// The guard. Counts its reads into `reads`.
pub fn plan(reads: &mut u64) -> Result<Plan, Skip> {
	use Skip::Mismatch;

	if !is_mainnet(reads) {
		return Err(Skip::NotMainnet);
	}
	let agent = agent();
	*reads += 1;
	let ledger = Agents::<Runtime>::get(&agent)
		.ok_or(Mismatch("pool 3's bonded account is not a DelegatedStaking agent"))?;
	let unclaimed = ledger.unclaimed_withdrawals;
	if unclaimed == U_0 {
		return Err(Mismatch("unclaimed_withdrawals is back at its uncorrected value"));
	}
	if unclaimed < U_TRUE {
		return Err(Mismatch("unclaimed_withdrawals is below U_TRUE"));
	}
	*reads += 2;
	let bonded = pallet_staking::Bonded::<Runtime>::get(&agent)
		.and_then(pallet_staking::Ledger::<Runtime>::get)
		.ok_or(Mismatch("pool 3's bonded account has no staking ledger"))?
		.total;

	let mut delegators: Vec<(AccountId, Balance)> = Vec::new();
	for (who, d) in Delegators::<Runtime>::iter() {
		*reads += 1;
		if d.agent == agent {
			delegators.push((who, d.amount));
		}
	}
	let proxy = AccountId::from(PROXY);
	let proxy_delegation = delegators
		.iter()
		.find(|(w, _)| *w == proxy)
		.map(|(_, a)| *a)
		.ok_or(Mismatch("pool 3's proxy is not a delegator"))?;
	let known: Vec<AccountId> = MEMBERS.iter().map(|k| AccountId::from(*k)).collect();

	let mut members = Vec::new();
	for who in &known {
		*reads += 1 + READS_PER_POOL_BALANCE;
		let member = PoolMembers::<Runtime>::get(who).filter(|m| m.pool_id == POOL_ID);
		let delegation = delegators.iter().find(|(w, _)| w == who).map(|(_, a)| *a);
		match (member, delegation) {
			(Some(m), Some(a)) => members.push((who.clone(), a, m.total_balance())),
			(None, None) => {},
			_ => {
				return Err(Mismatch(
					"a known member is a pool 3 member or a delegator to it, not both",
				))
			},
		}
	}
	for (who, a) in &delegators {
		if *who == proxy || known.contains(who) {
			continue;
		}
		*reads += 1 + READS_PER_POOL_BALANCE;
		let member = PoolMembers::<Runtime>::get(who)
			.filter(|m| m.pool_id == POOL_ID)
			.ok_or(Mismatch("a delegator to pool 3 is not a pool 3 member"))?;
		members.push((who.clone(), *a, member.total_balance()));
	}
	let delegated = delegators.iter().fold(0u128, |s, (_, a)| s.saturating_add(*a));
	if delegated != ledger.total_delegated {
		return Err(Mismatch("pool 3's delegations do not sum to total_delegated"));
	}
	if members.iter().any(|(_, a, b)| a.abs_diff(*b) > ROUNDING_MAX) {
		return Err(Mismatch(
			"a delegator's delegation differs from their pool balance by more than ROUNDING_MAX",
		));
	}

	let claimed = members.iter().fold(0u128, |s, (_, _, b)| s.saturating_add(*b));
	let dust = bonded
		.checked_add(unclaimed - U_TRUE)
		.and_then(|backing| backing.checked_sub(claimed))
		.ok_or(Mismatch("pool 3's members claim more than the pool backs"))?;
	if dust > DUST_MAX {
		return Err(Mismatch("bonded stake not covered by members' points is above DUST_MAX"));
	}
	let plan = Plan { agent, ledger, bonded, members, proxy, proxy_delegation, dust };
	if proxy_delegation < plan.proxy_keeps() {
		return Err(Mismatch(
			"the proxy's delegation does not cover U_TRUE, the dust and the members' shortfall",
		));
	}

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
	if residual != plan.proxy_slash() {
		return Err(DispatchError::Other("the residual pending slash is not the proxy's slash"));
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
	if plan.members.iter().any(|(w, a, b)| delegation(w) != *a.min(b)) {
		return Err(DispatchError::Other(
			"post-check: a member's delegation is not the lower of it and their pool balance",
		));
	}
	if delegation(&plan.proxy) != plan.proxy_keeps() {
		return Err(DispatchError::Other("post-check: the proxy does not keep what it backs"));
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
					"pool 3 fixed: members slashed {}, proxy slashed {}, dust {}, members' shortfall {}, {} writes",
					plan.member_slashes(),
					plan.proxy_slash(),
					plan.dust,
					plan.members_shortfall(),
					writes
				);
				// the post-check re-reads the ledger twice and every delegation
				db.reads_writes(reads + 2 + plan.members.len() as u64 + 1, writes)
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
					"pre_upgrade: members slash {}, proxy slash {}, dust {}, members' shortfall {}",
					plan.member_slashes(),
					plan.proxy_slash(),
					plan.dust,
					plan.members_shortfall()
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
		let unclaimed = plan.ledger.unclaimed_withdrawals;
		ensure!(ledger.unclaimed_withdrawals == unclaimed, "unclaimed_withdrawals changed");
		ensure!(ledger.pending_slash == 0, "pending_slash != 0");
		ensure!(ledger.payee == plan.ledger.payee, "payee changed");
		ensure!(
			ledger.total_delegated == plan.bonded + unclaimed,
			"total_delegated - unclaimed_withdrawals != bonded"
		);
		let staking = pallet_staking::Bonded::<Runtime>::get(&plan.agent)
			.and_then(pallet_staking::Ledger::<Runtime>::get)
			.ok_or("staking ledger missing")?;
		ensure!(staking.total == plan.bonded, "staking ledger changed");
		for (who, a, b) in &plan.members {
			ensure!(
				delegation(who) == *a.min(b),
				"a member's delegation is not the lower of it and their pool balance"
			);
			ensure!(pool_balance(who) == *b, "a member's pool balance changed");
		}
		ensure!(
			delegation(&plan.proxy) == plan.proxy_keeps(),
			"the proxy does not keep U_TRUE, the dust and the members' shortfall"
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
/// `total_delegated - unclaimed_withdrawals - pending_slash - bonded` before the fix: the missing slash, the sub-pool
/// surplus, and 4 planck of uncovered stake less 6 planck a non-member delegates' worth of rounding.
pub const POOL_1_GAP: Balance = 1_999_999_874_910;
/// The members' pending slashes less `pending_slash` before the fix.
pub const POOL_1_MISSING_SLASH: Balance = 1_999_999_874_906;
/// The sub-pools less unlocking stake and `unclaimed_withdrawals` before the fix.
pub const POOL_1_SUB_POOL_SURPLUS: Balance = 2;

pub fn pool_1_agent() -> AccountId {
	pallet_nomination_pools::Pallet::<Runtime>::generate_bonded_account(POOL_1_ID)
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

/// Pool 1's ledger and its gaps to the pool.
#[derive(Clone, Encode, Decode, RuntimeDebug)]
pub struct Pool1State {
	pub ledger: AgentLedger<Runtime>,
	/// `total_delegated - unclaimed_withdrawals - pending_slash - bonded`: exact under pool activity.
	pub gap: i128,
	/// The members' pending slashes less `pending_slash`: moves by members' rounding.
	pub missing_slash: i128,
	/// The sub-pools less unlocking stake and `unclaimed_withdrawals`: exact under pool activity.
	pub sub_pool_surplus: i128,
	pub members_pending_slash: Balance,
	pub members: u32,
	pub delegated: Balance,
}

fn signed(x: Balance) -> i128 {
	i128::try_from(x).unwrap_or(i128::MAX)
}

/// Reads pool 1's state. Counts its reads.
pub fn pool_1_state(reads: &mut u64) -> Result<Pool1State, Skip> {
	use Skip::Mismatch;

	if !is_mainnet(reads) {
		return Err(Skip::NotMainnet);
	}
	let agent = pool_1_agent();
	*reads += 1;
	let ledger = Agents::<Runtime>::get(&agent)
		.ok_or(Mismatch("pool 1's bonded account is not a DelegatedStaking agent"))?;
	*reads += 2;
	let staking = pallet_staking::Bonded::<Runtime>::get(&agent)
		.and_then(pallet_staking::Ledger::<Runtime>::get)
		.ok_or(Mismatch("pool 1's bonded account has no staking ledger"))?;
	let unlocking = staking.unlocking.iter().fold(0u128, |s, c| s.saturating_add(c.value));
	*reads += 1;
	let sub_pools = SubPoolsStorage::<Runtime>::get(POOL_1_ID)
		.map(|p| p.with_era.values().fold(p.no_era.balance, |s, e| s.saturating_add(e.balance)))
		.unwrap_or_default();
	let (mut members_pending_slash, mut members) = (0u128, 0u32);
	for (who, member) in PoolMembers::<Runtime>::iter() {
		*reads += 1;
		if member.pool_id == POOL_1_ID {
			*reads += 2 + READS_PER_POOL_BALANCE;
			members += 1;
			members_pending_slash = members_pending_slash.saturating_add(
				pallet_nomination_pools::Pallet::<Runtime>::api_member_pending_slash(who),
			);
		}
	}
	let delegated = delegated_to(&agent, reads);
	let (d, u, p) = (
		signed(ledger.total_delegated),
		signed(ledger.unclaimed_withdrawals),
		signed(ledger.pending_slash),
	);
	Ok(Pool1State {
		gap: d - u - p - signed(staking.total),
		missing_slash: signed(members_pending_slash) - p,
		sub_pool_surplus: signed(sub_pools) - signed(unlocking) - u,
		ledger,
		members_pending_slash,
		members,
		delegated,
	})
}

/// The most of the missing slash the fix records: more would take the gap below 0.
fn pool_1_slash_cap() -> i128 {
	signed(POOL_1_MISSING_SLASH) + signed(POOL_1_SUB_POOL_SURPLUS)
}

#[derive(RuntimeDebug)]
pub enum Pool1 {
	/// Every check passed: write `ledger`, which adds `added_slash` to `pending_slash` and the sub-pool surplus to
	/// `unclaimed_withdrawals`.
	Fix { ledger: AgentLedger<Runtime>, added_slash: Balance },
	/// The ledger already holds the fix.
	Done,
}

/// The pool 1 guard on a state read by `pool_1_state`.
pub fn pool_1_plan(state: &Pool1State) -> Result<Pool1, Skip> {
	use Skip::Mismatch;

	let rounding = signed(ROUNDING_MAX) + i128::from(state.members);
	if state.sub_pool_surplus == 0
		&& (0..=signed(POOL_1_SUB_POOL_SURPLUS) + rounding).contains(&state.gap)
		&& (-rounding..=signed(ROUNDING_MAX) - signed(POOL_1_SUB_POOL_SURPLUS))
			.contains(&state.missing_slash)
	{
		return Ok(Pool1::Done);
	}
	if state.gap != signed(POOL_1_GAP) {
		return Err(Mismatch(
			"pool 1's total_delegated - unclaimed - pending_slash - bonded is not the expected gap",
		));
	}
	if state.sub_pool_surplus != signed(POOL_1_SUB_POOL_SURPLUS) {
		return Err(Mismatch(
			"pool 1's sub-pools do not exceed its unlocking and unclaimed stake by the expected amount",
		));
	}
	let missing = signed(POOL_1_MISSING_SLASH);
	if !(missing - rounding..=missing + signed(ROUNDING_MAX)).contains(&state.missing_slash) {
		return Err(Mismatch(
			"pool 1's members' pending slashes are outside the expected band over pending_slash",
		));
	}
	if state.delegated != state.ledger.total_delegated {
		return Err(Mismatch("pool 1's delegations do not sum to total_delegated"));
	}
	let added_slash = Balance::try_from(state.missing_slash.min(pool_1_slash_cap()))
		.map_err(|_| Mismatch("pool 1's missing slash is negative"))?;
	let ledger = &state.ledger;
	Ok(Pool1::Fix {
		ledger: AgentLedger {
			payee: ledger.payee.clone(),
			total_delegated: ledger.total_delegated,
			unclaimed_withdrawals: ledger.unclaimed_withdrawals + POOL_1_SUB_POOL_SURPLUS,
			// The member's lost 199.999987491 CERE (6Q4PC7vf…, whose withdraw at #21,956,896 released 0) is
			// refunded by a standalone transfer, not by this migration.
			pending_slash: ledger.pending_slash + added_slash,
		},
		added_slash,
	})
}

pub struct FixPool1AgentLedger;

impl OnRuntimeUpgrade for FixPool1AgentLedger {
	fn on_runtime_upgrade() -> Weight {
		let db = <Runtime as frame_system::Config>::DbWeight::get();
		let mut reads = 0u64;
		let plan = pool_1_state(&mut reads)
			.and_then(|state| pool_1_plan(&state).map(|plan| (state.ledger, plan)));
		match plan {
			Ok((before, Pool1::Fix { ledger, .. })) => {
				log::info!(
					target: LOG_TARGET,
					"pool 1 fixed: pending_slash {} -> {}, unclaimed_withdrawals {} -> {}",
					before.pending_slash,
					ledger.pending_slash,
					before.unclaimed_withdrawals,
					ledger.unclaimed_withdrawals
				);
				Agents::<Runtime>::insert(pool_1_agent(), ledger);
				db.reads_writes(reads, 1)
			},
			Ok((_, Pool1::Done)) => {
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
		let state = match pool_1_state(&mut 0) {
			Err(Skip::NotMainnet) => return Ok(Vec::new()),
			Err(Skip::Mismatch(why)) => return Err(why.into()),
			Ok(state) => state,
		};
		let fixing = match pool_1_plan(&state) {
			Err(Skip::NotMainnet) => return Ok(Vec::new()),
			Err(Skip::Mismatch(why)) => return Err(why.into()),
			Ok(plan) => matches!(plan, Pool1::Fix { .. }),
		};
		log::info!(
			target: LOG_TARGET,
			"pre_upgrade: pool 1 {}, gap {}, missing slash {}, sub-pool surplus {}",
			if fixing { "will be fixed" } else { "already fixed" },
			state.gap,
			state.missing_slash,
			state.sub_pool_surplus
		);
		Ok((fixing, state, Balances::total_issuance()).encode())
	}

	#[cfg(feature = "try-runtime")]
	fn post_upgrade(encoded: Vec<u8>) -> Result<(), polkadot_sdk::sp_runtime::TryRuntimeError> {
		use polkadot_sdk::frame_support::ensure;

		if encoded.is_empty() {
			return Ok(());
		}
		let (fixing, before, issuance): (bool, Pool1State, Balance) =
			Decode::decode(&mut &encoded[..]).map_err(|_| "pre_upgrade state does not decode")?;
		let after = pool_1_state(&mut 0).map_err(|_| "pool 1 state unreadable after the fix")?;
		let (b, a) = (&before.ledger, &after.ledger);
		ensure!(a.total_delegated == b.total_delegated, "pool 1 total_delegated changed");
		ensure!(a.payee == b.payee, "pool 1 payee changed");
		ensure!(Balances::total_issuance() == issuance, "total issuance changed");
		ensure!(
			after.delegated == a.total_delegated,
			"pool 1's delegations do not sum to total_delegated"
		);
		if !fixing {
			ensure!(a.encode() == b.encode(), "pool 1's fixed ledger changed");
			return Ok(());
		}
		let added = before.missing_slash.min(pool_1_slash_cap());
		ensure!(
			a.unclaimed_withdrawals == b.unclaimed_withdrawals + POOL_1_SUB_POOL_SURPLUS,
			"pool 1 unclaimed_withdrawals did not take the sub-pool surplus"
		);
		ensure!(
			signed(a.pending_slash) == signed(b.pending_slash) + added,
			"pool 1 pending_slash did not take the missing slash"
		);
		ensure!(
			after.sub_pool_surplus == 0,
			"pool 1's sub-pools still exceed unlocking and unclaimed"
		);
		ensure!(
			after.gap == (pool_1_slash_cap() - before.missing_slash).max(0),
			"pool 1's gap after the fix is not the expected rounding"
		);
		ensure!(
			after.missing_slash <= 0
				|| after.missing_slash == before.missing_slash - pool_1_slash_cap(),
			"pool 1's members' pending slashes are not covered by pending_slash"
		);
		log::info!(target: LOG_TARGET, "post_upgrade: pool 1 ledger fixed and consistent");
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use polkadot_sdk::frame_support::assert_noop;
	use polkadot_sdk::frame_support::traits::fungible::{Mutate, MutateHold};
	use polkadot_sdk::frame_support::traits::tokens::Precision;
	use polkadot_sdk::pallet_delegated_staking::types::Delegation;
	use polkadot_sdk::pallet_nomination_pools::{
		BondedPoolInner, BondedPools, Commission, PoolMember, PoolRoles, PoolState,
	};
	use polkadot_sdk::sp_io::TestExternalities;
	use polkadot_sdk::sp_runtime::{BuildStorage, StateVersion};

	use super::*;

	// Pool 3 on Mainnet at #28,504,532 (spec 73158), before Thursday's batch.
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
	// After Thursday's batch: total_delegated and the proxy's pending slash.
	const D_1: Balance = 7_370_284_835_751_732;
	const P_1: Balance = 78_984_119_992_130;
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

	/// Moves `who`'s delegation by `by` (and the ledger's total with it), as rounding leaves it.
	fn shift_delegation(who: &AccountId, by: i128) {
		let d = delegation(who);
		if by > 0 {
			Balances::hold(&reason(), who, by as Balance).unwrap();
		} else {
			Balances::release(&reason(), who, (-by) as Balance, Precision::Exact).unwrap();
		}
		let amount = (d as i128 + by) as Balance;
		Delegators::<Runtime>::insert(who, Delegation::<Runtime> { agent: agent(), amount });
		Agents::<Runtime>::mutate(agent(), |l| {
			let l = l.as_mut().unwrap();
			l.total_delegated = (l.total_delegated as i128 + by) as Balance;
			l.pending_slash = (l.pending_slash as i128 + by) as Balance;
		});
	}

	/// Pool 3 before Thursday's batch.
	fn before_thursday() -> TestExternalities {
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

	/// Pool 3 as Mainnet holds it now: Thursday's ledger and the five member slashes applied.
	fn mainnet() -> TestExternalities {
		let mut ext = before_thursday();
		ext.execute_with(|| {
			Agents::<Runtime>::mutate(agent(), |l| {
				let l = l.as_mut().unwrap();
				l.unclaimed_withdrawals = U_TRUE;
				l.pending_slash = D_0 - U_TRUE - BONDED;
			});
			for i in 0..5 {
				pallet_nomination_pools::Pallet::<Runtime>::apply_slash(
					RuntimeOrigin::signed(treasury()),
					member(i).into(),
				)
				.unwrap();
			}
		});
		ext
	}

	fn root() -> Vec<u8> {
		polkadot_sdk::sp_io::storage::root(StateVersion::V1)
	}

	fn treasury_free() -> Balance {
		Balances::free_balance(treasury())
	}

	/// The books after the fix, whatever moved before it.
	fn assert_fixed(p: &Plan) {
		let l = Agents::<Runtime>::get(agent()).unwrap();
		assert_eq!(l.pending_slash, 0);
		assert_eq!(l.unclaimed_withdrawals, p.ledger.unclaimed_withdrawals);
		assert_eq!(l.total_delegated - l.unclaimed_withdrawals, p.bonded);
		for (who, a, b) in &p.members {
			assert_eq!(delegation(who), *a.min(b));
			assert_eq!(delegation_hold(who), *a.min(b));
		}
		assert_eq!(delegation(&proxy()), U_TRUE + p.dust + p.members_shortfall());
		let sum = Delegators::<Runtime>::iter().fold(0, |s, (_, d)| s + d.amount);
		assert_eq!(sum, l.total_delegated);
	}

	fn fix_and_check() -> Plan {
		let p = plan(&mut 0).unwrap();
		let treasury = treasury_free();
		FixPool3AgentLedger::on_runtime_upgrade();
		assert_fixed(&p);
		assert_eq!(treasury_free(), treasury + p.member_slashes() + p.proxy_slash());
		p
	}

	fn assert_skipped(why: &'static str) {
		let before = root();
		assert_eq!(plan(&mut 0).unwrap_err(), Skip::Mismatch(why));
		FixPool3AgentLedger::on_runtime_upgrade();
		assert_eq!(root(), before);
	}

	#[test]
	fn the_test_state_matches_mainnet_after_thursday() {
		mainnet().execute_with(|| {
			let l = Agents::<Runtime>::get(agent()).unwrap();
			assert_eq!(
				(l.total_delegated, l.unclaimed_withdrawals, l.pending_slash),
				(D_1, U_TRUE, P_1)
			);
			let p = plan(&mut 0).unwrap();
			assert_eq!(p.dust, DUST);
			assert_eq!(p.member_slashes(), 0);
			assert_eq!(p.members_shortfall(), 0);
			assert_eq!(p.proxy_slash(), P_1);
			assert_eq!(p.corrected_ledger().pending_slash, P_1);
		});
	}

	#[test]
	fn slashes_the_proxy_by_its_pending_slash() {
		mainnet().execute_with(|| {
			let issuance = Balances::total_issuance();
			let p = fix_and_check();
			assert_eq!(p.proxy_slash(), P_1);
			assert_eq!(delegation(&proxy()), U_TRUE + DUST);
			assert_eq!(Balances::total_issuance(), issuance);
		});
	}

	#[test]
	fn slashes_a_member_whose_delegation_rounds_above_their_balance() {
		mainnet().execute_with(|| {
			shift_delegation(&member(2), 1);
			let p = fix_and_check();
			assert_eq!(p.member_slashes(), 1);
			assert_eq!(delegation(&member(2)), pool_balance(&member(2)));
		});
	}

	#[test]
	fn the_proxy_backs_a_member_whose_balance_rounds_above_their_delegation() {
		mainnet().execute_with(|| {
			shift_delegation(&member(0), -1);
			let p = fix_and_check();
			assert_eq!(p.members_shortfall(), 1);
			assert_eq!(delegation(&proxy()), U_TRUE + DUST + 1);
		});
	}

	#[test]
	fn accepts_a_new_member() {
		mainnet().execute_with(|| {
			let (who, amount) = (AccountId::from([9u8; 32]), 100 * U_TRUE);
			let points = POOL_POINTS * amount / BONDED;
			delegate(&who, amount);
			PoolMembers::<Runtime>::insert(
				&who,
				PoolMember::<Runtime> { pool_id: POOL_ID, points, ..Default::default() },
			);
			BondedPools::<Runtime>::mutate(POOL_ID, |p| p.as_mut().unwrap().points += points);
			pallet_staking::Ledger::<Runtime>::mutate(agent(), |l| {
				let l = l.as_mut().unwrap();
				l.total += amount;
				l.active += amount;
			});
			Agents::<Runtime>::mutate(agent(), |l| l.as_mut().unwrap().total_delegated += amount);
			let p = fix_and_check();
			assert_eq!(p.members.len(), 6);
			assert_eq!(delegation(&who), amount.min(pool_balance(&who)));
		});
	}

	#[test]
	fn accepts_a_member_who_left() {
		mainnet().execute_with(|| {
			let who = member(2);
			let (a, points) = (delegation(&who), MEMBER_STATE[2].1);
			Balances::release(&reason(), &who, a, Precision::Exact).unwrap();
			Delegators::<Runtime>::remove(&who);
			PoolMembers::<Runtime>::remove(&who);
			BondedPools::<Runtime>::mutate(POOL_ID, |p| p.as_mut().unwrap().points -= points);
			pallet_staking::Ledger::<Runtime>::mutate(agent(), |l| {
				let l = l.as_mut().unwrap();
				l.total -= a;
				l.active -= a;
			});
			Agents::<Runtime>::mutate(agent(), |l| l.as_mut().unwrap().total_delegated -= a);
			let p = fix_and_check();
			assert_eq!(p.members.len(), 4);
		});
	}

	#[test]
	fn keeps_withdrawn_stake_in_unclaimed_withdrawals() {
		mainnet().execute_with(|| {
			// a member's unbonded chunk withdrawn from staking, not yet claimed by the member
			let (who, chunk) = (member(4), 5 * U_TRUE);
			let points = POOL_POINTS * chunk / BONDED;
			PoolMembers::<Runtime>::mutate(&who, |m| {
				let m = m.as_mut().unwrap();
				m.points -= points;
				m.unbonding_eras.try_insert(1, points).unwrap();
			});
			let withdrawn = BONDED * points / POOL_POINTS;
			BondedPools::<Runtime>::mutate(POOL_ID, |p| p.as_mut().unwrap().points -= points);
			let mut sub = polkadot_sdk::pallet_nomination_pools::SubPools::<Runtime>::default();
			sub.with_era
				.try_insert(
					1,
					polkadot_sdk::pallet_nomination_pools::UnbondPool {
						points,
						balance: withdrawn,
					},
				)
				.unwrap();
			SubPoolsStorage::<Runtime>::insert(POOL_ID, sub);
			pallet_staking::Ledger::<Runtime>::mutate(agent(), |l| {
				let l = l.as_mut().unwrap();
				l.total -= withdrawn;
				l.active -= withdrawn;
			});
			Agents::<Runtime>::mutate(agent(), |l| {
				l.as_mut().unwrap().unclaimed_withdrawals += withdrawn
			});
			let p = fix_and_check();
			assert_eq!(p.ledger.unclaimed_withdrawals, U_TRUE + withdrawn);
		});
	}

	#[test]
	fn a_second_run_writes_nothing() {
		mainnet().execute_with(|| {
			FixPool3AgentLedger::on_runtime_upgrade();
			let before = root();
			FixPool3AgentLedger::on_runtime_upgrade();
			assert_eq!(root(), before);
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
	fn skips_when_thursday_was_reverted() {
		before_thursday().execute_with(|| {
			assert_skipped("unclaimed_withdrawals is back at its uncorrected value");
		});
	}

	#[test]
	fn skips_when_unclaimed_withdrawals_is_below_u_true() {
		mainnet().execute_with(|| {
			Agents::<Runtime>::mutate(agent(), |l| l.as_mut().unwrap().unclaimed_withdrawals -= 1);
			assert_skipped("unclaimed_withdrawals is below U_TRUE");
		});
	}

	#[test]
	fn skips_when_a_member_was_not_slashed_on_thursday() {
		before_thursday().execute_with(|| {
			Agents::<Runtime>::mutate(agent(), |l| {
				l.as_mut().unwrap().unclaimed_withdrawals = U_TRUE
			});
			assert_skipped(
				"a delegator's delegation differs from their pool balance by more than ROUNDING_MAX",
			);
		});
	}

	#[test]
	fn skips_when_a_delegation_is_more_than_rounding_above_the_balance() {
		mainnet().execute_with(|| {
			shift_delegation(&member(1), ROUNDING_MAX as i128 + 1);
			assert_skipped(
				"a delegator's delegation differs from their pool balance by more than ROUNDING_MAX",
			);
		});
	}

	#[test]
	fn skips_when_a_delegation_is_more_than_rounding_below_the_balance() {
		mainnet().execute_with(|| {
			shift_delegation(&member(1), -(ROUNDING_MAX as i128) - 1);
			assert_skipped(
				"a delegator's delegation differs from their pool balance by more than ROUNDING_MAX",
			);
		});
	}

	#[test]
	fn skips_when_the_dust_is_above_the_bound() {
		mainnet().execute_with(|| {
			// unlocking stake no member's claim covers
			pallet_staking::Ledger::<Runtime>::mutate(agent(), |l| {
				l.as_mut().unwrap().total += DUST_MAX
			});
			assert_skipped("bonded stake not covered by members' points is above DUST_MAX");
		});
	}

	#[test]
	fn skips_when_members_claim_more_than_is_backed() {
		mainnet().execute_with(|| {
			pallet_staking::Ledger::<Runtime>::mutate(agent(), |l| l.as_mut().unwrap().total -= 3);
			assert_skipped("pool 3's members claim more than the pool backs");
		});
	}

	#[test]
	fn skips_when_a_delegator_is_not_a_pool_member() {
		mainnet().execute_with(|| {
			delegate(&AccountId::from([9u8; 32]), U_TRUE);
			assert_skipped("a delegator to pool 3 is not a pool 3 member");
		});
	}

	#[test]
	fn skips_when_a_known_member_left_the_pool_but_still_delegates() {
		mainnet().execute_with(|| {
			PoolMembers::<Runtime>::remove(member(2));
			assert_skipped("a known member is a pool 3 member or a delegator to it, not both");
		});
	}

	#[test]
	fn skips_when_the_proxy_is_gone() {
		mainnet().execute_with(|| {
			Delegators::<Runtime>::remove(proxy());
			assert_skipped("pool 3's proxy is not a delegator");
		});
	}

	#[test]
	fn skips_when_total_delegated_is_above_the_delegations() {
		mainnet().execute_with(|| {
			Agents::<Runtime>::mutate(agent(), |l| l.as_mut().unwrap().total_delegated += 1);
			assert_skipped("pool 3's delegations do not sum to total_delegated");
		});
	}

	#[test]
	fn skips_when_total_delegated_is_below_the_delegations() {
		mainnet().execute_with(|| {
			Agents::<Runtime>::mutate(agent(), |l| l.as_mut().unwrap().total_delegated -= 1);
			assert_skipped("pool 3's delegations do not sum to total_delegated");
		});
	}

	#[test]
	fn reads_the_delegation_hold_by_its_reason() {
		mainnet().execute_with(|| {
			let who = proxy();
			let preimage = RuntimeHoldReason::Preimage(pallet_preimage::HoldReason::Preimage);
			Balances::set_balance(&who, Balances::free_balance(&who) + PROXY_AMOUNT);
			Balances::hold(&preimage, &who, PROXY_AMOUNT).unwrap();
			Balances::release(&reason(), &who, U_TRUE + DUST + 1, Precision::Exact).unwrap();
			assert_skipped("the proxy's StakingDelegation hold is below its slash");
		});
	}

	#[test]
	fn a_failed_post_check_rolls_everything_back() {
		mainnet().execute_with(|| {
			shift_delegation(&member(2), 1);
			let mut p = plan(&mut 0).unwrap();
			p.dust += 1;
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
			// Thursday left the ledger right, so only the proxy slash writes; the post-check reads the ledger twice
			// and 6 delegations
			assert_eq!(
				weight,
				<Runtime as frame_system::Config>::DbWeight::get()
					.reads_writes(reads + 8, WRITES_PER_SLASH)
			);
		});
	}

	#[cfg(feature = "try-runtime")]
	#[test]
	fn the_try_runtime_checks_pass_with_rounding_on_both_sides() {
		mainnet().execute_with(|| {
			shift_delegation(&member(0), -1);
			shift_delegation(&member(3), 2);
			let state = FixPool3AgentLedger::pre_upgrade().unwrap();
			FixPool3AgentLedger::on_runtime_upgrade();
			FixPool3AgentLedger::post_upgrade(state).unwrap();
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

	// Pool 1 on Mainnet at #28,513,398 (spec 73158). Written out independently of the code under test.
	const D: Balance = 163_776_824_422_319_694;
	const BONDED: Balance = 115_812_430_510_177_299;
	const P_BEFORE: Balance = 5_688_039_318_883_064;
	const P_AFTER: Balance = 5_690_039_318_757_970;
	const U_BEFORE: Balance = 42_274_354_593_384_421;
	const U_AFTER: Balance = 42_274_354_593_384_423;
	const NON_MEMBER_AMOUNT: Balance = 2;
	const UNBONDING_ERA: u32 = 1_522;
	const PAD: Balance = 10_000_000_000;
	// the two test members, for the rounding band
	const N: Balance = 2;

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

	fn state() -> Pool1State {
		pool_1_state(&mut 0).unwrap()
	}

	fn gap() -> i128 {
		let l = ledger();
		(l.total_delegated - l.unclaimed_withdrawals - l.pending_slash) as i128 - BONDED as i128
	}

	/// Moves the bonded member's floored balance by changing the pool's points, as joins and unbonds do.
	fn move_pending_slash_by(points: i128) {
		BondedPools::<Runtime>::mutate(POOL_1_ID, |p| {
			let p = p.as_mut().unwrap();
			p.points = (p.points as i128 + points) as Balance;
		});
	}

	fn assert_skipped(why: &'static str) {
		let before = root();
		assert_eq!(pool_1_plan(&state()).unwrap_err(), Skip::Mismatch(why));
		FixPool1AgentLedger::on_runtime_upgrade();
		assert_eq!(root(), before);
	}

	#[test]
	fn the_test_state_matches_mainnet() {
		mainnet().execute_with(|| {
			assert_eq!(BONDED + P_AFTER + U_AFTER + NON_MEMBER_AMOUNT, D);
			let s = state();
			assert_eq!(
				(s.gap, s.missing_slash, s.sub_pool_surplus),
				(1_999_999_874_910, 1_999_999_874_906, 2)
			);
			assert_eq!(s.members_pending_slash, P_AFTER);
			assert_eq!(s.members, N as u32);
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
			assert_eq!(gap(), 2);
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
	fn records_the_members_pending_slashes_when_rounding_lowered_them() {
		mainnet().execute_with(|| {
			move_pending_slash_by(-500);
			let m = state().missing_slash;
			assert!(m < 1_999_999_874_906);
			FixPool1AgentLedger::on_runtime_upgrade();
			assert_eq!(ledger().pending_slash, state().members_pending_slash);
			assert_eq!(ledger().unclaimed_withdrawals, U_AFTER);
			assert_eq!(gap(), 2 + (1_999_999_874_906 - m));
		});
	}

	#[test]
	fn caps_the_recorded_slash_so_the_gap_stays_non_negative() {
		mainnet().execute_with(|| {
			move_pending_slash_by(500);
			assert!(state().missing_slash >= 1_999_999_874_906 + 3);
			FixPool1AgentLedger::on_runtime_upgrade();
			assert_eq!(ledger().pending_slash, P_BEFORE + 1_999_999_874_906 + 2);
			assert_eq!(gap(), 0);
		});
	}

	#[test]
	fn a_second_run_writes_nothing() {
		mainnet().execute_with(|| {
			FixPool1AgentLedger::on_runtime_upgrade();
			let before = root();
			assert!(matches!(pool_1_plan(&state()), Ok(Pool1::Done)));
			FixPool1AgentLedger::on_runtime_upgrade();
			assert_eq!(root(), before);
		});
	}

	#[test]
	fn does_nothing_off_mainnet() {
		mainnet().execute_with(|| {
			frame_system::BlockHash::<Runtime>::insert(0, Hash::repeat_byte(1));
			let before = root();
			assert_eq!(pool_1_state(&mut 0).unwrap_err(), Skip::NotMainnet);
			FixPool1AgentLedger::on_runtime_upgrade();
			assert_eq!(root(), before);
		});
	}

	#[test]
	fn skips_when_the_members_pending_slashes_are_above_the_band() {
		mainnet().execute_with(|| {
			move_pending_slash_by(ROUNDING_MAX as i128 + 10);
			assert_skipped(
				"pool 1's members' pending slashes are outside the expected band over pending_slash",
			);
		});
	}

	#[test]
	fn skips_when_the_members_pending_slashes_are_below_the_band() {
		mainnet().execute_with(|| {
			move_pending_slash_by(-((ROUNDING_MAX + N) as i128) - 10);
			assert_skipped(
				"pool 1's members' pending slashes are outside the expected band over pending_slash",
			);
		});
	}

	#[test]
	fn skips_when_pending_slash_moved_by_one_planck() {
		mainnet().execute_with(|| {
			Agents::<Runtime>::mutate(pool_1_agent(), |l| l.as_mut().unwrap().pending_slash += 1);
			assert_skipped(
				"pool 1's total_delegated - unclaimed - pending_slash - bonded is not the expected gap",
			);
		});
	}

	#[test]
	fn skips_when_pending_slash_moved_by_more_than_the_band() {
		mainnet().execute_with(|| {
			Agents::<Runtime>::mutate(pool_1_agent(), |l| {
				l.as_mut().unwrap().pending_slash -= ROUNDING_MAX + N + 1
			});
			assert_skipped(
				"pool 1's total_delegated - unclaimed - pending_slash - bonded is not the expected gap",
			);
		});
	}

	#[test]
	fn skips_when_the_bonded_stake_moved_by_one_planck() {
		mainnet().execute_with(|| {
			pallet_staking::Ledger::<Runtime>::mutate(pool_1_agent(), |l| {
				l.as_mut().unwrap().total += 1
			});
			assert_skipped(
				"pool 1's total_delegated - unclaimed - pending_slash - bonded is not the expected gap",
			);
		});
	}

	#[test]
	fn skips_when_total_delegated_moved_by_one_planck() {
		mainnet().execute_with(|| {
			Agents::<Runtime>::mutate(pool_1_agent(), |l| l.as_mut().unwrap().total_delegated += 1);
			assert_skipped(
				"pool 1's total_delegated - unclaimed - pending_slash - bonded is not the expected gap",
			);
		});
	}

	#[test]
	fn skips_when_a_sub_pool_moved_by_one_planck() {
		mainnet().execute_with(|| {
			SubPoolsStorage::<Runtime>::mutate(POOL_1_ID, |s| {
				s.as_mut().unwrap().no_era.balance += 1
			});
			assert_skipped(
				"pool 1's sub-pools do not exceed its unlocking and unclaimed stake by the expected amount",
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
	fn reports_the_counted_weight() {
		mainnet().execute_with(|| {
			let mut reads = 0;
			pool_1_plan(&pool_1_state(&mut reads).unwrap()).unwrap();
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

	#[cfg(feature = "try-runtime")]
	#[test]
	fn the_try_runtime_checks_pass_with_the_cap() {
		mainnet().execute_with(|| {
			move_pending_slash_by(500);
			let state = FixPool1AgentLedger::pre_upgrade().unwrap();
			FixPool1AgentLedger::on_runtime_upgrade();
			FixPool1AgentLedger::post_upgrade(state).unwrap();
		});
	}
}
