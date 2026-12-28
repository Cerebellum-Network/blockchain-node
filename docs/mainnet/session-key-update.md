<!--
MAINTAINER NOTES. Not shown when the page is rendered. Remove nothing here; fill the placeholders.

This page is a TEMPLATE for guide #2, sent to validators after the Mainnet runtime upgrade. Every
<PLACEHOLDER> below must be replaced before it is published. For each one: what goes there, who or
what produces it, why the guide needs it, and what must exist first.

P1 <E_SPEC_VERSION> — FILLED: 80800, the release runtime (blockchain-node master 35bb1ac6, transaction_version 28),
   on Mainnet since block #28,569,184. The quick guide (session-keys-simple.md) is for Cere's 8 validators and uses
   its own helper, docs/mainnet/session-keys-helper.sh.
   What:    the runtime spec_version of the upgrade that adds the fifth session key, as
            `state_getRuntimeVersion` reports it after the upgrade.
   Who:     the runtime version bump of the release runtime (BN-10).
   Why:     the procedure only works once the chain runs that runtime: before it, Session::set_keys
            takes four keys and a five-key call is refused. Operators check the number first.
   Needs:   the runtime upgrade enacted on Mainnet and the post-upgrade checks passed.

P2 <R_IMAGE_DIGEST> — FILLED as guide #1 does it (ruling K5b): the tag cerebellumnetwork/pos-node:8.8.0, with
   the digest sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485 in parentheses as an optional check. If an arm64 image is published under the
   same tag, the tag's digest becomes the multi-arch index digest: update it here and in guide #1.
   What:    the same image as guide #1 (its P2).
   Who:     the release that guide #1 announced.
   Why:     operators generate the new key with the release image, so no other tool is needed.
   Needs:   guide #1's P2.

P3 <APPS_URL> — FILLED: https://polkadot.js.org/apps/?rpc=wss%3A%2F%2Frpc.mainnet.cere.network%2Fws (the public Mainnet RPC).
   What:    a Polkadot.js Apps link opened on a Mainnet RPC, e.g.
            https://polkadot.js.org/apps/?rpc=wss%3A%2F%2Frpc.mainnet.cere.network%2Fws
   Who:     whoever owns the public Mainnet RPC.
   Why:     operators read their current keys and submit set_keys there.
   Needs:   an RPC that serves the post-upgrade metadata.

P4 <SUPPORT_CHANNEL>
   What:    the same support channel as guide #1 (its P9).
   Who:     the owner / Marketing.
   Why:     the guide sends operators there instead of rotating all their keys.
   Needs:   nothing.

P5 <SEND_DATE>
   What:    the date (UTC) the guide goes out.
   Who:     the owner.
   Why:     it is sent once the upgrade is enacted (done 2026-12-28, block #28,569,184) and the post-upgrade checks
            pass, after Cere's own validators have set their keys. Order after the upgrade: the runtime
            upgrade call, then the Sudo call that sets up DDC on Mainnet, then Cere's 8 validators' setKeys,
            then the inspector whitelist, last. set_keys is not included while a multi-block migration
            runs; the upgrade that adds the key runs none, and any later one is announced with its
            window.
   Needs:   P1.

Facts the text relies on (runtime at the polkadot-sdk =2512.3.2 pin, code-read at the 80800 runtime,
blockchain-node master 35bb1ac6; the call and field names also read from that runtime's metadata:
session.setKeys(keys, proof) with keys grandpa, babe, imOnline, authorityDiscovery, ddcVerification;
session.nextKeys; proxy.proxy(real, forceProxyType, call); Session and Proxy keep pallet indices 10 and 25):
- SessionKeys = grandpa, babe, im_online, authority_discovery, ddc_verification, in that order
  (runtime/cere/src/lib.rs, `pub struct SessionKeys`).
- The upgrade gives every validator the placeholder ddc_verification key "cer!" (0x63657221) followed
  by bytes 4..32 of its stash account (`transform_session_keys`). Nobody holds its secret. The
  runtime's key map ships empty (owner ruling L4), so this includes Cere's own validators: they set
  their keys first, with the quick guide. The migration (`session_keys::UpgradeSessionKeys`) writes it into NextKeys and
  QueuedKeys for every stash, with a KeyOwner entry for it.
- A validator that never calls set_keys keeps the placeholder. Session keys do not gate the staking
  election, and its BABE, GRANDPA, ImOnline and AuthorityDiscovery keys are untouched, so it keeps
  producing blocks and stays in the set. It is not an inspector: the ddc-verification inspector set
  is the session's validators that are on InspectorWhitelist. No migration writes the whitelist: the
  DAC authority (or Root) sets it after the upgrade, with Cere's 8 validators first. Until a node holds
  a whitelisted key, its ddc-payouts OCW logs two error lines per block ("Unexpected number of session
  verification keys is found", "Error collecting validator verification key") and its ddc-verification
  OCW skips at trace level; nothing is submitted and neither pallet has an offence or slash path.
- A validator inspects once all three hold: its real key in its session keys, the secret in its node's
  keystore, its account on InspectorWhitelist. The inspector set is recomputed at each new session.
- The key type is "cer!" (ddc-primitives DAC_VERIFICATION_KEY_TYPE), sr25519.
- set_keys is signed by the STASH: ValidatorIdOf = ConvertInto. A call signed by any other account
  fails with DuplicatedKey, because the four copied keys are registered (KeyOwner) to the stash
  (pallet-session 45.1.0 inner_set_keys). proxy.proxy(real = stash, ...) through a proxy of type Any or
  NonTransfer dispatches as the stash and works; a Staking proxy cannot make Session calls
  (runtime/cere/src/lib.rs, `impl InstanceFilter<RuntimeCall> for ProxyType`).
- author_hasKey is an unsafe RPC method (sc-rpc 50.0.0 `check_if_safe`). It answers under the default
  `--rpc-methods auto` when the node's RPC listens on localhost only, which is the usual validator setup.
- The proof is not checked: OpaqueKeys::ownership_proof_is_valid is the sp-runtime 45.0.0 default
  (`true`), so `0x` is accepted.
- KeyDeposit = 0, so only the transaction fee is needed.
- A session is 4 hours (EPOCH_DURATION_IN_BLOCKS = 4 * HOURS). Keys set in session N are used from
  session N+2, so within 8 hours.
- author_rotateKeys (sc-rpc 50.0.0) runs the best block's generate_session_keys: on 80800 it returns
  all five keys in one blob and puts all five secrets in the node's keystore. That is safe only on the
  node that signs for the validator; the quick guide's helper checks that the node holds the stash's
  current keys before it calls it.
- The inspector whitelist must name at least 6 keys (irf.min 3 + backups.min 3), each a session
  validator's queued or next ddcVerification key.

PREREQUISITES FOR PUBLISHING THIS GUIDE, IN ORDER
 1. The runtime upgrade enacted on Mainnet and its post-upgrade checks passed -> P1.
 2. Cere's own validators have set their real keys with the quick guide (they go first, ruling L4): each
    one's nextKeys holds its real key, and author_hasKey answers true on its signing node.
 3. A dry run on a test network by someone following only this text sets a real key.
 4. All placeholders filled, the page re-checked, then handed to Marketing -> P5.
-->

# Cere Mainnet: add your DDC verification session key

Audience: Cere Mainnet validators that take part in DDC verification. At first, that is only Cere's own
8 validators: they use the [quick guide](session-keys-simple.md) and its helper. Every other
validator has nothing to do for this key on the upgrade day: it keeps the placeholder key the upgrade
gives it (see below), and Cere tells it when to follow this guide. RPC and archive nodes need do
nothing.

Sent: **<SEND_DATE>** <!-- P5 -->, after Mainnet's runtime upgrade (runtime 80800 since block #28,569,184,
December 28, 2026).

## Why this step is needed

The runtime upgrade added a fifth session key, used by the DDC verification pallet. Your validator was
given a placeholder for it. Nobody holds the secret of a placeholder, so it cannot sign anything. Your
validator keeps producing blocks, voting on finality and its place in the active set with its other
four keys, which have not changed. This step replaces the placeholder with a real key that your node
holds, so that your validator can take part in DDC verification once Cere adds it to the list of
validators allowed to do it (the inspector whitelist). Until then, your node logs two error lines per
block from the DDC payouts worker ("Unexpected number of session verification keys is found" and "Error
collecting validator verification key"). They are expected and harmless: nothing is submitted and
nothing is penalised.

Before you start, check that the chain runs the new runtime: `specVersion` in Polkadot.js Apps (top
left) must be **80800 or higher** <!-- P1 -->. Before that, this procedure does not work.

## Is this safe to run?

This guide runs only a few commands on your server, all of them yours to read before you run them:

- **Step 1** runs `cere key generate` from the official image `cerebellumnetwork/pos-node:8.8.0` (the same image
  as the client upgrade; its digest is in the table below), in a throw-away container with no network and no log
  driver, so Docker keeps no log of it. It prints the new key's secret phrase and public key in your terminal.
- **Step 2** runs `cere key insert` inside your own node container (or as your node's user). It asks for the phrase
  at a prompt, so the phrase does not go into your shell history. The node keeps it in its keystore, as it does for
  every session key.
- **The check** asks your node, on `127.0.0.1`, whether it holds a public key (`author_hasKey`), or lists key file
  names in the keystore. Only the public key is sent, and only to your own node.
- **Steps 3 and 4** happen in Polkadot.js Apps. You paste only **public keys** there, and you sign with your stash
  as for any transaction.

**Where the secret phrase goes, and where it must never go.** It appears only in your terminal in Step 1 and at the
prompt in Step 2. Never paste it into Polkadot.js Apps, a website, a chat, an e-mail or a support request, and never
send it to a remote RPC (`author_insertKey`). Nobody from Cere will ask for it. You do not need it after Step 2.

**Limits:**
- Your terminal shows the phrase in Step 1: clear it afterwards, as Step 2 says, and do not run Step 1 in a session
  that is recorded or logged.
- Docker is as powerful as root on your server. Whoever has root there can read your node's keystore, as for your
  other session keys.

The quick guide's helper works differently (your node creates all five keys itself); its own section **"Is this
safe to run?"** in [session-keys-simple.md](session-keys-simple.md) says what it sends, reads and writes, and its limits.

## The rules

1. **Add one key, change nothing else.** This guide generates and inserts only the new `cer!` key.
   Run `author_rotateKeys` only on the node that signs for your validator, and then submit all five
   keys it returns (the quick guide's helper does this and checks the node first): it creates new keys
   of every type, including BABE and GRANDPA. If those new keys do not reach the node that actually
   signs, your validator stops producing blocks and voting two sessions later.
2. **`session.setKeys` must act as your STASH.** Either sign it with the stash itself, or submit it
   through a proxy of the stash with `proxy.proxy` (see Step 3). A call signed directly by the
   controller or any other account fails with `DuplicatedKey`: the four keys you copy belong to the
   stash, so the chain refuses them for any other account.
3. **Keep your four existing keys exactly as they are on chain.** You copy them from chain into the
   call; only the fifth key is new.
4. **One signing node per set of keys.** Insert the new key only on the node that signs for your
   validator. Never run two validator nodes with the same keys at the same time: both would sign, and
   that is an equivocation, an offence that can be slashed.

## What you need

<!-- Rows map to maintainer notes: P1, P2, P3. -->
| Item              | Value                                         |
|-------------------|-----------------------------------------------|
| Runtime version   | `80800` or higher                  |
| Docker image      | `cerebellumnetwork/pos-node:8.8.0` (digest `sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485`, an optional extra check) |
| Polkadot.js Apps  | `https://polkadot.js.org/apps/?rpc=wss%3A%2F%2Frpc.mainnet.cere.network%2Fws`                                  |
| Signing account   | your **stash**, or a proxy of it of type `Any` or `NonTransfer` |
| Balance           | enough for one transaction fee (there is no key deposit) |

## Step 1: generate the key

Generate the key on the validator host itself, in a terminal session that is not recorded or logged:

```sh
docker run --rm --log-driver none --network none cerebellumnetwork/pos-node:8.8.0 \
  /usr/local/bin/cere key generate --scheme sr25519
```

(If you run the `cere` binary, `cere key generate --scheme sr25519` does the same.)

It prints a **Secret phrase** and a **Public key (hex)**. Keep the secret phrase private: whoever has it
can sign with this key. You need the public key in Steps 3 and 4.

Use a key you have never used before. Do not reuse one of your existing session keys.

## Step 2: insert it into the signing node's keystore

Insert the key into the keystore that **the node signing for your validator** uses: the same base path
(or `--keystore-path`) and the same `--chain` as that node. You do not need to restart the node.
The command asks for the URI: paste the secret phrase from Step 1. Typing it at the prompt keeps it
out of your shell history.

Docker (the node's data directory mounted at `/data`, as in the upgrade guide):

```sh
docker exec -it <container-name> /usr/local/bin/cere key insert \
  --base-path /data --chain <the --chain value your node uses> \
  --key-type cer! --scheme sr25519
```

Binary under systemd, run as the user the node runs as:

```sh
sudo -u <node user> cere key insert \
  --base-path <your node's base path> --chain <the --chain value your node uses> \
  --key-type cer! --scheme sr25519
```

If your node uses `--keystore-path`, pass the same `--keystore-path <path>` to `key insert` instead of
relying on the base path.

Then remove the phrase from the screen: clear the terminal and its scrollback (for example
`clear && printf '\033[3J'`). You do not need the phrase again. Do not store it on the node or next
to it. If the key is ever lost, repeat this guide with a fresh key.

### Check that the signing node holds the key

Ask the node itself, on its local RPC (the usual validator setup has its RPC on `127.0.0.1:9944`):

```sh
curl -s -H 'Content-Type: application/json' \
  -d '{"id":1,"jsonrpc":"2.0","method":"author_hasKey","params":["<public key from Step 1>","cer!"]}' \
  http://127.0.0.1:9944
```

The answer must contain `"result":true`. This proves the node that signs can use the key.

If the call is refused as unsafe, your node's RPC is reachable from outside; **do not enable unsafe
RPC methods for this check.** Look for the key file instead, in the keystore directory the node
actually uses: `<base path>/chains/cere_mainnet/keystore/`, or your `--keystore-path`. The file name is
`63657221` (the hex of `cer!`) followed by the public key without `0x`:

```sh
ls <keystore directory> | grep '^63657221'
```

If the answer is `false` or the file is not there, the key went into another directory. Repeat Step 2
with the node's own base path or `--keystore-path`.

**Standby nodes.** If you keep a standby node for failover, it must not be running as a validator
while the main node is. Insert the new key on the standby only when you switch over to it, before
you start it as a validator, and check it the same way.

## Step 3: submit `session.setKeys` as the stash

1. In Polkadot.js Apps (`https://polkadot.js.org/apps/?rpc=wss%3A%2F%2Frpc.mainnet.cere.network%2Fws`), open **Developer → Chain state**, choose `session` →
   `nextKeys(AccountId32)`, select your **stash** account, and press `+`. It shows your five keys:
   `grandpa`, `babe`, `imOnline`, `authorityDiscovery` and the placeholder in the fifth field.
2. Open **Developer → Extrinsics**.
   - **Stash signs:** under "using the selected account", choose your **stash**. Choose `session` →
     `setKeys(keys, proof)`.
   - **Through a proxy:** choose the **proxy** account (type `Any` or `NonTransfer`; a `Staking`
     proxy cannot do this). Choose `proxy` → `proxy(real, forceProxyType, call)`, set `real` to your
     **stash**, leave `forceProxyType` empty, and as `call` choose `session` → `setKeys(keys, proof)`.
3. Fill in `keys`:
   - `grandpa`, `babe`, `imOnline`, `authorityDiscovery`: copy each value from step 3.1, unchanged;
   - the fifth field: the public key from Step 1 (with `0x`).
4. Set `proof` to `0x`.
5. Submit and sign.

The transaction must succeed. Through a proxy, also check that the events include
`proxy.ProxyExecuted` with `Ok`: the outer transaction can succeed while the inner call failed.

## Step 4: check

Query `session` → `nextKeys` for your stash again (as in step 3.1).

- The fifth field must equal your new public key.
- The other four must be unchanged.
- The fifth field must no longer be the placeholder. A placeholder starts with `0x63657221`, and the
  rest of it equals the same bytes of your stash's public key. Your new key does not have that form.

The new key is used from the session after next. Sessions are 4 hours, so that is within 8 hours.
Keep the node running with the key in its keystore.

## If something goes wrong

- **`DuplicatedKey`.** First check who the call acted as.
  - **It was not the stash** (signed by the controller or another account, or a proxy call without
    `real` = your stash): the call changed nothing. Submit it again as the stash (Step 3). The key you
    already inserted is fine; do not generate another one.
  - **It was the stash:** then the fifth key is already registered for another account, for example
    because someone copied it from your pending transaction. A copied key cannot sign for them, but it
    blocks yours. Generate and insert a fresh key (Steps 1 and 2) and submit again as the stash.
- **`author_hasKey` returns `false`.** The key is not in the keystore the signing node uses. Repeat
  Step 2 with that node's base path or `--keystore-path`.
- **`specVersion` is lower than 80800.** The runtime upgrade has not happened yet. Wait for
  it.
- **Anything else.** Contact us at `<SUPPORT_CHANNEL>` <!-- P4 --> before you change any other key.
