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
readonly DEFAULT_NODE_RPC_PORT=9944
readonly DEFAULT_WAIT_SECS=60
readonly DEFAULT_MIN_FREE_GIB=10
readonly DEFAULT_MAX_LAG_BLOCKS=20
readonly RPC_TIMEOUT_SECS=10
readonly KIB_PER_GIB=1048576
readonly AUTHORED_LOG_PATTERN="Pre-sealed block for proposal"
readonly ANON_VOLUME_NAME_LEN=64
readonly COMPOSE_PROJECT_LABEL="com.docker.compose.project"
readonly COMPOSE_CONFIG_LABEL="com.docker.compose.project.config_files"
readonly COMPOSE_SERVICE_LABEL="com.docker.compose.service"
readonly COMPOSE_WORKDIR_LABEL="com.docker.compose.project.working_dir"
readonly SPEC_DIR_IN_CONTAINER="/cereio/spec-data"
readonly DEFAULT_ENV_FILE=".env"
# compose variables that may be empty
readonly OPTIONAL_COMPOSE_VARS="CUSTOM_PARAMETERS"
readonly ELF_MAGIC="ELF"
readonly AUTHORITY_ROLE="Authority"
readonly SESSION_KEY_HEX_LEN=64
# the one telemetry argument a recreate may add (ruling K5a), with a node name when the node has none
readonly TELEMETRY_ARG="--telemetry-url 'wss://telemetry.polkadot.io/submit/ 0'"
# the validator minimum the guides state: 16 GB of RAM and 4 CPU cores. MemTotal shows a little less than
# the installed RAM (the kernel keeps some), so the RAM line allows for that.
readonly MIN_VALIDATOR_RAM_BYTES=15000000000
readonly MIN_VALIDATOR_CORES=4
readonly MEMINFO=/proc/meminfo
readonly BYTES_PER_KB=1024
# SessionKeys field order and key types of the Mainnet runtime (grandpa, babe, im_online,
# authority_discovery); a 5th key (ddc_verification, "cer!") follows on the staging runtime
readonly SESSION_KEY_TYPES="gran babe imon audi cer!"
readonly SESSION_KEY_TYPES_HEX="6772616e 62616265 696d6f6e 61756469 63657221"
readonly SESSION_KEY_COUNT_CURRENT=4
readonly SESSION_KEY_COUNT_WITH_DDC=5
readonly DEFAULT_WORKDIR="/"
readonly INFORMANT_PATTERN="\\([0-9]+ peers\\), best: #[0-9]+"
readonly IDLE_LOG_STATUS="Idle ("
readonly VERSION_LOG_PREFIX="version"
readonly ROLE_LOG_PREFIX="Role:"
readonly AUTHORITY_LOG_ROLE="AUTHORITY"
readonly IDENTITY_LOG_PATTERN="Local node identity is: "
readonly PEER_ID_PATTERN="12D3[1-9A-HJ-NP-Za-km-z]+"
readonly RELEASE_IMAGE_REPO="cerebellumnetwork/pos-node"
readonly NODE_EXECUTABLE_PATTERN="(^|/)cere( |\$)"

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
  --min-free-gib N         minimum free disk at the base path (default 10)
  --rpc URL                node RPC, for the current version and best block (default http://127.0.0.1:9944).
                           Used only if its peer id is the node's (from --docker/--systemd logs)
  --compose-dir DIR        Docker Compose: the directory you run compose in. Checks, from the env file
                           only, that recreating the service would mount the same /data and spec
                           directories as the running container and set every variable it uses
  --env-file FILE          the env file compose uses (relative to --compose-dir; default .env)
  --node-may-be-down       if the container is stopped or restarting, its best block is a WARN, not a FAIL
                           (the helper's rollback, for a node that crashed after an upgrade)
  --require-command-compare  FAIL, not WARN, when the compose command cannot be compared with the running one

post options:
  --expect-version VERSION release version. With a commit suffix (8.8.0-a99e253e199) system_version
                           must equal it exactly; without one, VERSION or VERSION-<commit> is accepted
  --min-block N            best block the node had before the upgrade (printed by pre)
  --peer-id ID             peer id the node had before the upgrade (printed by pre)
  --reference-rpc URL      a Mainnet RPC you trust (HTTP JSON-RPC), to compare head and runtime
  --max-lag N              allowed blocks behind --reference-rpc (default 20)
  --rpc URL                node RPC (default http://127.0.0.1:9944)
  --wait SECS              how long to watch block progress (default 60)
  --session-keys HEX       hex submitted with session.setKeys; required when the node is a validator.
                           Checked over RPC if allowed, otherwise against the keystore files
                           (a weaker check: the files exist under the right key types)
  --role validator|full    the node's role, when neither RPC, its logs nor its flags show it
  --image REF              Docker: the release image by digest; the container must run it
  --args "FLAGS"           the node's real command line, when the unit hides it
  --docker NAME | --systemd UNIT | --base-path PATH
                           where the keystore is; --docker/--systemd also count blocks authored
                           since the node (re)started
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

best_number_at() { hex_to_dec "$(rpc_at "$1" chain_getHeader '[]' | json_str number)"; }

systemd_default_base() {
	# default base path of the unit's user for an executable named $1
	local user home
	user=$(systemctl show -p User --value "$UNIT" 2>/dev/null)
	[ -z "$user" ] && user=root
	home=$(getent passwd "$user" 2>/dev/null | cut -d: -f6)
	[ -n "$home" ] && printf '%s/%s/%s' "$home" "$DEFAULT_BASE_PARENT" "$1"
}

load_args() {
	# the node's command line, from --args, the container or the unit; used by post
	[ -n "$ARGS" ] && return 0
	if [ -n "$CONTAINER" ]; then
		ARGS=$(docker inspect --format '{{.Path}} {{join .Args " "}}' "$CONTAINER" 2>/dev/null)
	elif [ -n "$UNIT" ]; then
		ARGS=$(systemctl show -p ExecStart --value "$UNIT" 2>/dev/null | sed -n 's/.*argv\[\]=\([^;]*\);.*/\1/p')
	fi
}

args_visible() {
	# whether ARGS really are the node's flags (not a wrapper script or unexpanded variables)
	[ -n "$ARGS_GIVEN" ] && return 0
	[ -n "$ARGS" ] || return 1
	printf '%s' "$ARGS" | grep -q '\$' && return 1
	local bin
	bin=$(printf '%s\n' "$ARGS" | awk '{print $1}')
	if [ -n "$UNIT" ] && [ -r "$bin" ] && [ "$(head -c 4 "$bin" | tail -c 3)" != "$ELF_MAGIC" ]; then
		return 1
	fi
	return 0
}

node_path_on_host() {
	# host path of a path the node sees; relative paths resolve against the node's working
	# directory. Returns 1 for a container path that is not on a mounted volume.
	local p="$1" wd=""
	case "$p" in
		/*) ;;
		*)
			if [ -n "$CONTAINER" ]; then wd=$(docker inspect --format '{{.Config.WorkingDir}}' "$CONTAINER" 2>/dev/null)
			elif [ -n "$UNIT" ]; then wd=$(systemctl show -p WorkingDirectory --value "$UNIT" 2>/dev/null)
			fi
			[ -z "$wd" ] && wd="$DEFAULT_WORKDIR"
			p="${wd%/}/$p" ;;
	esac
	if [ -n "$CONTAINER" ]; then docker_host_path_for "$p"; else printf '%s\n' "$p"; fi
}

keystore_on_host() {
	# the keystore directory: --keystore-path if the node passes it, else <base>/chains/<id>/keystore
	local kp
	kp=$(flag_value --keystore-path "$ARGS")
	if [ -n "$kp" ]; then node_path_on_host "$kp"
	else printf '%s\n' "$BASE_PATH/chains/$CHAIN_ID/keystore"; fi
}

resolve_base_path() {
	# fill BASE_PATH from --docker / --systemd when it was not given; used by post
	load_args
	[ -n "$BASE_PATH" ] && return 0
	if [ -n "$CONTAINER" ]; then
		local inner
		inner=$(base_path_flag "$ARGS")
		BASE_PATH=$(docker_host_path_for "${inner:-$DOCKER_DATA_DIR}") ||
			BASE_PATH=$(docker_host_path_for "$DOCKER_HOME_DATA_DIR" 2>/dev/null) || true
	elif [ -n "$UNIT" ]; then
		BASE_PATH=$(base_path_flag "$ARGS")
		[ -z "$BASE_PATH" ] && BASE_PATH=$(systemd_default_base "$(basename "$(printf '%s\n' "$ARGS" | awk '{print $1}')")")
	fi
	[ -n "$BASE_PATH" ]
}

keystore_holds_session_keys() {
	# keystore files are named hex(key type) + hex(public key); session keys are the 32-byte
	# public keys concatenated in SessionKeys field order. Checks that the file for each key
	# exists under its own key type and is not empty. Prints the missing ones; returns 1 if
	# any is missing, 2 if the hex is not 4 or 5 keys.
	local keystore="$1" hex missing="" chunk n i=1 type type_hex
	hex=$(printf '%s' "$2" | sed 's/^0x//' | tr 'A-F' 'a-f')
	n=$(( ${#hex} / SESSION_KEY_HEX_LEN ))
	if [ $(( ${#hex} % SESSION_KEY_HEX_LEN )) -ne 0 ] ||
		{ [ "$n" -ne "$SESSION_KEY_COUNT_CURRENT" ] && [ "$n" -ne "$SESSION_KEY_COUNT_WITH_DDC" ]; }; then
		printf 'unparseable'
		return 2
	fi
	while [ "$i" -le "$n" ]; do
		chunk="${hex:$(( (i - 1) * SESSION_KEY_HEX_LEN )):$SESSION_KEY_HEX_LEN}"
		type=$(printf '%s' "$SESSION_KEY_TYPES" | awk -v i="$i" '{print $i}')
		type_hex=$(printf '%s' "$SESSION_KEY_TYPES_HEX" | awk -v i="$i" '{print $i}')
		[ -s "$keystore/$type_hex$chunk" ] || missing="$missing $type:0x$chunk"
		i=$((i + 1))
	done
	printf '%s' "$missing"
	[ -z "$missing" ]
}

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
	local exec bin cur_name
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
		[ -z "$BASE_PATH" ] && BASE_PATH=$(systemd_default_base "$cur_name")
		info "base path: ${BASE_PATH:-<unknown>}"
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
		if [ -z "$flag" ] && [ -n "$COMPOSE_DIR" ]; then
			info "the running command has no --database: the compose check below says whether a recreate adds '--database $detected'"
			NEED_DATABASE="$detected"
		elif [ -z "$flag" ]; then
			fail "no --database flag today: add '--database $detected' to the new command (inside the quotes if the command is 'bash -c \"...\"', or in CUSTOM_PARAMETERS if the command ends with \${CUSTOM_PARAMETERS})"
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

	local keystore kp nkeys
	kp=$(flag_value --keystore-path "$ARGS")
	if ! keystore=$(keystore_on_host); then
		keystore=""
		if has_flag --validator "$ARGS"; then
			fail "--keystore-path $kp is not on a mounted volume: a new container will not have your session keys"
		else
			warn "--keystore-path $kp is not on a mounted volume"
		fi
	elif [ -n "$kp" ]; then
		info "keystore from --keystore-path $kp: $keystore"
	fi
	if [ -n "$keystore" ]; then
		nkeys=$(ls -A "$keystore" 2>/dev/null | wc -l | tr -d ' ')
		if [ "${nkeys:-0}" -gt 0 ]; then
			ok "keystore $keystore holds $nkeys key file(s): keep it"
		elif has_flag --validator "$ARGS"; then
			fail "validator with an empty or unreadable keystore at $keystore (try with sudo if it is not readable)"
		else
			info "keystore $keystore is empty (fine for a non-validator)"
		fi
	fi

	local key_file host_key_file
	key_file=$(flag_value --node-key-file "$ARGS")
	if has_flag --node-key "$ARGS"; then
		ok "node key given on the command line: keep that flag"
	elif [ -n "$key_file" ]; then
		host_key_file=$(node_path_on_host "$key_file") || host_key_file=""
		if [ -z "$host_key_file" ]; then
			if has_flag --validator "$ARGS"; then
				fail "--node-key-file $key_file is not on a mounted volume: a new container will not have it and the new client refuses to start a validator without it (NetworkKeyNotFound)"
			else
				warn "--node-key-file $key_file is not on a mounted volume: a new container gets a new peer id"
			fi
		elif [ -f "$host_key_file" ]; then
			ok "node key file $host_key_file: keep it and the --node-key-file flag"
		elif has_flag --validator "$ARGS"; then
			fail "--node-key-file points at $host_key_file, which does not exist (or is not readable: try with sudo): the new client refuses to start a validator without it (NetworkKeyNotFound)"
		else
			info "--node-key-file $host_key_file does not exist: the node will generate it and get a new peer id"
		fi
	elif [ -f "$chain/network/secret_ed25519" ]; then
		ok "node key $chain/network/secret_ed25519: keep it"
	elif has_flag --validator "$ARGS"; then
		fail "no node key at $chain/network/secret_ed25519: the new client refuses to start a validator without one (NetworkKeyNotFound)"
	else
		info "no node key found: the node will generate one and get a new peer id"
	fi

	check_host_size

	local avail_kib avail_gib mount_point what
	avail_kib=$(df -Pk "$BASE_PATH" 2>/dev/null | awk 'NR == 2 {print $4}')
	mount_point=$(df -Pk "$BASE_PATH" 2>/dev/null | awk 'NR == 2 {print $6}')
	if [ -n "$avail_kib" ]; then
		avail_gib=$((avail_kib / KIB_PER_GIB))
		what="free disk at base path $BASE_PATH (df 'Avail' of the filesystem mounted at ${mount_point:-?}, in GiB as df -h shows it)"
		if [ "$avail_gib" -ge "$MIN_FREE_GIB" ]; then
			ok "$what: ${avail_gib} GiB"
		else
			fail "$what: ${avail_gib} GiB (< ${MIN_FREE_GIB} GiB)"
		fi
	else
		warn "could not read free disk at $BASE_PATH"
	fi
}

env_file_value() {
	# KEY FILE -> value from the env file, outer quotes removed; returns 1 if the key is absent
	grep -q "^$1=" "$2" || return 1
	sed -n "s/^$1=//p" "$2" | tail -1 | sed -e 's/^"\(.*\)"$/\1/' -e "s/^'\\(.*\\)'\$/\\1/"
}

compose_service_block() {
	# FILE SERVICE -> the lines of that service in a compose file
	awk -v svc="$2" '
		$0 ~ "^  " svc ":[[:space:]]*$" { inb = 1; next }
		inb && /^  [^ #]/ { exit }
		inb { print }' "$1"
}

resolve_volume_source() {
	# SOURCE ENVFILE DIR -> host path compose would mount, with ${VAR} taken from the env file only
	local src="$1" var rest
	case "$src" in
		'${'*'}'*)
			var="${src#\$\{}"; rest="${var#*\}}"; var="${var%%\}*}"
			src="$(env_file_value "$var" "$2" || true)$rest" ;;
	esac
	case "$src" in
		"") ;;
		"~"/*) src="$HOME/${src#\~/}" ;;
		/*) ;;
		*) src="$3/${src#./}" ;;
	esac
	printf '%s' "$src"
}

compose_files() {
	# the compose files the container was created from, in order (later ones override), absolute
	local files wd f
	files=$(docker inspect --format "{{index .Config.Labels \"$COMPOSE_CONFIG_LABEL\"}}" "$CONTAINER" 2>/dev/null)
	wd=$(docker inspect --format "{{index .Config.Labels \"$COMPOSE_WORKDIR_LABEL\"}}" "$CONTAINER" 2>/dev/null)
	printf '%s\n' "$files" | tr ',' '\n' | while IFS= read -r f; do
		[ -z "$f" ] && continue
		case "$f" in /*) printf '%s\n' "$f" ;; *) printf '%s\n' "$wd/$f" ;; esac
	done
}

database_passed() {
	# DB ENVFILE TEXT ITEMS -> 0 if the rendered command passes --database DB. With ITEMS (a list command, one argument
	# per \037-separated item) the flag and its value must be their own items: compose does not split a list item
	if [ -n "$4" ]; then
		expand_vars "$4" "$2" | tr '\037' '\n' | awk -v db="$1" '
			prev == "--database" && $0 == db { found = 1 }
			$0 == "--database=" db { found = 1 }
			{ prev = $0 } END { exit !found }'
	else
		printf '%s' "$(expand_vars "$3" "$2")" | grep -Eq -- "--database[= ]$1([ \"]|\$)"
	fi
}

compose_command() {
	# FILE SERVICE -> "FORM<TAB>TEXT" for the service's command: FORM is line, block or list. A block (|, |-, >, >-) is
	# joined with spaces (compose splits it into words); a list (flow [..] or "- item" lines) keeps one argument per
	# item, separated by \037, quotes removed. Prints nothing when the service has no command.
	compose_service_block "$1" "$2" | awk '
		function unq(x) { sub(/^[ \t]+/, "", x); sub(/[ \t]+$/, "", x); gsub(/^["\047]|["\047]$/, "", x); return x }
		!found && match($0, /^[ \t]*command:/) {
			found = 1; ind = RLENGTH - length("command:"); val = substr($0, RLENGTH + 1); sub(/^[ \t]+/, "", val)
			if (val ~ /^\[/) { form = "list"; flow = val; if (val ~ /\]/) done = 1; next }
			if (val ~ /^[|>]/) { form = "block"; next }
			if (val == "") { form = "pending"; next }
			form = "line"; text = val; done = 1; next
		}
		found && !done {
			if (form == "list" && flow != "") { flow = flow " " $0; if ($0 ~ /\]/) done = 1; next }
			match($0, /^[ \t]*/); if (RLENGTH <= ind || $0 ~ /^[ \t]*$/) { done = 1; next }
			line = $0; sub(/^[ \t]+/, "", line)
			if (form == "pending") form = (line ~ /^- / || line == "-") ? "list" : "block"
			if (form == "list") { sub(/^-[ \t]*/, "", line); text = text (text == "" ? "" : "\037") unq(line) }
			else text = text (text == "" ? "" : " ") line
		}
		END {
			if (!found) exit
			if (flow != "") {
				sub(/^\[/, "", flow); sub(/\][ \t]*$/, "", flow); n = split(flow, it, ",")
				for (i = 1; i <= n; i++) { v = unq(it[i]); if (v != "") text = text (text == "" ? "" : "\037") v }
			}
			printf "%s\t%s\n", form, text
		}'
}

expand_vars() {
	# TEXT ENVFILE -> TEXT with every ${VAR} replaced by its value in the env file
	local text="$1" v val
	for v in $(printf '%s' "$text" | grep -o '\${[A-Za-z_][A-Za-z0-9_]*}' | tr -d '${}' | sort -u); do
		val=$(env_file_value "$v" "$2" 2>/dev/null || true)
		text=${text//"\${$v}"/"$val"}
	done
	printf '%s' "$text"
}

command_words() {
	# a command string -> one word per line, --database and its value removed (the one allowed change)
	printf '%s\n' "$1" | tr -s ' \t' '\n\n' | awk '
		skip { skip = 0; next }
		$0 == "--database" || $0 == "--db" { skip = 1; next }
		/^--(database|db)=/ { next }
		NF { print }'
}

secret_words() {
	# the values of --node-key/--password in word lists (one word per line), one per line
	printf '%s\n' "$@" | awk '
		take { print; take = 0; next }
		$0 == "--node-key" || $0 == "--password" { take = 1; next }
		/^--(node-key|password)=/ { sub(/^[^=]*=/, ""); print }'
}

mask_words() {
	# one word per line in, with every value listed in $SECRETS (one per line) replaced by <redacted>
	SECRETS="$1" awk '
		BEGIN { n = split(ENVIRON["SECRETS"], s, "\n"); for (i = 1; i <= n; i++) if (s[i] != "") m[s[i]] = 1 }
		{ w = $0; v = w; sub(/^--(node-key|password)=/, "", v)
		  if (w in m) print "<redacted>"
		  else if (v != w && (v in m)) print substr(w, 1, length(w) - length(v)) "<redacted>"
		  else print w }'
}

drop_removed_no_telemetry() {
	# the running command without --no-telemetry when the rendered one has none: a recreate may turn telemetry on
	if printf '%s' "$2" | tr ' ' '\n' | grep -qx -- "--no-telemetry"; then printf '%s' "$1"
	else printf '%s' "$1" | sed -E 's/(^| )--no-telemetry( |$)/\1\2/g'; fi
}

command_drift() {
	# two word lists (running, rendered) -> what differs, with secret values masked. Sorting separates
	# a secret from its flag, so the values themselves are masked, not the word after a flag
	local secrets only_new only_old
	secrets=$(secret_words "$1" "$2")
	only_new=$(comm -13 <(printf '%s\n' "$1" | sort) <(printf '%s\n' "$2" | sort) | mask_words "$secrets" | tr '\n' ' ')
	only_old=$(comm -23 <(printf '%s\n' "$1" | sort) <(printf '%s\n' "$2" | sort) | mask_words "$secrets" | tr '\n' ' ')
	if [ -z "$only_new$only_old" ]; then
		printf 'The same words in a different order'
	else
		printf 'Only in the new command: %s; only in the running one: %s' "${only_new:-none}" "${only_old:-none}"
	fi
}

not_compared() {
	# with --require-command-compare a command that could not be compared stops the upgrade
	if [ -n "$REQUIRE_COMMAND_COMPARE" ]; then fail "$1: compare it by hand (see the full guide)"; else warn "$1"; fi
}

pre_compose() {
	# a recreate must mount the same data and spec directories, set every variable the service uses
	# and render the same command as the running container (apart from --database)
	[ -z "$COMPOSE_DIR" ] && return 0
	[ -n "$CONTAINER" ] || { fail "--compose-dir needs --docker"; return; }
	local service env files="" f
	service=$(docker inspect --format "{{index .Config.Labels \"$COMPOSE_SERVICE_LABEL\"}}" "$CONTAINER" 2>/dev/null)
	while IFS= read -r f; do
		[ -n "$f" ] || continue
		if [ ! -f "$f" ]; then fail "compose file $f, which $CONTAINER was created from, is not on this host"; return; fi
		files="$files$f"$'\n'
	done <<EOF
$(compose_files)
EOF
	if [ -z "$service" ] || [ -z "$files" ]; then
		fail "$CONTAINER was not started by Docker Compose from a file on this host (labels: service '${service:-none}')"
		return
	fi
	env="${ENV_FILE_ARG:-$DEFAULT_ENV_FILE}"
	case "$env" in /*) ;; *) env="${COMPOSE_DIR%/}/$env" ;; esac
	[ -f "$env" ] || { fail "env file $env not found"; return; }
	info "compose files (later ones override): $(printf '%s' "$files" | tr '\n' ' ')service $service, env file $env"

	# every block of the service, one per file, in order
	local blocks="" block
	while IFS= read -r f; do
		[ -n "$f" ] || continue
		block=$(compose_service_block "$f" "$service")
		blocks="$blocks$block"$'\n'
	done <<EOF
$files
EOF
	[ -n "$(printf '%s' "$blocks" | tr -d '[:space:]')" ] || { fail "service $service not found in its compose files"; return; }

	local var val missing="" optional
	for var in $(printf '%s\n' "$blocks" | grep -o '\${[A-Za-z_][A-Za-z0-9_]*}' | tr -d '${}' | sort -u); do
		optional=""
		printf ' %s ' "$OPTIONAL_COMPOSE_VARS" | grep -q " $var " && optional=1
		if ! val=$(env_file_value "$var" "$env"); then
			# an optional variable may be absent: compose renders it empty (our validators' .env has no CUSTOM_PARAMETERS)
			if [ -n "$optional" ]; then info "$env has no $var line: a recreate passes it empty (unless the shell that runs compose sets $var)"
			else missing="$missing $var(not in the file)"; fi
		elif [ -z "$val" ] && [ -z "$optional" ]; then missing="$missing $var(empty)"; fi
	done
	if [ -n "$missing" ]; then
		fail "$env does not set:$missing. A recreate would leave them empty, or take them from your shell, which sudo clears. Set them in $env before recreating"
	else
		ok "every variable service $service uses is set in $env"
	fi

	# the command a recreate renders (the last file that sets one) against the running one
	local cmd rendered running_path running_inner cmd_form="" cc form text multi="" items=""
	cmd=""
	# the last compose file that sets a command wins
	while IFS= read -r f; do
		[ -n "$f" ] || continue
		cc=$(compose_command "$f" "$service")
		[ -n "$cc" ] || continue
		form=${cc%%$'\t'*}; text=${cc#*$'\t'}
		case "$form" in
			line) cmd="$text" cmd_form="" multi="" items="" ;;
			block|list)
				# a block or list that is itself bash -c "..." is compared like the one-line form
				items=""
				[ "$form" = list ] && items="$text"
				text=$(printf '%s' "$text" | tr '\037' ' ')
				case "$text" in
					'bash -c '*) cmd="$text" cmd_form="" multi="" items="" ;;
					*) cmd="" cmd_form="a YAML $form" multi=$(printf '%s' "$text" | tr -d "\"'") ;;
				esac ;;
		esac
	done <<EOF
$files
EOF
	running_path=$(docker inspect --format '{{.Path}}' "$CONTAINER" 2>/dev/null)
	if [ -n "$multi" ]; then
		# block or list form: compose passes each word as its own argument, so compare with the running Path + Args
		# (or Args alone, when the image's entrypoint supplies the Path)
		local want_cmd have_full have_args tele
		multi=$(expand_vars "$multi" "$env")
		tele=$(printf '%s' "$TELEMETRY_ARG" | tr -d "\"'")
		have_args=$(docker inspect --format '{{join .Args " "}}' "$CONTAINER" 2>/dev/null)
		have_full="$running_path $have_args"
		want_cmd=${multi//" $tele"/}
		have_full=${have_full//" $tele"/}; have_args=${have_args//" $tele"/}
		have_full=$(drop_removed_no_telemetry "$have_full" "$want_cmd"); have_args=$(drop_removed_no_telemetry "$have_args" "$want_cmd")
		if [ -z "$(flag_value --name "$have_full")" ]; then
			want_cmd=$(printf '%s\n' "$want_cmd" | sed -E 's/ --name[ =][^ ]+//')
		fi
		if [ "$(command_words "$want_cmd")" = "$(command_words "$have_full")" ] || [ "$(command_words "$want_cmd")" = "$(command_words "$have_args")" ]; then
			ok "a recreate renders the same command as the running node ($cmd_form, apart from --database, telemetry and a node name)"
		else
			fail "a recreate would change the node's command beyond --database: STOP. $(command_drift "$(command_words "$have_full")" "$(command_words "$want_cmd")")"
		fi
	fi
	if [ -n "$cmd" ] && [ "$running_path" = "bash" ] && [ "$(docker inspect --format '{{index .Args 0}}' "$CONTAINER" 2>/dev/null)" = "-c" ]; then
		case "$cmd" in
			'bash -c "'*'"') rendered=${cmd#bash -c \"}; rendered=${rendered%\"} ;;
			*) rendered="" ;;
		esac
		running_inner=$(docker inspect --format '{{index .Args 1}}' "$CONTAINER" 2>/dev/null)
		if [ -z "$rendered" ]; then
			not_compared "the compose command of $service is not of the form bash -c \"...\": not compared with the running command"
		else
			rendered=$(expand_vars "$rendered" "$env")
			local want_words have_words want_cmd have_cmd
			# allowed additions: --database (command_words), the telemetry argument, and --name when the node has none;
			# allowed removal: --no-telemetry
			want_cmd=${rendered//" $TELEMETRY_ARG"/}
			have_cmd=${running_inner//" $TELEMETRY_ARG"/}
			have_cmd=$(drop_removed_no_telemetry "$have_cmd" "$want_cmd")
			if [ -z "$(flag_value --name "$have_cmd")" ]; then
				want_cmd=$(printf '%s\n' "$want_cmd" | sed -E 's/ --name[ =][^ ]+//')
			fi
			want_words=$(command_words "$want_cmd")
			have_words=$(command_words "$have_cmd")
			if [ "$want_words" = "$have_words" ]; then
				ok "a recreate renders the same command as the running node (apart from --database, telemetry and a node name)"
				if printf '%s' "$rendered" | tr ' ' '\n' | grep -qx -- "--no-telemetry"; then
					info "the command has --no-telemetry: the node does not report to telemetry, whatever --telemetry-url says"
				else
					case "$rendered" in *"$TELEMETRY_ARG"*) ok "a recreate sends telemetry to telemetry.polkadot.io" ;; esac
				fi
			else
				fail "a recreate would change the node's command beyond --database: STOP. $(command_drift "$have_words" "$want_words")"
			fi
		fi
	elif [ -n "$cmd" ]; then
		not_compared "the running command is not bash -c \"...\": the rendered command was not compared"
	fi

	if [ -n "$NEED_DATABASE" ]; then
		if database_passed "$NEED_DATABASE" "$env" "${cmd:-$multi}" "$items"; then
			ok "a recreate passes --database $NEED_DATABASE"
		else
			fail "a recreate would still start without '--database $NEED_DATABASE': add it to CUSTOM_PARAMETERS in $env (or inside the quoted command)"
		fi
	fi

	# mounts: for each target, the last file that mounts something there wins
	local target line want running src_file dir
	for target in "$DOCKER_DATA_DIR" "$SPEC_DIR_IN_CONTAINER"; do
		running=$(docker inspect --format "{{range .Mounts}}{{if eq .Destination \"$target\"}}{{.Source}}{{end}}{{end}}" "$CONTAINER" 2>/dev/null)
		line="" src_file=""
		while IFS= read -r f; do
			[ -n "$f" ] || continue
			val=$(compose_service_block "$f" "$service" | sed -n "s|^[[:space:]]*-[[:space:]]*['\"]*\([^'\"]*\):$target\(:[a-z]*\)\{0,1\}['\"]*[[:space:]]*\$|\1|p" | tail -1)
			[ -n "$val" ] && { line="$val"; src_file="$f"; }
		done <<EOF
$files
EOF
		if [ -z "$line" ]; then
			[ -n "$running" ] && fail "no compose file of $service mounts anything at $target, but the running node mounts $running there: a recreate would start without it. STOP"
			continue
		fi
		dir=$(dirname "$src_file")
		want=$(resolve_volume_source "$line" "$env" "$dir")
		if [ -z "$want" ] || [ "${want%%:*}" = "" ]; then
			fail "a recreate would mount no directory at $target ('$line' is empty from $env): STOP, set it to $running"
		elif [ "$want" != "$running" ]; then
			fail "a recreate would mount $want at $target, but the running node uses $running: STOP, do not recreate"
		elif [ "$target" = "$DOCKER_DATA_DIR" ] && [ ! -d "$want/chains/$CHAIN_ID" ]; then
			fail "$want has no chains/$CHAIN_ID: a recreate would start on an empty data directory"
		else
			ok "a recreate mounts the same $target: $want"
			case "$line" in
				"~"/*) warn "$target comes from '$line', which is $want only for user $(id -un) (HOME=$HOME). Run docker compose as this same user, not with sudo or as another account: otherwise ~ is another directory" ;;
			esac
		fi
	done
}

container_down() {
	# stopped, or crash-looping (Docker reports Running=true between restarts, with Restarting=true)
	local state
	state=$(docker inspect --format '{{.State.Running}} {{.State.Restarting}}' "$CONTAINER" 2>/dev/null)
	[ "$state" != "true false" ]
}

check_host_size() {
	# validators: RAM and cores against the guides' minimum (Linux hosts; elsewhere not read)
	has_flag --validator "$ARGS" || return 0
	local mem_kb cores
	mem_kb=$(awk '/^MemTotal:/ {print $2}' "$MEMINFO" 2>/dev/null)
	cores=$(nproc 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null)
	if [ -z "$mem_kb" ]; then info "host RAM not read ($MEMINFO missing): for validators, 16 GB of RAM is the recommended minimum, with 4 cores"
	elif [ $((mem_kb * BYTES_PER_KB)) -lt "$MIN_VALIDATOR_RAM_BYTES" ]; then
		warn "this host has $((mem_kb / BYTES_PER_KB)) MiB of RAM, below the 16 GB recommended minimum for validators. The new client uses more memory than 5.x and grows after the start: the system can kill it for lack of memory (OOM), which stops your validator. You can go ahead, but add memory first if you can"
	else ok "host RAM $((mem_kb / BYTES_PER_KB)) MiB (16 GB recommended minimum for validators)"; fi
	if [ -z "$cores" ]; then :
	elif [ "$cores" -lt "$MIN_VALIDATOR_CORES" ]; then warn "this host has $cores CPU cores, below the $MIN_VALIDATOR_CORES validators need: the node can fall behind and miss its blocks. You can go ahead, but more cores are advised"
	else ok "host CPU cores: $cores"; fi
}

pre() {
	if [ -n "$CONTAINER" ]; then pre_docker
	elif [ -n "$UNIT" ]; then pre_systemd
	else
		usage
		exit 2
	fi
	pre_base_path
	pre_compose

	have_curl || info "curl not installed: reading the node's logs only"
	select_source
	local best="" ver=""
	case "$SOURCE" in
		rpc)
			ver=$(rpc system_version '[]' | json_str result)
			best=$(best_number_at "$RPC_URL")
			info "node at $RPC_URL reports version $ver, best block #$best" ;;
		logs)
			best=$(log_status_line | sed -n 's/.*best: #\([0-9]*\).*/\1/p')
			info "node RPC not used: best block #$best from the node's logs" ;;
		*)
			if [ -n "$NODE_MAY_BE_DOWN" ] && [ -n "$CONTAINER" ] && container_down; then
				warn "the node is not running (stopped or restarting): its best block was not read. The checks of the compose files, data and keys above do not need it"
			else
				fail "cannot read the node's best block: no RPC for this node and no status lines in its logs"
			fi ;;
	esac
	if [ -n "$NODE_PEER_ID" ]; then info "peer id: $NODE_PEER_ID"
	else info "peer id unknown: the node's startup 'Local node identity' line is no longer in its logs (log rotation). Post-flight then cannot compare it"; fi
	if [ -n "$best" ]; then
		info "WRITE THESE DOWN. After the upgrade run: upgrade-check.sh post --min-block $best${NODE_PEER_ID:+ --peer-id $NODE_PEER_ID} ..."
	fi
}

# ---------- post-flight ----------
# Data comes from the node's RPC when it answers, otherwise from the node's own logs
# (--docker / --systemd): a validator's RPC is often not reachable from the host, and the
# check must never require opening it.

node_logs() {
	# logs of the current run of the node, ANSI colours stripped
	if [ -n "$CONTAINER" ]; then
		local started
		started=$(docker inspect --format '{{.State.StartedAt}}' "$CONTAINER" 2>/dev/null) || return 1
		docker logs --since "$started" "$CONTAINER" 2>&1
	elif [ -n "$UNIT" ]; then
		local inv
		inv=$(systemctl show -p InvocationID --value "$UNIT" 2>/dev/null)
		[ -z "$inv" ] && return 1
		journalctl -q -o cat "_SYSTEMD_INVOCATION_ID=$inv" 2>/dev/null
	else
		return 1
	fi | sed 's/\x1b\[[0-9;]*m//g'
}

# last informant line: "<icon> <Status> (<n> peers), best: #<b> (...), finalized #<f> (...)"
log_status_line() { node_logs | grep -E "$INFORMANT_PATTERN" | tail -1; }

# the peer id the node printed at startup ("Local node identity is: 12D3...")
log_peer_id() { node_logs | grep "$IDENTITY_LOG_PATTERN" | grep -Eo "$PEER_ID_PATTERN" | tail -1; }

# yes if RPC_URL is this container's RPC as Docker publishes it on this host (localhost, its published port)
rpc_is_published_port() {
	[ -n "$CONTAINER" ] || return 1
	local inner url_port published
	inner=$(flag_value --rpc-port "$ARGS")
	url_port=$(printf '%s' "$RPC_URL" | sed -nE 's#^https?://(127\.0\.0\.1|localhost):([0-9]+)/?$#\2#p')
	[ -n "$url_port" ] || return 1
	published=$({ docker port "$CONTAINER" "${inner:-$DEFAULT_NODE_RPC_PORT}" 2>/dev/null || true; } | sed -nE 's/^(127\.0\.0\.1|0\.0\.0\.0):([0-9]+)$/\2/p')
	printf '%s\n' "$published" | grep -qx "$url_port"
}

select_source() {
	# SOURCE=rpc only when the RPC answers AND, with --docker/--systemd, it is that node (same peer
	# id as in the node's logs). Otherwise SOURCE=logs when the logs have status lines; else none.
	SOURCE=none
	NODE_PEER_ID=""
	local rpc_up="" rpc_id="" log_id=""
	[ -n "$(rpc system_version '[]' | json_str result)" ] && rpc_up=1
	if [ -n "$CONTAINER$UNIT" ]; then
		log_id=$(log_peer_id)
		if [ -n "$rpc_up" ]; then
			rpc_id=$(rpc system_localPeerId '[]' | json_str result)
			if [ -n "$log_id" ] && [ "$rpc_id" = "$log_id" ]; then
				SOURCE=rpc
			elif [ -z "$log_id" ] && [ -n "$rpc_id" ] && rpc_is_published_port; then
				# the startup line has rotated out, but Docker publishes this container's RPC port at RPC_URL
				SOURCE=rpc
				log_id="$rpc_id"
				info "the startup 'Local node identity' line is no longer in the logs: $RPC_URL is ${CONTAINER}'s published RPC port, so its peer id is read there"
			elif [ -n "$log_id" ]; then
				warn "the RPC at $RPC_URL is another node (peer id ${rpc_id:-unknown}), not ${CONTAINER:-$UNIT} ($log_id): reading ${CONTAINER:-$UNIT}'s logs instead. Pass --rpc with this node's own RPC to use it"
			else
				warn "cannot tie the RPC at $RPC_URL to ${CONTAINER:-$UNIT}: its startup 'Local node identity' line is not in the logs. Reading the logs instead"
			fi
		fi
		if [ "$SOURCE" != rpc ] && [ -n "$(log_status_line)" ]; then SOURCE=logs; fi
		# only the node's own identity line names its peer id; an RPC not tied to it may be another node
		NODE_PEER_ID="$log_id"
	elif [ -n "$rpc_up" ]; then
		SOURCE=rpc
		NODE_PEER_ID=$(rpc system_localPeerId '[]' | json_str result)
	fi
}

check_container_image() {
	# the container must run the release image given by digest
	local running wanted
	running=$(docker inspect --format '{{.Image}}' "$CONTAINER" 2>/dev/null)
	wanted=$(docker image inspect --format '{{.Id}}' "$IMAGE" 2>/dev/null)
	if [ -n "$wanted" ] && [ "$running" = "$wanted" ]; then ok "container runs the release image $IMAGE"
	else fail "container runs image ${running:-unknown}, not the release image $IMAGE"; fi
}

check_other_nodes() {
	# another Cere node on this host is fine (an RPC node), unless it is the old instance of this
	# node with the same keys
	local others="" name image
	if command -v docker >/dev/null 2>&1; then
		while read -r name image; do
			[ -z "$name" ] && continue
			[ "$name" = "$CONTAINER" ] && continue
			case "$image" in *"$RELEASE_IMAGE_REPO"*) others="$others container:$name($image)" ;; esac
		done <<EOF
$(docker ps --format '{{.Names}} {{.Image}}' 2>/dev/null)
EOF
	fi
	local pid
	for pid in $(pgrep -f "$NODE_EXECUTABLE_PATTERN" 2>/dev/null); do
		grep -Eq 'docker|containerd|kubepods' "/proc/$pid/cgroup" 2>/dev/null && continue
		if [ -n "$UNIT" ] && [ "$(systemctl show -p MainPID --value "$UNIT" 2>/dev/null)" = "$pid" ]; then continue; fi
		others="$others process:$pid"
	done
	if [ -n "$others" ]; then
		warn "other Cere node(s) running on this host:$others. If one is the old instance of THIS node with the same keys, stop it now: two nodes signing with the same keys is an equivocation (slashable)"
	fi
}

# in logs mode every status read in one step comes from the same informant line
snapshot() { [ "$SOURCE" = logs ] && SNAP=$(log_status_line); return 0; }

status_version() {
	if [ "$SOURCE" = rpc ]; then rpc system_version '[]' | json_str result
	else node_logs | sed -n "s/.* $VERSION_LOG_PREFIX \([0-9][^ ]*\).*/\1/p" | head -1; fi
}

status_role() {
	# validator | full | unknown. --role wins; then RPC; then the startup "Role:" log line;
	# then the --validator flag when the node's flags are visible.
	if [ -n "$ROLE" ]; then printf '%s' "$ROLE"; return; fi
	if [ "$SOURCE" = rpc ]; then
		if rpc system_nodeRoles '[]' | grep -q "\"$AUTHORITY_ROLE\""; then printf validator; else printf full; fi
		return
	fi
	local line
	line=$(node_logs | grep "$ROLE_LOG_PREFIX" | head -1)
	if [ -n "$line" ]; then
		if printf '%s' "$line" | grep -q "$ROLE_LOG_PREFIX $AUTHORITY_LOG_ROLE"; then printf validator; else printf full; fi
	elif args_visible; then
		if has_flag --validator "$ARGS"; then printf validator; else printf full; fi
	else
		printf unknown
	fi
}

status_peers() {
	if [ "$SOURCE" = rpc ]; then rpc system_health '[]' | json_raw peers
	else printf '%s' "$SNAP" | sed -n 's/.*(\([0-9]*\) peers).*/\1/p'; fi
}

status_best() {
	if [ "$SOURCE" = rpc ]; then best_number_at "$RPC_URL"
	else printf '%s' "$SNAP" | sed -n 's/.*best: #\([0-9]*\).*/\1/p'; fi
}

status_finalized() {
	if [ "$SOURCE" = rpc ]; then
		local h
		h=$(rpc chain_getFinalizedHead '[]' | json_str result)
		hex_to_dec "$(rpc chain_getHeader "[\"$h\"]" | json_str number)"
	else
		printf '%s' "$SNAP" | sed -n 's/.*finalized #\([0-9]*\).*/\1/p'
	fi
}

status_syncing() {
	if [ "$SOURCE" = rpc ]; then [ "$(rpc system_health '[]' | json_raw isSyncing)" = "true" ]
	else ! printf '%s' "$SNAP" | grep -q "$IDLE_LOG_STATUS"; fi
}

version_matches() {
	# exact VERSION; VERSION-<commit> (bare hex hash or "unknown") only when VERSION itself has
	# no commit suffix
	local ver="$1" want="$2" rest
	[ "$ver" = "$want" ] && return 0
	case "$want" in *-*) return 1 ;; esac
	case "$ver" in "$want"-*) ;; *) return 1 ;; esac
	rest="${ver#"$want"-}"
	printf '%s' "$rest" | grep -Eq '^([0-9a-f]+|unknown)$'
}

check_version_without_log() {
	# the startup version line is gone from the logs (rotation, a log file): check what was started
	if [ -n "$CONTAINER" ]; then
		if [ -z "$IMAGE" ] || [ "${IMAGE#*@sha256:}" = "$IMAGE" ]; then
			fail "version unknown: the startup version line is not in the container's logs; pass --image cerebellumnetwork/pos-node@sha256:... (by digest) to check the container's image instead"
			return
		fi
		local running wanted
		running=$(docker inspect --format '{{.Image}}' "$CONTAINER" 2>/dev/null)
		wanted=$(docker image inspect --format '{{.Id}}' "$IMAGE" 2>/dev/null)
		if [ -n "$wanted" ] && [ "$running" = "$wanted" ]; then ok "container runs image $IMAGE (version line not in logs)"
		else fail "container runs image ${running:-unknown}, not $IMAGE"; fi
	elif [ -n "$UNIT" ] && args_visible; then
		local bin ver
		bin=$(printf '%s\n' "$ARGS" | awk '{print $1}')
		ver=$("$bin" --version 2>/dev/null | awk '{print $NF}')
		if [ -z "$ver" ]; then fail "version unknown: no startup version line in the logs and '$bin --version' gave nothing"
		elif version_matches "$ver" "$EXPECT_VERSION"; then ok "$bin reports $ver (version line not in logs; this is the file on disk the unit runs)"
		else fail "$bin reports $ver, not release $EXPECT_VERSION"; fi
	else
		fail "version unknown: the startup version line is not in the node's logs and the unit's flags are not visible; pass --args"
	fi
}

check_keystore_files() {
	# author_hasSessionKeys is an unsafe RPC method. Check the keystore files instead;
	# never ask the operator to open unsafe RPC methods.
	if ! resolve_base_path; then
		fail "session keys not checked: the node did not answer author_hasSessionKeys (normal, do NOT enable unsafe RPC) and the keystore location is unknown: rerun with --docker, --systemd or --base-path"
		return
	fi
	local keystore missing
	if ! keystore=$(keystore_on_host); then
		fail "session keys not checked: --keystore-path $(flag_value --keystore-path "$ARGS") is not on a mounted volume"
		return
	fi
	if [ ! -r "$keystore" ]; then
		fail "session keys not checked: $keystore is not readable (try with sudo)"
		return
	fi
	missing=$(keystore_holds_session_keys "$keystore" "$SESSION_KEYS")
	case $? in
		0) ok "keystore $keystore has a non-empty file for every session key under its key type. This is a file check: unlike author_hasSessionKeys it does not prove the node can load the keys" ;;
		2) fail "--session-keys is not $SESSION_KEY_COUNT_CURRENT (or $SESSION_KEY_COUNT_WITH_DDC) 32-byte keys" ;;
		*) fail "keystore $keystore has no non-empty file for:$missing" ;;
	esac
}

post() {
	if [ -z "$EXPECT_VERSION" ]; then
		usage
		exit 2
	fi
	if [ -z "$MIN_BLOCK" ] && [ -z "$REFERENCE_RPC" ]; then
		fail "pass --min-block (the best block pre printed) or --reference-rpc: without one, a node resyncing from block #0 looks healthy"
		return
	fi
	if [ -n "$REFERENCE_RPC" ] && ! have_curl; then
		fail "curl is required for --reference-rpc"
		return
	fi

	SNAP=""
	select_source
	case "$SOURCE" in
		rpc) info "reading the node's RPC at $RPC_URL${CONTAINER:+ (peer id matches $CONTAINER)}" ;;
		logs) info "reading the node's logs (do not open the RPC for this check)" ;;
		*)
			if [ -n "$CONTAINER$UNIT" ]; then
				fail "no RPC for this node and no status lines (\"(N peers), best: #...\") in its logs since it started: a --log filter, a log file or log rotation can remove them"
			elif ! have_curl; then
				fail "curl is not installed: install it, or pass --docker or --systemd to read the node's logs"
			else
				fail "no answer from $RPC_URL: if the node's RPC is not reachable from this host, pass --docker or --systemd to read its logs instead (do not open the RPC for this check)"
			fi
			return ;;
	esac

	local ver
	load_args
	ver=$(status_version)
	if [ -n "$ver" ]; then
		if version_matches "$ver" "$EXPECT_VERSION"; then ok "version $ver"
		else fail "version $ver is not release $EXPECT_VERSION"; fi
	elif [ -z "$CONTAINER" ] || [ -z "$IMAGE" ]; then
		check_version_without_log
	fi
	if [ -n "$CONTAINER" ] && [ -n "$IMAGE" ]; then
		if [ "${IMAGE#*@sha256:}" = "$IMAGE" ]; then fail "--image $IMAGE is not a digest reference: use $RELEASE_IMAGE_REPO@sha256:..."
		else check_container_image; fi
	fi

	if [ -n "$PEER_ID" ]; then
		if [ -z "$NODE_PEER_ID" ]; then fail "peer id not read (no RPC for this node and no 'Local node identity' line in its logs)"
		elif [ "$NODE_PEER_ID" = "$PEER_ID" ]; then ok "peer id unchanged: $NODE_PEER_ID"
		else fail "peer id changed: $PEER_ID -> $NODE_PEER_ID (the node lost its network key)"; fi
	fi
	check_other_nodes

	case "$(status_role)" in
		validator)
			info "node role: validator"
			[ -z "$SESSION_KEYS" ] && warn "this node is a validator, but no --session-keys was given, so its keystore was not checked. To check it, take your stash's session.nextKeys in Polkadot.js (Developer, Chain state): join the four values grandpa, babe, imOnline and authorityDiscovery, in that order, into one 0x... value (drop the 0x of the last three) and pass it as --session-keys" ;;
		full) info "node role: not a validator" ;;
		*) fail "cannot tell whether this node is a validator: its startup 'Role:' log line is gone (log rotation or a log file) and its flags are not visible. Pass --role validator or --role full" ;;
	esac

	snapshot
	local peers
	peers=$(status_peers)
	if [ "${peers:-0}" -gt 0 ]; then ok "peers: $peers"; else fail "peers: ${peers:-unknown}"; fi

	local b0 f0 b1 f1
	b0=$(status_best); f0=$(status_finalized)
	info "best #$b0, finalized #$f0; watching for ${WAIT_SECS}s"
	sleep "$WAIT_SECS"
	snapshot
	b1=$(status_best); f1=$(status_finalized)
	if [ "${b1:-0}" -gt "${b0:-0}" ]; then ok "best block advanced #$b0 -> #$b1"
	else fail "best block did not advance (#$b0 -> #$b1)"; fi
	if [ "${f1:-0}" -gt "${f0:-0}" ]; then ok "finalized block advanced #$f0 -> #$f1"
	else fail "finalized block did not advance (#$f0 -> #$f1)"; fi
	info "best - finalized gap: $(( ${b1:-0} - ${f1:-0} )) blocks"

	if status_syncing; then
		fail "node is still syncing (best #$b1): if it restarted from block #0 its database is new; otherwise run again once it has caught up"
	fi

	if [ -n "$MIN_BLOCK" ]; then
		if [ "${b1:-0}" -ge "$MIN_BLOCK" ]; then ok "best #$b1 is past the pre-upgrade best #$MIN_BLOCK"
		else fail "best #$b1 is below the pre-upgrade best #$MIN_BLOCK: the node is on a new database"; fi
	fi

	local spec=""
	[ "$SOURCE" = rpc ] && spec=$(rpc state_getRuntimeVersion '[]' | json_raw specVersion)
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
			if [ "$SOURCE" = logs ]; then info "runtime specVersion not compared (node RPC not reachable)"
			elif [ "$spec" = "$rspec" ]; then ok "runtime specVersion $spec matches the reference"
			else fail "runtime specVersion ${spec:-unknown} differs from the reference's ${rspec:-unknown}"; fi
		fi
	elif [ -n "$spec" ]; then
		info "runtime specVersion: $spec"
	fi

	if [ -n "$SESSION_KEYS" ]; then
		local has=""
		[ "$SOURCE" = rpc ] && has=$(rpc author_hasSessionKeys "[\"$SESSION_KEYS\"]" | json_raw result)
		case "$has" in
			true) ok "keystore holds all session keys (author_hasSessionKeys)" ;;
			false) fail "keystore does NOT hold all session keys for $SESSION_KEYS (author_hasSessionKeys)" ;;
			*) check_keystore_files ;;
		esac
	fi

	local authored
	if authored=$(node_logs | grep -c "$AUTHORED_LOG_PATTERN"); [ -n "$CONTAINER$UNIT" ]; then
		info "blocks authored since the node started: $authored (0 is normal in a short window)"
	fi
}

# ---------- main ----------

MODE="${1:-}"
[ $# -gt 0 ] && shift
CONTAINER="" UNIT="" ARGS="" ARGS_GIVEN="" ROLE="" BASE_PATH="" IMAGE=""
RPC_URL="$DEFAULT_RPC" WAIT_SECS="$DEFAULT_WAIT_SECS" MIN_FREE_GIB="$DEFAULT_MIN_FREE_GIB"
EXPECT_VERSION="" SESSION_KEYS="" MIN_BLOCK="" REFERENCE_RPC="" MAX_LAG_BLOCKS="$DEFAULT_MAX_LAG_BLOCKS" PEER_ID=""
COMPOSE_DIR="" ENV_FILE_ARG="" NEED_DATABASE="" NODE_MAY_BE_DOWN="" REQUIRE_COMMAND_COMPARE=""

while [ $# -gt 0 ]; do
	case "$1" in
		--docker) CONTAINER="$2"; shift 2 ;;
		--systemd) UNIT="$2"; shift 2 ;;
		--args) ARGS="$2"; ARGS_GIVEN=1; shift 2 ;;
		--role) ROLE="$2"; shift 2 ;;
		--base-path) BASE_PATH="$2"; shift 2 ;;
		--image) IMAGE="$2"; shift 2 ;;
		--min-free-gib) MIN_FREE_GIB="$2"; shift 2 ;;
		--compose-dir) COMPOSE_DIR="$2"; shift 2 ;;
		--env-file) ENV_FILE_ARG="$2"; shift 2 ;;
		--node-may-be-down) NODE_MAY_BE_DOWN=1; shift ;;
		--require-command-compare) REQUIRE_COMMAND_COMPARE=1; shift ;;
		--rpc) RPC_URL="$2"; shift 2 ;;
		--wait) WAIT_SECS="$2"; shift 2 ;;
		--expect-version) EXPECT_VERSION="$2"; shift 2 ;;
		--session-keys) SESSION_KEYS="$2"; shift 2 ;;
		--min-block) MIN_BLOCK="$2"; shift 2 ;;
		--peer-id) PEER_ID="$2"; shift 2 ;;
		--reference-rpc) REFERENCE_RPC="$2"; shift 2 ;;
		--max-lag) MAX_LAG_BLOCKS="$2"; shift 2 ;;
		-h|--help) usage; exit 0 ;;
		*) echo "unknown option: $1" >&2; usage; exit 2 ;;
	esac
done

case "$ROLE" in
	""|validator|full) ;;
	*) echo "--role must be 'validator' or 'full'" >&2; exit 2 ;;
esac

case "$MODE" in
	pre) pre ;;
	post) post ;;
	*) usage; exit 2 ;;
esac

printf '\n%d FAIL, %d WARN\n' "$fails" "$warns"
[ "$fails" -eq 0 ]
