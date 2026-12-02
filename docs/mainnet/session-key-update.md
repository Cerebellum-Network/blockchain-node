<!--
MAINTAINER NOTES. Not shown when the page is rendered. Remove nothing here; fill the placeholders.

This page is a TEMPLATE for guide #2, sent to validators after the Mainnet runtime upgrade. Every
<PLACEHOLDER> below must be replaced before it is published. For each one: what goes there, who or
what produces it, why the guide needs it, and what must exist first.

P1 <E_SPEC_VERSION>
   What:    the runtime spec_version of the upgrade that adds the fifth session key, as
            `state_getRuntimeVersion` reports it after the upgrade.
   Who:     the runtime version bump of the release runtime (BN-10).
   Why:     the procedure only works once the chain runs that runtime: before it, Session::set_keys
            takes four keys and a five-key call is refused. Operators check the number first.
   Needs:   the runtime upgrade enacted on Mainnet and the post-upgrade checks passed.

P2 <R_IMAGE_DIGEST>
   What:    the same multi-arch image index digest as guide #1 (its P2), sha256:<64 hex>.
   Who:     the release that guide #1 announced.
   Why:     operators generate the new key with the release image, so no other tool is needed.
   Needs:   guide #1's P2.

P3 <APPS_URL>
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
   Why:     it is sent once the upgrade is enacted and the post-upgrade checks pass, after Cere's own
            validators have set their keys. set_keys is not included while a multi-block migration
            runs; the upgrade that adds the key runs none, and any later one is announced with its
            window.
   Needs:   P1.

Facts the text relies on (runtime at the polkadot-sdk =2512.3.2 pin, code-read):
- SessionKeys = grandpa, babe, im_online, authority_discovery, ddc_verification, in that order
  (runtime/cere/src/lib.rs, `pub struct SessionKeys`).
- The upgrade gives every validator the placeholder ddc_verification key "cer!" (0x63657221) followed
  by bytes 4..32 of its stash account (`transform_session_keys`). Nobody holds its secret.
- The key type is "cer!" (ddc-primitives DAC_VERIFICATION_KEY_TYPE), sr25519.
- set_keys is signed by the STASH: ValidatorIdOf = ConvertInto. A controller-signed call registers keys
  for the controller account, not for the validator.
- The proof is not checked: OpaqueKeys::ownership_proof_is_valid is the sp-runtime 45.0.0 default
  (`true`), so `0x` is accepted.
- KeyDeposit = 0, so only the transaction fee is needed.
- A session is 4 hours (EPOCH_DURATION_IN_BLOCKS = 4 * HOURS). Keys set in session N are used from
  session N+2, so within 8 hours.

PREREQUISITES FOR PUBLISHING THIS GUIDE, IN ORDER
 1. The runtime upgrade enacted on Mainnet and its post-upgrade checks passed -> P1.
 2. Cere's own validators have set their keys with this procedure, and the result was checked.
 3. A dry run on a test network by someone following only this text sets a real key.
 4. All placeholders filled, the page re-checked, then handed to Marketing -> P5.
-->

# Cere Mainnet: add your DDC verification session key

Audience: everyone who runs a Cere Mainnet validator. RPC and archive nodes need do nothing.

Sent: **<SEND_DATE>** <!-- P5 -->

## Why this step is needed

The runtime upgrade added a fifth session key, used by the DDC verification pallet. Every validator
was given a placeholder for it. Nobody holds the secret of a placeholder, so it cannot sign anything.
Your validator keeps producing blocks and voting on finality with its other four keys, which have not
changed. This step replaces the placeholder with a real key that your node holds.

Before you start, check that the chain runs the new runtime: `specVersion` in Polkadot.js Apps (top
left) must be **<E_SPEC_VERSION>** <!-- P1 -->. Before that, this procedure does not work.

## The rules

1. **Add one key, change nothing else.** Generate and insert only the new `cer!` key.
   **Do not run `author_rotateKeys`**: it creates new keys of every type, including BABE and
   GRANDPA. If those new keys do not reach the node that actually signs, your validator stops
   producing blocks and voting two sessions later.
2. **Submit `session.setKeys` from your STASH account.** Not from the controller, not from a proxy.
   A call from any other account appears to succeed but sets nothing for your validator.
3. **Keep your four existing keys exactly as they are on chain.** You copy them from chain into the
   call; only the fifth key is new.

## What you need

<!-- Rows map to maintainer notes: P1, P2, P3. -->
| Item              | Value                                         |
|-------------------|-----------------------------------------------|
| Runtime version   | `<E_SPEC_VERSION>`                            |
| Docker image      | `cerebellumnetwork/pos-node@<R_IMAGE_DIGEST>` |
| Polkadot.js Apps  | `<APPS_URL>`                                  |
| Signing account   | your validator's **stash** account            |
| Balance           | enough for one transaction fee (there is no key deposit) |

## Step 1: generate the key

Run this anywhere, for example on the validator host:

```sh
docker run --rm cerebellumnetwork/pos-node@<R_IMAGE_DIGEST> \
  /usr/local/bin/cere key generate --scheme sr25519
```

It prints a **Secret phrase** and a **Public key (hex)**. Keep the secret phrase private: whoever has it
can sign with this key. You need the public key in step 3.

Use a key you have never used before. Do not reuse one of your existing session keys.

## Step 2: insert it into the validator's keystore

Insert the key into the keystore of **the node that signs for your validator**, the same base path
and chain that node uses. You do not need to restart the node.

```sh
docker exec -it <container-name> /usr/local/bin/cere key insert \
  --base-path /data --chain <the --chain value your node uses> \
  --key-type cer! --scheme sr25519
```

It asks for the URI: paste the secret phrase from step 1. Typing it at the prompt keeps it out of your
shell history. If your node uses `--keystore-path`, pass the same `--keystore-path` instead of relying
on the base path.

Check that the key file is there. Its name is `63657221` (the hex of `cer!`) followed by the public
key without `0x`:

```sh
docker exec <container-name> ls /data/chains/cere_mainnet/keystore/ | grep '^63657221'
```

If you run a backup node with the same keys, insert the key there too.

## Step 3: submit `session.setKeys` from the stash

1. In Polkadot.js Apps (`<APPS_URL>`), open **Developer → Chain state**, choose `session` →
   `nextKeys(AccountId32)`, select your **stash** account, and press `+`. It shows your five keys:
   `grandpa`, `babe`, `imOnline`, `authorityDiscovery` and the placeholder in the fifth field.
2. Open **Developer → Extrinsics**. Under "using the selected account", choose your **stash**. Choose
   `session` → `setKeys(keys, proof)`.
3. Fill in `keys`:
   - `grandpa`, `babe`, `imOnline`, `authorityDiscovery`: copy each value from step 1 of this section,
     unchanged;
   - the fifth field: the public key from Step 1 (with `0x`).
4. Set `proof` to `0x`.
5. Submit and sign with the stash.

The transaction must succeed. If it fails with `DuplicatedKey`, see "If something goes wrong".

## Step 4: check

Query `session` → `nextKeys` for your stash again (as in step 3.1).

- The fifth field must equal your new public key.
- The other four must be unchanged.
- The fifth field must no longer be the placeholder. A placeholder starts with `0x63657221`, and the
  rest of it equals the same bytes of your stash's public key. Your new key does not have that form.

The new key is used from the session after next. Sessions are 4 hours, so that is within 8 hours.
Keep the node running with the key in its keystore.

## If something goes wrong

- **`session.setKeys` was submitted from the controller (or another account).** It set the keys for
  that account, not for your validator. From that same account, submit `session.purgeKeys()`. Then
  submit `session.setKeys` again from the stash, as in Step 3. Generating and inserting a fresh key
  (Steps 1 and 2) before resubmitting also works and avoids the purge.
- **`DuplicatedKey`.** The fifth key is already registered for another account: either your own
  earlier call from the wrong account (see above), or someone copied your key from a pending
  transaction. A copied key cannot sign for them, but it blocks yours. Generate and insert a fresh key
  (Steps 1 and 2) and submit again.
- **`specVersion` is lower than <E_SPEC_VERSION>.** The runtime upgrade has not happened yet. Wait for
  it.
- **Anything else.** Contact us at `<SUPPORT_CHANNEL>` <!-- P4 --> before you change any other key.
