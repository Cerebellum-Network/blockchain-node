<!--
MAINTAINER NOTES. Short version of node-client-upgrade.md for operators who set up their node with Cere's
earlier validator guide (nodes-installation-scripts). The full guide stays the reference; every case the
helper refuses sends the reader there. Placeholders, as in the full guide: <R_DEADLINE> (P8),
<SUPPORT_CHANNEL> (P9). The helper URL is pinned to commit 42740da0, which added the helper; merge with a merge commit so it stays in dev history.
-->

# Upgrade your Cere Mainnet node to 8.7.0 (short version)

For: Cere Mainnet validators and node operators who run their node with Docker Compose as Cere's
instructions set it up:

- Cere's 2024 validator instructions: a folder `~/cere-network` with a `.env` file and a container
  `cere_validator_node`. This is probably the most common setup.
- Cere's earlier public guide: a folder `nodes-installation-scripts` with `configs/.env.mainnet`.

The helper recognises which one you have from the files themselves. If you set up your node another
way, use the [full guide](node-client-upgrade.md).

Do it before: **<R_DEADLINE>**

## Why

A Mainnet upgrade is coming that only client 8.7.0 can follow. A node on an older client stops at that
point. Upgrading now changes nothing on chain and keeps your keys and data.

## What you need

- A login to the server that runs your node, with `sudo`.
- An x86_64 (amd64) server. Validators need at least 16 GB of RAM and 4 CPU cores.
- About 15 minutes. Your node restarts once.

## Step 1: get the helper

On the server, go to the folder you start your node from and download the helper:

```sh
cd ~/cere-network                         # or ~/nodes-installation-scripts, or wherever that folder is
curl -fLO https://raw.githubusercontent.com/Cerebellum-Network/blockchain-node/42740da035b383a6225b2db2a68ab75661146257/scripts/mainnet/upgrade-helper/cere-upgrade-helper.sh
```

## Step 2: let it look at your setup

```sh
sudo bash cere-upgrade-helper.sh detect
```

It shows what it found: your node's container, which settings file it uses (`.env` or
`configs/.env.mainnet`), where your data is, and which database you use. It changes nothing.

If it prints `STOP:`, the helper does not recognise your setup, or found something it will not upgrade
(for example a node on client 4.x or older). Use the [full guide](node-client-upgrade.md) instead, or
contact us.

Running it with `sudo` is fine. The helper reads your node's folders from the running container itself,
not from settings in your shell, and writes them into the settings file, so they cannot get lost.

## Step 3: upgrade

Validators: the helper can also confirm that your node holds your current session keys. For that it
needs them as one `0x…` value. If you rejoined with Cere's 2024 instructions, these are the keys you set
then, not the ones from when you first became a validator. To get the value:

1. In Polkadot.js Apps, go to **Developer → Chain state**, choose `session` → `nextKeys`, select your
   **stash** account and press `+`.
2. Join the four values in this order: `grandpa`, `babe`, `imOnline`, `authorityDiscovery`. Keep the `0x`
   of the first one and drop the `0x` of the other three.

Then run:

```sh
sudo bash cere-upgrade-helper.sh upgrade --session-keys 0x<your session keys>
```

Other nodes, or a validator without that value (the upgrade works the same; only the key check is
skipped):

```sh
sudo bash cere-upgrade-helper.sh upgrade
```

The helper:

1. checks your node and notes its current block and network identity;
2. shows exactly what it will change and asks you to confirm;
3. downloads the 8.7.0 image (it changes nothing until that succeeds);
4. saves copies of your settings files;
5. sets the new version and the database setting the new client needs, and records your node's data
   and chain-spec folders in the settings file if they are not there yet;
6. checks that restarting would keep the same data folder, the same keys, every setting and the same
   command line (only the database setting may be added), using every compose file your node was
   started with. **If not, it puts your settings file back and stops without touching the node**;
7. restarts your node on 8.7.0;
8. waits for it to start and checks it;
9. watches it for another 10 minutes, while its memory use settles, before it says `Done`.

The first start can take several minutes while the node opens its database. **Do not stop it.**
If your server has less than 16 GB of RAM or fewer than 4 cores, the check warns you before anything
changes. The new client needs more memory than the old one, so add memory first.

## Step 4: read the result

- `Done: the node runs the release` means you are finished.
- If the check reports `FAIL` because the node is still catching up, wait a few minutes and run the
  check command the helper printed again.
- A validator authors blocks only in its own time slots, so it can take a while before you see one.

## If something goes wrong

Go back to your previous version with:

```sh
sudo bash cere-upgrade-helper.sh rollback
```

This puts back the settings files the helper saved and restarts the node. It works until the Mainnet
upgrade happens; after that, the old client cannot follow the chain.

Then contact us at `<SUPPORT_CHANNEL>`. Please do not delete or move any data.

## Two things never to do

- **Never run your old and new node at the same time.** Two nodes signing with the same keys is an
  offence that can be slashed. The helper replaces the old container; do not start another copy.
- **Never post the output of `docker inspect` or your node's full command line anywhere public.** It can
  contain your node's private network key. If we ask for details, send the helper's output only: it hides
  node keys.
