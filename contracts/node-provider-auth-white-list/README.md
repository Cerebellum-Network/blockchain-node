# Node Provider Auth White List Contract

The authorization contract a DDC cluster names in its `node_provider_auth_contract` parameter. When a node provider calls
`join_cluster`, pallet-ddc-clusters calls the contract's `is_authorized` message (selector `0x96b0453e`) and lets the node
join only if the answer is `true`.

The contract keeps a list of node public keys. The account that deploys it is the admin, and only the admin adds or removes
keys (`add_node_pub_key`, `remove_node_pub_key`). `has_node_pub_key` and `get_admin` read the state.

Ported to ink! 5 from https://github.com/Cerebellum-Network/ddc-node-provider-auth-contracts (`white_list`, ink! 4.2).

### Build ink! Contract

```sh
cargo contract build --release
```

The pallet tests use the built contract: copy `target/ink/node_provider_auth_white_list.wasm` to
`pallets/ddc-clusters/src/test_data/node_provider_auth_white_list.wasm` after changing the contract.
