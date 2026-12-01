# Cere Mainnet: node client upgrade to <R_VERSION>

Audience: everyone who runs a Cere Mainnet validator, RPC node or archive node.

Deadline: **<R_DEADLINE>**

## Why this upgrade is needed

A Mainnet runtime upgrade is planned after the deadline. The new runtime calls host functions
(`ext_ddc_dac_*`) that client <R_VERSION> provides and older clients (5.x, 7.x) do not. A node on an
older client cannot run the new runtime: it stops importing blocks at the upgrade block and stays
stuck there.

Client <R_VERSION> runs today's Mainnet runtime as well, so you can upgrade now. Your validator keeps
producing blocks and voting on finality exactly as it does today. Nothing changes on chain when you
upgrade the client.

This guide covers only the client. **Do not change your session keys.** A separate guide, sent after
the runtime upgrade, covers the one session-key step that will be needed then.

## What you need

| Item              | Value                                         |
|-------------------|-----------------------------------------------|
| Version           | `<R_VERSION>`                                 |
| Docker image      | `cerebellumnetwork/pos-node@<R_IMAGE_DIGEST>` |
| Binary (amd64)    | `<R_BINARY_URL>`                              |
| Binary SHA-256    | `<R_BINARY_SHA256>`                           |
| Release notes     | `<R_RELEASE_URL>`                             |
| Platform          | Linux x86_64 (amd64) only                     |
| Check script      | `scripts/mainnet/upgrade-check.sh` in this repository |

**Use the image by its digest, not by a tag.** Several published `v8.*` images are not suitable:
`v8.1.0-rc1` lacks some of the required host functions, and `v8.5.0` / `v8.6.0` report version
`8.0.1`. "Any v8 image" is not enough. Only the digest above is the release.

## The three rules

1. **Keep the same base path, keystore and node key.** Point the new client at the same data
   directory (the same `--base-path`, or the same Docker volume mounted at `/data`). Your session keys
   live in `<base path>/chains/cere_mainnet/keystore` and your network identity in
   `<base path>/chains/cere_mainnet/network/secret_ed25519` (or wherever your `--node-key` /
   `--node-key-file` flag points). Do not delete, move or purge anything.
2. **Pass the database backend explicitly.** If your current command has no `--database` flag, add
   `--database rocksdb`, which is the database earlier Cere clients use by default. If your current command already has
   `--database paritydb` (or another value), keep that value unchanged. A client started without a
   matching `--database` flag can open a new, empty database next to your existing one and resync
   Mainnet from genesis, with no error.
3. **Change nothing else.** Keep `--chain`, `--name`, `--validator`, ports, RPC flags, telemetry and
   bootnodes as they are. The only changes are the image (or binary) and, if it was missing,
   `--database rocksdb`.

## Before you start

Run the pre-flight check on the host, against your running node. It only reads. It does not stop,
restart or change anything.

```sh
# Docker
./upgrade-check.sh pre --docker <container-name> --image cerebellumnetwork/pos-node@<R_IMAGE_DIGEST>

# Binary / systemd
./upgrade-check.sh pre --systemd <unit-name> --binary /path/to/new/cere --binary-sha256 <R_BINARY_SHA256>
```

It reports:

- the current client, image or binary, and its command-line flags
- which base path is in use and which database it finds there (RocksDB or ParityDB), and which
  `--database` flag that means you need
- whether the keystore and node key are present
- free disk space
- for Docker, whether the release image you pulled has the expected digest
- for binary operators, whether the new binary's SHA-256 matches

Fix anything marked `FAIL` before you continue.

## Upgrade: Docker

1. Pull the release by digest:

   ```sh
   docker pull cerebellumnetwork/pos-node@<R_IMAGE_DIGEST>
   ```

2. Recreate the container with the **same** volume, ports, name and command. Change only the image
   reference, and add `--database rocksdb` if your command did not already have a `--database`
   flag.

   With Docker Compose, edit only the `image:` line (and the command, if needed), then run
   `docker compose up -d <service>`.

   With `docker run`, use your existing command and change only the image, for example:

   ```sh
   docker stop <container-name> && docker rm <container-name>
   docker run -d --name <container-name> \
     <your existing -p / -v / --restart options, unchanged> \
     cerebellumnetwork/pos-node@<R_IMAGE_DIGEST> \
     /usr/local/bin/cere <your existing flags, unchanged> --database rocksdb
   ```

   The image runs as user `cerenetwork` (uid 1000) with its data directory at `/data`, the same as
   earlier `pos-node` images. A volume that worked before keeps working.

   **If your container was started without a `-v` option for `/data`**, Docker put your data in an
   anonymous volume. A new container does not reuse it: it would start with an empty database and an
   empty keystore. The pre-flight check reports this and prints the volume name. Pass it explicitly
   to the new container as `-v <volume-name>:/data`.

## Upgrade: binary / systemd

1. Download the binary and check its hash:

   ```sh
   curl -fLo cere-<R_VERSION> <R_BINARY_URL>
   echo "<R_BINARY_SHA256>  cere-<R_VERSION>" | sha256sum -c -
   chmod +x cere-<R_VERSION>
   ./cere-<R_VERSION> --version
   ```

2. Keep the old binary. Install the new one at the path your unit's `ExecStart` uses (or point
   `ExecStart` at the new file). Add `--database rocksdb` to `ExecStart` if it has no `--database`
   flag. Leave `--base-path` and every other flag unchanged.

3. Restart:

   ```sh
   sudo systemctl daemon-reload
   sudo systemctl restart <unit-name>
   ```

## After the restart

Run the post-flight check against the node's local RPC (default `http://127.0.0.1:9944`):

```sh
./upgrade-check.sh post --expect-version <R_VERSION> [--rpc http://127.0.0.1:9944] \
  [--docker <container-name> | --systemd <unit-name>]
```

It checks:

- `system_version` starts with `<R_VERSION>`
- the node has peers (`system_health`)
- the best block **and** the finalized block both advance during the wait, and the gap between them
  is shown
- the on-chain runtime version the node is running (it is still today's Mainnet runtime; that is
  expected)
- with `--docker` / `--systemd`, how many blocks this node has authored since the restart
  (`Pre-sealed block` log lines)

If you are a validator, also add `--session-keys <the hex you submitted with session.setKeys>`. This
confirms that the restarted node holds all your session keys. It needs your RPC to allow unsafe
methods on localhost, which is the default when the RPC listens only on 127.0.0.1. If your RPC does
not allow them, the script says the check was skipped.

A validator authors a block only when BABE assigns it a slot, so a short window can show 0 authored
blocks and still be healthy. Check again after an hour or so, or watch your logs for
`🔖 Pre-sealed block for proposal at`. A node that follows the chain and has the right keys keeps
authoring and voting on the current runtime.

## If something goes wrong

- **The node starts syncing from block #0.** It has opened a new, empty database. Stop it at once.
  Check that the base path or volume is the same as before and that the `--database` flag matches the
  database the pre-flight check found. Do not delete the old database directory.
- **The node fails to start with an error about `--database`.** The binary is not the release. Check
  the digest or SHA-256 again.
- **Anything else.** Contact us at `<SUPPORT_CHANNEL>` before you delete or move any data.

## If you do not upgrade by the deadline

After the runtime upgrade, a node on an older client cannot import the upgrade block. It stops
following the chain, so it cannot author blocks or vote on finality. Too many such validators would put
Mainnet finality at risk.

To protect the network, validators that have not upgraded by **<R_DEADLINE>** may be chilled by the
Root (sudo) origin. Chilling removes them from the set of validator candidates for the next election.
Your stake stays where it is. Once your node runs <R_VERSION> and is in sync, you can declare your
intention to validate again (`staking.validate`) in the usual way.

We would much rather you upgrade early. If you need help or more time, contact us at
`<SUPPORT_CHANNEL>` before the deadline.
