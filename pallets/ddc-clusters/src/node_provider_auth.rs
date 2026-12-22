use codec::{DecodeAll, Encode};
use ddc_primitives::{NodePubKey, NodeType};
#[cfg(any(feature = "runtime-benchmarks", test))]
use hex_literal::hex;
use polkadot_sdk::frame_support::weights::Weight;
use polkadot_sdk::sp_core::crypto::UncheckedFrom;
#[cfg(any(feature = "runtime-benchmarks", test))]
use polkadot_sdk::sp_runtime::traits::Hash;
use polkadot_sdk::sp_runtime::traits::Zero;
use polkadot_sdk::sp_std::prelude::Vec;
#[cfg(any(feature = "runtime-benchmarks", test))]
use polkadot_sdk::sp_std::vec;

use crate::Config;

/// ink! 4.x selector for the "is_authorized" message, equals to the first four bytes of the
/// blake2("is_authorized"). See also: https://use.ink/basics/selectors#selector-calculation/,
/// https://use.ink/macros-attributes/selector/.
const INK_SELECTOR_IS_AUTHORIZED: [u8; 4] = [0x96, 0xb0, 0x45, 0x3e];

/// The maximum weight the cluster's auth contract call may consume. `join_cluster` declares it on
/// top of its benchmarked weight and charges only what the call used.
pub const EXTENSION_CALL_GAS_LIMIT: Weight = Weight::from_parts(50_000_000_000, 1024 * 1024);

/// The weight the test and benchmark helpers give to deploying and configuring a contract.
#[cfg(any(feature = "runtime-benchmarks", test))]
const DEPLOY_GAS_LIMIT: Weight = Weight::from_parts(5_000_000_000_000, 0).set_proof_size(u64::MAX);

pub struct NodeProviderAuthContract<T: Config> {
	pub contract_id: T::AccountId,
	caller_id: T::AccountId,
}

impl<T: Config> NodeProviderAuthContract<T>
where
	T::AccountId: UncheckedFrom<T::Hash> + AsRef<[u8]>,
{
	/// Asks the contract whether the node may join. Returns the answer and the weight the call
	/// consumed, which is reported whether or not the call succeeded. The query must not write:
	/// a call that needs a storage deposit fails.
	pub fn is_authorized(
		&self,
		node_provider_id: T::AccountId,
		node_pub_key: NodePubKey,
		node_type: NodeType,
	) -> (Result<bool, NodeProviderAuthContractError>, Weight) {
		let call_data = {
			// is_authorized(node_provider: AccountId, node: Vec<u8>, node_variant: u8) -> bool
			let args: ([u8; 4], T::AccountId, Vec<u8>, u8) = (
				INK_SELECTOR_IS_AUTHORIZED,
				node_provider_id,
				/* remove the first byte* added by SCALE */
				node_pub_key.encode()[1..].to_vec(),
				node_type.into(),
			);
			args.encode()
		};

		let outcome = polkadot_sdk::pallet_contracts::Pallet::<T>::bare_call(
			self.caller_id.clone(),
			self.contract_id.clone(),
			Default::default(),
			EXTENSION_CALL_GAS_LIMIT,
			Some(Zero::zero()),
			call_data,
			polkadot_sdk::pallet_contracts::DebugInfo::Skip,
			polkadot_sdk::pallet_contracts::CollectEvents::Skip,
			polkadot_sdk::pallet_contracts::Determinism::Enforced,
		);

		// An ink! message answers `Result<bool, LangError>`. Only `Ok(true)` from a call that did
		// not revert authorizes the node.
		let is_authorized = outcome
			.result
			.map(|output| {
				!output.did_revert()
					&& matches!(Result::<bool, u8>::decode_all(&mut &output.data[..]), Ok(Ok(true)))
			})
			.map_err(|_| NodeProviderAuthContractError::ContractCallFailed);

		(is_authorized, outcome.gas_consumed)
	}

	#[allow(dead_code)] //FIXME: remove this after fixing benchmark
	#[cfg(any(feature = "runtime-benchmarks", test))]
	pub fn deploy_contract(
		&self,
		caller_id: T::AccountId,
	) -> Result<Self, NodeProviderAuthContractError> {
		pub const CTOR_SELECTOR: [u8; 4] = hex!("9bae9d5e");

		fn encode_constructor() -> Vec<u8> {
			CTOR_SELECTOR.to_vec()
		}

		// Load the contract code.
		let wasm = &include_bytes!("./test_data/node_provider_auth_white_list.wasm")[..];
		let _wasm_hash = <T as polkadot_sdk::frame_system::Config>::Hashing::hash(wasm);
		let contract_args = encode_constructor();

		// upload and instantiate the contract
		let code_hash = polkadot_sdk::pallet_contracts::Pallet::<T>::bare_upload_code(
			caller_id.clone(),
			wasm.to_vec(),
			None,
			polkadot_sdk::pallet_contracts::Determinism::Enforced,
		)
		.unwrap()
		.code_hash;

		// Deploy the contract.
		let contract_id = polkadot_sdk::pallet_contracts::Pallet::<T>::bare_instantiate(
			caller_id.clone(),
			Default::default(),
			DEPLOY_GAS_LIMIT,
			None,
			polkadot_sdk::pallet_contracts::Code::Existing(code_hash),
			contract_args,
			vec![],
			polkadot_sdk::pallet_contracts::DebugInfo::Skip,
			polkadot_sdk::pallet_contracts::CollectEvents::Skip,
		)
		.result
		.map_err(|_| NodeProviderAuthContractError::ContractDeployFailed)?
		.account_id;

		Ok(Self::new(contract_id, caller_id))
	}

	#[allow(dead_code)] //FIXME: remove this after fixing benchmark
	#[cfg(any(feature = "runtime-benchmarks", test))]
	pub fn authorize_node(
		&self,
		node_pub_key: NodePubKey,
	) -> Result<bool, NodeProviderAuthContractError> {
		pub const ADD_DDC_NODE_SELECTOR: [u8; 4] = hex!("7a04093d");

		let call_data = {
			// is_authorized(node_provider: AccountId, node: Vec<u8>, node_variant: u8) -> bool
			let args: ([u8; 4], Vec<u8>) =
				(ADD_DDC_NODE_SELECTOR, node_pub_key.encode()[1..].to_vec());
			args.encode()
		};

		let _ = polkadot_sdk::pallet_contracts::Pallet::<T>::bare_call(
			self.caller_id.clone(),
			self.contract_id.clone(),
			Default::default(),
			DEPLOY_GAS_LIMIT,
			None,
			call_data,
			polkadot_sdk::pallet_contracts::DebugInfo::Skip,
			polkadot_sdk::pallet_contracts::CollectEvents::Skip,
			polkadot_sdk::pallet_contracts::Determinism::Enforced,
		)
		.result
		.map_err(|_| NodeProviderAuthContractError::NodeAuthorizationNotSuccessful)?;

		Ok(true)
	}

	pub fn new(contract_id: T::AccountId, caller_id: T::AccountId) -> Self {
		Self { contract_id, caller_id }
	}
}

pub enum NodeProviderAuthContractError {
	ContractCallFailed,
	ContractDeployFailed,
	NodeAuthorizationNotSuccessful,
}
