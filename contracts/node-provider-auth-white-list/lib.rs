#![cfg_attr(not(feature = "std"), no_std, no_main)]

/// Authorizes nodes to join a DDC cluster from a list of node public keys kept by the admin.
/// pallet-ddc-clusters calls `is_authorized` when a node provider joins the cluster.
#[ink::contract]
mod node_provider_auth_white_list {
	use ink::{prelude::vec::Vec, storage::Mapping};

	type NodePubKey = Vec<u8>;
	type NodeType = u8;

	#[ink(storage)]
	pub struct WhiteListAuthContract {
		admin: AccountId,
		list: Mapping<NodePubKey, bool>,
	}

	#[derive(Debug, PartialEq, Eq)]
	#[ink::scale_derive(Encode, Decode, TypeInfo)]
	pub enum Error {
		OnlyAdmin,
	}

	pub type Result<T> = core::result::Result<T, Error>;

	impl Default for WhiteListAuthContract {
		fn default() -> Self {
			Self::new()
		}
	}

	impl WhiteListAuthContract {
		/// The caller becomes the admin.
		#[ink(constructor)]
		pub fn new() -> Self {
			Self { admin: Self::env().caller(), list: Mapping::new() }
		}

		/// Whether the node may join the cluster. The selector is the one pallet-ddc-clusters
		/// calls.
		#[ink(message, selector = 0x96b0453e)]
		pub fn is_authorized(
			&self,
			_node_provider: AccountId,
			node_pub_key: NodePubKey,
			_node_variant: NodeType,
		) -> bool {
			self.has_node_pub_key(node_pub_key)
		}

		#[ink(message)]
		pub fn add_node_pub_key(&mut self, node_pub_key: NodePubKey) -> Result<()> {
			self.ensure_admin()?;
			self.list.insert(node_pub_key, &true);
			Ok(())
		}

		#[ink(message)]
		pub fn remove_node_pub_key(&mut self, node_pub_key: NodePubKey) -> Result<()> {
			self.ensure_admin()?;
			self.list.remove(node_pub_key);
			Ok(())
		}

		#[ink(message)]
		pub fn has_node_pub_key(&self, node_pub_key: NodePubKey) -> bool {
			self.list.contains(node_pub_key)
		}

		#[ink(message)]
		pub fn get_admin(&self) -> AccountId {
			self.admin
		}

		fn ensure_admin(&self) -> Result<()> {
			if self.env().caller() != self.admin {
				return Err(Error::OnlyAdmin);
			}
			Ok(())
		}
	}

	#[cfg(test)]
	mod tests {
		use super::*;

		fn accounts() -> ink::env::test::DefaultAccounts<ink::env::DefaultEnvironment> {
			ink::env::test::default_accounts::<ink::env::DefaultEnvironment>()
		}

		fn set_caller(caller: AccountId) {
			ink::env::test::set_caller::<ink::env::DefaultEnvironment>(caller);
		}

		#[ink::test]
		fn the_deployer_is_the_admin() {
			set_caller(accounts().alice);
			let contract = WhiteListAuthContract::new();

			assert_eq!(contract.get_admin(), accounts().alice);
		}

		#[ink::test]
		fn a_listed_node_is_authorized_until_it_is_removed() {
			set_caller(accounts().alice);
			let mut contract = WhiteListAuthContract::new();
			let node = vec![1u8; 32];

			assert!(!contract.is_authorized(accounts().bob, node.clone(), 1));
			assert_eq!(contract.add_node_pub_key(node.clone()), Ok(()));
			assert!(contract.is_authorized(accounts().bob, node.clone(), 1));
			assert!(contract.has_node_pub_key(node.clone()));
			assert_eq!(contract.remove_node_pub_key(node.clone()), Ok(()));
			assert!(!contract.is_authorized(accounts().bob, node, 1));
		}

		#[ink::test]
		fn only_the_admin_changes_the_list() {
			set_caller(accounts().alice);
			let mut contract = WhiteListAuthContract::new();
			let node = vec![2u8; 32];
			assert_eq!(contract.add_node_pub_key(node.clone()), Ok(()));

			set_caller(accounts().bob);
			assert_eq!(contract.add_node_pub_key(vec![3u8; 32]), Err(Error::OnlyAdmin));
			assert_eq!(contract.remove_node_pub_key(node.clone()), Err(Error::OnlyAdmin));
			assert!(contract.has_node_pub_key(node));
			assert!(!contract.has_node_pub_key(vec![3u8; 32]));
		}
	}
}
