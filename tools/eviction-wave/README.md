# eviction-wave

Builds the eviction wave and reads it back. It never signs or submits.

`build` reads `Staking::Validators` at the finalized head and a census (`tools/census`). It encodes, against the
chain's live metadata, `sudo(utility.batch([sudo_as(controller(s), Staking::chill()) …]))` for every intention
`s` not in the census's `u_now`, with `controller(s)` from `Staking::Bonded`, and records the call's blake2-256
hash. It refuses a census without `expected` or with an empty `u_now`, since either would chill every intention.
There is no `force_new_era`.

`readback` judges a finalized block that includes the signed wave. A planned stash counts as chilled only if its
item emitted `Sudo::SudoAsDone(Ok)` and the stash is no longer in `Staking::Validators`. Every other planned
stash goes on the resubmission list. It also checks that every `u_now` stash is still a validator.

```
cargo build --release --locked
./target/release/eviction-wave --rpc wss://<rpc node> build --census census-<session>.json --out plan.json
./target/release/eviction-wave --rpc wss://<rpc node> readback --plan plan.json --block <hash> --out readback.json
```

`examples/submit_local.rs` signs a plan's exact bytes with the //Alice dev key, for local test nets only.

This crate is standalone: it is not a member of the node workspace and has its own `Cargo.lock`.
