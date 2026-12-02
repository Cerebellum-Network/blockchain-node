# dead-voters

Read-only reader of S_dead: the GRANDPA voters missing from the prevotes of every one of the last N (≥ 5) closed
rounds on every polled node, mapped to their stashes through `Session::KeyOwner`, minus the stashes a census
(`tools/census`) saw live on release R.

It polls `grandpa_roundState` on two or more of our nodes. A round counts once it is closed (a later round is
that node's best). Block authorship is not used. It flags a disagreement above 10% between nodes
(|A Δ B| / |A ∪ B|).

While at least a third of the voters are offline, no round completes. The best round then never advances, and
S_dead cannot be formed: the tool reports `complete: false` and exits non-zero.

```
cargo build --release --locked
./target/release/dead-voters --rpc ws://127.0.0.1:<tunnel 1> --rpc ws://127.0.0.1:<tunnel 2> \
  --census census-<session>.json --out s-dead.json
```

This crate is standalone: it is not a member of the node workspace and has its own `Cargo.lock`.
