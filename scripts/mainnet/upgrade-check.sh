#!/usr/bin/env bash
# Pre- and post-flight checks for the Cere Mainnet node client upgrade.
# See docs/mainnet/node-client-upgrade.md. Read-only: never stops, restarts or writes to the node.

set -u

readonly CHAIN_ID="cere_mainnet"
readonly DOCKER_DATA_DIR="/data"
readonly DOCKER_HOME_DATA_DIR="/cerenetwork/.local/share/cere"
readonly DEFAULT_EXECUTABLE="cere"
readonly DEFAULT_BASE_PARENT=".local/share"
readonly DEFAULT_RPC="http://127.0.0.1:9944"
readonly DEFAULT_WAIT_SECS=60
readonly DEFAULT_MIN_FREE_GIB=10
readonly DEFAULT_MAX_LAG_BLOCKS=20
readonly RPC_TIMEOUT_SECS=10
readonly KIB_PER_GIB=1048576
readonly AUTHORED_LOG_PATTERN="Pre-sealed block for proposal"
readonly ANON_VOLUME_NAME_LEN=64
readonly COMPOSE_PROJECT_LABEL="com.docker.compose.project"
readonly ELF_MAGIC="ELF"
readonly AUTHORITY_ROLE="Authority"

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
  upgrade-check.sh post --expect-version VERSION (--min-block N | --reference-rpc URL) [options]

pre options:
  --docker NAME            container of the node
  --systemd UNIT           systemd unit of the node
  --args "FLAGS"           the node's real command line, when the unit hides it
                           (EnvironmentFile variables, wrapper scripts)
  --base-path PATH         host path of the node's base path (overrides detection)
  --image REF              release image to verify locally: cerebellumnetwork/pos-node@sha256:...
  --binary PATH            new binary to verify (systemd operators)
  --binary-sha256 HEX      expected SHA-256 of --binary
  --min-free-gib N         minimum free disk at the base path (default 10)
  --rpc URL                node RPC, for the current version and best block (default http://127.0.0.1:9944)

post options:
  --expect-version VERSION release version; system_version must be exactly VERSION or VERSION-<commit>
  --min-block N            best block the node had before the upgrade (printed by pre)
  --reference-rpc URL      a Mainnet RPC you trust (HTTP JSON-RPC), to compare head and runtime
  --max-lag N              allowed blocks behind --reference-rpc (default 20)
  --rpc URL                node RPC (default http://127.0.0.1:9944)
  --wait SECS              how long to watch block progress (default 60)
  --session-keys HEX       hex submitted with session.setKeys; required when the node is a validator
  --docker NAME | --systemd UNIT
                           count blocks authored since the node (re)started
EOF
}

# ---------- helpers ----------

have_curl() { command -v curl >/dev/null 2>&1; }

rpc_at() {
	# rpc_at URL METHOD PARAMS_JSON -> raw JSON response on stdout
	have_curl || return 1
	curl -s -m "$RPC_TIMEOUT_SECS" -H 'Content-Type: application/json' \
		-d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$2\",\"params\":$3}" "$1"
}

rpc() { rpc_at "$RPC_URL" "$@"; }

json_str() { sed -n "s/.*\"$1\":\"\\([^\"]*\\)\".*/\\1/p"; }
json_raw() { sed -n "s/.*\"$1\":\\([^,}]*\\).*/\\1/p"; }

hex_to_dec() { [ -n "$1" ] && printf '%d' "$1"; }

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

base_path_flag() {
	local p
	p=$(flag_value --base-path "$1")
	[ -z "$p" ] && p=$(flag_value -d "$1")
	printf '%s' "$p"
}

sha256_of() {
	if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | awk '{print $1}'
	else shasum -a 256 "$1" | awk '{print $1}'; fi
}

best_number_at() { hex_to_dec "$(rpc_at "$1" chain_getHeader '[]' | json_str number)"; }

# ---------- pre-flight ----------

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
	local image running compose
	image=$(docker inspect --format '{{.Config.Image}}' "$CONTAINER")
	running=$(docker inspect --format '{{.State.Running}}' "$CONTAINER")
	compose=$(docker inspect --format "{{index .Config.Labels \"$COMPOSE_PROJECT_LABEL\"}}" "$CONTAINER" 2>/dev/null)
	info "container $CONTAINER running=$running image=$image${compose:+ compose-project=$compose}"
	[ -z "$ARGS" ] && ARGS=$(docker inspect --format '{{.Path}} {{join .Args " "}}' "$CONTAINER" 2>/dev/null)
	info "command: $(printf '%s' "$ARGS" | redact_args)"

	if [ -z "$BASE_PATH" ]; then
		local inner
		inner=$(base_path_flag "$ARGS")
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
		printf '%s' "$name" | grep -Eq "^[0-9a-f]{$ANON_VOLUME_NAME_LEN}\$" || continue
		if [ -n "$compose" ]; then
			warn "data is on an anonymous volume ($name). 'docker compose up -d' keeps it when it recreates the service; 'docker compose down', 'docker compose rm' or '--renew-anon-volumes' do NOT"
		else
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
	local exec user home bin cur_name
	exec=$(systemctl show -p ExecStart --value "$UNIT" 2>/dev/null)
	if [ -z "$exec" ]; then
		fail "unit '$UNIT' not found or has no ExecStart"
		return
	fi
	info "unit $UNIT active=$(systemctl is-active "$UNIT" 2>/dev/null)"
	if [ -n "$ARGS" ]; then
		info "using the command line given with --args"
	else
		ARGS=$(printf '%s\n' "$exec" | sed -n 's/.*argv\[\]=\([^;]*\);.*/\1/p')
		[ -z "$ARGS" ] && ARGS="$exec"
	fi
	info "command: $(printf '%s' "$ARGS" | redact_args)"
	bin=$(printf '%s\n' "$ARGS" | awk '{print $1}')

	local hidden=""
	if printf '%s' "$ARGS" | grep -q '\$'; then
		hidden="it uses unexpanded variables"
	elif [ -r "$bin" ] && [ "$(head -c 4 "$bin" | tail -c 3)" != "$ELF_MAGIC" ]; then
		hidden="$bin is a script, not the node binary"
	fi
	if [ -n "$hidden" ]; then
		fail "the unit's command line does not show the node's flags ($hidden): rerun with --args \"<the full cere command line>\" (and --base-path if it is not in it)"
	fi

	if [ -x "$bin" ] && [ -z "$hidden" ]; then
		info "current binary $bin: $("$bin" --version 2>/dev/null | head -1)"
	fi
	cur_name=$(basename "${bin:-$DEFAULT_EXECUTABLE}")
	[ -n "$hidden" ] && cur_name="$DEFAULT_EXECUTABLE"

	local explicit
	explicit=$(base_path_flag "$ARGS")
	if [ -z "$BASE_PATH" ]; then
		BASE_PATH="$explicit"
		if [ -z "$BASE_PATH" ]; then
			user=$(systemctl show -p User --value "$UNIT" 2>/dev/null)
			[ -z "$user" ] && user=root
			home=$(getent passwd "$user" 2>/dev/null | cut -d: -f6)
			[ -n "$home" ] && BASE_PATH="$home/$DEFAULT_BASE_PARENT/$cur_name"
		fi
		info "base path: ${BASE_PATH:-<unknown>}"
	fi

	if [ -n "$BINARY" ]; then
		if [ ! -f "$BINARY" ]; then
			fail "new binary $BINARY not found"
		else
			info "new binary: $("$BINARY" --version 2>/dev/null | head -1)"
			if [ -z "$explicit" ] && [ "$(basename "$BINARY")" != "$cur_name" ]; then
				fail "the command line has no --base-path, so the default base path follows the binary's FILE NAME: running '$(basename "$BINARY")' would use ~/$DEFAULT_BASE_PARENT/$(basename "$BINARY"), a new empty directory. Install the new binary under the name '$cur_name', or add '--base-path ${BASE_PATH:-<current base path>}'"
			fi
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
		warn "both RocksDB ($(du -sh "$rocks" 2>/dev/null | cut -f1)) and ParityDB ($(du -sh "$parity" 2>/dev/null | cut -f1)) exist: the larger one is your real database; pass that one with --database"
	elif [ -d "$rocks" ]; then
		detected=rocksdb
		ok "database: RocksDB at $rocks ($(du -sh "$rocks" 2>/dev/null | cut -f1))"
	elif [ -d "$parity" ]; then
		detected=paritydb
		ok "database: ParityDB at $parity ($(du -sh "$parity" 2>/dev/null | cut -f1))"
	else
		fail "no database found under $chain"
	fi

	local flag norm
	flag=$(flag_value --database "$ARGS")
	[ -z "$flag" ] && flag=$(flag_value --db "$ARGS")
	norm=$(printf '%s' "$flag" | tr 'A-Z' 'a-z')
	[ "$norm" = "paritydb-experimental" ] && norm=paritydb
	if [ -n "$detected" ]; then
		if [ -z "$flag" ]; then
			warn "no --database flag today: add '--database $detected' to the new command"
		elif [ "$norm" = "auto" ]; then
			ok "--database auto opens the existing $detected database: keep it"
		elif [ "$norm" = "$detected" ]; then
			ok "--database $flag matches the database on disk: keep it"
		else
			fail "--database $flag does not match the $detected database on disk"
		fi
	fi

	if has_flag --keystore-uri "$ARGS"; then
		fail "--keystore-uri (remote keystore) no longer exists in the new client: it will refuse to start. Contact us before upgrading"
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
	elif has_flag --validator "$ARGS"; then
		fail "no node key at $chain/network/secret_ed25519: the new client refuses to start a validator without one (NetworkKeyNotFound)"
	else
		info "no node key found: the node will generate one and get a new peer id"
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
	if [ -n "$CONTAINER" ]; then pre_docker
	elif [ -n "$UNIT" ]; then pre_systemd
	else
		usage
		exit 2
	fi
	pre_base_path

	if ! have_curl; then
		info "curl not installed: current version and best block not read (needed for 'post --min-block')"
		return
	fi
	local ver best
	ver=$(rpc system_version '[]' | json_str result)
	if [ -n "$ver" ]; then
		best=$(best_number_at "$RPC_URL")
		info "node at $RPC_URL reports version $ver, best block #$best"
		info "after the upgrade run: upgrade-check.sh post --min-block $best ..."
	else
		info "node RPC at $RPC_URL not reachable from here: note your node's best block before upgrading, for 'post --min-block'"
	fi
}

# ---------- post-flight ----------

finalized_number() {
	local h
	h=$(rpc chain_getFinalizedHead '[]' | json_str result)
	hex_to_dec "$(rpc chain_getHeader "[\"$h\"]" | json_str number)"
}

version_matches() {
	# exact VERSION, or VERSION-<commit> where <commit> is a bare hex hash or "unknown"
	local ver="$1" want="$2" rest
	[ "$ver" = "$want" ] && return 0
	case "$ver" in "$want"-*) ;; *) return 1 ;; esac
	rest="${ver#"$want"-}"
	printf '%s' "$rest" | grep -Eq '^([0-9a-f]+|unknown)$'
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
	if [ -z "$MIN_BLOCK" ] && [ -z "$REFERENCE_RPC" ]; then
		fail "pass --min-block (the best block pre printed) or --reference-rpc: without one, a node resyncing from block #0 looks healthy"
		return
	fi

	local ver
	ver=$(rpc system_version '[]' | json_str result)
	if [ -z "$ver" ]; then
		fail "no answer from $RPC_URL"
		return
	fi
	if version_matches "$ver" "$EXPECT_VERSION"; then ok "system_version $ver"
	else fail "system_version $ver is not release $EXPECT_VERSION"; fi

	local roles
	roles=$(rpc system_nodeRoles '[]')
	if printf '%s' "$roles" | grep -q "\"$AUTHORITY_ROLE\""; then
		info "node role: validator"
		[ -z "$SESSION_KEYS" ] && fail "this node is a validator: pass --session-keys so the keystore is checked"
	fi

	local peers
	peers=$(rpc system_health '[]' | json_raw peers)
	if [ "${peers:-0}" -gt 0 ]; then ok "peers: $peers"; else fail "peers: ${peers:-unknown}"; fi

	local b0 f0 b1 f1
	b0=$(best_number_at "$RPC_URL"); f0=$(finalized_number)
	info "best #$b0, finalized #$f0; watching for ${WAIT_SECS}s"
	sleep "$WAIT_SECS"
	b1=$(best_number_at "$RPC_URL"); f1=$(finalized_number)
	if [ "${b1:-0}" -gt "${b0:-0}" ]; then ok "best block advanced #$b0 -> #$b1"
	else fail "best block did not advance (#$b0 -> #$b1)"; fi
	if [ "${f1:-0}" -gt "${f0:-0}" ]; then ok "finalized block advanced #$f0 -> #$f1"
	else fail "finalized block did not advance (#$f0 -> #$f1)"; fi
	info "best - finalized gap: $(( ${b1:-0} - ${f1:-0} )) blocks"

	if [ "$(rpc system_health '[]' | json_raw isSyncing)" = "true" ]; then
		fail "node is still syncing (best #$b1): if it restarted from block #0 its database is new; otherwise run again once it has caught up"
	fi

	if [ -n "$MIN_BLOCK" ]; then
		if [ "${b1:-0}" -ge "$MIN_BLOCK" ]; then ok "best #$b1 is past the pre-upgrade best #$MIN_BLOCK"
		else fail "best #$b1 is below the pre-upgrade best #$MIN_BLOCK: the node is on a new database"; fi
	fi

	local spec
	spec=$(rpc state_getRuntimeVersion '[]' | json_raw specVersion)
	if [ -n "$REFERENCE_RPC" ]; then
		local rbest rspec
		rbest=$(best_number_at "$REFERENCE_RPC")
		rspec=$(rpc_at "$REFERENCE_RPC" state_getRuntimeVersion '[]' | json_raw specVersion)
		if [ -z "$rbest" ]; then
			fail "no answer from reference $REFERENCE_RPC"
		else
			if [ $(( rbest - ${b1:-0} )) -le "$MAX_LAG_BLOCKS" ]; then
				ok "within $MAX_LAG_BLOCKS blocks of the reference (#$b1 vs #$rbest)"
			else
				fail "$(( rbest - ${b1:-0} )) blocks behind the reference (#$b1 vs #$rbest)"
			fi
			if [ "$spec" = "$rspec" ]; then ok "runtime specVersion $spec matches the reference"
			else fail "runtime specVersion ${spec:-unknown} differs from the reference's ${rspec:-unknown}"; fi
		fi
	else
		info "runtime specVersion: ${spec:-unknown}"
	fi

	if [ -n "$SESSION_KEYS" ]; then
		local resp has
		resp=$(rpc author_hasSessionKeys "[\"$SESSION_KEYS\"]")
		has=$(printf '%s' "$resp" | json_raw result)
		case "$has" in
			true) ok "keystore holds all session keys" ;;
			false) fail "keystore does NOT hold all session keys for $SESSION_KEYS" ;;
			*) fail "author_hasSessionKeys not answered (unsafe RPC not allowed on --rpc?): $(printf '%s' "$resp" | json_str message)" ;;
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
CONTAINER="" UNIT="" ARGS="" BASE_PATH="" IMAGE="" BINARY="" BINARY_SHA256=""
RPC_URL="$DEFAULT_RPC" WAIT_SECS="$DEFAULT_WAIT_SECS" MIN_FREE_GIB="$DEFAULT_MIN_FREE_GIB"
EXPECT_VERSION="" SESSION_KEYS="" MIN_BLOCK="" REFERENCE_RPC="" MAX_LAG_BLOCKS="$DEFAULT_MAX_LAG_BLOCKS"

while [ $# -gt 0 ]; do
	case "$1" in
		--docker) CONTAINER="$2"; shift 2 ;;
		--systemd) UNIT="$2"; shift 2 ;;
		--args) ARGS="$2"; shift 2 ;;
		--base-path) BASE_PATH="$2"; shift 2 ;;
		--image) IMAGE="$2"; shift 2 ;;
		--binary) BINARY="$2"; shift 2 ;;
		--binary-sha256) BINARY_SHA256="$2"; shift 2 ;;
		--min-free-gib) MIN_FREE_GIB="$2"; shift 2 ;;
		--rpc) RPC_URL="$2"; shift 2 ;;
		--wait) WAIT_SECS="$2"; shift 2 ;;
		--expect-version) EXPECT_VERSION="$2"; shift 2 ;;
		--session-keys) SESSION_KEYS="$2"; shift 2 ;;
		--min-block) MIN_BLOCK="$2"; shift 2 ;;
		--reference-rpc) REFERENCE_RPC="$2"; shift 2 ;;
		--max-lag) MAX_LAG_BLOCKS="$2"; shift 2 ;;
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
