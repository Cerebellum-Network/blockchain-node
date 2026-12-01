#!/usr/bin/env bash
# Pre- and post-flight checks for the Cere Mainnet node client upgrade.
# See docs/mainnet/node-client-upgrade.md. Read-only: never stops, restarts or writes to the node.

set -u

readonly CHAIN_ID="cere_mainnet"
readonly DOCKER_DATA_DIR="/data"
readonly DOCKER_HOME_DATA_DIR="/cerenetwork/.local/share/cere"
readonly DEFAULT_BASE_SUBDIR=".local/share/cere"
readonly DEFAULT_RPC="http://127.0.0.1:9944"
readonly DEFAULT_WAIT_SECS=60
readonly DEFAULT_MIN_FREE_GIB=10
readonly RPC_TIMEOUT_SECS=10
readonly KIB_PER_GIB=1048576
readonly AUTHORED_LOG_PATTERN="Pre-sealed block for proposal"
readonly ANON_VOLUME_NAME_LEN=64

fails=0
warns=0

ok()   { printf 'OK    %s\n' "$*"; }
info() { printf 'INFO  %s\n' "$*"; }
warn() { printf 'WARN  %s\n' "$*"; warns=$((warns + 1)); }
fail() { printf 'FAIL  %s\n' "$*"; fails=$((fails + 1)); }

usage() {
	cat <<'EOF'
Usage:
  upgrade-check.sh pre  (--docker NAME | --systemd UNIT) [options]
  upgrade-check.sh post --expect-version VERSION [options]

pre options:
  --docker NAME            running container of the node
  --systemd UNIT           systemd unit of the node
  --base-path PATH         host path of the node's base path (overrides detection)
  --image REF              release image to verify locally, e.g. cerebellumnetwork/pos-node@sha256:...
  --binary PATH            new binary to verify (systemd operators)
  --binary-sha256 HEX      expected SHA-256 of --binary
  --min-free-gib N         minimum free disk at the base path (default 10)
  --rpc URL                node RPC, for the current version (default http://127.0.0.1:9944)

post options:
  --expect-version VERSION release version; system_version must start with it
  --rpc URL                node RPC (default http://127.0.0.1:9944)
  --wait SECS              how long to watch block progress (default 60)
  --session-keys HEX       hex submitted with session.setKeys; checks the keystore holds them
  --docker NAME | --systemd UNIT
                           count blocks authored since the node (re)started
EOF
}

# ---------- helpers ----------

have_curl() { command -v curl >/dev/null 2>&1; }

rpc() {
	# rpc METHOD PARAMS_JSON -> raw JSON response on stdout
	have_curl || return 1
	curl -s -m "$RPC_TIMEOUT_SECS" -H 'Content-Type: application/json' \
		-d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$1\",\"params\":$2}" "$RPC_URL"
}

json_str() { sed -n "s/.*\"$1\":\"\\([^\"]*\\)\".*/\\1/p"; }
json_raw() { sed -n "s/.*\"$1\":\\([^,}]*\\).*/\\1/p"; }

hex_to_dec() { printf '%d' "$1"; }

redact_args() {
	# hide secret values that may appear on a command line
	sed -E 's/(--node-key[= ])[^ ]+/\1<redacted>/g; s/(--password[= ])[^ ]+/\1<redacted>/g'
}

# value of a CLI flag from a space-separated arg string: flag_value "--base-path" "$args"
flag_value() {
	printf '%s\n' "$2" | tr ' ' '\n' | awk -v f="$1" '
		found { print; exit }
		$0 == f { found = 1; next }
		index($0, f "=") == 1 { print substr($0, length(f) + 2); exit }'
}

has_flag() { printf '%s\n' "$2" | tr ' ' '\n' | grep -Eq -- "^$1(=|\$)"; }

sha256_of() {
	if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | awk '{print $1}'
	else shasum -a 256 "$1" | awk '{print $1}'; fi
}

# ---------- pre-flight ----------

docker_args() {
	docker inspect --format '{{.Path}} {{join .Args " "}}' "$CONTAINER" 2>/dev/null
}

docker_host_path_for() {
	# map a path inside the container to its host source via the container's mounts
	local inner="$1" dest src
	while IFS='|' read -r dest src; do
		[ -z "$dest" ] && continue
		case "$inner" in
			"$dest") printf '%s\n' "$src"; return 0 ;;
			"$dest"/*) printf '%s%s\n' "$src" "${inner#"$dest"}"; return 0 ;;
		esac
	done <<EOF
$(docker inspect --format '{{range .Mounts}}{{.Destination}}|{{.Source}}{{"\n"}}{{end}}' "$CONTAINER" 2>/dev/null)
EOF
	return 1
}

pre_docker() {
	command -v docker >/dev/null 2>&1 || { fail "docker not found"; return; }
	if ! docker inspect "$CONTAINER" >/dev/null 2>&1; then
		fail "container '$CONTAINER' not found (try with sudo if docker needs it)"
		return
	fi
	local image running
	image=$(docker inspect --format '{{.Config.Image}}' "$CONTAINER")
	running=$(docker inspect --format '{{.State.Running}}' "$CONTAINER")
	info "container $CONTAINER running=$running image=$image"
	ARGS=$(docker_args)
	info "command: $(printf '%s' "$ARGS" | redact_args)"

	if [ -z "$BASE_PATH" ]; then
		local inner
		inner=$(flag_value --base-path "$ARGS")
		[ -z "$inner" ] && inner=$(flag_value -d "$ARGS")
		[ -z "$inner" ] && inner="$DOCKER_DATA_DIR"
		BASE_PATH=$(docker_host_path_for "$inner") ||
			BASE_PATH=$(docker_host_path_for "$DOCKER_HOME_DATA_DIR" 2>/dev/null) || true
		if [ -z "$BASE_PATH" ]; then
			fail "base path $inner is not on a mounted volume: data would be lost with the container"
			return
		fi
		info "base path in container: $inner -> host: $BASE_PATH"
	fi

	local name
	while IFS='|' read -r name; do
		if printf '%s' "$name" | grep -Eq "^[0-9a-f]{$ANON_VOLUME_NAME_LEN}\$"; then
			fail "data is on an anonymous volume ($name): 'docker rm' + 'docker run' will NOT reuse it; add '-v $name:$DOCKER_DATA_DIR' to the new run command"
		fi
	done <<EOF
$(docker inspect --format '{{range .Mounts}}{{if eq .Type "volume"}}{{.Name}}{{"\n"}}{{end}}{{end}}' "$CONTAINER" 2>/dev/null)
EOF

	if [ -n "$IMAGE" ] && [ "${IMAGE#*@sha256:}" = "$IMAGE" ]; then
		fail "--image $IMAGE is not a digest reference: use cerebellumnetwork/pos-node@sha256:..."
	elif [ -n "$IMAGE" ]; then
		local want digests
		want="${IMAGE##*@}"
		digests=$(docker image inspect --format '{{join .RepoDigests " "}}' "$IMAGE" 2>/dev/null)
		if [ -z "$digests" ]; then
			fail "release image $IMAGE is not on this host: docker pull it first"
		elif printf '%s' "$digests" | grep -q -- "$want"; then
			ok "release image present with digest $want"
		else
			fail "release image digests ($digests) do not include $want"
		fi
	else
		warn "no --image given: release image digest not checked"
	fi
}

pre_systemd() {
	command -v systemctl >/dev/null 2>&1 || { fail "systemctl not found"; return; }
	local exec user home bin
	exec=$(systemctl show -p ExecStart --value "$UNIT" 2>/dev/null)
	if [ -z "$exec" ]; then
		fail "unit '$UNIT' not found or has no ExecStart"
		return
	fi
	ARGS=$(printf '%s\n' "$exec" | sed -n 's/.*argv\[\]=\([^;]*\);.*/\1/p')
	[ -z "$ARGS" ] && ARGS="$exec"
	info "unit $UNIT active=$(systemctl is-active "$UNIT" 2>/dev/null)"
	info "command: $(printf '%s' "$ARGS" | redact_args)"
	bin=$(printf '%s\n' "$ARGS" | awk '{print $1}')
	if [ -x "$bin" ]; then
		info "current binary $bin: $("$bin" --version 2>/dev/null | head -1)"
	fi

	if [ -z "$BASE_PATH" ]; then
		BASE_PATH=$(flag_value --base-path "$ARGS")
		[ -z "$BASE_PATH" ] && BASE_PATH=$(flag_value -d "$ARGS")
		if [ -z "$BASE_PATH" ]; then
			user=$(systemctl show -p User --value "$UNIT" 2>/dev/null)
			[ -z "$user" ] && user=root
			home=$(getent passwd "$user" 2>/dev/null | cut -d: -f6)
			[ -n "$home" ] && BASE_PATH="$home/$DEFAULT_BASE_SUBDIR"
		fi
		info "base path: ${BASE_PATH:-<unknown>}"
	fi

	if [ -n "$BINARY" ]; then
		if [ ! -f "$BINARY" ]; then
			fail "new binary $BINARY not found"
		else
			info "new binary: $("$BINARY" --version 2>/dev/null | head -1)"
			if [ -n "$BINARY_SHA256" ]; then
				if [ "$(sha256_of "$BINARY")" = "$BINARY_SHA256" ]; then
					ok "new binary SHA-256 matches"
				else
					fail "new binary SHA-256 is $(sha256_of "$BINARY"), expected $BINARY_SHA256"
				fi
			else
				warn "no --binary-sha256 given: new binary not verified"
			fi
		fi
	else
		warn "no --binary given: new binary not checked"
	fi
}

pre_base_path() {
	if [ -z "$BASE_PATH" ]; then
		fail "could not determine the base path; pass --base-path"
		return
	fi
	if [ ! -d "$BASE_PATH" ]; then
		fail "base path $BASE_PATH not found or not readable (try with sudo)"
		return
	fi
	local chain="$BASE_PATH/chains/$CHAIN_ID"
	if [ ! -d "$chain" ]; then
		fail "$chain not found (chains present: $(ls "$BASE_PATH/chains" 2>/dev/null | tr '\n' ' '))"
		return
	fi
	ok "chain directory $chain"

	local rocks="$chain/db/full" parity="$chain/paritydb/full" detected=""
	if [ -d "$rocks" ] && [ -d "$parity" ]; then
		warn "both RocksDB ($(du -sh "$rocks" 2>/dev/null | cut -f1)) and ParityDB ($(du -sh "$parity" 2>/dev/null | cut -f1)) exist: the larger one is your real database"
	elif [ -d "$rocks" ]; then
		detected=rocksdb
		ok "database: RocksDB at $rocks ($(du -sh "$rocks" 2>/dev/null | cut -f1))"
	elif [ -d "$parity" ]; then
		detected=paritydb
		ok "database: ParityDB at $parity ($(du -sh "$parity" 2>/dev/null | cut -f1))"
	else
		fail "no database found under $chain"
	fi

	local flag
	flag=$(flag_value --database "$ARGS")
	[ -z "$flag" ] && flag=$(flag_value --db "$ARGS")
	if [ -n "$detected" ]; then
		if [ -z "$flag" ]; then
			warn "no --database flag today: add '--database $detected' to the new command"
		elif [ "$(printf '%s' "$flag" | tr 'A-Z' 'a-z')" = "$detected" ]; then
			ok "--database $flag matches the database on disk: keep it"
		else
			fail "--database $flag does not match the $detected database on disk"
		fi
	fi

	local keystore="$chain/keystore" nkeys
	nkeys=$(ls -A "$keystore" 2>/dev/null | wc -l | tr -d ' ')
	if [ "${nkeys:-0}" -gt 0 ]; then
		ok "keystore $keystore holds $nkeys key file(s): keep it"
	elif has_flag --validator "$ARGS"; then
		fail "validator with an empty or unreadable keystore at $keystore"
	else
		info "keystore $keystore is empty (fine for a non-validator)"
	fi

	if has_flag --node-key "$ARGS" || has_flag --node-key-file "$ARGS"; then
		ok "node key given on the command line: keep that flag"
	elif [ -f "$chain/network/secret_ed25519" ]; then
		ok "node key $chain/network/secret_ed25519: keep it"
	else
		warn "no node key found: the node will get a new peer id"
	fi

	local avail_kib avail_gib
	avail_kib=$(df -Pk "$BASE_PATH" 2>/dev/null | awk 'NR == 2 {print $4}')
	if [ -n "$avail_kib" ]; then
		avail_gib=$((avail_kib / KIB_PER_GIB))
		if [ "$avail_gib" -ge "$MIN_FREE_GIB" ]; then
			ok "free disk at base path: ${avail_gib} GiB"
		else
			fail "free disk at base path: ${avail_gib} GiB (< ${MIN_FREE_GIB} GiB)"
		fi
	else
		warn "could not read free disk at $BASE_PATH"
	fi
}

pre() {
	ARGS=""
	if [ -n "$CONTAINER" ]; then pre_docker
	elif [ -n "$UNIT" ]; then pre_systemd
	else
		usage
		exit 2
	fi
	pre_base_path

	local ver
	ver=$(rpc system_version '[]' | json_str result)
	if ! have_curl; then
		info "curl not installed: current node version not read (not required for pre-flight)"
	elif [ -n "$ver" ]; then
		info "node at $RPC_URL reports version $ver"
	else
		info "node RPC at $RPC_URL not reachable from here (not required for pre-flight)"
	fi
}

# ---------- post-flight ----------

best_number() { hex_to_dec "$(rpc chain_getHeader '[]' | json_str number)"; }

finalized_number() {
	local h
	h=$(rpc chain_getFinalizedHead '[]' | json_str result)
	hex_to_dec "$(rpc chain_getHeader "[\"$h\"]" | json_str number)"
}

authored_since_start() {
	if [ -n "$CONTAINER" ]; then
		local started
		started=$(docker inspect --format '{{.State.StartedAt}}' "$CONTAINER" 2>/dev/null) || return 1
		docker logs --since "$started" "$CONTAINER" 2>&1 | grep -c "$AUTHORED_LOG_PATTERN"
	elif [ -n "$UNIT" ]; then
		local inv
		inv=$(systemctl show -p InvocationID --value "$UNIT" 2>/dev/null)
		[ -z "$inv" ] && return 1
		journalctl -q -o cat "_SYSTEMD_INVOCATION_ID=$inv" 2>/dev/null | grep -c "$AUTHORED_LOG_PATTERN"
	else
		return 1
	fi
}

post() {
	if [ -z "$EXPECT_VERSION" ]; then
		usage
		exit 2
	fi
	if ! have_curl; then
		fail "curl is required for the post-flight check"
		return
	fi

	local ver
	ver=$(rpc system_version '[]' | json_str result)
	if [ -z "$ver" ]; then
		fail "no answer from $RPC_URL"
		return
	fi
	case "$ver" in
		"$EXPECT_VERSION"*) ok "system_version $ver" ;;
		*) fail "system_version $ver does not start with $EXPECT_VERSION" ;;
	esac

	local health peers syncing
	health=$(rpc system_health '[]')
	peers=$(printf '%s' "$health" | json_raw peers)
	syncing=$(printf '%s' "$health" | json_raw isSyncing)
	if [ "${peers:-0}" -gt 0 ]; then ok "peers: $peers"; else fail "peers: ${peers:-unknown}"; fi
	[ "$syncing" = "true" ] && warn "node reports isSyncing=true: wait until it catches up and run again"

	local spec
	spec=$(rpc state_getRuntimeVersion '[]' | json_raw specVersion)
	info "on-chain runtime specVersion: ${spec:-unknown}"

	local b0 f0 b1 f1
	b0=$(best_number); f0=$(finalized_number)
	info "best #$b0, finalized #$f0; watching for ${WAIT_SECS}s"
	sleep "$WAIT_SECS"
	b1=$(best_number); f1=$(finalized_number)
	if [ "$b1" -gt "$b0" ]; then ok "best block advanced #$b0 -> #$b1"
	else fail "best block did not advance (#$b0 -> #$b1)"; fi
	if [ "$f1" -gt "$f0" ]; then ok "finalized block advanced #$f0 -> #$f1"
	else fail "finalized block did not advance (#$f0 -> #$f1)"; fi
	info "best - finalized gap: $((b1 - f1)) blocks"

	if [ -n "$SESSION_KEYS" ]; then
		local resp has
		resp=$(rpc author_hasSessionKeys "[\"$SESSION_KEYS\"]")
		has=$(printf '%s' "$resp" | json_raw result)
		case "$has" in
			true) ok "keystore holds all session keys" ;;
			false) fail "keystore does NOT hold all session keys for $SESSION_KEYS" ;;
			*) warn "author_hasSessionKeys not answered (unsafe RPC not allowed?): $(printf '%s' "$resp" | json_str message)" ;;
		esac
	fi

	local authored
	if authored=$(authored_since_start); then
		info "blocks authored since the node started: $authored (0 is normal in a short window)"
	fi
}

# ---------- main ----------

MODE="${1:-}"
[ $# -gt 0 ] && shift
CONTAINER="" UNIT="" BASE_PATH="" IMAGE="" BINARY="" BINARY_SHA256=""
RPC_URL="$DEFAULT_RPC" WAIT_SECS="$DEFAULT_WAIT_SECS" MIN_FREE_GIB="$DEFAULT_MIN_FREE_GIB"
EXPECT_VERSION="" SESSION_KEYS=""

while [ $# -gt 0 ]; do
	case "$1" in
		--docker) CONTAINER="$2"; shift 2 ;;
		--systemd) UNIT="$2"; shift 2 ;;
		--base-path) BASE_PATH="$2"; shift 2 ;;
		--image) IMAGE="$2"; shift 2 ;;
		--binary) BINARY="$2"; shift 2 ;;
		--binary-sha256) BINARY_SHA256="$2"; shift 2 ;;
		--min-free-gib) MIN_FREE_GIB="$2"; shift 2 ;;
		--rpc) RPC_URL="$2"; shift 2 ;;
		--wait) WAIT_SECS="$2"; shift 2 ;;
		--expect-version) EXPECT_VERSION="$2"; shift 2 ;;
		--session-keys) SESSION_KEYS="$2"; shift 2 ;;
		-h|--help) usage; exit 0 ;;
		*) echo "unknown option: $1" >&2; usage; exit 2 ;;
	esac
done

case "$MODE" in
	pre) pre ;;
	post) post ;;
	*) usage; exit 2 ;;
esac

printf '\n%d FAIL, %d WARN\n' "$fails" "$warns"
[ "$fails" -eq 0 ]
