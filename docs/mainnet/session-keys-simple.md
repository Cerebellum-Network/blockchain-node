<!--
MAINTAINER NOTES. Short version of session-key-update.md (guide #2) for operators who set up their node
with Cere's earlier validator guide. The full guide stays the reference. Placeholders, as in the full
guide: <SUPPORT_CHANNEL> (P4); P1 (80800) and P3 (the Apps link) are filled. The helper URL is pinned to commit 1d2b90b9,
the same helper and checksum as the 8.8.0 upgrade guides (PR #887); its insert-key code is unchanged since 45bb16f6. The
upgrade runtime is spec 80800 (blockchain-node master 5109b66c). The pinned helper's insert-key refuses below its built-in
81000 (RELEASE_SPEC_VERSION); the helper stays unchanged because the published upgrade guide pins it, so Step 1 sets
RELEASE_SPEC_VERSION=80800 through --dev, the only way the helper accepts it. The link to session-key-update.md resolves
(#844 is merged).
-->

# Add your new Cere Mainnet session key (short version)

For: Cere Mainnet validators who run their node with Docker Compose as Cere's instructions set it up:
the 2024 validator instructions or the earlier public guide (`nodes-installation-scripts`). Folder and container
names differ from server to server; the helper finds your node from the files. Other setups: use the
[full guide](session-key-update.md).

## Why

The Mainnet upgrade added a fifth session key, used for DDC verification. Your validator has a
placeholder for it that cannot sign anything. This replaces it with a real key that your node holds.
Your other four keys stay exactly as they are.

## Who does this, and when

At first, only Cere's own 8 validators take part in DDC verification, so only they create this key now.
They do it after Mainnet's runtime upgrade (runtime 80800), planned for **Monday, December 28, 2026**, once
Cere has set up DDC on Mainnet. Before the upgrade, the helper refuses and the chain does not accept a fifth key.

A validator takes part in DDC verification once three things hold:
- its real fifth key is in its session keys (this guide, Step 3);
- the matching secret is in its node's keystore (Step 1);
- Cere has added it to the list of validators allowed to verify (the inspector whitelist).

The key is used from the session after next (within about 8 hours), and a whitelist change from the next
session.

**Every other validator: nothing to do for this key on December 28.** The upgrade gives your validator
a placeholder fifth key. With it, your validator keeps producing blocks and keeps its place in the
active set. Until it has a real key on the whitelist, its node logs two error lines per block from the
DDC payouts worker ("Unexpected number of session verification keys is found" and "Error collecting
validator verification key"). They are expected and harmless: the node simply takes no part in DDC
verification or payouts, and nothing is submitted or penalised. Cere adds more validators to DDC
verification later and will tell you when to follow this guide.

## Before you start

- Your node runs client 8.8.0 (see the short upgrade guide).
- In Polkadot.js Apps (`https://polkadot.js.org/apps/?rpc=wss%3A%2F%2Frpc.mainnet.cere.network%2Fws`), the runtime version shown at the top left is
  **80800** or higher. Before that, these steps do not work.
- You can sign with your **stash** account (or with a proxy of it of type `Any` or `NonTransfer`).

## Is this safe to run?

**The helper leaves no secret in any log, in its output or in a file of its own. The new key's secret phrase exists
only in the memory of the key-generation container (no network, no Docker log) until your node's own binary writes it
into your node's keystore, where every session key lives. `insert-key` does not change your settings file and makes no
backup of it.**

The helper is open source, in Cere's public `blockchain-node` repository:
[the helper at commit `1d2b90b9`](https://github.com/Cerebellum-Network/blockchain-node/blob/1d2b90b958b150634856daa3e042194214db438e/scripts/mainnet/upgrade-helper/cere-upgrade-helper.sh). To confirm your copy is exactly that one,
`sha256sum cere-upgrade-helper.sh` must print `788a37db2c9074789834d6044ef65f71013dd85c4637292c4b1fedb3c4e34f1b`.

When it creates your new key, the helper generates the key and puts it into your node's keystore inside a short-lived
container that has **no network and no log driver**. It uses your node's own image and binary, and the container sees
your node's volumes and nothing more. The secret phrase is never shown, never logged, and never written to a file on
your server. Your node keeps it in its keystore, as it does for every session key. Only the public key comes out. To
show you the values to paste, the helper reads your stash's public keys from your node's own RPC on the local loopback
address. It never sends a key, a seed or a secret phrase off the server.

**Limits:** the phrase lives only in memory, which can be written to swap and which root on your server can read while
the container runs. The checksum above is published in the same repository as the helper, so it shows that your copy is
the published one. It cannot protect you if the repository itself were compromised. The helper runs with `sudo` and
controls Docker, which is as powerful as root on your server.

## Step 1: create the key on your node

On the server, in the folder your `docker-compose.yaml` is in (for example `~/cere-network`):

```sh
cd ~/cere-network                         # the folder your docker-compose.yaml is in
curl -fLO https://raw.githubusercontent.com/Cerebellum-Network/blockchain-node/1d2b90b958b150634856daa3e042194214db438e/scripts/mainnet/upgrade-helper/cere-upgrade-helper.sh                      # skip if you still have it from the upgrade
sudo RELEASE_SPEC_VERSION=80800 bash cere-upgrade-helper.sh insert-key --dev --stash <your stash address>   # refuses before the runtime upgrade
```

The helper was written for a runtime numbered 81000; the upgrade ships 80800. `RELEASE_SPEC_VERSION=80800` with
`--dev` tells it the right number. It is the only setting this changes, and the helper prints one warning about it:
`WARNING (--dev): RELEASE_SPEC_VERSION overridden from the environment: 80800`. That warning is expected. If `sudo`
refuses to pass the setting, run `sudo env RELEASE_SPEC_VERSION=80800 bash cere-upgrade-helper.sh insert-key --dev --stash <your stash address>`.

Without the helper: create and insert the key by hand with the [full guide](session-key-update.md), Steps 1 and 2,
then continue here at Step 3.

If you download it again, `sha256sum cere-upgrade-helper.sh` must print `788a37db2c9074789834d6044ef65f71013dd85c4637292c4b1fedb3c4e34f1b`.

The helper creates a new key, puts it into your node's keystore and checks that the key file is there.
It then reads your stash's four current keys from the chain through your node's own RPC (on this
server's local address, `127.0.0.1`), checks that this node holds them (it asks the node, or, if the
node's RPC allows only safe methods, looks for the key files), and prints **all five values to paste
in Step 3**, plus the same keys as one value in case a form asks for that. If this node
does not hold them, the address is not this node's stash (for example a controller): the helper says so
and prints nothing to paste. These are public keys only. The secret part is never
shown, logged or stored anywhere except your node's keystore; you do not need it.

If it prints `STOP:` because the runtime upgrade has not happened yet, wait for it. If it prints `STOP:`
because nothing answers on your node's RPC, check that the node is running and has finished starting
(`docker ps`, `docker logs --tail 20 <container>`), then run the same command again. Any other `STOP:`:
see the full guide, or contact us at `<SUPPORT_CHANNEL>`.

**Do not use "rotate keys" (`author_rotateKeys`)**: it replaces all five keys and can stop your
validator.

## Step 2: check the values (only if the helper could not print them)

The helper prints the five values for you. Only if it says it could not read your current keys: in
Polkadot.js Apps (`https://polkadot.js.org/apps/?rpc=wss%3A%2F%2Frpc.mainnet.cere.network%2Fws`), **Developer → Chain state**, choose `session` → `nextKeys`, select your
**stash** account and press `+`. Note the four values `grandpa`, `babe`, `imOnline` and
`authorityDiscovery`.

## Step 3: submit the keys from your stash

**Developer → Extrinsics**, account: your **stash**, call `session` → `setKeys`:

- `grandpa`, `babe`, `imOnline`, `authorityDiscovery`: the four values the helper printed (or from Step 2),
  unchanged;
- the fifth field (`ddcVerification`): the new public key the helper printed;
- `proof`: `0x`.

Submit and sign with the stash.

If your stash is kept offline behind a proxy, use `proxy` → `proxy` from the proxy account instead, with
`real` = your stash and `call` = the `session.setKeys` above. Afterwards, check that the events include
`proxy.ProxyExecuted` with `Ok`: the outer transaction can succeed while the inner call failed. A proxy
with a delay cannot use `proxy.proxy` directly; it has to announce the call first (see the full guide).

## Step 4: check

Look at `session` → `nextKeys` for your stash again. The fifth value must now be your new public key and
the other four unchanged. Sessions last 4 hours. The new key is queued at the next session change and
used from the one after it, so it is in use within about 8 hours of your transaction (at least 4).

This key lets your validator take part in DDC verification once Cere adds it to the list of validators
allowed to do it. You do not need to submit anything else.

## If something goes wrong

- **`DuplicatedKey`**: check two things, in this order.
  1. You signed with the stash (or through `proxy.proxy` with `real` = your stash). A call from any
     other account always fails this way. Submit it again from the stash, with the same key.
  2. The four keys you copied in Step 2 are your **stash's** `nextKeys`, not another account's. Copy them
     again from the stash and submit again, with the same new key.
  Only if both are right and the call still fails, someone may have copied your new key from an earlier
  pending transaction: run `insert-key` once more for a fresh key and submit that.
- The transaction fails for another reason: see the full guide, or contact us at `<SUPPORT_CHANNEL>`
  before you change any other key.
