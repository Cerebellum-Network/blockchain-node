<!--
MAINTAINER NOTES. Short version of node-client-upgrade.md for operators who set up their node with Cere's
earlier validator guide (nodes-installation-scripts). The full guide stays the reference; every case the
helper refuses sends the reader there. Kept in line with the published Notion page: deadlines December 18
and 21, 2026; chill on December 22; Mainnet upgrade on December 24. Placeholder, as in the full guide:
<SUPPORT_CHANNEL> (P9). The helper URL is pinned to commit 1d2b90b9 (PR #887, telemetry required), which
pins the check script at 98502f12; both are in dev history through #887's merge commit.
-->

# [Quick guide] Upgrade your Cere Mainnet node to 8.8.0

For: Cere Mainnet validators who run their node with Docker Compose as Cere's instructions set it up:

- Cere's 2024 validator instructions: a `.env` file next to your `docker-compose.yaml`. This is probably the
  most common setup.
- Cere's earlier public guide (`nodes-installation-scripts`): the settings in `configs/.env.mainnet`.

Folder and container names differ from server to server. The helper recognises which setup you have from the files
themselves, and finds the node container that was started from that folder. If you set up your node another
way, use the [full guide](node-client-upgrade.md).

Do it before: **December 18, 2026**

Final deadline: **December 21, 2026**. Validators still on an older client are removed from the active set on
December 22, 2026, before the Mainnet upgrade on December 24, 2026.

## Why

A Mainnet upgrade is coming that only client 8.8.0 can follow. A node on an older client stops at that
point. Upgrading now changes nothing on chain and keeps your keys and data.

## What you need

- A login to the server that runs your node, with `sudo`.
- An interactive terminal on that server: log in with `ssh` and type the commands there. The helper shows what it
  will change and waits for you to answer `y`. That question needs a terminal: run through `ssh <host> 'bash …'` or
  a script, it is not shown and the helper seems to hang.
- An x86_64 (amd64) server. For validators, 16 GB of RAM is the recommended minimum, with 4 CPU cores.
- About 20 minutes. Your node restarts once.
- The release image: `cerebellumnetwork/pos-node:8.8.0` (optional extra check: its digest is
  `sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485`; the helper checks it for
  you and stops if the image is anything else).

## Is this safe to run?

> 🛡️ **The helper writes no secret to any log or to its output. A new key's secret phrase exists only in the memory of
> the key-generation container (no network, no Docker log) until your node's own binary writes it into your node's
> keystore. `NODE_KEY` and any `--node-key` value are masked in everything the helper prints, including the lines of your
> node's log it shows when the node fails to start or stops. While it runs, its temporary copies of your settings file are
> readable only by their owner; they are removed when it exits, also when you stop it with Ctrl-C, but not if the server
> loses power or the helper is killed with `kill -9`. Afterwards your secrets are where they were before (your settings
> file, Docker's record of your node container, your node's keystore), plus one backup
> of your settings file, which contains `NODE_KEY` and is readable only by its owner.**

> 💡 The helper and the check it runs are open source, in Cere's public `blockchain-node` repository:
> [the helper at commit `1d2b90b9`](https://github.com/Cerebellum-Network/blockchain-node/blob/1d2b90b958b150634856daa3e042194214db438e/scripts/mainnet/upgrade-helper/cere-upgrade-helper.sh) and [the check script at commit `98502f12`](https://github.com/Cerebellum-Network/blockchain-node/blob/98502f12ca0437dadbcc380d0941980c965a6417/scripts/mainnet/upgrade-check.sh).
> You can read every line before you run them.

To confirm that your download is exactly that helper:

```sh
sha256sum cere-upgrade-helper.sh   # must print 788a37db2c9074789834d6044ef65f71013dd85c4637292c4b1fedb3c4e34f1b
```

The helper only runs a check script with the SHA-256 `7cb2c37b9475224f6c66a475cb4c21bd03d6ed6c34403a9772478989eca6f52a`. It verifies that before using it.
Overrides from your shell environment are ignored unless you pass `--dev`, which is meant for testing only.

**What it sends.** It never sends a key, a seed, a secret phrase, a token or the contents of your `.env` off the
server. It connects to Docker Hub (the node image `cerebellumnetwork/pos-node:8.8.0`, whose digest it checks before
anything changes), to GitHub (the one pinned check script, verified by its SHA-256 before it runs), and to your node's
own RPC on the local loopback address, with public keys only.

**What it reads.** Your node container's settings (labels, mounts, command line), your compose files and your settings
file (`.env` or `configs/.env.mainnet`). It reads `NODE_KEY` there only to check that it is set, and never prints it. It
reads which key files exist in your keystore, by name, never their contents. It also reads your node's logs (status,
version and name lines), the amount of memory and the number of CPU cores. It does not read your shell history, SSH
keys, wallets or other files in your home directory.

**What it writes.**
- Your settings file: `VERSION`; `CUSTOM_PARAMETERS` with `--database` and telemetry, without `--no-telemetry`; and
  the data and chain-spec folder lines.
- One backup, `…backup-before-upgrade`, readable only by its owner (mode 600).
- A verified copy of the check script next to the helper.
- Temporary files, removed when it exits.

It does not edit your compose files or your node's data.

**What it prints.** Public keys, folder paths, versions and check results. `NODE_KEY` and any `--node-key` value are
masked in everything it prints.

**Limits, so this note does not claim more than it should:**
- The secret phrase of a new key lives only in memory (in that container's process and its `/dev/shm`). Memory can be
  written to swap, and root on your server can read a running container's memory.
- The checksum above is published in the same repository as the helper. It shows that your copy is the published one.
  It cannot protect you if the repository itself were compromised.
- The helper runs with `sudo` and controls Docker, which is as powerful as root on your server.
- After the upgrade, your node itself reports to telemetry (see Step 4 for exactly what it sends).
- On this setup your node's own command line carries its node key (`--node-key`). Other users on the same server can see
  it there, as before. The helper does not change that, and never prints it.

## Step 1: get the helper

On the server where your blockchain node is running, go to the folder your `docker-compose.yaml` is in (for example
`~/cere-network`) and download the helper:

```sh
# ssh -o ServerAliveInterval=30 user@server.ip
cd ~/cere-network   # or ~/cere-mainnet depending on where the folder your docker-compose.yaml is in
curl -fLO https://raw.githubusercontent.com/Cerebellum-Network/blockchain-node/1d2b90b958b150634856daa3e042194214db438e/scripts/mainnet/upgrade-helper/cere-upgrade-helper.sh
```

Optional check that the file is the reviewed one: `sha256sum cere-upgrade-helper.sh` (on macOS
`shasum -a 256 cere-upgrade-helper.sh`) must print `788a37db2c9074789834d6044ef65f71013dd85c4637292c4b1fedb3c4e34f1b`. The helper in turn only
runs a check script with the SHA-256 `7cb2c37b9475224f6c66a475cb4c21bd03d6ed6c34403a9772478989eca6f52a`.

If the download fails, check the server's internet access; if it still fails, contact us at
`<SUPPORT_CHANNEL>`.

## Step 2: let it look at your setup

```sh
sudo bash cere-upgrade-helper.sh detect
```

It shows what it found: your node's container, which settings file it uses (`.env` or
`configs/.env.mainnet`), where your data is, and which database you use. It changes nothing.

If it prints `STOP:`, the helper does not recognise your setup, or found something it will not upgrade
(for example a node on client 4.x or older). Go to the [full guide](node-client-upgrade.md), section **"Which Docker Compose
setup you have"**, or contact us at `<SUPPORT_CHANNEL>`.

Running it with `sudo` is fine. The helper reads your node's folders from the running container itself,
not from settings in your shell, and writes them into the settings file, so they cannot get lost.

## Step 3: upgrade

Validators, give the helper your **stash address** (the `6…` address you validate with, not a controller).
If you do not know it, open the explorer's [Staking → Account actions](https://explorer.dev.cere.network/?rpc=wss%3A%2F%2Frpc.mainnet.cere.network%2Fws#/staking/actions)
page on Mainnet: it lists the stash and controller of the accounts in your wallet extension.
It reads that stash's session keys from the chain and checks that your node holds them.

![Explorer, Staking → Accounts: copy your stash address](images/explorer-staking-accounts-stash.png)

If your node does not hold them, the helper says the address is probably not this node's stash and skips the key
check:

```sh
sudo bash cere-upgrade-helper.sh upgrade --stash <your stash address>
```

> *At `Go ahead? [y/N]`, answer `y`. The summary above it may say `1 FAIL`: that is expected, the helper fixes it itself.*

**If your ssh connection drops while the helper runs, your node keeps running.** Log in again, go to the same folder
and run `sudo docker ps`. If your node shows `cerebellumnetwork/pos-node:8.8.0` and `Up`, run
`sudo docker logs --tail 5 <container name>`: if the last lines show the block number going up, the upgrade is done.
If it still shows the old version, run the upgrade command again. If the helper then stops with "more than one Cere node", do not change anything and contact us at `<SUPPORT_CHANNEL>`. If no node is running, contact us at `<SUPPORT_CHANNEL>`.

The helper:

1. checks your node and notes its current block and network identity;
2. shows exactly what it will change and asks you to confirm;
3. downloads the 8.8.0 image (it changes nothing until that succeeds);
4. saves copies of your settings files;
5. sets the new version and the database setting the new client needs, turns on telemetry, which is
   required (it removes `--no-telemetry` and adds the telemetry setting if your node does not report to it
   yet; your node keeps its name), and records your node's data and chain-spec folders in the settings file
   if they are not there yet;
6. checks that restarting would keep the same data folder, the same keys, every setting and the same
   command line (only the database and telemetry settings may be added, and `--no-telemetry` removed),
   using every compose file your node was started with. **If not, it puts your settings file back and stops without touching the
   node.** Then go to the [full guide](node-client-upgrade.md), section **"Upgrade: Docker"**, or contact us;
7. restarts your node on 8.8.0;
8. waits for it to start and checks it;
9. watches it for another 10 minutes, while its memory use settles, before it says `Done`.

The first start can take several minutes while the node opens its database. **Do not stop it.**
If your server has less than 16 GB of RAM or fewer than 4 cores, the check warns you before anything
changes. The new client uses more memory than the old one, so we recommend adding memory first ([full guide](node-client-upgrade.md),
section **"What you need"**).

## Step 4: read the result

- `Done: the node runs the release` means you are finished. It now also shows on [telemetry](https://telemetry.polkadot.io/#list/0x81443836a9a24caaa23f1241897d1235717535711d1d3fe24eae4fdc942c092c):
  choose the chain **Cere Mainnet Beta** at the top and look for your node's name. It shows the client
  version (`8.8.0`) and whether the node is in sync.
- What telemetry makes public: your node's name; its client and version; its operating system and
  architecture; its peer id (the node's network public key); its hardware (CPU model, memory, number of
  cores, Linux kernel and distribution, and whether it runs in a virtual machine); the node's hardware
  benchmark scores; its peer count and best and finalized block; and a rough location derived from your
  server's IP address, which the telemetry server sees. It never sends secret keys.
- Telemetry is required for every Mainnet node upgraded with this guide: Cere uses it to see each node's
  version and state during the upgrade. Do not add `--no-telemetry`.
- If the check reports `FAIL` because the node is still catching up, wait a few minutes and run the
  check command the helper printed again. If it still fails, see the [full guide](node-client-upgrade.md), section **"After the
  restart"**.
- If the node stops or restarts during the 10-minute watch, the helper says so: roll back (below) and see
  the [full guide](node-client-upgrade.md), section **"If something goes wrong"**.
- A validator authors blocks only in its own time slots, so it can take a while before you see one.

## If something goes wrong

Go back to your previous version with:

```sh
sudo bash cere-upgrade-helper.sh rollback
```

This puts back the settings files the helper saved and restarts the node, also when the new node has
crashed. It works until the Mainnet upgrade happens; after that, the old client cannot follow the chain.
If the rollback itself prints `STOP:`, see the [full guide](node-client-upgrade.md), section **"If something goes wrong"**.

Then contact us at `<SUPPORT_CHANNEL>`. Please do not delete or move any data.

## Two things never to do

- **Never run your old and new node at the same time.** Two nodes signing with the same keys is an
  offence that can be slashed. The helper replaces the old container; do not start another copy.
- **Never post the output of `docker inspect` or your node's full command line anywhere public.** It can
  contain your node's private network key. If we ask for details, send the helper's output only: it hides
  node keys.
