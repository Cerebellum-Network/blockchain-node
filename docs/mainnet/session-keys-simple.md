<!--
MAINTAINER NOTES. Quick guide for Cere's own 8 Mainnet validators (only they get a real ddcVerification key at
first; every other validator keeps the placeholder the upgrade wrote and is told later). session-key-update.md
stays the full reference and the manual path. Placeholder: <SUPPORT_CHANNEL>, as in the full guide. The helper URL
is pinned to commit 5a9ceea8 on this branch: merge the PR with a merge commit, not a squash, or the pin
stops resolving.
Facts, code-read at blockchain-node master 35bb1ac6 (the runtime Mainnet runs, spec 80800 since #28,569,184):
- SessionKeys = grandpa, babe, im_online, authority_discovery, ddc_verification (runtime/cere/src/lib.rs:580-588);
  session.setKeys is pallet 10, call 0 (lib.rs:1948), so the call data is 0x0a00 ++ 160 key bytes ++ 0x00 (empty
  proof); checked against live Mainnet metadata. KeyDeposit 0 (lib.rs:620).
- author_rotateKeys (sc-rpc 50.0.0 author/mod.rs:117-129) calls the best block's generate_session_keys
  (lib.rs:2605-2607), so on a synced node it returns all five keys in one 160-byte blob and puts their secrets in
  the node's keystore. It is an unsafe RPC method; Cere's validators run --rpc-methods unsafe with no published
  RPC port, so the helper reaches it at the container's address.
- The whitelist (ddcVerification.setInspectorWhitelist, Root or the DAC authority 6TSnSP9X…) must name at least 6
  keys (irf.min 3 + backups.min 3, lib.rs:1669-1672), each a session validator's queued or next ddcVerification
  key (lib.rs:1632-1652): Cere whitelists once at least 6 of the 8 have set their keys. The inspector set is
  recomputed at each new session from the session's active keys on the whitelist.
- Until a node's key is in the inspector set, the ddc-payouts OCW logs at error level on every block
  "🚨 Unexpected number of session verification keys is found. Expected: 1, Actual: 0" and
  "❌ Error collecting validator verification key: FailedToCollectVerificationKey"; the ddc-verification OCW logs
  "⚠️ This validator holds no verification key of the inspector set, skipping verification" at trace level only.
- Each Cere validator stash is its own controller and signs setKeys itself (no sudo).
- The helper refuses to rotate unless the node's own log (last 5 h, at most 200,000 lines, 120 s cap) shows a block it
  sealed ("Pre-sealed block for proposal at N. Hash now H", sc-consensus-slots 0.54.0 lib.rs:405-411, info level)
  that is on the chain and whose BABE pre-digest authority index maps, through Session::Validators, to the stash. The
  validators are read at the best block when the seal is in the current session (Babe::EpochStart; sessions follow
  BABE epochs, runtime lib.rs:611-612), else at the seal's own block if it is at most 200 blocks old, so a node with
  the default 256-block state pruning can answer. A standby or a copy that holds the keys but does not author fails
  it; check warns instead of stopping. Each other outcome (log unreadable, no seal yet in this session, seals not on
  the chain, timeout) has its own message.
-->

# [Quick guide] Set the DDC verification key on Cere's Mainnet validators

For: Cere's own 8 Mainnet validators, run with Docker Compose. Every other validator has nothing to do for
now: Cere will tell them when.

Do it: now. Mainnet runs runtime **80800** since block #28,569,184 (December 28, 2026), and the DAC
authority is set.

## Why

The runtime upgrade gave every validator a fifth session key, `ddcVerification` (key type `cer!`), as a
placeholder that no node holds. A validator takes part in DDC verification only once its real key is on chain,
in its node's keystore, and on the inspector whitelist that Cere's DAC authority keeps. This guide does the
first two; Cere does the third.

The helper asks your node for a new set of all five session keys. The node keeps its current keys too, and the
chain switches to the new ones two session changes after you submit them (sessions last 4 hours), so block
production carries on without a gap.

## What you need

- A login to the validator's server, with `sudo`, in an interactive terminal.
- The validator's **stash** account in your Polkadot.js browser extension. Each of Cere's validator stashes is
  its own controller, so the stash signs.
- A little CERE free on the stash for one transaction fee (there is no key deposit).
- The node running client 8.8.0 and in sync.
- About 10 minutes, then up to 8 hours until the key is in use.

## Is this safe to run?

> 🛡️ **The helper never reads, prints or stores a secret key, and it never submits a transaction.** Your node
> creates the new keys itself (`author_rotateKeys`) and keeps their secrets in its own keystore, as it does for every
> session key. The helper only sees public keys. You sign the one transaction yourself, in Polkadot.js Apps.

> 💡 The helper is open source, in Cere's public `blockchain-node` repository:
> [the helper at commit `5a9ceea8`](https://github.com/Cerebellum-Network/blockchain-node/blob/5a9ceea8137336c32d42ae5cb754610f24e05a40/docs/mainnet/session-keys-helper.sh).
> You can read every line before you run it.

**What it sends.** Nothing leaves the server. It talks only to your node's own RPC, on the server itself.

**What it reads.** Which container runs your validator, and its RPC address. From the node: the chain, the
runtime version, whether it is in sync, your stash's session keys on chain, and whether the keystore holds given
public keys.

**What it writes.** Nothing on disk. Your node writes the new keys into its keystore when the helper asks it to.

**What it prints.** Public keys and a Polkadot.js link with the `session.setKeys` call.

**Limits:**
- `author_rotateKeys` is an RPC method that changes the keystore, so the node must allow such methods on its RPC,
  which should be reachable only from the server itself. If it does not allow them, the helper stops and nothing
  changes.
- The checksum below is published in the same repository as the helper. It shows that your copy is the published
  one. It cannot protect you if the repository itself were compromised.
- The helper runs with `sudo` and uses Docker, which is as powerful as root on your server.

## Step 1: get the helper

On the validator's server:

```sh
curl -fLO https://raw.githubusercontent.com/Cerebellum-Network/blockchain-node/5a9ceea8137336c32d42ae5cb754610f24e05a40/docs/mainnet/session-keys-helper.sh
```

Optional check that the file is the reviewed one: `sha256sum session-keys-helper.sh` must print
`addf9ff90baaed0fb7044b4862c6da23b93de117b14cc933a74851e1812accf2`.

## Step 2: create the keys on your node

Run it only on the validator that actually produces blocks for that stash.

```sh
sudo bash session-keys-helper.sh rotate --stash <your stash address>
```

The helper:

1. finds your validator container and its RPC;
2. checks that the node is on Cere Mainnet, runs runtime 80800 or higher, and is in sync;
3. checks that this node holds your stash's current block-production keys, and that its own log shows a recent block
   it produced for this stash (a standby or a copy of the node fails this);
4. asks the node for five new session keys and checks that its keystore holds all five, including the `cer!` key;
5. prints the five public keys and a Polkadot.js link with the `session.setKeys` call.

If it prints `Nothing to do`, this stash already has a key that this node holds: go to Step 4.

If it prints `STOP:`, nothing was changed. Read the line: it says what to fix (for example the wrong stash, a
node still syncing, a node that has not produced a block for this stash yet in this session: wait 30 minutes and run
it again).

## Step 3: sign the call with your stash

Open the link the helper printed. Polkadot.js Apps opens **Developer → Extrinsics → Decode** and must show
`session.setKeys` with the five keys the helper printed and `proof` `0x`. Choose your **stash** as the account,
open the **Submission** tab and press **Submit Transaction**. Sign in the extension.

The transaction must show `ExtrinsicSuccess`.

## Step 4: check

```sh
sudo bash session-keys-helper.sh check --stash <your stash address>
```

It shows where your key stands:

- `in this node's keystore: yes`: the key on chain is this node's.
- `queued for the next session`, then `active in this session`: the chain takes it up over the next two session
  changes.
- `on the inspector whitelist`: Cere's DAC authority has added it. Cere does this once at least 6 of its 8
  validators have set their keys.
- `verifying (active and whitelisted): yes`: done. The validator takes part in DDC verification.

Until then, your node logs two error lines on every block from the DDC payouts worker:
`Unexpected number of session verification keys is found. Expected: 1, Actual: 0` and
`Error collecting validator verification key`. They are expected and harmless, and they stop once `check` says
`verifying: yes`.

## If something goes wrong

- **Before you sign**, nothing has changed on chain. You can run Step 2 again: it creates a fresh set, and only
  the link it printed last matters.
- **The transaction failed**, or `check` still says `in this node's keystore: no` after it succeeded: it was
  probably signed by an account other than the stash. Run Step 2 again and sign the new link with the stash.
- **Anything else**: contact us at `<SUPPORT_CHANNEL>` before you change any key.

## Two things never to do

- **Never run a second node with this validator's keystore** at the same time as this one, and never copy the
  keystore to another server. Two nodes signing with the same keys is an offence that can be slashed.
- **Never post the output of `docker inspect` or your node's full command line anywhere public.** It can contain
  your node's private network key. If we ask for details, send the helper's output only: it shows public keys only.
