# census

Read-only census of the client each validator intention runs.

At the finalized block it reads `Staking::Validators` and each stash's authority-discovery key from
`Session::NextKeys`, looks up the stash's signed authority-discovery record in the DHT, checks it as the node
does (signed by that key; every address names one peer; the peer signature, when present, is by that peer),
dials the peer and reads its identify agent.

It submits nothing, never listens, and never dials a denied IP (49.12.35.203 always, plus `--deny-ip`), checked
after DNS resolution. It writes `census-<session>.json` with, per stash, `stash`, `peer_id`, the raw `agent`,
its parsed `token` and `time`, plus `expected` and `u_now`. Peer addresses are used to dial and never written out.

The token is the agent up to the first `" ("`, without a leading `<impl>/` or `<impl>/v`. A stash is in
`u_now` iff its token equals EXPECTED as a whole string. EXPECTED is the token of `--reference`, our node
running the published release image, and must contain `<version>-<sha11>` from `--release-record`; otherwise
no `u_now` is written and the census exits non-zero.

```
cargo build --release --locked
./target/release/census \
  --rpc wss://<rpc node> \
  --bootnode /dns4/<host>/tcp/30333/p2p/<peer id> \
  --reference /dns4/<our node on R>/tcp/30333/p2p/<peer id> \
  --release-record release-record.json \
  --out-dir <dir>
```

This crate is standalone: it is not a member of the node workspace and has its own `Cargo.lock`.
