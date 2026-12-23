<!--
MAINTAINER NOTES. Not shown when the page is rendered. Remove nothing here; fill the placeholders.

This page is a TEMPLATE. Every <PLACEHOLDER> below must be replaced before it is published to
validators. For each one: what goes there, who or what produces it, why the guide needs it, and what
must exist first.

P1 <R_VERSION> — FILLED: 8.8.0. Tag v8.8.0 → a99e253e1992471fd930ce7e5736057ac1117347 on dev (owner
   rulings T3, T4); nodes report "8.8.0-a99e253e199".
   What:    the client version, e.g. 8.8.0. Exactly the `version` of node/cli/Cargo.toml (crate
            cere-cli) on the release commit; nodes report it as "<R_VERSION>-<commit>".
   Who:     set by the client version bump PR (blockchain-node PR #868, 8.8.0), merged into the
            branch the release is built from.
   Why:     operators and upgrade-check.sh (`post --expect-version`) compare it with what the node
            reports. Every published v8 image (v8.5.0, v8.6.0) reports 8.0.1, so without a new
            version the release cannot be told apart.
   Needs:   the bump merged; the release commit frozen (no further client changes, owner ruling E1).

P2 <R_IMAGE_DIGEST> — FILLED: sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485.
   cerebellumnetwork/pos-node:8.8.0 (G2: tag without "v"; `latest` untouched), published by release-image.yaml
   run 47368206810 from tag v8.8.0. It is a single linux/amd64 manifest, NOT a multi-arch index: ruling G3
   ships amd64 first and arm64 later, which sequences F2 below. The text and the "Platform" row say amd64 only.
   The notes below are the original requirement, kept for the arm64 follow-up.
   What:    the sha256 digest of the MULTI-ARCH INDEX (manifest list) of
            cerebellumnetwork/pos-node:v<R_VERSION>, in the form sha256:<64 hex>. The index must hold
            both linux/amd64 and linux/arm64 images (owner ruling F2); `docker pull` by the index
            digest then picks the host's platform. `docker buildx imagetools inspect
            cerebellumnetwork/pos-node:v<R_VERSION>` prints it as "Digest:" with one "Platform:" line per
            image.
   Who:     the GitHub workflow "Publish docker image to DockerHub"
            (.github/workflows/publish-docker-image-to-dockerhub.yaml). It runs when the GitHub
            release for tag v<R_VERSION> is published, retags the image built for the release commit
            and prints the digest. That workflow re-tags with `docker pull` / `docker tag` / `docker
            push`, which carries ONE platform only, so as written it cannot publish a multi-arch index.
            The arm64 build pipeline is being worked out: .github/workflows/manual-build.yaml builds
            amd64 only, and an arm64 build takes over 6 h and is killed on the GitHub runner; the owner
            suggests a multi-step build with caching (F2).
   Why:     tags can be moved or reused, and several v8 tags are unsuitable. Operators pull and
            verify by digest, and the pre-flight check refuses a tag.
   Needs:   P1; tag v<R_VERSION> and its GitHub release, aligned by whoever the owner names (ruling
            E2).

P3 <R_BINARY_URL>, P4 <R_BINARY_SHA256> — RETIRED. The release is Docker-only (owner ruling F2). Binary
   operators switch to the Docker image in this upgrade ("Switching from the binary to Docker").

P5 <R_RELEASE_URL> — FILLED: https://github.com/Cerebellum-Network/blockchain-node/releases/tag/v8.8.0
   There is no GitHub Release object (G4); that URL shows the annotated tag and its release notes.
   What:    https://github.com/Cerebellum-Network/blockchain-node/releases/tag/v<R_VERSION>
   Who:     whoever publishes the GitHub release (ruling E2).
   Why:     release notes and the provenance of the image.
   Needs:   P1 and the published release.

P6 <R_BINARY_OS_REQUIREMENT> — RETIRED. Docker-only: the image carries its own userland
   (phusion/baseimage:jammy-1.0.1), so the host's glibc does not matter. The host needs Docker on Linux,
   amd64 only for this release (the "Platform" row; G3).
P7 <R_HARDWARE_REQUIREMENT> — FILLED by owner rulings F3 and L13: validators need at least 16 GB of RAM
   and 4 CPU cores. Disk is not specified. Neither ruling states anything for RPC and archive nodes.
   Ruling T12 words it for operators as "16 GB of RAM recommended minimum".

P8 <R_DEADLINE> — FILLED from the published Notion page: do it before December 18, 2026; final deadline
   December 21, 2026; validators still on an older client chilled on December 22, 2026; Mainnet upgrade on
   December 24, 2026.
   What:    date and time (UTC) by which nodes must run <R_VERSION>.
   Who:     the owner.
   Why:     it is the date after which validators still on an old client may be chilled (rulings
            "Validators that don't upgrade by a deadline are evicted by sudo" and E7). It must fall
            before the runtime upgrade that needs the new host functions; the owner's planned window
            for that upgrade is 2026-12-14..18 (ruling D2). The plan's draft sequence asks for at least
            14 days between the release (P1-P5) and the deadline. Reconcile the two before setting it.
   Needs:   P1, P2, P5 published; the date of the runtime upgrade.

P9 <SUPPORT_CHANNEL>
   What:    where operators ask for help (e.g. a Discord channel or email address).
   Who:     the owner / Marketing.
   Why:     the guide tells operators to contact us instead of deleting data or switching back.
   Needs:   nothing.

P10 <UPGRADE_CHECK_URL> — FILLED: pinned to commit 98502f12 (SHA-256 7cb2c37b…f52a), from PR #887: a recreate may
   drop --no-telemetry, which the telemetry change in rule 3 needs. The upgrade helper (1d2b90b9) pins the same
   commit. Both are in dev history through #887's merge commit. Before that: commit dde464fb (SHA-256 ddb868d5…473c). It has everything this text
   uses: the --compose-dir check including override files, the rendered-command comparison and its redacted diff, and
   rendering of YAML block and list commands (ruling T21). The upgrade helper then pinned 8833aef1 (a21958a8…c99c),
   which differs only in that block/list rendering. Earlier pins (fb83170f, 868b7c64, 7b6dbac3, bd7e039b, a7d65b9c)
   lack later fixes; a7d65b9c can print a node key in that diff. The script is
   not at tag v8.7.0, so a tag-pinned URL would 404. A commit-pinned URL cannot change under operators. Merge
   the PR with a merge commit, not a squash, so dde464fb stays in dev's history.
   What:    a raw download URL of scripts/mainnet/upgrade-check.sh at the release tag, e.g.
            https://raw.githubusercontent.com/Cerebellum-Network/blockchain-node/v<R_VERSION>/scripts/mainnet/upgrade-check.sh
   Who:     follows from the release tag once this PR (#823) is merged into the release branch.
   Why:     operators run it before and after the upgrade; a tag-pinned URL cannot change under them.
   Needs:   this PR merged into the branch the tag is cut from; P1.

CENSUS EXPECTED TOKEN (T-1, designer r48 rule): 8.8.0-a99e253e199, the release's version string after the
   implementation prefix is stripped. Confirm it against the agent string rpc-1 reports once it runs 8.8.0.

Not a placeholder for us: "<a Mainnet HTTP RPC you trust>" in the post-flight command is filled in
by the operator. Cere may offer its public endpoint here; the HTTP form of
wss://rpc.mainnet.cere.network/ws has not been checked.

PREREQUISITES FOR PUBLISHING THIS GUIDE, IN ORDER
 1. Client version bump merged (PR #868) and carried to the release branch; no other client change
    (rulings E1, E2).
 2. Release commit frozen. Its client must provide every host function the target runtime imports,
    open existing Mainnet databases in place without new flags, and follow Mainnet on the current
    runtime (the plan's release gates).
 3. DONE for amd64: tag v8.8.0 and pos-node:8.8.0 (sha256:63a9e8e88166…) published (T3; G2, G3, G4) -> P2, P5.
    arm64 follows later (G3).
 4. Rolled out first on Cere's own Mainnet nodes, with findings recorded (ruling E3). Each production
    act is approved by the owner when it starts.
 5. Deadline set against the runtime-upgrade date (P8); support channel chosen (P9).
 6. This PR merged so the script exists at the release tag -> P10.
 7. All placeholders filled, the page re-checked, then handed to Marketing.
-->

# Cere Mainnet: node client upgrade to 8.8.0

Audience: everyone who runs a Cere Mainnet validator, RPC node or archive node.

Do it before: **December 18, 2026** <!-- P8 -->

Final deadline: **December 21, 2026**. Validators still on an older client are removed from the active set on
December 22, 2026, before the Mainnet upgrade on December 24, 2026.

## Why this upgrade is needed

A Mainnet runtime upgrade is planned after the deadline. The new runtime calls host functions
(`ext_ddc_dac_*`) that client 8.8.0 provides and older clients (5.x, 7.x) do not. A node on an
older client cannot run the new runtime: it stops importing blocks at the upgrade block and stays
stuck there.

Client 8.8.0 also runs today's Mainnet runtime, so you can upgrade before the runtime upgrade.
Upgrading the client changes nothing on chain.

**For validators, 16 GB of RAM is the recommended minimum, with 4 CPU cores.** The new client uses more memory than 5.x. In our simulation
(a local test network under CPU emulation, not Mainnet, observed for about 2 h 40 min), nodes on the new
client line used between about 1.3 and 3.4 GiB, against about 0.4 GiB for 5.1.0 nodes before the
upgrade. One new-client node grew steadily to about 3.4 GiB and was killed twice; the first kill was for
lack of memory. Watch your node's memory after the upgrade.

This guide covers only the client. **Do not change your session keys.** A separate guide, sent after
the runtime upgrade, covers the one session-key step that will be needed then.

## What you need

<!-- Rows map to maintainer notes: Version P1, Docker image P2, Release notes P5, Check script P10.
     Hardware is owner ruling F3. -->
| Item              | Value                                         |
|-------------------|-----------------------------------------------|
| Version           | `8.8.0`                                 |
| Docker image      | `cerebellumnetwork/pos-node:8.8.0` (digest `sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485`, an optional extra check) |
| Release notes     | `https://github.com/Cerebellum-Network/blockchain-node/releases/tag/v8.8.0`                             |
| Platform          | Docker on Linux, amd64 (x86_64)               |
| Hardware          | Validators: 16 GB of RAM recommended minimum, 4 CPU cores |
| Check script      | `https://raw.githubusercontent.com/Cerebellum-Network/blockchain-node/98502f12ca0437dadbcc380d0941980c965a6417/scripts/mainnet/upgrade-check.sh`                         |

**The release is a Docker image only.** If you run the `cere` binary today (for example under
systemd), you switch to the Docker image in this upgrade; see "Switching from the binary to Docker"
below. The image is for linux/amd64 (x86_64) hosts. An arm64 image is not published yet; if your node runs
on arm64, contact us at `<SUPPORT_CHANNEL>` before upgrading.

**Use exactly `cerebellumnetwork/pos-node:8.8.0`.** Several published `v8.*` images are not suitable:
`v8.1.0-rc1` lacks some of the required host functions, and `v8.5.0` / `v8.6.0` report version
`8.0.1`. "Any v8 image" is not enough. The pre- and post-flight checks confirm, by the digest above,
that the image you run is the release.

## The three rules

1. **Keep the same base path, keystore and node key.** Point the new client at the same data
   directory (the same `--base-path`, or the same Docker volume mounted at `/data`). Your session keys
   live in `<base path>/chains/cere_mainnet/keystore` (or wherever your `--keystore-path` flag
   points) and your network identity in `<base path>/chains/cere_mainnet/network/secret_ed25519` (or
   wherever your `--node-key` / `--node-key-file` flag points). Do not delete, move or purge anything.
   - Binary operators: your base path is the directory the pre-flight check reports (by default
     `~/.local/share/cere` of the user the node runs as). It becomes the container's `/data`.
   - The new client refuses to start a validator that has no node key file and no `--node-key` /
     `--node-key-file` (5.x generated one silently). The pre-flight check tells you if yours is missing.
   - Stop the old node before you start the new one, and never run both. Two nodes signing with the
     same keys is an equivocation, which can be slashed. The post-flight check warns if another Cere
     node is running on the host.
2. **Pass the database backend explicitly, matching what is on disk.** The pre-flight check finds
   your database (RocksDB or ParityDB) and tells you which `--database` value to use. If your command
   already has a `--database` flag that matches, keep it. A missing flag is a `FAIL` in the check. A
   client started without a matching `--database` flag can open a new, empty database next to your
   existing one and resync Mainnet from genesis, with no error. Where the flag goes:
   - in a `docker run` command: after your other flags;
   - in a compose `command:` of the form `bash -c "/usr/local/bin/cere …"`: **inside the quotes**. After the
     closing quote it does not reach the node;
   - if that command ends with `${CUSTOM_PARAMETERS}` inside the quotes, you can put it in the
     `CUSTOM_PARAMETERS=` line of the env file instead.
3. **Change nothing else, apart from telemetry.** Keep `--chain`, `--name`, `--validator`, ports, RPC flags
   and bootnodes as they are. The only changes are the image, the `--database` flag if it was missing, and
   telemetry, which is required: remove `--no-telemetry` if your command has it, and add
   `--telemetry-url 'wss://telemetry.polkadot.io/submit/ 0'` unless your command already sends to
   `wss://telemetry.polkadot.io/submit/`. One exception: `--keystore-uri` (remote keystore) no longer
   exists in the new client, and a node passing it does not start. If you use it, contact us at `<SUPPORT_CHANNEL>` <!-- P9 -->
   before upgrading.

## Before you start

### Is this safe to run?

The check script is open source, in Cere's public `blockchain-node` repository:
[the check script at commit `98502f12`](https://github.com/Cerebellum-Network/blockchain-node/blob/98502f12ca0437dadbcc380d0941980c965a6417/scripts/mainnet/upgrade-check.sh). You can read every line before you run it. To confirm your
download is exactly that file, `sha256sum upgrade-check.sh` must print `7cb2c37b9475224f6c66a475cb4c21bd03d6ed6c34403a9772478989eca6f52a`. That checksum is published in the same
repository as the script: it shows that your copy is the published one, but it cannot protect you if the repository
itself were compromised.

If you use the upgrade helper from the [short guide](node-client-upgrade-simple.md) instead, its "Is this safe to run?"
section says what the helper reads, writes and sends.

Run the pre-flight check on the host, against your running node. It only reads. It does not stop,
restart or change anything.

```sh
curl -fLO https://raw.githubusercontent.com/Cerebellum-Network/blockchain-node/98502f12ca0437dadbcc380d0941980c965a6417/scripts/mainnet/upgrade-check.sh   # P10
chmod +x upgrade-check.sh
sha256sum upgrade-check.sh    # optional: must print 7cb2c37b9475224f6c66a475cb4c21bd03d6ed6c34403a9772478989eca6f52a

# Docker
./upgrade-check.sh pre --docker <container-name> --image cerebellumnetwork/pos-node@sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485

# Binary under systemd (checks the node you run today, before you switch to Docker)
./upgrade-check.sh pre --systemd <unit-name>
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
- the node's current best block and its peer id. **Write both down**: the post-flight check needs them
  (`--min-block`, `--peer-id`). They come from the node's RPC when that RPC is this node, otherwise from
  the node's logs, so you do not need to open the RPC. If the node's startup line has rotated out of
  its logs, the check says the peer id is unknown rather than guessing; post-flight then skips that
  comparison.

Fix anything marked `FAIL` before you continue.

## Upgrade: Docker

**Never paste the output of `docker inspect`, `docker ps --no-trunc` or your container's command line
anywhere public (chat, tickets, forums).** On a validator the command line usually holds `--node-key`,
the node's private network key. When you share details with us, share the version and log lines only.

1. Pull the release:

   ```sh
   docker pull cerebellumnetwork/pos-node:8.8.0
   ```

   Optional extra check: the image's digest must be `sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485`.

   ```sh
   docker image inspect --format '{{json .RepoDigests}}' cerebellumnetwork/pos-node:8.8.0
   ```

   It lists `cerebellumnetwork/pos-node@sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485`. The pre- and post-flight checks verify this digest as well.

2. Recreate the container with the **same** volume, ports, name and command. Change only the image
   reference, add the `--database` flag the pre-flight check named if your command did not already have
   one, and make the telemetry change in rule 3.

   With Docker Compose, edit only the `image:` line (and the command, if `--database` or telemetry needs it), then run
   `docker compose up -d <service>`. Do not run `docker compose down` or `docker compose rm`, and do
   not pass `--renew-anon-volumes`: if your data is on an anonymous volume, those discard it.

   **If your compose file takes the image from `.env`**, for example
   `image: cerebellumnetwork/pos-node:${VERSION}`, leave the compose `image:` line as it is and change
   only the `VERSION=` line in `.env`, to the release tag. The pre- and post-flight checks verify that the
   image is the release, by its digest:

   ```sh
   VERSION=8.8.0
   ```

   Add the `--database` flag too if the check asked for it (rule 2), and make the telemetry change (rule 3):
   in the compose `command:`, or in `CUSTOM_PARAMETERS=` if your command passes it on. Change nothing else in `.env`: it often holds
   the node's other settings. **Before you recreate, run the pre-flight check again with
   `--compose-dir <the directory you run compose in>`.** It reads the compose file and the env file the
   way a recreate will, and FAILs if the new container would mount a different or empty data directory,
   or start with an empty variable such as `NODE_KEY`. Any FAIL there: do not recreate. Then run
   `docker compose up -d --no-deps <service>`. The setups described below are the common ones.

   To check which image the running container uses, without printing its command line:

   ```sh
   docker image inspect --format '{{json .RepoDigests}}' "$(docker inspect --format '{{.Image}}' <container-name>)"
   ```

   It must list `cerebellumnetwork/pos-node@sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485`.

   With `docker run`, use your existing command and change only the image and what rules 2 and 3 ask for, for example:

   ```sh
   docker stop <container-name> && docker rm <container-name>
   docker run -d --name <container-name> \
     <your existing -p / -v / --restart options, unchanged> \
     cerebellumnetwork/pos-node:8.8.0 \
     /usr/local/bin/cere <your existing flags, with the telemetry change in rule 3> --database <value from the pre-flight check>
   ```

   The image runs as user `cerenetwork` (uid 1000) with its data directory at `/data`, the same as
   earlier `pos-node` images. A volume that worked before keeps working.

   **If your container was started without a `-v` option for `/data`**, Docker put your data in an
   anonymous volume. A new container does not reuse it: it would start with an empty database and an
   empty keystore. The pre-flight check reports this and prints the volume name. Pass it explicitly
   to the new container as `-v <volume-name>:/data`.

### Which Docker Compose setup you have

External validators most likely run one of two setups, both based on Cere's `nodes-installation-scripts`
repository. Tell them apart by what is in the files, not by the container's name: `cere_validator_node`
appears in both.

Find the directory you start the node from:

```sh
docker inspect --format '{{index .Config.Labels "com.docker.compose.project.working_dir"}}' <container-name>
```

- **Setup A, Cere's 2024 validator instructions.** That directory (usually `~/cere-network`) has a
  `.env` with `NODE_KEY=` and `BOOT_NODE_ID=` lines, and its `docker-compose.yaml` mounts
  `${MOUNT_SOURCE}:/data` and `${SPEC_SOURCE}:/cereio/spec-data`. We expect this to be the most common
  setup, because it is how validators rejoined after the 2024 recovery; we cannot see external hosts
  to confirm it.
- **Setup B, the earlier public guide.** There is no `.env` with `NODE_KEY=`. The settings are in
  `configs/.env.mainnet`, and the compose command has `--chain /cereio/spec-data/${SPEC_PATH}/customSpecRaw.json`.

- **Your own compose file.** The `image:` line names a fixed tag, for example
  `image: cerebellumnetwork/pos-node:v7.3.15`, instead of `${VERSION}`. See "Your own compose file"
  below.

If none of these matches, use the general steps above.

**If the compose directory belongs to root**, for example `/root/cere-network`, do every step below as
root, in a root login shell (`sudo -i`). This includes reading the files, the pre-flight check and the
recreate. A `~/cere-data` in the compose file then means `/root/cere-data`, the directory the running
node uses. If your login can run `docker` with `sudo` but cannot open a root shell, you cannot read the
compose file: ask someone with root access to do the upgrade.

### Setup A: Cere's 2024 validator instructions (`~/cere-network`)

The 2024 instructions set `MOUNT_SOURCE` and `SPEC_SOURCE` as shell variables, and the compose file
needs them. In a new shell they are gone, so a recreate would mount nothing at `/data`. Step 2 writes
them into `.env` from the running container, so they no longer depend on your shell or on `sudo`.

1. Go to the directory and run the pre-flight check. **Write down the best block and peer id it prints.**

   ```sh
   cd ~/cere-network                  # the directory found above
   C=cere_validator_node              # your container, as `docker ps` shows it
   ./upgrade-check.sh pre --docker "$C" --image cerebellumnetwork/pos-node@sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485
   ```

2. Write the running container's folders into `.env`:

   ```sh
   MS=$(docker inspect -f '{{ range .Mounts }}{{ if eq .Destination "/data" }}{{ .Source }}{{ end }}{{ end }}' "$C")
   SS=$(docker inspect -f '{{ range .Mounts }}{{ if eq .Destination "/cereio/spec-data" }}{{ .Source }}{{ end }}{{ end }}' "$C")
   echo "data:$MS"; echo "spec:$SS"
   cp -p .env .env.before-8.8.0
   grep -q '^MOUNT_SOURCE=' .env || echo "MOUNT_SOURCE=$MS" >> .env
   grep -q '^SPEC_SOURCE=' .env || echo "SPEC_SOURCE=$SS" >> .env
   ```

   Both paths must be non-empty. If `echo` shows an empty path, stop and contact us. If `.env` already
   had `MOUNT_SOURCE=` or `SPEC_SOURCE=` lines, they must equal these two paths. The
   `DATA_MOUNT_SOURCE=` and `SPEC_MOUNT_SOURCE=` lines from 2024 are not used by the compose file;
   leave them.

3. In `.env`, change these two lines and nothing else (rule 3: leave out `--no-telemetry`, and leave out the
   `--telemetry-url` part if your command already sends to `wss://telemetry.polkadot.io/submit/`):

   ```sh
   VERSION=8.8.0
   CUSTOM_PARAMETERS=<what it held before> --database <value from the pre-flight check> --telemetry-url 'wss://telemetry.polkadot.io/submit/ 0'
   ```

   `${CUSTOM_PARAMETERS}` sits inside the quoted `bash -c "…"` command of this compose file, so the
   flag reaches the node.

4. **Check before you recreate.** It must show no FAIL about the compose setup:

   ```sh
   ./upgrade-check.sh pre --docker "$C" --compose-dir . --image cerebellumnetwork/pos-node@sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485
   ```

   Look for `a recreate mounts the same /data`, `a recreate mounts the same /cereio/spec-data`,
   `every variable service validator_node uses is set`, `a recreate renders the same command as the
   running node` and `a recreate passes --database`. The check reads every compose file the container
   was created from, including a `docker-compose.override.yml`. **Any FAIL on these lines: do not
   recreate.** Run the check and the recreate below as the same user. Fix `.env`, or put back `.env.before-8.8.0` and contact us. Note
   that the check still says the running command has no `--database`; that is the old container.

5. Recreate the node from the same directory:

   ```sh
   unset MOUNT_SOURCE SPEC_SOURCE
   docker-compose --env-file .env pull validator_node
   docker-compose --env-file .env up -d --no-deps validator_node
   ```

   `unset` makes sure old shell variables cannot override `.env`. Newer Docker installs spell the
   command `docker compose`, with the same arguments. If `docker-compose` stops with
   `Network … needs to be recreated - option "com.docker.network.enable_ipv6" has changed`, nothing was
   changed: run the same two lines with `docker compose`. We saw this with docker-compose 1.29.2 and a
   current Docker Engine.

6. Run the post-flight check with `--docker "$C"`, the best block and the peer id from step 1. Your
   node key comes from `NODE_KEY` in `.env`, so the peer id stays the same.

### Setup B: the earlier public guide (`configs/.env.mainnet`)

The settings are in `configs/.env.mainnet`. The data is in `./chain-data`, mounted at `/data`. Run the
commands below from the clone's directory.

1. Run the pre-flight check against your container, for example
   `./upgrade-check.sh pre --docker add_validation_node_custom --image cerebellumnetwork/pos-node@sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485`.
   Write down the best block and peer id.
2. Open the compose file and look at your service's `command:`. If it still contains `--ws-port 9944`,
   `--ws-external` or `--unsafe-ws-external`, your node runs client 4.x or older: clients from 5.x on
   refuse those flags. **Moving a 4.x database straight to 8.8.0 has not been tested. Contact us at
   `<SUPPORT_CHANNEL>` before you upgrade such a node.** If your node runs a 5.x or 7.x client today,
   those flags are already gone and you can continue.
3. In `configs/.env.mainnet`, change only these two lines (rule 3: leave out `--no-telemetry`, and leave out
   the `--telemetry-url` part if your command already sends to `wss://telemetry.polkadot.io/submit/`):

   ```sh
   VERSION=8.8.0
   CUSTOM_PARAMETERS=<what it held before> --database <value from the pre-flight check> --telemetry-url 'wss://telemetry.polkadot.io/submit/ 0'
   ```

   In these compose files `${CUSTOM_PARAMETERS}` sits inside the quoted `bash -c "…"` command, so the
   flag reaches the node.
4. **Check before you recreate:**

   ```sh
   ./upgrade-check.sh pre --docker <container-name> --compose-dir . --env-file configs/.env.mainnet \
     --image cerebellumnetwork/pos-node@sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485
   ```

   Any FAIL about the compose setup (a different or empty `/data`, an empty variable, a changed
   command): do not recreate. Run the check and the recreate as the same user: a `~/…` path in the
   compose file means a different directory for another user or under `sudo`, and the check says
   which user it checked for.
   This matters in particular if your container was started from `docker-compose.nodes.yaml`. That file
   mounts `~/cere-data`, which is a different directory when you run it as another user or with
   `sudo`, and a recreate would then start the node on empty data.
5. Recreate the service. **Always pass `--env-file ./configs/.env.mainnet`**: without it the image
   version, node name and chain spec path are empty.

   ```sh
   docker-compose --env-file ./configs/.env.mainnet pull <service>
   docker-compose --env-file ./configs/.env.mainnet up -d --no-deps <service>
   ```

   `<service>` is `add_validation_node_custom` with `docker-compose.yaml`. A node started from
   `docker-compose.nodes.yaml` needs `-f docker-compose.nodes.yaml` and that file's service name:
   `validator_node` (container `cere_validator_node`), `full_node` (`cere_full_node`) or `archive_node`
   (`cere_archive_node`). The check prints it. If the check in step 4 listed
   other compose files than `docker-compose.yaml` (and its `docker-compose.override.yml`, which compose
   loads by itself), pass every listed file with `-f`, in the listed order, and use the service name the
   check printed. `docker compose` works with the same arguments.
6. Run the post-flight check with `--docker <container-name>`. This setup publishes the node's RPC on
   port 9944 with `--rpc-methods=Unsafe`, so the check reads the RPC. Leave those settings as they are
   for this upgrade. A node that is not a validator, such as an RPC node, needs no `--session-keys`.

### Your own compose file

This covers a compose file that names the image with a fixed tag and lists its own flags, for example an
archive node's with `--pruning archive`. The variables in the compose file come from the `.env` in the
compose directory, or from the file you pass with `--env-file`. An `env_file:` entry in the compose file
only sets the container's environment.

1. Run the pre-flight check against your container and write down the best block and peer id.
2. Make a copy of the compose file, then change only these things in it: the `image:` line, the
   `--database` flag if the check asked for one, and telemetry (rule 3).

   ```sh
   cp -p docker-compose.yml docker-compose.yml.before-8.8.0
   ```

   ```yaml
   image: cerebellumnetwork/pos-node:8.8.0
   ```

   Add `--database <value from the pre-flight check>` to the command, inside the quotes if the command
   is `bash -c "…"`. Apart from the telemetry change in rule 3, keep every other flag as it is, in
   particular `--pruning archive` on an archive node.
3. **Check before you recreate:**

   ```sh
   ./upgrade-check.sh pre --docker <container-name> --compose-dir <the compose directory> \
     --image cerebellumnetwork/pos-node@sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485
   ```

   Add `--env-file <file>` if you start the node with `--env-file`. Any FAIL about the compose setup:
   do not recreate. The check reads the `command:` whether it is one `bash -c "…"` line, a YAML block (`command: |-`
   with one part per line; put `--database <value>` on its own line, or in `CUSTOM_PARAMETERS`) or a YAML list (put
   `--database` and the value as two separate items: one list item is never split). If the check says the command is not of the form `bash -c "…"` and was not
   compared, compare it yourself: apart from `--database`, the telemetry argument
   (`--telemetry-url 'wss://telemetry.polkadot.io/submit/ 0'`), a removed `--no-telemetry` and a `--name` when the running node has none, the
   `command:` in the compose file must give the same flags as the running node. Read them with `docker inspect --format '{{json .Args}}'
   <container-name>`, and do not share that output: on a validator it holds `--node-key`.
4. Recreate the service from the compose directory, with every compose file the check listed:

   ```sh
   docker compose -f <each listed file> pull <service>
   docker compose -f <each listed file> up -d --no-deps <service>
   ```

5. Run the post-flight check with `--docker <container-name>`. An archive node's first start can take
   longer than a validator's (see "After the restart").

To switch back, put the copy from step 2 back and run step 4 again.

## Switching from the binary to Docker

If you run the `cere` binary today, the upgrade moves the node into the release image. It keeps the
same data directory and keys, and the same flags apart from the changes in step 5.

1. Run the pre-flight check against the running node (`pre --systemd <unit-name>`, above). Note the
   **base path**, the **`--database` value** and the **best block** it reports.

2. Pull the release:

   ```sh
   docker pull cerebellumnetwork/pos-node:8.8.0
   ```

   Optional extra check: the image's digest must be `sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485`.

   ```sh
   docker image inspect --format '{{json .RepoDigests}}' cerebellumnetwork/pos-node:8.8.0
   ```

   It lists `cerebellumnetwork/pos-node@sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485`. The pre- and post-flight checks verify this digest as well.

3. Stop the binary and keep it from starting again:

   ```sh
   sudo systemctl stop <unit-name>
   sudo systemctl disable <unit-name>
   ```

4. The image runs as user `cerenetwork` (uid 1000). Give it your data directory:

   ```sh
   sudo chown -R 1000:1000 <base path>
   ```

   If your flags point `--keystore-path` or `--node-key-file` outside the base path, do the same for
   those paths.

5. Start the node from the image. Mount the base path at `/data` and pass `--base-path /data`; keep every
   other flag from your unit's `ExecStart`, add the `--database` value from step 1 if it was missing, and make
   the telemetry change in rule 3:

   ```sh
   docker run -d --name cere-node --restart unless-stopped --network host \
     -v <base path>:/data \
     cerebellumnetwork/pos-node:8.8.0 \
     /usr/local/bin/cere --base-path /data <your other flags, with the telemetry change in rule 3> --database <value from step 1>
   ```

   - `--network host` keeps the ports your node uses today, and its RPC stays on `127.0.0.1` of the host.
   - Every host path in your flags must be mounted at the same path: add `-v <path>:<path>` for
     `--keystore-path`, `--node-key-file`, a `--chain` given as a file, `--password-filename` and any
     other flag that names a file or directory. A missing mount stops the node from starting.
   - Remove any `--base-path` or `-d` your flags already had; `--base-path /data` replaces it. The node
     refuses to start with both.

6. Run the post-flight check with `--docker cere-node` (next section).

## After the restart

**The first start can take a while. Do not restart the node during it.** The new client opens your
existing database in place. In our first Mainnet validator upgrade, the log showed the
`Database: RocksDb at …` line and then nothing for 2 minutes 18 seconds, after which the node continued
and its RPC came up. That is one measurement. A larger database, such as an archive node's, can take
longer, and we have no figure for it. If something restarts the node automatically when its RPC does
not answer (a health check), switch that off for the first start.

After that, the node reconnects to the network. In that upgrade the validator had 8 peers about a minute after its
RPC came up and 9 to 12 later in the first hour, and it authored its first block about 17 minutes after
the restart. A validator authors only at its own BABE slots, so the first block can take longer. That is
normal.

What you can check:

- the version string is `8.8.0-a99e253e199` (`system_version`);
- the peer id is the same as before the upgrade (`system_localPeerId` before and after): the node kept
  its network key;
- `author_hasSessionKeys` with your session keys returns `true`;
- the best and finalized blocks stay within a few blocks of a reference node you trust;
- at least one `🔖 Pre-sealed block for proposal at` line appears within the first hour.

The post-flight check below covers most of these.

Run the post-flight check on the host. It reads the node's local RPC (default
`http://127.0.0.1:9944`) when it answers. A validator's RPC is often not reachable from the host (for
example inside a container without `--unsafe-rpc-external`). In that case, pass `--docker` and the
script reads the node's own logs instead. **Do not open or widen your node's RPC
for this check.**

```sh
./upgrade-check.sh post --expect-version 8.8.0-a99e253e199 \
  --min-block <best block from the pre-flight> --peer-id <peer id from the pre-flight> \
  [--reference-rpc <a Mainnet HTTP RPC you trust>] [--rpc http://127.0.0.1:9944] \
  [--session-keys <hex>] [--docker <container-name> --image cerebellumnetwork/pos-node@sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485]
```

If more than one node runs on the host, the check uses the RPC only when it belongs to the node you
named with `--docker` (the same peer id as in that node's logs). Otherwise it reads that node's logs and
says so. Pass `--rpc` with your node's own RPC address to use its RPC.

It checks:

- `system_version` is exactly `8.8.0-a99e253e199`. Release candidates and other builds fail
- with `--docker` and `--image`, the container runs the release image (by digest), not just that the
  image is on the host
- with `--peer-id`, the node kept its network identity
- the node has peers (`system_health`)
- the best block **and** the finalized block both advance during the wait, and the gap between them
  is shown
- the node is no longer syncing, and its best block is past the one it had before the upgrade
  (`--min-block`). A node that restarted from block #0 on a new database fails here
- with `--reference-rpc`, that the node is within a few blocks of that RPC's head and, when the node's
  RPC answers, runs the same runtime version
- with `--docker`, how many blocks this node has authored since the restart
  (`Pre-sealed block` log lines)

Validators should add `--session-keys <hex>`, together with `--docker` (or `--systemd`, or `--base-path`), so the
script can find the keystore if the node's RPC does not answer. The hex is your stash's four current session keys: in
Polkadot.js, **Developer → Chain state**, `session` → `nextKeys` for your stash; join the values `grandpa`, `babe`,
`imOnline` and `authorityDiscovery`, in that order, into one `0x…` value (drop the `0x` of the last three). Without
`--session-keys` the check prints a WARN that the keystore was not checked; that alone does not make it fail.
- If the node's RPC answers and allows it, the script asks the node (`author_hasSessionKeys`). That
  confirms the node can load all your session keys.
- Otherwise the script checks the keystore directory on disk (honouring `--keystore-path`). It checks
  that a non-empty key file exists for every session key, under that key's type (`gran`, `babe`,
  `imon`, `audi`). This is a weaker check: it does not prove the files can be loaded. Your node
  authoring blocks (`Pre-sealed block` in its logs) and taking part in finality is the final
  confirmation.

**Do not enable unsafe RPC methods (`--rpc-methods unsafe`) for this check.**

When the script reads the node's logs, it needs the lines the node prints at startup (its version and
role). If log rotation has removed them, the script says so. You can then add
`--image cerebellumnetwork/pos-node@sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485`, and
`--role validator` (or `--role full`). The script does not silently skip the validator checks.

If the node has only just restarted and is still catching up, wait a few minutes and run the check
again.

A validator authors a block only when BABE assigns it a slot, so a short window can show 0 authored
blocks and still be healthy. Check again after an hour or so, or watch your logs for
`🔖 Pre-sealed block for proposal at`.

## If something goes wrong

- **`docker-compose` stops with `KeyError: 'ContainerConfig'`.** `docker-compose 1.x` does not work with
  Docker Engine 26.0 or later. It has already stopped your node's container and renamed it to
  `<id>_<container-name>` (see `docker ps -a`), so your node is down. In the same shell, run the pre-flight
  check against that name with `--compose-dir` (as in your setup's step 4). It must show no `FAIL`.
  `docker inspect --format '{{range .Mounts}}{{.Type}} {{.Destination}}{{"\n"}}{{end}}' <id>_<container-name>`
  must show `bind /data`. Only then, and only for this error, run `docker rm <id>_<container-name>`, then the
  same `up -d --no-deps` line again. If it shows `volume /data`, remove nothing and contact us at
  `<SUPPORT_CHANNEL>`.
- **The node starts syncing from block #0.** It has opened a new, empty database. Stop it at once.
  Check that the base path or volume is the same as before and that the `--database` flag matches the
  database the pre-flight check found. Do not delete the old database directory.
- **The node fails to start with an error about `--database`.** The image is not the release. Check
  the digest again.
- **The container exits with "Permission denied" on its data.** The data directory is not owned by
  uid 1000; see step 4 of "Switching from the binary to Docker".
- **Anything else.** Contact us at `<SUPPORT_CHANNEL>` before you delete or move any data.

Switching back is possible until the runtime upgrade. In our local test network, an RPC node switched from
this client back to v7.3.16, and a validator back to v5.1.0, on the same data volume. Each opened its database
and kept importing blocks, and the validator kept authoring blocks and voting on finality. To switch
back, recreate the container with your previous image and the same volume and command. After the runtime
upgrade it is not possible at all, because the previous client cannot run the new runtime. If you hit a
problem, contact us before switching back.

## If you do not upgrade by the deadline

After the runtime upgrade, a node on an older client will not be able to produce new blocks. It cannot
import the upgrade block, so it stops following the chain and cannot vote on finality either. Too many such validators would put
Mainnet finality at risk.

A validator that is still in the active set with an old client can be reported offline. That is an
offence which can carry a slash for the validator and its nominators.

To protect the network, validators that have not upgraded by **December 21, 2026** are chilled on
December 22, 2026 by the Root origin. Chilling removes them from the set of validator candidates for the next election.
Chilling itself does not move or slash stake. Once your node runs 8.8.0 and is in sync, you can
declare your intention to validate again (`staking.validate`) in the usual way.

We would much rather you upgrade early. If you need help or more time, contact us at
`<SUPPORT_CHANNEL>` before the deadline.
