# census

Read-only census of the client each validator intention runs.

At the finalized block it reads `Staking::Validators` and each stash's authority-discovery key from
`Session::NextKeys`, looks up the stash's signed authority-discovery record in the DHT, checks it as the node
does (signed by that key; every address names one peer; the peer signature, when present, is by that peer),
dials the peer and reads its identify agent.

It submits nothing, never listens, and never dials a denied IP (49.12.35.203 always, plus `--deny-ip`), checked
after DNS resolution. It writes `census-<session>.json` with, per stash, only `stash`, `peer_id`, `agent` and
`time`, plus `u_now`: the stashes whose client version (the agent up to the first `" ("`, i.e. without the
node name) equals `--release-client`. Peer addresses are used to dial and never written out.

```
cargo build --release --locked
./target/release/census \
  --rpc wss://<rpc node> \
  --bootnode /dns4/<host>/tcp/30333/p2p/<peer id> \
  --release-client 'Cere Node/v<version>-<commit>' \
  --out-dir <dir>
```

This crate is standalone: it is not a member of the node workspace and has its own `Cargo.lock`.
