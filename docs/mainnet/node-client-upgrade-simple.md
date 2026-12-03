<!--
MAINTAINER NOTES. Short version of node-client-upgrade.md for operators who set up their node with Cere's
earlier validator guide (nodes-installation-scripts). The full guide stays the reference; every case the
helper refuses sends the reader there. Placeholders, as in the full guide: <R_DEADLINE> (P8),
<SUPPORT_CHANNEL> (P9). The helper URL is pinned to commit ab301467, which added the helper; merge with a merge commit so it stays in dev history.
-->

# Upgrade your Cere Mainnet node to 8.7.0 (short version)

For: Cere Mainnet validators and node operators who installed their node with Cere's earlier guide
(the `nodes-installation-scripts` folder). If you set up your node another way, use the
[full guide](node-client-upgrade.md).

Do it before: **<R_DEADLINE>**

## Why

A Mainnet upgrade is coming that only client 8.7.0 can follow. A node on an older client stops at that
point. Upgrading now changes nothing on chain and keeps your keys and data.

## What you need

- A login to the server that runs your node, with `sudo`.
- An x86_64 (amd64) server. Validators need at least 16 GB of RAM.
- About 15 minutes. Your node restarts once.

## Step 1: get the helper

On the server, go to the folder you start your node from and download the helper:

```sh
cd ~/nodes-installation-scripts          # or wherever that folder is
curl -fLO https://raw.githubusercontent.com/Cerebellum-Network/blockchain-node/ab301467a7746475f34047a67ea9e41aba77bd42/scripts/mainnet/upgrade-helper/cere-upgrade-helper.sh
```

## Step 2: let it look at your setup

```sh
sudo bash cere-upgrade-helper.sh detect
```

It shows what it found: your node's container, its settings file (`configs/.env.mainnet`), where your
data is, and which database you use. It changes nothing.

If it prints `STOP:`, your setup is different from the earlier guide's. Use the
[full guide](node-client-upgrade.md) instead.

## Step 3: upgrade

Validators, run this with the session keys you submitted when you became a validator (the long `0x…`
value):

```sh
sudo bash cere-upgrade-helper.sh upgrade --session-keys 0x<your session keys>
```

Other nodes:

```sh
sudo bash cere-upgrade-helper.sh upgrade
```

The helper:

1. checks your node and notes its current block and network identity;
2. shows exactly what it will change and asks you to confirm;
3. downloads the 8.7.0 image (it changes nothing until that succeeds);
4. saves copies of your settings files;
5. sets the new version and the database setting the new client needs;
6. restarts your node on 8.7.0;
7. waits for it to start and checks it.

The first start can take several minutes while the node opens its database. **Do not stop it.**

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
  contain your node's private network key. If we ask for details, send the helper's output only.
