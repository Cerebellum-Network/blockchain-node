# Cere Mainnet: node client upgrade to <R_VERSION>

Audience: everyone who runs a Cere Mainnet validator, RPC node or archive node.

Deadline: **<R_DEADLINE>**

## Why this upgrade is needed

A Mainnet runtime upgrade is planned after the deadline. The new runtime calls host functions
(`ext_ddc_dac_*`) that client <R_VERSION> provides and older clients (5.x, 7.x) do not. A node on an
older client cannot run the new runtime: it stops importing blocks at the upgrade block and stays
stuck there.

Client <R_VERSION> also runs today's Mainnet runtime, so you can upgrade before the runtime upgrade.
Upgrading the client changes nothing on chain.

**Plan for more memory.** In our simulation (a local test network under CPU emulation, not Mainnet,
observed for about 2 h 40 min), nodes on the new client line used between about 1.3 and 3.4 GiB of
memory, against about 0.4 GiB for 5.1.0 nodes before the upgrade. One new-client node grew steadily to
about 3.4 GiB and was killed twice; the first kill was for lack of memory. We cannot yet give a minimum
figure for Mainnet. Leave generous memory headroom and watch your node's memory after the upgrade.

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
| Binary needs      | `<R_BINARY_OS_REQUIREMENT>`                   |
| Check script      | `scripts/mainnet/upgrade-check.sh` in this repository |

**Use the image by its digest, not by a tag.** Several published `v8.*` images are not suitable:
`v8.1.0-rc1` lacks some of the required host functions, and `v8.5.0` / `v8.6.0` report version
`8.0.1`. "Any v8 image" is not enough. Only the digest above is the release.

## The three rules

1. **Keep the same base path, keystore and node key.** Point the new client at the same data
   directory (the same `--base-path`, or the same Docker volume mounted at `/data`). Your session keys
   live in `<base path>/chains/cere_mainnet/keystore` (or wherever your `--keystore-path` flag
   points) and your network identity in `<base path>/chains/cere_mainnet/network/secret_ed25519` (or
   wherever your `--node-key` / `--node-key-file` flag points). Do not delete, move or purge anything.
   - If you pass no `--base-path`, the default base path is `~/.local/share/<file name of the binary>`.
     Binary operators: the new binary must keep the **same file name** as the old one (normally
     `cere`), or you must add `--base-path` with your current path. Otherwise the node starts in a new,
     empty directory.
   - The new client refuses to start a validator that has no node key file and no `--node-key` /
     `--node-key-file` (5.x generated one silently). The pre-flight check tells you if yours is missing.
2. **Pass the database backend explicitly, matching what is on disk.** The pre-flight check finds
   your database (RocksDB or ParityDB) and tells you which `--database` value to use. If your command
   already has a `--database` flag that matches, keep it. A client started without a matching
   `--database` flag can open a new, empty database next to your existing one and resync Mainnet from
   genesis, with no error.
3. **Change nothing else.** Keep `--chain`, `--name`, `--validator`, ports, RPC flags, telemetry and
   bootnodes as they are. The only changes are the image (or binary) and, if it was missing, the
   `--database` flag. One exception: `--keystore-uri` (remote keystore) no longer exists in the new
   client and a node passing it does not start. If you use it, contact us at `<SUPPORT_CHANNEL>`
   before upgrading.

## Before you start

Run the pre-flight check on the host, against your running node. It only reads. It does not stop,
restart or change anything.

```sh
# Docker
./upgrade-check.sh pre --docker <container-name> --image cerebellumnetwork/pos-node@<R_IMAGE_DIGEST>

# Binary / systemd
./upgrade-check.sh pre --systemd <unit-name> --binary /path/to/new/cere --binary-sha256 <R_BINARY_SHA256>
```

If your systemd unit starts the node through a wrapper script or takes its flags from an
`EnvironmentFile` variable, the check cannot see the flags and says so. Run it again with
`--args "<the full cere command line>"`.

It reports:

- the current client, image or binary, and its command-line flags
- which base path is in use and which database it finds there (RocksDB or ParityDB), and which
  `--database` flag that means you need
- whether the keystore and node key are present
- free disk space
- for Docker, whether the release image you pulled has the expected digest
- for binary operators, whether the new binary's SHA-256 matches and whether its file name keeps
  the same default base path
- the node's current best block. **Write it down**: the post-flight check needs it (`--min-block`)

Fix anything marked `FAIL` before you continue.

## Upgrade: Docker

1. Pull the release by digest:

   ```sh
   docker pull cerebellumnetwork/pos-node@<R_IMAGE_DIGEST>
   ```

2. Recreate the container with the **same** volume, ports, name and command. Change only the image
   reference, and add the `--database` flag the pre-flight check named if your command did not
   already have one.

   With Docker Compose, edit only the `image:` line (and the command, if needed), then run
   `docker compose up -d <service>`. Do not run `docker compose down` or `docker compose rm`, and do
   not pass `--renew-anon-volumes`: if your data is on an anonymous volume, those discard it.

   With `docker run`, use your existing command and change only the image, for example:

   ```sh
   docker stop <container-name> && docker rm <container-name>
   docker run -d --name <container-name> \
     <your existing -p / -v / --restart options, unchanged> \
     cerebellumnetwork/pos-node@<R_IMAGE_DIGEST> \
     /usr/local/bin/cere <your existing flags, unchanged> --database <value from the pre-flight check>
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
   mkdir -p cere-<R_VERSION> && cd cere-<R_VERSION>
   curl -fLo cere <R_BINARY_URL>
   echo "<R_BINARY_SHA256>  cere" | sha256sum -c -
   chmod +x cere
   ./cere --version
   ```

   The file is named `cere`, the same name as the binary you run today, so the default base path does
   not change (rule 1).

2. Install the new binary at the path your unit's `ExecStart` uses, under the same file name. Add the
   `--database` flag the pre-flight check named to `ExecStart` if it has none. Leave `--base-path`
   and every other flag unchanged.

3. Restart:

   ```sh
   sudo systemctl daemon-reload
   sudo systemctl restart <unit-name>
   ```

## After the restart

Run the post-flight check on the host. It reads the node's local RPC (default
`http://127.0.0.1:9944`) when it answers. A validator's RPC is often not reachable from the host (for
example inside a container without `--unsafe-rpc-external`). In that case, pass `--docker` or
`--systemd` and the script reads the node's own logs instead. **Do not open or widen your node's RPC
for this check.**

```sh
./upgrade-check.sh post --expect-version <R_VERSION> --min-block <best block from the pre-flight> \
  [--reference-rpc <a Mainnet HTTP RPC you trust>] [--rpc http://127.0.0.1:9944] \
  [--session-keys <hex>] [--docker <container-name> | --systemd <unit-name>]
```

It checks:

- `system_version` is exactly `<R_VERSION>` (plus the build's commit suffix). Release candidates and
  other builds fail
- the node has peers (`system_health`)
- the best block **and** the finalized block both advance during the wait, and the gap between them
  is shown
- the node is no longer syncing, and its best block is past the one it had before the upgrade
  (`--min-block`). A node that restarted from block #0 on a new database fails here
- with `--reference-rpc`, that the node is within a few blocks of that RPC's head and, when the node's
  RPC answers, runs the same runtime version
- with `--docker` / `--systemd`, how many blocks this node has authored since the restart
  (`Pre-sealed block` log lines)

Validators must add `--session-keys <the hex you submitted with session.setKeys>`, together with
`--docker`, `--systemd` or `--base-path`; the check fails without them on a validator node.
- If the node's RPC answers and allows it, the script asks the node (`author_hasSessionKeys`). That
  confirms the node can load all your session keys.
- Otherwise the script checks the keystore directory on disk (honouring `--keystore-path`). It checks
  that a non-empty key file exists for every session key, under that key's type (`gran`, `babe`,
  `imon`, `audi`). This is a weaker check: it does not prove the files can be loaded. Your node
  authoring blocks (`Pre-sealed block` in its logs) and taking part in finality is the final
  confirmation.

**Do not enable unsafe RPC methods (`--rpc-methods unsafe`) for this check.**

When the script reads the node's logs, it needs the lines the node prints at startup (its version and
role). If log rotation or a log file has removed them, the script says so. Docker operators can then
add `--image cerebellumnetwork/pos-node@<R_IMAGE_DIGEST>`, and anyone can add
`--role validator` (or `--role full`). The script does not silently skip the validator checks.

If the node has only just restarted and is still catching up, wait a few minutes and run the check
again.

A validator authors a block only when BABE assigns it a slot, so a short window can show 0 authored
blocks and still be healthy. Check again after an hour or so, or watch your logs for
`🔖 Pre-sealed block for proposal at`.

## If something goes wrong

- **The node starts syncing from block #0.** It has opened a new, empty database. Stop it at once.
  Check that the base path or volume is the same as before and that the `--database` flag matches the
  database the pre-flight check found. Do not delete the old database directory.
- **The node fails to start with an error about `--database`.** The binary is not the release. Check
  the digest or SHA-256 again.
- **Anything else.** Contact us at `<SUPPORT_CHANNEL>` before you delete or move any data.

Switching back to your previous client has not been tested. After the runtime upgrade it is not
possible at all, because the previous client cannot run the new runtime. If you hit a problem, contact
us rather than switching back.

## If you do not upgrade by the deadline

After the runtime upgrade, a node on an older client cannot import the upgrade block. It stops
following the chain, so it cannot author blocks or vote on finality. Too many such validators would put
Mainnet finality at risk.

A validator that is still in the active set with an old client can be reported offline. That is an
offence which can carry a slash for the validator and its nominators.

The stuck node also keeps using memory. In our simulation (local, CPU-emulated), old-client nodes
frozen at the upgrade block grew from about 0.4 GiB to 2.2–2.5 GiB within about 50 minutes and to
about 2.5–3.1 GiB later in the same run, and another node on the same machine was killed for lack of memory.
Do not leave an old client running next to other services.

To protect the network, validators that have not upgraded by **<R_DEADLINE>** may be chilled by the
Root (sudo) origin. Chilling removes them from the set of validator candidates for the next election.
Chilling itself does not move or slash stake. Once your node runs <R_VERSION> and is in sync, you can
declare your intention to validate again (`staking.validate`) in the usual way.

We would much rather you upgrade early. If you need help or more time, contact us at
`<SUPPORT_CHANNEL>` before the deadline.
