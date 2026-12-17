#!/usr/bin/env bash
# Guided steps for Cere Mainnet node operators who run the node with Docker Compose and take the
# image version from an env file (VERSION=...), as Cere's earlier validator guide
# (nodes-installation-scripts) set it up.
#
#   detect      show what the helper found: container, compose file, env file, data, database
#   upgrade     guide #1: back up, set the release image and --database, recreate, check
#   rollback    put back the files saved by the last upgrade and recreate the node
#   insert-key  guide #2: create the node's ddc_verification ("cer!") key in its keystore
#
# docs/mainnet/node-client-upgrade-simple.md and docs/mainnet/session-keys-simple.md explain them.
set -euo pipefail

readonly IMAGE_REPO="cerebellumnetwork/pos-node"
# S7: the release values below are built in. Environment overrides (RELEASE_TAG, RELEASE_DIGEST, EXPECT_VERSION,
# CHECK_SCRIPT_URL, CHECK_SCRIPT_SHA256, RELEASE_SPEC_VERSION) apply only with --dev, so a leftover or hostile
# environment under `sudo -E` or a root shell cannot redirect the check script or weaken the image check.
ENV_OVERRIDES="RELEASE_TAG=${RELEASE_TAG:-} RELEASE_DIGEST=${RELEASE_DIGEST:-} EXPECT_VERSION=${EXPECT_VERSION:-} CHECK_SCRIPT_URL=${CHECK_SCRIPT_URL:-} CHECK_SCRIPT_SHA256=${CHECK_SCRIPT_SHA256:-} RELEASE_SPEC_VERSION=${RELEASE_SPEC_VERSION:-}"
RELEASE_TAG="8.8.0"
# the digest the release tag must resolve to: the helper stops if the pulled image is anything else
RELEASE_DIGEST="sha256:63a9e8e88166a9855d32f63662b3a6e53566ac795f6792edff84d6ba1dc7f485"
EXPECT_VERSION="8.8.0-a99e253e199"
CHECK_SCRIPT_URL="https://raw.githubusercontent.com/Cerebellum-Network/blockchain-node/98502f12ca0437dadbcc380d0941980c965a6417/scripts/mainnet/upgrade-check.sh"
# S2: the only check script the helper runs is the one with this SHA-256 (upgrade-check.sh at the commit above)
CHECK_SCRIPT_SHA256="7cb2c37b9475224f6c66a475cb4c21bd03d6ed6c34403a9772478989eca6f52a"
readonly EARLIER_GUIDE_ENV_FILE="configs/.env.mainnet"
readonly DEFAULT_ENV_FILE=".env"
readonly DATA_DIR_IN_CONTAINER="/data"
readonly SPEC_DIR_IN_CONTAINER="/cereio/spec-data"
readonly LABEL_WORKDIR="com.docker.compose.project.working_dir"
# compose variables that may be empty
readonly OPTIONAL_VARS="CUSTOM_PARAMETERS"
readonly LABEL_PROJECT_DIR="com.docker.compose.project.working_dir"
readonly LABEL_CONFIG_FILES="com.docker.compose.project.config_files"
readonly LABEL_SERVICE="com.docker.compose.service"
readonly LABEL_PROJECT="com.docker.compose.project"
# S5: the one backup of the env file (it holds NODE_KEY), kept 0600; the old name is still read by rollback
readonly BACKUP_SUFFIX=".backup-before-upgrade"
readonly OLD_BACKUP_SUFFIX=".bak-upgrade-helper"
readonly START_WAIT_SECS="${START_WAIT_SECS:-1800}"
readonly POLL_SECS=10
readonly STATUS_LOG_TEXT="peers), best: #"
# Docker Engine API version from which docker-compose 1.x cannot recreate a container (Engine 26.0)
readonly V1_BROKEN_FROM_API="1.45"
readonly DDC_KEY_TYPE="cer!"
readonly DDC_KEY_TYPE_HEX="63657221"
# flags only clients up to 4.x accept: such a node is not one the helper upgrades
readonly OLD_CLIENT_FLAGS_PATTERN=' --ws-port[ =]| --unsafe-ws-external| --ws-external'
# the one pre-flight FAIL expected before the upgrade: the running command has no --database yet
readonly EXPECTED_PRE_FAIL="no --database flag today"
# after the post-check passes, watch the node through its memory peak before calling it done
readonly WATCH_SECS="${WATCH_SECS:-600}"
readonly WATCH_POLL_SECS=30
# a progress line this often during the start wait and the watch, so the session is never silent for long
readonly PROGRESS_SECS=60
# guide #2's key is usable only from the Mainnet release runtime on (ruling M2)
RELEASE_SPEC_VERSION="81000"
readonly NODE_RPC_PORT_IN_CONTAINER="9944/tcp"
# K5a: every upgraded node reports to the public telemetry under a node name
readonly TELEMETRY_URL="wss://telemetry.polkadot.io/submit/"
readonly TELEMETRY_ARG="--telemetry-url '$TELEMETRY_URL 0'"
readonly NODE_NAME_LOG_PREFIX="Node name: "
# K5c: storage prefix of Session::NextKeys (twox128("Session") ++ twox128("NextKeys"))
readonly NEXT_KEYS_PREFIX="0xcec5070d609dd3497f72bde07fc96ba04c014e6bf8b8c2c011e7290b85696bb3"
readonly SESSION_KEY_HEX_LEN=64
readonly KEYS_PAGE_SIZE=1000

say()  { printf '%s\n' "$*"; }
# never print a node key: --node-key and its value can sit in CUSTOM_PARAMETERS
redact() { sed -E 's/(--node-key[= ])[^ ]+/\1<redacted>/g; s/(--password[= ])[^ ]+/\1<redacted>/g'; }
step() { printf '\n==> %s\n' "$*"; }
die()  { printf 'STOP: %s\n' "$*" >&2; exit 1; }

usage() {
	cat <<'EOF'
Usage: cere-upgrade-helper.sh COMMAND [--dir DIR] [--container NAME] [--yes] [--session-keys HEX] [--runtime-checked]

  detect       show what the helper found
  upgrade      upgrade the node to the release (asks before changing anything unless --yes)
  rollback     restore the files the last upgrade saved and recreate the node
  insert-key   create the node's ddc_verification ("cer!") key in its keystore

  --dir DIR          directory with your compose file (default: the current directory)
  --container NAME   the node's container, if more than one runs from that directory
  --session-keys HEX validators: your current session keys, for the check after the upgrade. In
                     Polkadot.js (Developer, Chain state) take session.nextKeys of your stash and join
                     grandpa, babe, imOnline and authorityDiscovery, in that order, into one 0x... value
  --runtime-checked  insert-key: you checked yourself that Mainnet runs spec 81000 or later
                     (only needed when the helper cannot read it from the node)
  --stash ADDR       validators: your stash address. upgrade reads its current session keys from chain to check
                     the keystore; insert-key shows exactly what to paste into session.setKeys (public keys only)
  --yes              do not ask for confirmation
  --dev              testing only: honour RELEASE_TAG, RELEASE_DIGEST, EXPECT_VERSION, CHECK_SCRIPT_URL,
                     CHECK_SCRIPT_SHA256 and RELEASE_SPEC_VERSION from the environment
EOF
}

compose() {
	if docker compose version >/dev/null 2>&1; then docker compose "$@"
	elif command -v docker-compose >/dev/null 2>&1; then docker-compose "$@"
	else die "neither 'docker compose' nor 'docker-compose' is installed"; fi
}

label() { docker inspect --format "{{index .Config.Labels \"$2\"}}" "$1" 2>/dev/null; }

confirm() {
	[ -n "$YES" ] && return 0
	local answer
	read -r -p "$1 [y/N] " answer
	case "$answer" in y|Y|yes|YES) return 0 ;; *) die "nothing changed" ;; esac
}

flag_value() {
	# value of a flag in a space-separated command line
	printf '%s\n' "$2" | tr ' ' '\n' | awk -v f="$1" '
		found { print; exit }
		$0 == f { found = 1; next }
		index($0, f "=") == 1 { print substr($0, length(f) + 2); exit }'
}

env_value() { sed -n "s/^$1=//p" "$2" | tail -1 | sed 's/^"\(.*\)"$/\1/'; }

service_block() {
	# FILE SERVICE -> the lines of that service in a compose file
	awk -v svc="$2" '
		$0 ~ "^  " svc ":[[:space:]]*$" { inb = 1; next }
		inb && /^  [^ #]/ { exit }
		inb { print }' "$1"
}

volume_var() {
	# TARGET -> the variable a "- ${VAR}:TARGET" volume line of the service uses, if any
	# the last file that mounts something there wins; a literal path there means no variable
	local last
	last=$(printf '%s\n' "$BLOCK" | sed -n "s|^[[:space:]]*-[[:space:]]*['\"]*\([^'\"]*\):$1\(:[a-z]*\)\{0,1\}['\"]*[[:space:]]*\$|\1|p" | tail -1)
	printf '%s' "$last" | sed -n 's|^\${\([A-Za-z_][A-Za-z0-9_]*\)}$|\1|p'
}

container_path_on_host() {
	# a path inside the container -> the host path behind it, through the mount with the longest matching
	# destination (any mount, not only /data); empty if no mount covers it
	printf '%s\n' "$(docker inspect --format '{{range .Mounts}}{{.Destination}}|{{.Source}}{{"\n"}}{{end}}' "$CONTAINER" 2>/dev/null)" |
		awk -F'|' -v p="$1" 'NF == 2 && (p == $1 || index(p, $1 "/") == 1) && length($1) > best { best = length($1); host = $2 substr(p, length($1) + 1) }
			END { if (best) print host }'
}

mount_source() { docker inspect --format "{{range .Mounts}}{{if eq .Destination \"$1\"}}{{.Source}}{{end}}{{end}}" "$CONTAINER"; }

compose_clean() {
	# compose with the service's variables removed from the environment, so only the env file sets them
	local unset_args=() v
	for v in $SERVICE_VARS; do unset_args+=(-u "$v"); done
	env "${unset_args[@]}" bash -c "$(declare -f compose die); compose \"\$@\"" compose "$@"
}

service_containers() {
	# every container of the service, also one an earlier docker-compose 1.x renamed to <id>_<name>
	docker ps -a --filter "label=$LABEL_PROJECT=$PROJECT" --filter "label=$LABEL_SERVICE=$SERVICE" --format "{{.Names}}"
}

renamed_containers() {
	# what a docker-compose 1.x recreate leaves when it fails: the old container, stopped and renamed to
	# <id>_<name>. Docker Compose (either version) then fails on a name conflict until it is removed.
	service_containers | grep -E '^[0-9a-f]{12}_' || true
}

compose_v1_affected() {
	# docker-compose 1.x crashes when it recreates a container on Docker Engine 26.0 or later (API 1.45 dropped
	# ContainerConfig, KeyError 'ContainerConfig'), after it has already stopped the old container and renamed
	# it to <id>_<name>. Older engines, and the Docker Compose plugin, recreate normally.
	docker compose version >/dev/null 2>&1 && return 1
	local api
	api=$(docker version --format '{{.Server.APIVersion}}' 2>/dev/null) || return 0
	[ "$(printf '%s\n%s\n' "$V1_BROKEN_FROM_API" "$api" | sort -V | head -1)" = "$V1_BROKEN_FROM_API" ]
}

compose_v1_probe() {
	# what 'up' needs before any container is touched: the rendered files and the project network. It creates
	# nothing for a service that has a container (also a stopped or renamed one) and starts nothing.
	compose_clean -p "$PROJECT" "${COMPOSE_ARGS[@]}" "${ENV_ARGS[@]}" up --no-start --no-recreate --no-deps "$SERVICE"
}

compose_v1_guard() {
	# When docker-compose 1.x cannot recreate the node, or a failed recreate left <id>_<name>, recreate_node
	# removes the service's containers itself and compose creates a fresh one. That keeps the node's data and
	# keys only if the data folder is a host folder and no Docker volume is mounted, and it must not leave the
	# node without a container, so both are checked before anything is changed.
	compose_v1_affected || [ -n "$(renamed_containers)" ] || return 0
	local c
	for c in $(service_containers); do
		[ "$(docker inspect --format '{{range .Mounts}}{{if eq .Destination "'"$DATA_DIR_IN_CONTAINER"'"}}{{.Type}}{{end}}{{end}}' "$c")" = "bind" ] ||
			die "container $c does not mount a host folder at $DATA_DIR_IN_CONTAINER, so the helper cannot replace it safely. Install the Docker Compose plugin ('docker compose') and run again. Nothing was changed"
		case " $(docker inspect --format '{{range .Mounts}}{{.Type}} {{end}}' "$c") " in *" volume "*|*" tmpfs "*)
			die "container $c has a Docker volume, which the helper cannot carry over when it replaces the container. Install the Docker Compose plugin ('docker compose') and run again. Nothing was changed" ;;
		esac
	done
	if compose_v1_affected; then
		compose_v1_probe ||
			die "docker-compose 1.x could not prepare the node's project (above), so it could not start the node again. Install the Docker Compose plugin ('docker compose') and run again. Nothing was changed"
	fi
}

write_folder_lines() {
	# the volume sources the compose file takes from variables, written into the env file from the folders the
	# node mounted, so that compose (which gets them from the env file only) mounts the same folders
	local v host
	for v in "$DATA_VAR:$DATA_HOST" "$SPEC_VAR:$SPEC_HOST"; do
		host="${v#*:}"; v="${v%%:*}"
		[ -n "$v" ] && [ -n "$host" ] && [ -z "$(env_value "$v" "$ENV_FILE")" ] && set_env_line "$v" "$host" "$ENV_FILE"
	done
	return 0
}

folder_lines_ok() {
	# the env file gives every variable volume source the folder the node mounted
	local v host
	for v in "$DATA_VAR:$DATA_HOST" "$SPEC_VAR:$SPEC_HOST"; do
		host="${v#*:}"; v="${v%%:*}"
		[ -z "$v" ] || [ "$(env_value "$v" "$ENV_FILE")" = "$host" ] || return 1
	done
}

node_stopped_help() {
	# the exact command that starts the node again once its container is gone
	local cmd f
	cmd="cd $(printf '%q' "$DIR") && sudo docker-compose -p $(printf '%q' "$PROJECT")"
	for f in "${COMPOSE_FILES[@]}"; do cmd="$cmd -f $(printf '%q' "$f")"; done
	cmd="$cmd --env-file $(printf '%q' "$ENV_FILE") up -d --no-deps $(printf '%q' "$SERVICE")"
	printf '%s\n' "your node is stopped: its container was removed and no new one could be started (the error is above)." \
		"Its data and keys are untouched in $DATA_HOST. To start it, fix that error, then run:" \
		"  $cmd" \
		"(with the Docker Compose plugin, the same command with 'docker compose')"
	[ -n "$DATA_VAR" ] && printf '%s\n' "Before you run it, check that $ENV_FILE has the line $DATA_VAR=$DATA_HOST"
	[ -n "$SPEC_VAR" ] && [ -n "$SPEC_HOST" ] && printf '%s\n' "and the line $SPEC_VAR=$SPEC_HOST"
	return 0
}

start_previous_node() {
	# after a failed recreate that removed the node's container: the env file from before this run plus the
	# folder lines, checked, then up; 0 only when the node runs the previous image on the same data folder
	local c
	cat "$WORK/env.before-this-run" > "$ENV_FILE"
	write_folder_lines
	folder_lines_ok || { say "$ENV_FILE does not give the node's folders, so the helper does not start it"; return 1; }
	say "starting the node again with the settings from before this run"
	compose_clean -p "$PROJECT" "${COMPOSE_ARGS[@]}" "${ENV_ARGS[@]}" up -d --no-deps "$SERVICE" || return 1
	c=$(docker ps --filter "label=$LABEL_PROJECT=$PROJECT" --filter "label=$LABEL_SERVICE=$SERVICE" --format '{{.Names}}' | head -1)
	[ -n "$c" ] || return 1
	if [ "$(docker inspect --format '{{range .Mounts}}{{if eq .Destination "'"$DATA_DIR_IN_CONTAINER"'"}}{{.Source}}{{end}}{{end}}' "$c")" != "$DATA_HOST" ]; then
		say "the started container does not mount $DATA_HOST at $DATA_DIR_IN_CONTAINER: stopping it"
		docker stop "$c" >/dev/null || true
		return 1
	fi
	[ "$(docker inspect --format '{{.State.Running}} {{.Config.Image}}' "$c")" = "true $IMAGE_REPO:$VERSION_NOW" ] || return 1
	CONTAINER="$c"
}

recreate_node() {
	# 0: the node runs in a new container; 2: failed before anything was removed; 3: failed after the node's
	# container was removed; 1: compose failed otherwise
	local c removed=""
	if compose_v1_affected; then
		compose_v1_probe || return 2
		say "docker-compose 1.x on this Docker Engine: removing the node's container before creating the new one (data and keys stay in $DATA_HOST)"
		compose_clean -p "$PROJECT" "${COMPOSE_ARGS[@]}" "${ENV_ARGS[@]}" rm -s -f "$SERVICE" || return 1
		removed=1
	fi
	for c in $(renamed_containers); do
		say "removing $c, left behind by a failed docker-compose 1.x recreate (data and keys stay in $DATA_HOST)"
		docker rm -f "$c" >/dev/null || return 1
		removed=1
	done
	if ! compose_clean -p "$PROJECT" "${COMPOSE_ARGS[@]}" "${ENV_ARGS[@]}" up -d --no-deps "$SERVICE"; then
		[ -n "$removed" ] && return 3
		return 1
	fi
	CONTAINER=$(docker ps --filter "label=$LABEL_PROJECT=$PROJECT" --filter "label=$LABEL_SERVICE=$SERVICE" --format '{{.Names}}' | head -1)
	[ -n "$CONTAINER" ]
}

# ---------- detect ----------

detect() {
	command -v docker >/dev/null 2>&1 || die "docker is not installed or not on PATH"
	DIR=$(cd "$DIR" && pwd)
	if [ -z "$CONTAINER" ]; then
		local found
		found=$(docker ps -a --filter "label=$LABEL_PROJECT_DIR=$DIR" --format '{{.Names}} {{.Image}}' | awk -v r="$IMAGE_REPO" 'index($2, r) == 1 {print $1}')
		case "$(printf '%s\n' "$found" | grep -c .)" in
			0) die "no Cere node container was started from $DIR with Docker Compose. Run the helper in the directory you start the node from (for the earlier guide: the nodes-installation-scripts directory)" ;;
			1) CONTAINER="$found" ;;
			*) die "more than one Cere node runs from $DIR ($(printf '%s' "$found" | tr '\n' ' ')): pass --container NAME" ;;
		esac
	fi
	docker inspect "$CONTAINER" >/dev/null 2>&1 || die "container $CONTAINER not found"

	SERVICE=$(label "$CONTAINER" "$LABEL_SERVICE")
	PROJECT=$(label "$CONTAINER" "$LABEL_PROJECT")
	# every compose file the container was created from (an override too), in order
	COMPOSE_FILES=() COMPOSE_ARGS=()
	local f wd
	wd=$(label "$CONTAINER" "$LABEL_WORKDIR")
	while IFS= read -r f; do
		[ -n "$f" ] || continue
		case "$f" in /*) ;; *) f="$wd/$f" ;; esac
		[ -f "$f" ] || die "$CONTAINER was created from $f, which is not on this host: follow the full guide"
		COMPOSE_FILES+=("$f"); COMPOSE_ARGS+=(-f "$f")
	done <<EOF
$(label "$CONTAINER" "$LABEL_CONFIG_FILES" | tr ',' '\n')
EOF
	[ -n "$SERVICE" ] && [ "${#COMPOSE_FILES[@]}" -gt 0 ] || die "$CONTAINER was not started with Docker Compose from a file the helper can read: follow the full guide"
	COMPOSE_FILE_PATH="${COMPOSE_FILES[0]}"

	# The env file is the one that sets every variable the service uses, apart from the volume
	# sources the helper reads from the running container. Decided by content, not by file name.
	BLOCK=""
	for f in "${COMPOSE_FILES[@]}"; do BLOCK="$BLOCK$(service_block "$f" "$SERVICE")"$'\n'; done
	[ -n "$(printf '%s' "$BLOCK" | tr -d '[:space:]')" ] || die "service $SERVICE not found in its compose files: follow the full guide"
	SERVICE_VARS=$(printf '%s\n' "$BLOCK" | grep -o '\${[A-Za-z_][A-Za-z0-9_]*}' | tr -d '${}' | sort -u)
	DATA_VAR=$(volume_var "$DATA_DIR_IN_CONTAINER")
	SPEC_VAR=$(volume_var "$SPEC_DIR_IN_CONTAINER")
	local candidate passing="" v
	for candidate in "$DIR/$DEFAULT_ENV_FILE" "$DIR/$EARLIER_GUIDE_ENV_FILE"; do
		[ -f "$candidate" ] || continue
		local ok=1
		for v in $SERVICE_VARS; do
			case " $DATA_VAR $SPEC_VAR $OPTIONAL_VARS " in *" $v "*) continue ;; esac
			[ -n "$(env_value "$v" "$candidate")" ] || { ok=""; break; }
		done
		[ -n "$ok" ] && passing="$passing $candidate"
	done
	case "$(printf '%s\n' $passing | grep -c .)" in
		1) ENV_FILE=$(printf '%s' $passing) ;;
		0) die "neither $DEFAULT_ENV_FILE nor $EARLIER_GUIDE_ENV_FILE in $DIR sets every variable $SERVICE uses ($(printf '%s' "$SERVICE_VARS" | tr '\n' ' ')): follow the full guide" ;;
		*) die "both $DEFAULT_ENV_FILE and $EARLIER_GUIDE_ENV_FILE in $DIR set every variable $SERVICE uses: the helper cannot tell which one you start the node with. Follow the full guide" ;;
	esac
	if grep -q '^NODE_KEY=' "$ENV_FILE" && [ -n "$DATA_VAR" ]; then LAYOUT="2024-instructions"
	elif [ "$ENV_FILE" = "$DIR/$EARLIER_GUIDE_ENV_FILE" ]; then LAYOUT="earlier-guide"
	else LAYOUT="env"; fi
	ENV_ARGS=(--env-file "$ENV_FILE")
	grep -q '^VERSION=' "$ENV_FILE" || die "$ENV_FILE has no VERSION= line: follow the full guide"
	printf '%s' "$BLOCK" | grep -q '\${VERSION}' || die "the compose files do not take the image from \${VERSION}: follow the full guide"
	printf '%s' "$BLOCK" | grep -Eq -- "$OLD_CLIENT_FLAGS_PATTERN" && die "the node's compose command has --ws-* flags, so it runs client 4.x or older. Moving such a database straight to $RELEASE_TAG has not been tested: contact us before upgrading"

	COMMAND=$(docker inspect --format '{{.Path}} {{join .Args " "}}' "$CONTAINER")
	DATA_HOST=$(mount_source "$DATA_DIR_IN_CONTAINER")
	SPEC_HOST=$(mount_source "$SPEC_DIR_IN_CONTAINER")
	[ -n "$DATA_HOST" ] || die "$CONTAINER has no volume at $DATA_DIR_IN_CONTAINER: follow the full guide"
	BASE_IN_CONTAINER=$(flag_value --base-path "$COMMAND")
	[ -z "$BASE_IN_CONTAINER" ] && BASE_IN_CONTAINER=$(flag_value -d "$COMMAND")
	[ -z "$BASE_IN_CONTAINER" ] && BASE_IN_CONTAINER="$DATA_DIR_IN_CONTAINER"
	[ "$BASE_IN_CONTAINER" = "$DATA_DIR_IN_CONTAINER" ] || die "the node's base path is $BASE_IN_CONTAINER, not $DATA_DIR_IN_CONTAINER: follow the full guide"

	local chains
	chains=$(ls "$DATA_HOST/chains" 2>/dev/null || true)
	[ "$(printf '%s\n' "$chains" | grep -c .)" -eq 1 ] || die "expected one chain directory in $DATA_HOST/chains, found: ${chains:-none} (run the helper with sudo if it is not readable)"
	CHAIN_DIR="$DATA_HOST/chains/$chains"
	if [ -d "$CHAIN_DIR/db/full" ] && [ -d "$CHAIN_DIR/paritydb/full" ]; then
		die "both a RocksDB and a ParityDB database exist in $CHAIN_DIR: follow the full guide"
	elif [ -d "$CHAIN_DIR/db/full" ]; then DATABASE=rocksdb
	elif [ -d "$CHAIN_DIR/paritydb/full" ]; then DATABASE=paritydb
	else die "no database found in $CHAIN_DIR"; fi

	DATABASE_FLAG=$(flag_value --database "$COMMAND")
	[ -z "$DATABASE_FLAG" ] && DATABASE_FLAG=$(flag_value --db "$COMMAND")
	CHAIN_ARG=$(flag_value --chain "$COMMAND")
	KEYSTORE_ARG=$(flag_value --keystore-path "$COMMAND")
	VERSION_NOW=$(env_value VERSION "$ENV_FILE")
	CUSTOM_IN_COMPOSE=""
	printf '%s' "$BLOCK" | grep -q '\${CUSTOM_PARAMETERS}' && CUSTOM_IN_COMPOSE=1
	VALIDATOR=""
	printf '%s' "$COMMAND" | tr ' ' '\n' | grep -qx -- '--validator' && VALIDATOR=1
}

show() {
	say "layout:        $LAYOUT"
	say "container:     $CONTAINER (service $SERVICE)"
	say "compose files: ${COMPOSE_FILES[*]}"
	say "env file:      $ENV_FILE (VERSION=$VERSION_NOW)"
	say "data:          $DATA_HOST -> $DATA_DIR_IN_CONTAINER"
	say "database:      $DATABASE${DATABASE_FLAG:+ (flag --database $DATABASE_FLAG)}"
	if [ -n "$VALIDATOR" ]; then say "role:          validator"; else say "role:          not a validator"; fi
	say "image:         $(docker inspect --format '{{.Config.Image}}' "$CONTAINER")"
}

# ---------- upgrade / rollback ----------

sha256_of() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }

kept_check_path() { printf '%s/upgrade-check-%s.sh' "$(cd "$(dirname "$0")" && pwd)" "${CHECK_SCRIPT_SHA256:0:12}"; }

rerun_check_path() {
	# the check script the printed re-run commands name: a file that exists with the expected SHA-256
	local here f
	here=$(cd "$(dirname "$0")" && pwd)
	for f in "$(kept_check_path)" "$here/upgrade-check.sh" "$here/../upgrade-check.sh"; do
		[ -f "$f" ] && [ "$(sha256_of "$f")" = "$CHECK_SCRIPT_SHA256" ] && { printf '%s' "$f"; return; }
	done
	kept_check_path
}

check_script() {
	# S2: only a check script with the expected SHA-256 runs. A copy next to the helper (or one directory up) is used
	# only if it matches; otherwise the pinned one is downloaded and verified.
	# R1: the helper never runs that file in place. It copies it into its own work directory (mktemp -d: mode 0700,
	# owned by the user running the helper, root under sudo), checks the copy's SHA-256 again and runs only that copy,
	# so changing the file in your directory while the helper runs has no effect.
	local here f src="" kept private="$WORK/upgrade-check.verified.sh"
	here=$(cd "$(dirname "$0")" && pwd)
	# a verified copy is also kept next to the helper, so the commands the helper prints for you keep working
	kept=$(kept_check_path)
	for f in "$kept" "$here/upgrade-check.sh" "$here/../upgrade-check.sh"; do
		[ -f "$f" ] || continue
		if [ "$(sha256_of "$f")" = "$CHECK_SCRIPT_SHA256" ]; then src="$f"; break; fi
		say "note: ignoring $f: it is not the check script this helper was built with (it uses its own)" >&2
	done
	if [ -z "$src" ]; then
		curl -fsSL -o "$WORK/upgrade-check.download" "$CHECK_SCRIPT_URL" || die "cannot download the check script from $CHECK_SCRIPT_URL: nothing was changed"
		src="$WORK/upgrade-check.download"
		if [ "$(sha256_of "$src")" != "$CHECK_SCRIPT_SHA256" ] && { [ -z "$DEV" ] || [ -n "$CHECK_SCRIPT_SHA256_SET" ]; }; then
			die "the check script from $CHECK_SCRIPT_URL does not have the SHA-256 this helper expects ($CHECK_SCRIPT_SHA256): it will not run it. Nothing was changed; contact us"
		fi
	fi
	# the printed re-run commands name the kept copy: write it whether the script came from this folder or the download
	if [ "$src" != "$kept" ] && [ "$(sha256_of "$src")" = "$CHECK_SCRIPT_SHA256" ]; then
		cp "$src" "$kept" 2>/dev/null && chmod 644 "$kept"
	fi
	cp "$src" "$private" || die "cannot copy the check script into $WORK: nothing was changed"
	chmod 500 "$private"
	if [ "$(sha256_of "$private")" != "$CHECK_SCRIPT_SHA256" ]; then
		[ -n "$DEV" ] && [ -z "$CHECK_SCRIPT_SHA256_SET" ] || die "the check script changed while the helper copied it: nothing was changed; run the helper again"
		say "WARNING (--dev): running an unverified check script from $CHECK_SCRIPT_URL" >&2
	fi
	printf '%s' "$private"
}

set_env_line() {
	# set KEY=VALUE in the env file, keeping every other line as it is
	local key="$1" value="$2" file="$3" tmp mode
	mode=$(stat -c %a "$file" 2>/dev/null || stat -f %Lp "$file" 2>/dev/null || echo 600)
	# the rewrite holds NODE_KEY: owner-only from creation, whatever the settings file's own mode
	tmp=$(umask 077 && mktemp "$file.XXXXXX")
	ENV_TMP="$tmp"
	if grep -q "^$key=" "$file"; then
		awk -v k="$key" -v v="$value" 'index($0, k "=") == 1 { print k "=" v; next } { print }' "$file" > "$tmp"
	else
		cat "$file" > "$tmp"
		printf '%s=%s\n' "$key" "$value" >> "$tmp"
	fi
	mv "$tmp" "$file"
	ENV_TMP=""
	chmod "$mode" "$file"
}

node_log_tail() {
	# the node's last log lines, masked like everything else the helper prints: a bash syntax error in the node's
	# own command makes bash echo the whole line, --node-key value included
	local out key
	out=$(docker logs --tail 20 "$CONTAINER" 2>&1 | redact)
	key=$(env_value NODE_KEY "$ENV_FILE" 2>/dev/null || true)
	[ -n "$key" ] && out=${out//"$key"/<redacted>}
	printf '%s' "$out"
}

wait_for_node() {
	# wait until the recreated node logs its identity and a status line
	local waited=0 started
	started=$(docker inspect --format '{{.State.StartedAt}}' "$CONTAINER")
	say "waiting for the node to open its database and start (this can take several minutes; do not stop it)"
	while [ "$waited" -lt "$START_WAIT_SECS" ]; do
		[ "$(docker inspect --format '{{.State.Running}}' "$CONTAINER" 2>/dev/null)" = "true" ] ||
			die "the node stopped. Its last log lines:
$(node_log_tail)
Run '$0 rollback --dir $DIR' to go back"
		if docker logs --since "$started" "$CONTAINER" 2>&1 | grep -qF "$STATUS_LOG_TEXT"; then
			say "node is up after ${waited}s"
			return 0
		fi
		sleep "$POLL_SECS"
		waited=$((waited + POLL_SECS))
		[ $((waited % PROGRESS_SECS)) -eq 0 ] && say "  still starting after ${waited}s (the node is opening its database; do not stop it)"
	done
	die "the node did not report its status within ${START_WAIT_SECS}s. Check 'docker logs $CONTAINER'"
}

watch_node() {
	# the new client's memory grows after the start: no "Done" until it has run WATCH_SECS without a restart
	local restarts waited=0 state
	restarts=$(docker inspect --format '{{.RestartCount}}' "$CONTAINER")
	step "Watching the node for $((WATCH_SECS / 60)) minutes while its memory use settles (do not stop it)"
	while [ "$waited" -lt "$WATCH_SECS" ]; do
		sleep "$WATCH_POLL_SECS"
		waited=$((waited + WATCH_POLL_SECS))
		state=$(docker inspect --format '{{.State.Running}} {{.State.OOMKilled}} {{.RestartCount}}' "$CONTAINER" 2>/dev/null)
		case "$state" in
			"true false $restarts")
				[ $((waited % PROGRESS_SECS)) -eq 0 ] &&
					say "  watching: $((waited / 60)) of $((WATCH_SECS / 60)) minutes, node running, memory $(docker stats --no-stream --format '{{.MemUsage}}' "$CONTAINER" 2>/dev/null | cut -d/ -f1 | tr -d ' ')" ;;
			*" true "*) die "the node was killed for lack of memory (OOM). For validators, 16 GB of RAM is the recommended minimum. Run '$0 rollback --dir $DIR' to go back, then add memory" ;;
			*) die "the node stopped or restarted during the first $((WATCH_SECS / 60)) minutes. Its last log lines:
$(node_log_tail)
Run '$0 rollback --dir $DIR' to go back" ;;
		esac
	done
	say "the node ran $((WATCH_SECS / 60)) minutes without a restart; memory now: $(docker stats --no-stream --format '{{.MemUsage}}' "$CONTAINER" 2>/dev/null)"
}

upgrade() {
	detect
	show
	local check pre_out min_block peer_id custom="" new_custom="" custom_changed="" other_fails
	check=$(check_script)

	# K5c: with --stash the helper reads the validator's current session keys from chain itself
	if [ -n "$VALIDATOR" ] && [ -z "$SESSION_KEYS" ] && [ -n "$STASH" ]; then
		local derived
		derived=$(stash_session_keys "$STASH")
		if [ -z "$derived" ]; then
			say "NOTE: could not read the session keys of $STASH through this node: the check after the upgrade skips the key check"
		elif [ "$(node_holds_keys "$derived")" = "no" ]; then
			say "NOTE: $STASH has session keys on chain, but this node does not hold them. Check that this is the stash this"
			say "      node validates for (not a controller or another validator). The check after the upgrade skips the key check."
		else
			SESSION_KEYS="0x$derived"
			say "session keys of $STASH read from chain, and this node holds them (public keys): $SESSION_KEYS"
		fi
	elif [ -n "$VALIDATOR" ] && [ -z "$SESSION_KEYS" ]; then
		say "NOTE: no --stash given, so the check after the upgrade cannot confirm this validator's keys."
		say "      Run with --stash <your stash address> to include it."
	fi

	step "Checking the node before the upgrade"
	local rpc_args=() a
	while IFS= read -r a; do [ -n "$a" ] && rpc_args+=("$a"); done < <(node_rpc_args)
	pre_out=$(bash "$check" pre --docker "$CONTAINER" "${rpc_args[@]+"${rpc_args[@]}"}" 2>&1 || true)
	printf '%s\n' "$pre_out" | grep -v "$EXPECTED_PRE_FAIL" || true
	other_fails=$(printf '%s\n' "$pre_out" | grep '^FAIL' | grep -vc "$EXPECTED_PRE_FAIL" || true)
	[ "${other_fails:-0}" -eq 0 ] || die "the check above found $other_fails problem(s) marked FAIL. Fix them first (see the full guide); nothing was changed"
	min_block=$(printf '%s\n' "$pre_out" | sed -n 's/.*--min-block \([0-9]*\).*/\1/p' | tail -1)
	peer_id=$(printf '%s\n' "$pre_out" | sed -n 's/.*--peer-id \(12D3[^ ]*\).*/\1/p' | tail -1)
	[ -n "$min_block" ] || die "could not read the node's best block before the upgrade"
	# the peer id post-flight compares: from the node's own RPC (its published port, so it is this container), the
	# logs only if the RPC does not answer. The startup line the logs need rotates out on long-running nodes
	local rpc_peer_id
	rpc_peer_id=$(node_rpc system_localPeerId '[]' | sed -n 's/.*"result":"\(12D3[A-Za-z0-9]*\)".*/\1/p')
	if [ -n "$rpc_peer_id" ]; then
		[ -z "$peer_id" ] || [ "$peer_id" = "$rpc_peer_id" ] ||
			die "the node's RPC reports peer id $rpc_peer_id, but its logs say $peer_id: nothing was changed. Contact us"
		peer_id="$rpc_peer_id"
		say "peer id before the upgrade (from the node's RPC): $peer_id"
	elif [ -n "$peer_id" ]; then
		say "peer id before the upgrade (from the node's logs): $peer_id"
	else
		say "peer id before the upgrade: unknown (no answer from the node's RPC, no startup line in its logs); the check after the upgrade cannot compare it"
	fi

	local extra="" node_name="" telemetry_plan="" base_custom block_nc custom_db
	# what the settings file already passes: after an interrupted run it can hold this helper's own additions while the
	# node still runs the old command, so only flags it does not have yet are added (a flag given twice stops the node)
	custom=$(env_value CUSTOM_PARAMETERS "$ENV_FILE")
	custom_db=$(flag_value --database "$custom")
	if [ -z "$DATABASE_FLAG" ]; then
		[ -n "$CUSTOM_IN_COMPOSE" ] || die "the node's command has no --database flag and the compose file does not pass CUSTOM_PARAMETERS: add '--database $DATABASE' to the command yourself (full guide, section 'Upgrade: Docker', step 2)"
		if [ -z "$custom_db" ]; then extra="$extra --database $DATABASE"
		elif [ "$(printf '%s' "$custom_db" | tr 'A-Z' 'a-z')" != "$DATABASE" ] && [ "$custom_db" != "auto" ]; then
			die "$ENV_FILE passes --database $custom_db in CUSTOM_PARAMETERS, but the database on disk is $DATABASE: follow the full guide, section 'Before you start'"
		fi
	elif [ "$(printf '%s' "$DATABASE_FLAG" | tr 'A-Z' 'a-z')" != "$DATABASE" ] && [ "$DATABASE_FLAG" != "auto" ]; then
		die "the node's --database $DATABASE_FLAG does not match the $DATABASE database on disk: follow the full guide, section 'Before you start'"
	fi
	# K5a: every upgraded node reports to telemetry.polkadot.io (another telemetry URL is kept beside it, --no-telemetry
	# is removed), and keeps a node name if it has none (its current name, so it is not renamed)
	block_nc=$(printf '%s\n' "$BLOCK" | grep -v '^[[:space:]]*#' || true)
	if has_no_telemetry "$block_nc"; then
		die "the compose command of $SERVICE has --no-telemetry, and a node upgraded with this helper must report to telemetry: remove --no-telemetry from the command in $COMPOSE_FILE_PATH, then run the helper again. Nothing was changed"
	fi
	base_custom="$custom"
	if [ -n "$CUSTOM_IN_COMPOSE" ]; then
		base_custom=$(drop_no_telemetry "$custom")
		[ "$base_custom" != "$custom" ] && telemetry_plan="--no-telemetry is removed, "
		has_no_telemetry "$base_custom" && die "CUSTOM_PARAMETERS in $ENV_FILE has --no-telemetry inside quotes, where the helper does not remove it, and a node upgraded with this helper must report to telemetry: remove --no-telemetry from that line, then run the helper again. Nothing was changed"
	fi
	if ! printf '%s\n%s' "$block_nc" "$base_custom" | grep -qF -- "$TELEMETRY_URL"; then
		[ -n "$CUSTOM_IN_COMPOSE" ] || die "the node does not send telemetry to $TELEMETRY_URL, and the compose file does not pass \${CUSTOM_PARAMETERS} for the helper to add it: add $TELEMETRY_ARG to the node's command in $COMPOSE_FILE_PATH (and remove --no-telemetry if it is there), then run the helper again. Nothing was changed"
		extra="$extra $TELEMETRY_ARG"
		telemetry_plan="$telemetry_plan$TELEMETRY_ARG is added, "
	fi
	if [ -z "$(flag_value --name "$COMMAND")" ] && [ -n "$CUSTOM_IN_COMPOSE" ] && [ -z "$(flag_value --name "$custom")" ]; then
		node_name=$(docker logs "$CONTAINER" 2>&1 | sed -n "s/.*$NODE_NAME_LOG_PREFIX\([^ ]*\).*/\1/p" | head -1)
		[ -n "$node_name" ] && extra="$extra --name $node_name"
	fi
	if [ -n "$extra" ] || [ "$base_custom" != "$custom" ]; then
		new_custom=$(printf '%s%s' "$base_custom" "$extra" | sed 's/^ *//')
		custom_changed=1
	fi

	# volume sources the compose file takes from variables: from the running container, never the shell
	local fills=() var v host target now
	for var in "$DATA_VAR:$DATA_HOST:$DATA_DIR_IN_CONTAINER" "$SPEC_VAR:$SPEC_HOST:$SPEC_DIR_IN_CONTAINER"; do
		IFS=: read -r v host target <<<"$var"
		[ -n "$v" ] || continue
		[ -n "$host" ] || die "the running container mounts nothing at $target, but $COMPOSE_FILE_PATH needs \${$v} for it: follow the full guide"
		now=$(env_value "$v" "$ENV_FILE")
		if [ -z "$now" ]; then fills+=("$v=$host")
		elif [ "$now" != "$host" ]; then die "$ENV_FILE has $v=$now, but the running container mounts $host at $target: a recreate would use another directory. Fix it or follow the full guide"; fi
	done

	step "Planned changes"
	say "  $ENV_FILE: VERSION=$VERSION_NOW  ->  VERSION=$RELEASE_TAG (the image's digest is checked after the download)"
	[ -n "$custom_changed" ] && say "  $ENV_FILE: CUSTOM_PARAMETERS=$custom  ->  CUSTOM_PARAMETERS=$new_custom" | redact
	[ -n "$telemetry_plan" ] && say "  telemetry (required): ${telemetry_plan%, }, so the node reports to telemetry.polkadot.io"
	[ -n "$node_name" ] && say "  the node keeps its current name on telemetry: $node_name"
	local f
	for f in "${fills[@]+"${fills[@]}"}"; do say "  $ENV_FILE: add $f (the folder the running node uses)"; done
	say "  then: recreate $SERVICE with the release image (the node restarts once)"
	if [ -f "$ENV_FILE$BACKUP_SUFFIX" ]; then say "  backup: keeping the one from your first upgrade run, $ENV_FILE$BACKUP_SUFFIX"
	elif [ -f "$ENV_FILE$OLD_BACKUP_SUFFIX" ]; then say "  backup: keeping the one from your first upgrade run, renamed to $ENV_FILE$BACKUP_SUFFIX"
	else say "  backup: $ENV_FILE$BACKUP_SUFFIX"; fi
	confirm "Go ahead?"
	compose_v1_guard

	step "Pulling the release image (nothing is changed before it is on this host)"
	docker pull "$IMAGE_REPO:$RELEASE_TAG" || die "could not pull $IMAGE_REPO:$RELEASE_TAG: nothing was changed"
	docker image inspect --format '{{join .RepoDigests " "}}' "$IMAGE_REPO:$RELEASE_TAG" | tr ' ' '\n' | grep -qxF "$IMAGE_REPO@$RELEASE_DIGEST" ||
		die "the image $IMAGE_REPO:$RELEASE_TAG on this host is not the release ($RELEASE_DIGEST): nothing was changed. Contact us"
	say "the image is the release: $IMAGE_REPO:$RELEASE_TAG ($RELEASE_DIGEST)"

	step "Backing up"
	# a second run keeps the first backup: that one holds the settings from before any upgrade
	adopt_old_backup
	if [ ! -f "$ENV_FILE$BACKUP_SUFFIX" ]; then
		(umask 077 && cp "$ENV_FILE" "$ENV_FILE$BACKUP_SUFFIX")
		chmod 600 "$ENV_FILE$BACKUP_SUFFIX"
	fi
	(umask 077 && cp "$ENV_FILE" "$WORK/env.before-this-run")

	step "Changing the settings"
	set_env_line VERSION "$RELEASE_TAG" "$ENV_FILE"
	[ -n "$custom_changed" ] && set_env_line CUSTOM_PARAMETERS "$new_custom" "$ENV_FILE"
	for f in "${fills[@]+"${fills[@]}"}"; do set_env_line "${f%%=*}" "${f#*=}" "$ENV_FILE"; done

	step "Checking what a recreate would do"
	local recheck rc=0
	recheck=$(bash "$check" pre --docker "$CONTAINER" --compose-dir "$DIR" --env-file "$ENV_FILE" --require-command-compare 2>&1) || rc=$?
	printf '%s\n' "$recheck" | grep -E '^(FAIL|WARN)|recreate|does not set|every variable|compose files' || true
	if [ "$rc" -ne 0 ]; then
		cat "$WORK/env.before-this-run" > "$ENV_FILE"
		die "the check found a problem (FAIL above): a recreate would not keep this node's data, keys or settings. $ENV_FILE is restored and the node was not touched"
	fi

	step "Recreating the node"
	local recreate_rc=0
	recreate_node || recreate_rc=$?
	case "$recreate_rc" in
		0) ;;
		2) cat "$WORK/env.before-this-run" > "$ENV_FILE"
			die "docker-compose 1.x could not prepare the node's project (above). $ENV_FILE is restored and the node was not touched. Install the Docker Compose plugin ('docker compose') and run again" ;;
		3) if start_previous_node; then
				die "the release could not be started (the error is above). Your node runs its previous version again ($IMAGE_REPO:$VERSION_NOW, container $CONTAINER) and $ENV_FILE is restored, with the lines for the node's folders. Contact us"
			fi
			die "$(node_stopped_help)" ;;
		*) die "recreating the node failed. Run '$0 rollback --dir $DIR' to go back" ;;
	esac
	wait_for_node

	step "Checking the node after the upgrade"
	local post_args=(post --docker "$CONTAINER" --expect-version "$EXPECT_VERSION" --min-block "$min_block" --image "$IMAGE_REPO@$RELEASE_DIGEST")
	while IFS= read -r a; do [ -n "$a" ] && post_args+=("$a"); done < <(node_rpc_args)
	[ -n "$peer_id" ] && post_args+=(--peer-id "$peer_id")
	[ -n "$SESSION_KEYS" ] && post_args+=(--session-keys "$SESSION_KEYS")
	local post_rc=0 tele_rc=0
	bash "$check" "${post_args[@]}" || post_rc=1
	telemetry_post_check || tele_rc=1
	if [ "$post_rc" -eq 0 ] && [ "$tele_rc" -eq 0 ]; then
		watch_node
		step "Done: the node runs the release"
	else
		if [ "$post_rc" -ne 0 ]; then
			say ""
			say "The check above reported a FAIL. If the node is still catching up, run the same check again in a few minutes:"
			local rerun_path
			rerun_path=$(rerun_check_path)
			say "  bash $rerun_path ${post_args[*]}"
			say "  (that copy is in your directory: first check that sha256sum $rerun_path prints $CHECK_SCRIPT_SHA256)"
		fi
		if [ "$tele_rc" -ne 0 ]; then
			say ""
			say "Telemetry is NOT on: the node now runs 8.8.0, but it does not report to telemetry, which is required."
			say "  Remove --no-telemetry from wherever the node's command gets it ($COMPOSE_FILE_PATH, $ENV_FILE or a variable they use),"
			say "  make sure the command passes $TELEMETRY_ARG, then run '$0 upgrade' again."
		fi
		say "To go back to your previous version: $0 rollback --dir $DIR"
		exit 1
	fi
}

drop_no_telemetry() {
	# the settings without the --no-telemetry flag
	local out="$1" prev=""
	while [ "$out" != "$prev" ]; do prev="$out"; out=$(printf '%s' "$out" | sed -E 's/(^| )--no-telemetry( |$)/\1/'); done
	printf '%s' "$out" | sed 's/^ *//; s/ *$//'
}

has_no_telemetry() {
	# TEXT -> true if it holds a --no-telemetry word (quotes and any whitespace separate words)
	printf '%s' "$1" | tr "\"'" '  ' | tr '[:space:]' '\n' | grep -qx -- "--no-telemetry"
}

telemetry_post_check() {
	local cmd found=""
	cmd=$(docker inspect --format '{{.Path}} {{join .Args " "}}' "$CONTAINER" 2>/dev/null || true)
	if printf '%s' "$cmd" | grep -qF -- "$TELEMETRY_URL" && ! has_no_telemetry "$cmd"; then
		printf 'OK    telemetry: the node reports to %s\n' "$TELEMETRY_URL"
		return 0
	fi
	has_no_telemetry "$cmd" && found="--no-telemetry"
	printf '%s' "$cmd" | grep -qF -- "$TELEMETRY_URL" || found="${found:+$found and }no --telemetry-url for $TELEMETRY_URL"
	printf 'FAIL  telemetry: the node does not report to %s: its command has %s\n' "$TELEMETRY_URL" "$found"
	return 1
}

adopt_old_backup() {
	# an earlier helper's backup (the env file's own mode) becomes the one backup, owner-only
	if [ ! -f "$ENV_FILE$BACKUP_SUFFIX" ] && [ -f "$ENV_FILE$OLD_BACKUP_SUFFIX" ]; then
		mv "$ENV_FILE$OLD_BACKUP_SUFFIX" "$ENV_FILE$BACKUP_SUFFIX"
	fi
	[ -f "$ENV_FILE$BACKUP_SUFFIX" ] && chmod 600 "$ENV_FILE$BACKUP_SUFFIX"
	return 0
}

rollback() {
	detect
	adopt_old_backup
	[ -f "$ENV_FILE$BACKUP_SUFFIX" ] || die "no backup from an upgrade found next to $ENV_FILE"
	say "restore $ENV_FILE from $ENV_FILE$BACKUP_SUFFIX and recreate $SERVICE"
	confirm "Go back?"
	compose_v1_guard
	local check rc=0 recheck
	check=$(check_script)
	(umask 077 && cp "$ENV_FILE" "$WORK/env.before-rollback")
	cat "$ENV_FILE$BACKUP_SUFFIX" > "$ENV_FILE"
	# keep the volume sources the upgrade wrote: the same folders the running node mounts
	local v host
	for v in "$DATA_VAR:$DATA_HOST" "$SPEC_VAR:$SPEC_HOST"; do
		host="${v#*:}"; v="${v%%:*}"
		[ -n "$v" ] && [ -n "$host" ] && [ -z "$(env_value "$v" "$ENV_FILE")" ] && set_env_line "$v" "$host" "$ENV_FILE"
	done
	# a node that crashed after the upgrade cannot report its best block: the checks that matter for going
	# back (the files, mounts, variables and command) come from the container's record and the disk
	recheck=$(bash "$check" pre --docker "$CONTAINER" --compose-dir "$DIR" --env-file "$ENV_FILE" --node-may-be-down 2>&1) || rc=$?
	printf '%s\n' "$recheck" | grep -E '^(FAIL|WARN)|recreate|does not set|every variable|compose files' || true
	if [ "$rc" -ne 0 ]; then
		cat "$WORK/env.before-rollback" > "$ENV_FILE"
		die "the check found a problem (FAIL above): going back now would not keep this node's data, keys or settings. Nothing was changed"
	fi
	local recreate_rc=0
	recreate_node || recreate_rc=$?
	case "$recreate_rc" in
		0) ;;
		2) cat "$WORK/env.before-rollback" > "$ENV_FILE"
			die "docker-compose 1.x could not prepare the node's project (above). Nothing was changed. Install the Docker Compose plugin ('docker compose') and run again" ;;
		3) die "$(node_stopped_help)" ;;
		*) die "recreating the node failed (the error is above). Run 'docker ps -a' to see the node's container, and contact us" ;;
	esac
	wait_for_node
	step "Back on VERSION=$(env_value VERSION "$ENV_FILE")"
}

# ---------- insert-key ----------

node_rpc_args() {
	# --rpc for the check script: this container's published RPC port, so the check reads this node's RPC
	local port
	port=$(node_rpc_port)
	[ -n "$port" ] && printf -- '--rpc\nhttp://127.0.0.1:%s\n' "$port"
	return 0
}

node_rpc_port() {
	# the host port the node's RPC is published on, or nothing
	{ docker port "$CONTAINER" "$NODE_RPC_PORT_IN_CONTAINER" 2>/dev/null || true; } | sed -n 's/^.*:\([0-9][0-9]*\)$/\1/p' | head -1
}

check_release_runtime() {
	# the fifth key exists only from the release runtime on; before it, session.setKeys has no place for it
	local port spec="" out rc=0
	port=$(node_rpc_port)
	if [ -n "$port" ] && command -v curl >/dev/null 2>&1; then
		out=$(curl -s -m 10 -H 'Content-Type: application/json' -d '{"id":1,"jsonrpc":"2.0","method":"state_getRuntimeVersion","params":[]}' "http://127.0.0.1:$port") || rc=$?
		[ "$rc" -eq 0 ] || die "your node publishes its RPC on 127.0.0.1:$port, but nothing answers there (curl exit code $rc). The helper needs it to read the runtime version and your stash's keys. Check that the node is running and has finished starting (docker ps; docker logs --tail 20 $CONTAINER) and that nothing on this server blocks 127.0.0.1:$port, then run this again. Nothing was changed"
		spec=$(printf '%s' "$out" | sed -n 's/.*"specVersion":\([0-9][0-9]*\).*/\1/p')
	fi
	if [ -n "$spec" ]; then
		[ "$spec" -ge "$RELEASE_SPEC_VERSION" ] || die "Mainnet runs runtime spec $spec. This key is used only from spec $RELEASE_SPEC_VERSION on, after the runtime upgrade: run insert-key then"
		say "runtime spec $spec (>= $RELEASE_SPEC_VERSION)"
	elif [ -n "$RUNTIME_CHECKED" ]; then
		say "runtime spec not readable from the node; --runtime-checked given"
	else
		die "cannot read the runtime version from the node. In Polkadot.js the version at the top left must be $RELEASE_SPEC_VERSION or higher; if it is, run again with --runtime-checked"
	fi
}

node_rpc() {
	# METHOD PARAMS_JSON -> the JSON response of the node's own RPC (its published 9944), or nothing
	local port
	port=$(node_rpc_port)
	[ -n "$port" ] && command -v curl >/dev/null 2>&1 || return 0
	curl -s -m 20 -H 'Content-Type: application/json' -d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$1\",\"params\":$2}" "http://127.0.0.1:$port" || true
}

stash_public_hex() {
	# SS58 address -> its 32-byte public key as hex (no 0x), checksum verified; empty if not decodable
	command -v python3 >/dev/null 2>&1 || return 0
	python3 -I - "$1" <<'PY' 2>/dev/null
import hashlib, sys
A = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
n = 0
for ch in sys.argv[1]:
    n = n * 58 + A.index(ch)
raw = n.to_bytes((n.bit_length() + 7) // 8, "big")
raw = b"\0" * (len(sys.argv[1]) - len(sys.argv[1].lstrip("1"))) + raw
plen = 1 if raw[0] < 64 else 2
body, check = raw[:plen + 32], raw[plen + 32:]
if len(check) != 2 or hashlib.blake2b(b"SS58PRE" + body, digest_size=64).digest()[:2] != check:
    sys.exit(1)
print(body[plen:].hex())
PY
}

node_holds_keys() {
	# HEX (four keys, no 0x) -> "yes" if this node's keystore holds all four, "no" if not, "" if it cannot tell
	local hex="$1" answer keystore i t k all="yes"
	# author_hasKey per key and key type: works whatever the runtime's SessionKeys layout (4 or 5 keys)
	i=0
	for t in gran babe imon audi; do
		k="0x${hex:$((i * SESSION_KEY_HEX_LEN)):$SESSION_KEY_HEX_LEN}"
		answer=$(node_rpc author_hasKey "[\"$k\",\"$t\"]" | sed -nE 's/.*"result":(true|false).*/\1/p')
		case "$answer" in true) ;; false) all="no" ;; *) all="" ; break ;; esac
		i=$((i + 1))
	done
	[ -n "$all" ] && { printf '%s' "$all"; return; }
	# the RPC can refuse author_* (safe methods only): look for the key files instead
	if [ -n "$KEYSTORE_ARG" ]; then keystore=$(container_path_on_host "$KEYSTORE_ARG"); else keystore="$CHAIN_DIR/keystore"; fi
	[ -d "$keystore" ] || return 0
	i=0
	for t in 6772616e 62616265 696d6f6e 61756469; do
		[ -s "$keystore/$t${hex:$((i * SESSION_KEY_HEX_LEN)):$SESSION_KEY_HEX_LEN}" ] || { printf no; return; }
		i=$((i + 1))
	done
	printf yes
}

stash_session_keys() {
	# STASH -> its four current session public keys from chain, concatenated as hex (no 0x); empty if not found
	local pub keys key="" start="" value
	pub=$(stash_public_hex "$1")
	[ -n "$pub" ] || return 0
	while [ -z "$key" ]; do
		keys=$(node_rpc state_getKeysPaged "[\"$NEXT_KEYS_PREFIX\",$KEYS_PAGE_SIZE${start:+,\"$start\"}]")
		[ -n "$keys" ] || break
		key=$(printf '%s' "$keys" | grep -o '"0x[0-9a-f]*"' | tr -d '"' | grep -i "$pub\$" | head -1)
		[ -n "$key" ] && break
		start=$(printf '%s' "$keys" | grep -o '"0x[0-9a-f]*"' | tr -d '"' | tail -1)
		[ "$(printf '%s' "$keys" | grep -o '"0x[0-9a-f]*"' | grep -c .)" -lt "$KEYS_PAGE_SIZE" ] && break
	done
	[ -n "$key" ] || return 0
	value=$(node_rpc state_getStorage "[\"$key\"]" | sed -n 's/.*"result":"0x\([0-9a-f]*\)".*/\1/p')
	[ "${#value}" -ge $((4 * SESSION_KEY_HEX_LEN)) ] && printf '%s' "${value:0:$((4 * SESSION_KEY_HEX_LEN))}"
}

show_set_keys_values() {
	# K5c: the stash's four current keys from chain plus the new key, as the session.setKeys form wants them
	local stash="$1" new_public="$2" value i v
	value=$(stash_session_keys "$stash")
	if [ -z "$value" ]; then
		say "Could not read the current keys of $stash through this node (its RPC not published on this server, python3 missing, an invalid address, or no keys for it)."
		say "Check the address, or copy the four keys from Polkadot.js (docs/mainnet/session-keys-simple.md, step 2)."
		return 0
	fi
	if [ "$(node_holds_keys "$value")" = "no" ]; then
		say "$stash has session keys on chain, but THIS node does not hold them: it is not the stash this node"
		say "validates for (a controller, or another validator's stash). Not showing them as yours. Run again with"
		say "your stash address, or copy the four keys from Polkadot.js (docs/mainnet/session-keys-simple.md, step 2)."
		return 0
	fi
	say "Paste these into session.setKeys (Developer, Extrinsics), signed by your stash $stash:"
	i=0
	for v in grandpa babe imOnline authorityDiscovery; do
		say "    $v: 0x${value:$((i * SESSION_KEY_HEX_LEN)):$SESSION_KEY_HEX_LEN}"
		i=$((i + 1))
	done
	say "    ddcVerification (the new key): $new_public"
	say "    proof: 0x"
	say "The first four are your current keys, read from chain, unchanged. All five together, if a form asks for one value:"
	say "    0x$value${new_public#0x}"
	say "These are public keys only."
}

insert_key() {
	detect
	show
	[ -n "$VALIDATOR" ] || die "$CONTAINER is not a validator (no --validator flag): only validators need this key"
	[ -n "$CHAIN_ARG" ] || die "cannot find the node's --chain value in its command"
	check_release_runtime
	local public keystore_host

	step "Creating a new sr25519 key and putting it into the node's keystore"
	# S1/S3/S4: the secret phrase never reaches a log, a host file or this shell. A throw-away container of the node's
	# image, with the node's volumes, no network and NO log driver, generates the key and inserts it with the node's own
	# binary. Inside it the phrase lives in a bash variable and a 0600 file in that container's own /dev/shm (memory),
	# which is overwritten and disappears with the container. The image has only bash and cere, so this uses bash
	# builtins only. Only the public key comes back.
	local image platform
	image=$(docker inspect --format '{{.Config.Image}}' "$CONTAINER")
	# the image's own platform: without it Docker warns on a host of another architecture (e.g. amd64 under emulation)
	platform=$(docker image inspect --format '{{.Os}}/{{.Architecture}}' "$image" 2>/dev/null || true)
	public=$(docker run --rm -i --log-driver none --network none ${platform:+--platform "$platform"} --volumes-from "$CONTAINER" --entrypoint bash "$image" \
		-s -- "$BASE_IN_CONTAINER" "$CHAIN_ARG" "$KEYSTORE_ARG" "$DDC_KEY_TYPE" <<'IN_CONTAINER'
set +x
set -eu
umask 077
[ -d /dev/shm ] || { echo "no /dev/shm in the container" >&2; exit 1; }
f=/dev/shm/cer-key.$$.$RANDOM
json=$(/usr/local/bin/cere key generate --scheme sr25519 --output-type json)
re_phrase='"secretPhrase": *"([^"]*)"'
re_public='"publicKey": *"(0x[0-9a-f]{64})"'
[[ $json =~ $re_phrase ]] || { echo "could not create a key" >&2; exit 1; }
phrase=${BASH_REMATCH[1]}
[[ $json =~ $re_public ]] || { echo "could not create a key" >&2; exit 1; }
pub=${BASH_REMATCH[1]}
json=""
set -C
printf '%s' "$phrase" > "$f"
set +C
trap 'printf "%*s" "${#phrase}" "" > "$f"; phrase=""' EXIT
args=(/usr/local/bin/cere key insert --base-path "$1" --chain "$2" --key-type "$4" --scheme sr25519 --suri "$f")
[ -n "$3" ] && args+=(--keystore-path "$3")
"${args[@]}" > /dev/null
printf '%s\n' "$pub"
IN_CONTAINER
) || die "could not create or insert the key: nothing to submit"
	printf '%s' "$public" | grep -qE '^0x[0-9a-f]{64}$' || die "unexpected answer from the key step inside $CONTAINER: nothing to submit"

	if [ -n "$KEYSTORE_ARG" ]; then
		keystore_host=$(container_path_on_host "$KEYSTORE_ARG")
		[ -n "$keystore_host" ] || die "the keystore $KEYSTORE_ARG is on no volume of $CONTAINER, so the helper cannot check the key file: check it with the full guide"
	else
		keystore_host="$CHAIN_DIR/keystore"
	fi
	[ -s "$keystore_host/$DDC_KEY_TYPE_HEX${public#0x}" ] || die "the key file is not in $keystore_host: the key did not reach the node's keystore"

	step "Done"
	say "The node's keystore now holds the new key:"
	say ""
	say "    $public"
	say ""
	if [ -n "$STASH" ]; then
		say ""
		show_set_keys_values "$STASH" "$public"
	else
		say "Submit it with session.setKeys from your STASH account, as the fifth key, with your four"
		say "existing keys unchanged and proof 0x (docs/mainnet/session-keys-simple.md, step 3)."
		say "Run with --stash <your stash address> and the helper shows all five values to paste."
	fi
	say "The secret phrase was never shown, logged or written outside the short-lived key container (no network, no log)."
	say "The node keeps it in its keystore, as it does for every session key; you do not need it."
}

# ---------- main ----------

CMD="${1:-}"
[ $# -gt 0 ] && shift
DIR="." CONTAINER="" YES="" SESSION_KEYS="" RUNTIME_CHECKED="" STASH="" DEV="" ENV_TMP="" CHECK_SCRIPT_SHA256_SET=""
while [ $# -gt 0 ]; do
	case "$1" in
		--dir) DIR="$2"; shift 2 ;;
		--container) CONTAINER="$2"; shift 2 ;;
		--session-keys) SESSION_KEYS="$2"; shift 2 ;;
		--yes) YES=1; shift ;;
		--runtime-checked) RUNTIME_CHECKED=1; shift ;;
		--stash) STASH="$2"; shift 2 ;;
		--dev) DEV=1; shift ;;
		-h|--help) usage; exit 0 ;;
		*) usage; die "unknown option: $1" ;;
	esac
done
if [ -n "$DEV" ]; then
	for kv in $ENV_OVERRIDES; do
		k=${kv%%=*} v=${kv#*=}
		[ -n "$v" ] || continue
		printf -v "$k" '%s' "$v"
		[ "$k" = CHECK_SCRIPT_SHA256 ] && CHECK_SCRIPT_SHA256_SET=1
		say "WARNING (--dev): $k overridden from the environment: $v" >&2
	done
fi
readonly RELEASE_TAG RELEASE_DIGEST EXPECT_VERSION CHECK_SCRIPT_URL CHECK_SCRIPT_SHA256 RELEASE_SPEC_VERSION
WORK=$(mktemp -d)
trap 'rm -f "${ENV_TMP:-}"; rm -rf "$WORK"' EXIT

case "$CMD" in
	detect) detect; show ;;
	upgrade) upgrade ;;
	rollback) rollback ;;
	insert-key) insert_key ;;
	*) usage; exit 2 ;;
esac
