# contingency

T-8: the finality contingencies, encoded for each metadata given and decoded back through the same metadata, plus
the GRANDPA set-id read-back. It never signs or submits.

- C2a: `sudo(utility.force_batch([sudo_as(controller(s), Staking::chill()) for s in S_dead,
  Staking::force_new_era()]))`, the same bytes `tools/dead-voters` emits.
- C2b: `sudo(Grandpa::note_stalled(delay, best_finalized_block_number))` (delay defaults to 100).

```
cargo build --release --locked
./target/release/contingency encode --metadata old=mainnet.hex --metadata new=hw.hex \
  --stash 0x<s1> --stash 0x<s2> --best-finalized <n> --out encodings.json
./target/release/contingency set-id --rpc ws://127.0.0.1:<port>
```

`--metadata label=path` takes the hex `state_getMetadata` returns. `--rpc` adds the live node's metadata as
`live`. Each encoding is decoded back as that metadata's RuntimeCall, consuming every byte, and written out with
its blake2-256 hash. `set-id` prints the finalized number, `Grandpa::CurrentSetId`, `Stalled` and
`PendingChange`.

This crate is standalone: it is not a member of the node workspace and has its own `Cargo.lock`.
