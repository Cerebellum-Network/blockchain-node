# dead-voters

Read-only reader of S_dead from `grandpa_roundState` on our nodes, in two modes selected by observation.

- **NORMAL** (rounds completing): the voters missing from the prevotes of every one of the last N (≥ 5) closed
  rounds on every observer, mapped to stashes through `Session::KeyOwner`, minus the stashes a census
  (`tools/census`) saw live on release R, with a flag when observers disagree by more than 10%. For watching,
  not for C2a.
- **STALLED** (no round completing): declared only when, on at least two observers, the best round and set id
  are unchanged, the finalized head has not advanced, the finality lag exceeds 50 blocks, and all of that has
  held for at least 10 minutes and 20 polls. A shorter window is refused.
  - Shape P (the frozen round's prevote weight is below the threshold): candidates are the voters missing from
    its prevotes. Shape C (prevote weight at or above the threshold): live voters precommit once a prevote-GHOST
    exists, so candidates are the voters missing from its precommits. This includes voters that died after
    prevoting. A shape that changes inside the window, or differs between observers, is never automatic.
  - Candidates must be missing at every poll on every observer. A candidate is excluded if a census inside the
    window shows it on R, if it authored a block since E (`--e-block`), or if any observer saw it vote in the
    shape's phase.
  - The C2a call (chill S_dead + `force_new_era`) is marked automatic only if α (|S_dead| ≤ half the
    authorities), β (the remaining prevoters exceed 2/3 of the remaining set) and γ (the observers' candidate
    sets agree exactly) all hold.
  - Otherwise the output directory is the human-decision pack: raw round-state dumps per node per poll, the
    census and authorship tables, each candidate's reasons, the post-removal numbers, and the encoded C2a for
    exactly S_dead with its hash.
  - "Stalled, no missing voters" is reported separately, so nobody chills validators when C2a cannot help.

Nothing is ever signed or submitted.

```
cargo build --release --locked
./target/release/dead-voters --rpc ws://127.0.0.1:<tunnel 1> --rpc ws://127.0.0.1:<tunnel 2> \
  --census census-<session>.json --e-block <first block of the upgraded runtime> --out-dir <dir>
```

This crate is standalone: it is not a member of the node workspace and has its own `Cargo.lock`.
