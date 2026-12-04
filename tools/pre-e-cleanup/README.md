# pre-e-cleanup

Verifies, encodes and reads back the pre-upgrade cleanup acts (T-4). Every call is encoded against the live
metadata of the chain it reads, so it uses that chain's current pallet and call indices. It never signs or
submits.

Input: a targets file in the `t4_targets.json` schema (referendum, whitelisted call, preimages, TechComm proposal,
payouts vault and Treasury, multisigs with their reconstructed `cancel_as_multi` arguments), plus the preimages to
unnote (`--preimage`) and the agendas to clear (`--agenda`, default #13,896,000 and #14,227,200).

- `verify` re-reads every target at the finalized head and lists anything missing or changed.
- `encode` refuses if any target is missing, then writes one file per act, each with its call data and
  blake2-256 hash. The one exception is a multisig that is no longer on chain (executed or cancelled since the
  targets file was made): it needs no cancel, so it is reported and left out of act f.
  For example, Mainnet had 29 of the file's 30 pending at #28,210,173:
  - a: `sudo(batch_all([Referenda::cancel, refund_decision_deposit, refund_submission_deposit]))`
  - b: `sudo(force_batch([Scheduler::cancel(when, i) …]))` for every task in each agenda
  - c: `sudo(Whitelist::remove_whitelisted_call(hash))`
  - d: `sudo(force_batch([Preimage::unnote_preimage(h) …]))`
  - e: `TechComm::close(hash, index, weight bound, length bound)`, signed by any account; the weight bound
    comes from `TransactionPaymentCallApi_query_call_info`
  - f: `sudo(force_batch([sudo_as(depositor, Multisig::cancel_as_multi(…)) …]))`. On the spec the file was made
    under, each inner `cancel_as_multi` must equal the file's own encoding, or encoding stops.
  - g: `sudo(sudo_as(vault, Balances::transfer_all(Treasury, keep_alive = false)))`
- `readback --act X --before H0 --after H1` checks that act's acceptance: the referendum Cancelled with both
  deposits taken back, agendas empty, whitelisted call absent, preimages absent, TechComm storage empty,
  multisigs gone, vault emptied into the Treasury. The expected deposits and tickets are read from the chain at
  the `before` block (never from the file). Each counts as returned when its holder's reserved balance falls by
  exactly that amount.
- `preimages` reports every preimage in the targets file: status, request count, ticket, whether bytes are
  stored, its live referrers (scheduled tasks and ongoing referenda that look it up, and a whitelisting), and,
  for a `System::set_code` preimage, the blake2-256 of the wasm it carries.
- `unrequest --hash H` encodes `sudo(force_batch([Preimage::unrequest_preimage(H) × count]))`. It refuses
  unless the preimage is Requested with a non-zero count and has no live referrer.

```
cargo build --release --locked
./target/release/pre-e-cleanup --rpc wss://<rpc node> --targets t4_targets.json \
  --preimage 0x<hash> --preimage 0x<hash> encode --out-dir acts
./target/release/pre-e-cleanup --rpc wss://<rpc node> --targets t4_targets.json \
  --preimage 0x<hash> --preimage 0x<hash> readback --act a --before <hash> --after <hash> --out a.json
```

`examples/setup_local.rs` creates one of each target on a dev chain and writes a matching targets file;
`examples/submit_local.rs` signs an act with the //Alice dev key. Both are for local test nets only.

This crate is standalone: it is not a member of the node workspace and has its own `Cargo.lock`.
