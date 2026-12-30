<!--
MAINTAINER NOTES. Quick guide for every Cere Mainnet validator, in the form of node-client-upgrade-simple.md.
session-key-update.md is not published for now: every case the helper refuses sends the reader to Cere support.
Placeholder: <SUPPORT_CHANNEL>, as in session-key-update.md. The helper URL is pinned to commit 4766ce14 on this
branch: merge the PR with a merge commit, not a squash, or the pin stops resolving.
Facts, code-read at blockchain-node master 35bb1ac6 (the runtime Mainnet runs, spec 80800 since #28,569,184):
- SessionKeys = grandpa, babe, im_online, authority_discovery, ddc_verification (runtime/cere/src/lib.rs:580-588);
  session.setKeys is pallet 10, call 0 (lib.rs:1948), so the call data is 0x0a00 ++ 160 key bytes ++ 0x00 (empty
  proof); checked against live Mainnet metadata. KeyDeposit 0 (lib.rs:620).
- Session's ValidatorIdOf is ConvertInto (lib.rs:610): set_keys stores the keys for the account that submits it
  (pallet-session 45.1.0 lib.rs:694-699). So the stash submits, or a proxy of the stash through proxy.proxy; only
  proxy types Any and NonTransfer allow Session calls (ProxyType filter, lib.rs:364-387). A controller that is not the
  stash cannot: the call carries the stash's four current keys, so from another account it fails with
  session.DuplicatedKey and changes nothing (tested).
- The helper creates only the ddc_verification key, as guide #1's insert-key does: the node's own binary
  (`cere key insert`) in a throw-away container with the node's volumes, no network and no log driver. The four
  current keys stay. That container runs as the keystore folder's owner (who can create files there) and inserts into
  the exact keystore folder the helper then checks; the helper then gives the file the owner and mode of the node's live key files
  (the files of the stash's session keys on chain; they must agree on owner and mode), so it gets the owner and mode
  of those files. Key files the chain does not use for the stash (old sets) are ignored. Tested: folder and files root;
  folder and files uid 1000; folder root with files uid 1000 (a real Cere layout), with the node run as root and as
  1000; the same plus a stale root-owned 755 key set the chain no longer uses; folder and files root with files 755,
  with the node run as root and as 1000 (the new file gets 755, and the node run as 1000 reads it); live key files that
  are symlinks (owner and mode read from their targets). Run without sudo, the helper goes on only if the new file needs
  no other owner or mode than the key step's 0600 as the folder's owner, and stops before writing anything otherwise. If the owner or mode still differs, the helper removes the file and stops. The running node reads keys from
  its keystore folder, so it uses the new key without a restart (tested: the OCW error lines stopped at the session
  where the key became active, same container start).
- RPC is used for public chain data only (safe methods). Client 8.8.0 refuses --rpc-external on a validator, so a
  validator's RPC is reachable from outside its container only with --unsafe-rpc-external; the keystore is checked
  by its files, never through author_* methods.
- The whitelist (ddcVerification.setInspectorWhitelist, Root or the DAC authority) is Cere's step; it must name at
  least 6 keys (irf.min 3 + backups.min 3, lib.rs:1669-1672), each a session validator's queued or next
  ddcVerification key (lib.rs:1632-1652). The inspector set is recomputed at each new session.
- Until a node's key is in the inspector set, the ddc-payouts OCW logs at error level on every block
  "🚨 Unexpected number of session verification keys is found. Expected: 1, Actual: 0" and
  "❌ Error collecting validator verification key: FailedToCollectVerificationKey".
- The helper refuses to insert unless the node's own log (last 5 h, at most 200,000 lines, 120 s cap) shows a block it
  sealed ("Pre-sealed block for proposal at N. Hash now H", sc-consensus-slots 0.54.0 lib.rs:405-411, info level)
  that is on the chain and whose BABE pre-digest authority index maps, through Session::Validators, to the stash. The
  validators are read at the best block when the seal is in the current session (Babe::EpochStart; sessions follow
  BABE epochs, runtime lib.rs:611-612), else at the seal's own block if it is at most 200 blocks old, so a node with
  the default 256-block state pruning can answer. check warns instead of stopping. Each other outcome (log
  unreadable, no seal yet in this session, seals not on the chain, timeout) has its own message.
-->

# [Quick guide] Set the DDC verification key on your Cere Mainnet validator

For: every Cere Mainnet validator whose node runs in Docker: with Docker Compose as Cere's instructions set it up
(Cere's 2024 validator instructions, or the earlier public guide `nodes-installation-scripts`), or as a single
`docker run` container. The helper finds your node container itself. If your node does not run in Docker, contact
Cere support at `<SUPPORT_CHANNEL>`.

Do it: now. Mainnet runs runtime **80800** since block #28,569,184 (December 28, 2026).

## Why

The runtime upgrade gave every validator a fifth session key, `ddcVerification` (key type `cer!`), as a
placeholder that no node holds. A validator takes part in DDC verification only once its real key is in its node's
keystore and on chain. This guide does both. After that, Cere (the DAC authority) adds the key to the inspector
whitelist; there is nothing for you to do for that step.

Your four current session keys stay as they are. Block production and finality are not affected.

## What you need

- A login to the validator's server, with `sudo`, in an interactive terminal.
- In your Polkadot.js browser extension: your validator's **stash** account, or an account that is a proxy of the
  stash with type **Any** or **NonTransfer**. The helper lists those proxies for you. **Your controller cannot do
  this** unless it is the stash itself.
- A little CERE on that account for one transaction fee (there is no key deposit).
- The node running client 8.8.0, in sync, and producing blocks.
- `curl` and `python3` on the server.
- About 10 minutes, then up to 8 hours until the key is in use.

## Is this safe to run?

> 🛡️ **The helper never shows, logs or stores a secret, and it never submits a transaction.** Your node's own
> binary creates the new key in a short-lived container with no network and no Docker log, and writes it into your
> node's keystore, as it does for every session key. The secret phrase exists only in that container's memory until
> then. The helper only sees the public key. You submit the one transaction yourself, in Polkadot.js Apps.

> 💡 The helper is open source, in Cere's public `blockchain-node` repository:
> [the helper at commit `4766ce14`](https://github.com/Cerebellum-Network/blockchain-node/blob/4766ce14a769d386002d61775d3a5968d0d178e8/docs/mainnet/session-keys-helper.sh).
> You can read every line before you run it.

**What it sends.** It never sends a key, a seed or a secret phrase off the server. It reads public chain data (your
stash's session keys, its controller and proxies, the validator set, recent block headers) from your node's own RPC
if it can reach it from the server, or from a Mainnet RPC you name with `--rpc`.

**What it reads.** Your node container's settings (command line, mounts, Compose labels), which key files exist in
your node's keystore (by name, never their contents), and your node's log (its status and `Pre-sealed block` lines).

**What it writes.** One new key file in your node's keystore, written by your node's own binary, with the same owner
and mode as your other key files. Nothing else.

**What it prints.** Public keys, your stash's controller and proxies, and a Polkadot.js link with the
`session.setKeys` call.

**Limits:**
- The secret phrase of the new key lives only in memory (in that container's process and its `/dev/shm`). Memory can
  be written to swap, and root on your server can read a running container's memory.
- The checksum below is published in the same repository as the helper. It shows that your copy is the published
  one. It cannot protect you if the repository itself were compromised.
- The helper runs with `sudo` and uses Docker, which is as powerful as root on your server.

## Step 1: get the helper

On the validator's server, go to the folder your `docker-compose.yaml` is in, if you use Docker Compose (for example
`~/cere-network`), and download the helper:

```sh
curl -fLO https://raw.githubusercontent.com/Cerebellum-Network/blockchain-node/4766ce14a769d386002d61775d3a5968d0d178e8/docs/mainnet/session-keys-helper.sh
```

Optional check that the file is the reviewed one: `sha256sum session-keys-helper.sh` must print
`07acea2b7c1c7dc62f35659fcfd86d0fc23cc294982b1a2c42b22783027b14db`.

## Step 2: create the key on your node

Run it only on the validator that actually produces blocks for that stash.

```sh
sudo bash session-keys-helper.sh insert-key --stash <your stash address>
```

The helper:

1. finds your validator container (the one started from this folder, or the only validator container on the
   server) and its keystore;
2. checks that the chain is Cere Mainnet on runtime 80800 or higher, and that your node is in sync;
3. checks that your node holds your stash's current block-production keys, and that its own log shows a recent block
   it produced for this stash (a standby or a copy of the node fails this);
4. creates the new `cer!` key with your node's own binary and checks that the key file is in the keystore;
5. prints the five session keys (your four current ones and the new one), who can submit them, and a Polkadot.js link
   with the `session.setKeys` call.

If it prints `Nothing to do`, your stash's key on chain is already in this node's keystore: go to Step 4.

If it prints `STOP:`, nothing changed on chain and your node's existing keys are untouched. Read the line: it says
what to fix. For example:
- the wrong stash address, or a node still syncing;
- a node that has not produced a block for this stash yet in this session: wait 30 minutes and run it again;
- the node's RPC is not reachable from the server: run it again with `--rpc https://rpc.mainnet.cere.network` (or
  another Mainnet RPC you trust). Do not open your node's RPC for this;
- more than one validator container on the server: run it in the folder of the node's `docker-compose.yaml`, or add
  `--container <name>`;
- a setup the helper does not recognise: contact Cere support at `<SUPPORT_CHANNEL>`.

## Step 3: submit the call from your stash

Open the link the helper printed. Polkadot.js Apps opens **Developer → Extrinsics → Decode** and must show
`session.setKeys` with the five keys the helper printed and an empty proof (under encoding details: `proof` `00`).
Open the **Submission** tab and choose the account:

- your **stash**; or
- one of the proxies the helper listed: choose that account and turn on **use a proxy for this call**, with your stash
  as the proxied account.

Press **Submit Transaction** and sign in the extension. The transaction must show `ExtrinsicSuccess`.

## Step 4: check

```sh
sudo bash session-keys-helper.sh check --stash <your stash address>
```

It shows where your key stands and always ends with a framed block. If it says **Your keys are set. Nothing more for
you to do.**, you are finished: the chain queues the key at the next session change and makes it active at the one
after (sessions last 4 hours, so up to about 8 hours), then Cere adds it to the inspector whitelist. Run `check` again
if you want to follow it. If the block starts with **NEXT**, it says exactly what to do; **DONE** means the validator
takes part in DDC verification.

- `in this node's keystore: yes`: the key on chain is this node's.
- `queued for the next session`, then `active in this session`: the chain takes it up over the next two session
  changes (sessions last 4 hours).
- `on the inspector whitelist`: Cere has added it. You do not need to do anything for this.
- `verifying (active and whitelisted): yes`: done. The validator takes part in DDC verification.

Your node uses the new key without a restart. Until the key is active and whitelisted, your node logs two error lines
on every block from the DDC payouts worker: `Unexpected number of session verification keys is found. Expected: 1,
Actual: 0` and `Error collecting validator verification key`. They are expected and harmless, and they stop once
`check` says `verifying: yes`.

## If something goes wrong

- **Before you submit**, nothing has changed on chain. You can run Step 2 again: it creates a fresh key, and only the
  link it printed last matters.
- **The transaction failed with `session.DuplicatedKey`**: it was submitted from an account other than your stash (for
  example the controller), and nothing changed. Submit the same link from your stash, or from one of the proxies the
  helper listed.
- **Anything else**: contact us at `<SUPPORT_CHANNEL>` before you change any key.

## Two things never to do

- **Never run a second node with this validator's keystore** at the same time as this one, and never copy the
  keystore to another server. Two nodes signing with the same keys is an offence that can be slashed.
- **Never post the output of `docker inspect` or your node's full command line anywhere public.** It can contain
  your node's private network key. If we ask for details, send the helper's output only: it shows public keys only.
