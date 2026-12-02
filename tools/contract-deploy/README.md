# contract-deploy

Encodes and reads back T-5: deploying the customer-deposit contract, then pointing the cluster's protocol params
at it. It never signs or submits.

- `instantiate --code <wasm> --expected-code-hash <h> --deployer <acct> --cluster-id <20 bytes> --unlock-delay <n>`
  refuses unless blake2-256 of the code equals `h` (no other code is deployed). It dry-runs
  `ContractsApi_instantiate` for the gas, the storage deposit and the new contract's address, and encodes
  `Contracts::instantiate_with_code` for the deployer to sign. The constructor is `new(cluster_id,
  unlock_delay_blocks)`, with ink!'s default selector. The dry run fails while the runtime's contracts are
  disabled, so it cannot be prepared before E.
- `params --cluster-id <id> --contract <addr>` reads the live `DdcClusters::ClustersGovParams(cluster)` and
  replaces only `customer_deposit_contract` (the call replaces the whole struct). It refuses unless exactly that
  field differs, then encodes `sudo(DdcClustersGov::update_cluster_protocol(cluster, params))`. `--from-defaults`
  builds the params from type defaults instead, as a negative control. Against non-default live params, it is
  refused.
- `readback` checks that the contract exists with the expected code hash, and that the params changed in exactly
  `customer_deposit_contract`, now equal to the contract.
- `balance --contract <addr> --account <acct>` dry-runs `DdcBalancesFetcher::get_balance` (`0xa40735c6`).

```
cargo build --release --locked
./target/release/contract-deploy --rpc wss://<rpc node> instantiate --code customer_deposit.wasm \
  --expected-code-hash 0x<testnet code hash> --deployer 0x<acct> --cluster-id 0x<id> --unlock-delay <n> --out i.json
./target/release/contract-deploy --rpc wss://<rpc node> params --cluster-id 0x<id> --contract 0x<addr> --out p.json
```

The examples (`setup_local`, `submit_local`, `deposit_local`) are for local test nets only.

This crate is standalone: it is not a member of the node workspace and has its own `Cargo.lock`.
