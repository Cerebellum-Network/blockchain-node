#!/usr/bin/env bash
# Sets up the ddcVerification ("cer!") session key of a Cere Mainnet validator, on the server that runs its node.
#
#   insert-key --stash <address>   creates the new key in the node's keystore with the node's own binary, keeps the
#                                  stash's four current session keys, and prints the session.setKeys call to submit
#                                  from the stash (or from a proxy of the stash) in Polkadot.js Apps
#   check      --stash <address>   where the stash's ddcVerification key stands: on chain, active, whitelisted, verifying
#
# Both first check that this node is the one producing blocks for the stash: its own log must show a block it sealed
# that is on the chain, with the stash as the block's BABE author, read from state every node keeps (the current
# session's validators, or the block's own state if it is recent). insert-key stops otherwise; check warns.
#
# The node must run in Docker. RPC is used for public chain data only (safe methods): the node's own RPC if this server
# can reach it, or the Mainnet RPC given with --rpc. The keystore is checked by its key files. The helper never shows,
# logs or stores a secret, and it never submits a transaction. docs/mainnet/session-keys-simple.md explains it.
set -euo pipefail
# a STOP inside $(...) ends the caller too
shopt -s inherit_errexit

readonly MAINNET_GENESIS="0x81443836a9a24caaa23f1241897d1235717535711d1d3fe24eae4fdc942c092c"
readonly MIN_SPEC_VERSION=80800
readonly APPS_URL="https://polkadot.js.org/apps/?rpc=wss%3A%2F%2Frpc.mainnet.cere.network%2Fws"
readonly SUPPORT="Nothing was changed: contact Cere support"
readonly PUBLIC_RPC="https://rpc.mainnet.cere.network"
readonly IMAGE_REPO="cerebellumnetwork/pos-node"
readonly LABEL_PROJECT_DIR="com.docker.compose.project.working_dir"
readonly DEFAULT_RPC_PORT=9944
readonly DATA_DIR_IN_CONTAINER="/data"
readonly SS58_PREFIX=54
# session.setKeys: Session is pallet 10 in the runtime, setKeys its call 0
readonly SET_KEYS_CALL_PREFIX="0a00"
# an empty `proof` (Bytes): compact length 0
readonly EMPTY_PROOF="00"
# SessionKeys order on runtime 80800: grandpa, babe, im_online, authority_discovery, ddc_verification
readonly KEY_NAMES="grandpa babe imOnline authorityDiscovery ddcVerification"
# key types as the keystore names its files (hex of gran, babe, imon, audi, cer!)
readonly KEY_TYPES_HEX="6772616e 62616265 696d6f6e 61756469 63657221"
readonly DDC_KEY_TYPE="cer!"
readonly DDC_KEY_TYPE_HEX="63657221"
readonly KEY_COUNT=5
readonly KEY_HEX_LEN=64
# the node may lag the RPC it is compared with by this many blocks
readonly MAX_BLOCKS_BEHIND=20
# twox128(pallet) ++ twox128(item)
readonly NEXT_KEYS_PREFIX="0xcec5070d609dd3497f72bde07fc96ba04c014e6bf8b8c2c011e7290b85696bb3"
readonly QUEUED_KEYS="0xcec5070d609dd3497f72bde07fc96ba0e0cdd062e6eaf24295ad4ccfc41d4609"
readonly BONDED_PREFIX="0x5f3e4907f716ac89b6347d15ececedca3ed14b45ed20d054f05e37e2542cfe70"
readonly PROXIES_PREFIX="0x1809d78346727a0ef58c0fa03bafa3231d885dcfb277f185f2d8e62a5f290c85"
readonly VALIDATOR_SET="0xbcc9756078b797c3f088cbb56cd62cfd7d9fe37370ac390779f35763d98106e8"
readonly INSPECTOR_WHITELIST="0xbcc9756078b797c3f088cbb56cd62cfd859dfe9592b7379ee586b3d882996162"
readonly INSPECTORS_SET="0xbcc9756078b797c3f088cbb56cd62cfd5ea6e03e7e289d820c07f80df3782160"
readonly SESSION_VALIDATORS="0xcec5070d609dd3497f72bde07fc96ba088dcde934c658227ee1dfafcd6e16903"
readonly EPOCH_START="0x1cb6f36e027abb2091cfb5110ab5087fe90e2fbf2d792cb324bffa9427fe1f0e"
# the node's log is read back this far (a session is 4 hours) and at most this many lines, within this many seconds
readonly SIGNER_LOG_WINDOW="5h"
readonly SIGNER_LOG_TAIL=200000
readonly SIGNER_LOG_TIMEOUT=120
# the newest blocks the node sealed that are checked, newest first
readonly SIGNER_BLOCKS_CHECKED=30
# a seal before the current session is attributed with the state at its own block only if it is this recent:
# a node with the default state pruning keeps the state of the last 256 blocks
readonly RECENT_STATE_BLOCKS=200
readonly KEYS_PAGE_SIZE=1000

say()  { printf '%s\n' "$*"; }
die()  { printf 'STOP: %s\n' "$*" >&2; exit 1; }

usage() {
	cat <<'EOF2'
usage: sudo bash session-keys-helper.sh insert-key --stash <stash address>
       sudo bash session-keys-helper.sh check      --stash <stash address>
options:
  --container <name>   the node's container, if the helper cannot tell which one it is
  --rpc <url>          a Mainnet RPC to read chain data from, if this server cannot reach the node's own RPC
                       (for example https://rpc.mainnet.cere.network)
  --dev                testing only: accept a chain other than Cere Mainnet
EOF2
}

rpc() {
	# METHOD PARAMS_JSON -> the "result" of the RPC as JSON text; stops on an RPC error
	local out
	out=$(curl -s -m 30 -H 'Content-Type: application/json' \
		-d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$1\",\"params\":$2}" "$RPC") \
		|| die "nothing answers on the RPC at $RPC. Check that it is running and reachable from this server"
	case "$out" in
		*'"error"'*) die "the RPC at $RPC answered $1 with an error: $(printf '%s' "$out" | sed -n 's/.*"message":"\([^"]*\)".*/\1/p')" ;;
	esac
	printf '%s' "$out" | sed -n 's/.*"result":\(.*\)}$/\1/p'
}

rpc_try() {
	# METHOD PARAMS_JSON -> the "result" of the RPC, or nothing if it answers with an error (e.g. pruned state)
	local out
	out=$(curl -s -m 30 -H 'Content-Type: application/json' \
		-d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$1\",\"params\":$2}" "$RPC") || return 0
	case "$out" in *'"error"'*) return 0 ;; esac
	printf '%s' "$out" | sed -n 's/.*"result":\(.*\)}$/\1/p'
}

hex_result() { tr -d '"'; }

answers() {
	# URL -> success if a JSON-RPC server answers chain_getBlockHash there
	curl -s -m 10 -H 'Content-Type: application/json' -d '{"id":1,"jsonrpc":"2.0","method":"chain_getBlockHash","params":[0]}' "$1" 2>/dev/null \
		| grep '"result":"0x' >/dev/null
}

flag_value() {
	# FLAG COMMAND -> the value given to FLAG (--flag v or --flag=v) in the command line, or nothing
	printf '%s\n' "$2" | tr ' ' '\n' | awk -v f="$1" '!d && $0 == f {getline; print; d = 1} !d && index($0, f "=") == 1 {print substr($0, length(f) + 2); d = 1}' | tr -d "\"'"
}

host_path() {
	# PATH_IN_CONTAINER -> where it is on this server, through the container's mounts (longest matching one), or nothing
	local p=$1
	docker inspect --format '{{range .Mounts}}{{.Destination}}|{{.Source}}{{"\n"}}{{end}}' "$CONTAINER" \
		| awk -F'|' -v p="$p" '$1 != "" && (p == $1 || index(p, $1 "/") == 1) && length($1) > best {best = length($1); src = $2 substr(p, length($1) + 1)} END {if (src != "") print src}'
}

find_node() {
	command -v docker >/dev/null 2>&1 || die "docker not found. The helper works only with a node that runs in Docker. $SUPPORT"
	if [ -z "$CONTAINER" ]; then
		local found here
		# first: a node container started with Docker Compose from this folder, as in the node-client upgrade guide
		here=$(pwd)
		found=$(docker ps --filter "label=$LABEL_PROJECT_DIR=$here" --format '{{.Names}} {{.Image}}' | awk -v r="$IMAGE_REPO" 'index($2, r) == 1 {print $1}')
		if [ "$(printf '%s\n' "$found" | grep -c .)" -ne 1 ]; then
			# else: the one running validator container on this server
			found=$(docker ps --format '{{.Names}} {{.Image}}' | awk -v r="$IMAGE_REPO" 'index($2, r) == 1 {print $1}' \
				| while read -r c; do docker inspect --format '{{.Path}} {{join .Args " "}}' "$c" | grep -- '--validator' >/dev/null && printf '%s\n' "$c"; done)
		fi
		case "$(printf '%s\n' "$found" | grep -c .)" in
			0) die "no running $IMAGE_REPO container with --validator on this server. If your node runs in Docker under another image name, give --container <name>; the helper works only with a node that runs in Docker. $SUPPORT" ;;
			1) CONTAINER=$found ;;
			*) die "more than one validator container on this server: $(printf '%s' "$found" | tr '\n' ' '). Run the helper in the folder of the node's docker-compose.yaml, or give --container <name>" ;;
		esac
	fi
	[ "$(docker inspect --format '{{.State.Running}}' "$CONTAINER" 2>/dev/null)" = true ] || die "no running container $CONTAINER"
	COMMAND=$(docker inspect --format '{{.Path}} {{join .Args " "}}' "$CONTAINER")
	printf '%s' "$COMMAND" | tr ' "' '\n\n' | grep -x -- '--validator' >/dev/null || die "$CONTAINER does not run with --validator: only a validator's node needs this key"
	CHAIN_ARG=$(flag_value --chain "$COMMAND")
	KEYSTORE_ARG=$(flag_value --keystore-path "$COMMAND")
	BASE_ARG=$(flag_value --base-path "$COMMAND")
	[ -n "$BASE_ARG" ] || BASE_ARG=$(flag_value -d "$COMMAND")
	[ -n "$CHAIN_ARG" ] || die "cannot find the node's --chain value in its command line. $SUPPORT"
	# no base path flag: the image's /data volume, as in the node-client upgrade helper; the keystore checks below prove it
	if [ -z "$BASE_ARG" ] && [ -z "$KEYSTORE_ARG" ] && [ -n "$(host_path "$DATA_DIR_IN_CONTAINER")" ]; then BASE_ARG=$DATA_DIR_IN_CONTAINER; fi
	[ -n "$BASE_ARG" ] || [ -n "$KEYSTORE_ARG" ] || die "the node's command line sets neither --base-path nor --keystore-path and has no volume at $DATA_DIR_IN_CONTAINER, so the helper cannot find its keystore. $SUPPORT"
	if [ -n "$KEYSTORE_ARG" ]; then
		KEYSTORE=$(host_path "$KEYSTORE_ARG")
		KEYSTORE_IN=$KEYSTORE_ARG
	else
		local base chains
		base=$(host_path "$BASE_ARG")
		[ -n "$base" ] || die "the node's base path $BASE_ARG is not on a volume of $CONTAINER. $SUPPORT"
		chains=$(ls "$base/chains" 2>/dev/null || true)
		[ "$(printf '%s\n' "$chains" | grep -c .)" -eq 1 ] || die "expected one chain folder in $base/chains, found: ${chains:-none} (run the helper with sudo if it is not readable). $SUPPORT"
		KEYSTORE="$base/chains/$chains/keystore"
		KEYSTORE_IN="$BASE_ARG/chains/$chains/keystore"
	fi
	[ -n "$KEYSTORE" ] && [ -d "$KEYSTORE" ] || die "cannot find the node's keystore on this server (${KEYSTORE:-${KEYSTORE_ARG:-not on a volume}}; run the helper with sudo if it is not readable). $SUPPORT"
	say "node: container $CONTAINER, keystore $KEYSTORE"
	find_rpc
}

find_rpc() {
	if [ -n "$RPC" ]; then
		answers "$RPC" || die "nothing answers on --rpc $RPC"
		say "chain data from: $RPC (--rpc)"
		return 0
	fi
	local port host_port ip url=""
	port=$(flag_value --rpc-port "$COMMAND")
	port=${port:-$DEFAULT_RPC_PORT}
	host_port=$({ docker port "$CONTAINER" "$port/tcp" 2>/dev/null || true; } | awk -F: '!d && /^(0\.0\.0\.0|127\.0\.0\.1|\[::\]):[0-9]+$/ {print $NF; d = 1}')
	[ -n "$host_port" ] && answers "http://127.0.0.1:$host_port" && url="http://127.0.0.1:$host_port"
	if [ -z "$url" ]; then
		for ip in $(docker inspect --format '{{range .NetworkSettings.Networks}}{{.IPAddress}} {{end}}' "$CONTAINER"); do
			answers "http://$ip:$port" && { url="http://$ip:$port"; break; }
		done
	fi
	[ -n "$url" ] || die "this server cannot reach the node's own RPC (port $port, published or on the container's address). Run again with --rpc <a Mainnet RPC you trust>, for example --rpc $PUBLIC_RPC: the helper reads only public chain data through it. Do not open your node's RPC for this"
	RPC=$url
	say "chain data from: the node's own RPC, $RPC"
}

node_log_best() {
	# -> the best block in the node's latest status line, or nothing
	{ docker logs --tail 200 "$CONTAINER" 2>&1 || true; } | sed -n 's/.*peers), best: #\([0-9][0-9]*\).*/\1/p' | tail -1
}

check_chain() {
	local genesis spec health best node_best
	genesis=$(rpc chain_getBlockHash '[0]' | hex_result)
	if [ "$genesis" != "$MAINNET_GENESIS" ]; then
		[ -n "$DEV" ] || die "$RPC is not on Cere Mainnet (genesis $genesis)"
		say "WARNING (--dev): not Cere Mainnet (genesis $genesis); the Polkadot.js link below points at Mainnet" >&2
	fi
	spec=$(rpc state_getRuntimeVersion '[]' | sed -n 's/.*"specVersion":\([0-9][0-9]*\).*/\1/p')
	[ -n "$spec" ] || die "cannot read the runtime version from $RPC"
	[ "$spec" -ge "$MIN_SPEC_VERSION" ] || die "the chain runs runtime $spec; this key needs $MIN_SPEC_VERSION or higher. If the node is still syncing, wait until it has caught up"
	health=$(rpc system_health '[]')
	case "$health" in *'"isSyncing":true'*) die "$RPC is still syncing: wait until it has caught up, then run this again" ;; esac
	best=$(rpc chain_getHeader '[]' | sed -n 's/.*"number":"0x\([0-9a-f]*\)".*/\1/p')
	best=$((16#$best))
	node_best=$(node_log_best)
	[ -n "$node_best" ] || die "the node's log shows no status line ('best: #'): check that it runs and that docker logs works for $CONTAINER"
	[ $((best - node_best)) -le "$MAX_BLOCKS_BEHIND" ] || die "the node is at block #$node_best, the chain at #$best: wait until the node has caught up, then run this again"
	say "runtime $spec; the node is at #$node_best, the chain at #$best"
}

stash_public() {
	# SS58 address -> its 32-byte public key as 0x hex, checksum verified
	command -v python3 >/dev/null 2>&1 || die "python3 is needed to read the stash address"
	python3 -I - "$1" <<'PY' 2>/dev/null || die "$1 is not a valid address"
import hashlib, sys
A = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
s = sys.argv[1]
n = 0
for ch in s:
    n = n * 58 + A.index(ch)
raw = n.to_bytes((n.bit_length() + 7) // 8, "big")
raw = b"\0" * (len(s) - len(s.lstrip("1"))) + raw
plen = 1 if raw[0] < 64 else 2
body, check = raw[:plen + 32], raw[plen + 32:]
if len(check) != 2 or hashlib.blake2b(b"SS58PRE" + body, digest_size=64).digest()[:2] != check:
    sys.exit(1)
print("0x" + body[plen:].hex())
PY
}

address_of() {
	# 32-byte public key (hex) -> its Cere address (SS58, prefix 54)
	python3 -I - "${1#0x}" "$SS58_PREFIX" <<'PY'
import hashlib, sys
A = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
body = bytes([int(sys.argv[2])]) + bytes.fromhex(sys.argv[1])
raw = body + hashlib.blake2b(b"SS58PRE" + body, digest_size=64).digest()[:2]
n = int.from_bytes(raw, "big")
s = ""
while n:
    n, r = divmod(n, 58)
    s = A[r] + s
print("1" * (len(raw) - len(raw.lstrip(b"\0"))) + s)
PY
}

map_value() {
	# PREFIX PUBLIC -> the value (hex, no 0x) stored under PUBLIC in a Twox64Concat map, or nothing
	local prefix=$1 pub=${2#0x} page start="" key="" all
	[[ $pub =~ ^[0-9a-f]{64}$ ]] || die "no public key to look up"
	while :; do
		page=$(rpc state_getKeysPaged "[\"$prefix\",$KEYS_PAGE_SIZE${start:+,\"$start\"}]")
		all=$(printf '%s' "$page" | grep -o '"0x[0-9a-f]*"' | tr -d '"' || true)
		key=$(printf '%s\n' "$all" | grep -i "$pub\$" | sed -n 1p || true)
		[ -n "$key" ] && break
		[ "$(printf '%s\n' "$all" | grep -c .)" -lt "$KEYS_PAGE_SIZE" ] && return 0
		start=$(printf '%s\n' "$all" | tail -1)
	done
	rpc state_getStorage "[\"$key\"]" | hex_result | sed 's/^0x//'
}

key_at() { printf '0x%s' "${1:$(($2 * KEY_HEX_LEN)):$KEY_HEX_LEN}"; }

has_key() {
	# PUBLIC TYPE_HEX -> true/false: is its file in the node's keystore
	[ -s "$KEYSTORE/$2${1#0x}" ] && printf true || printf false
}

in_vec() {
	# STORAGE_KEY PUBLIC -> yes/no: is PUBLIC one of the 32-byte entries of the Vec<AccountId> stored there
	local value
	value=$(rpc state_getStorage "[\"$1\"]" | hex_result)
	python3 -I - "$value" "${2#0x}" <<'PY'
import sys
v, k = sys.argv[1], sys.argv[2]
b = bytes.fromhex(v[2:]) if v.startswith("0x") else b""
mode = b[0] & 3 if b else 0
off = {0: 1, 1: 2, 2: 4}.get(mode, 1) if b else 0
want = bytes.fromhex(k)
print("yes" if any(b[i:i + 32] == want for i in range(off, len(b), 32)) else "no")
PY
}

in_queued() {
	# PUBLIC -> yes/no: is it the ddcVerification key of an entry of Session::QueuedKeys (Vec<(AccountId, SessionKeys)>)
	local value
	value=$(rpc state_getStorage "[\"$QUEUED_KEYS\"]" | hex_result)
	python3 -I - "$value" "${1#0x}" <<'PY'
import sys
v, k = sys.argv[1], sys.argv[2]
b = bytes.fromhex(v[2:]) if v.startswith("0x") else b""
mode = b[0] & 3 if b else 0
off = {0: 1, 1: 2, 2: 4}.get(mode, 1) if b else 0
entry = 32 + 5 * 32
want = bytes.fromhex(k)
print("yes" if any(b[i + entry - 32:i + entry] == want for i in range(off, len(b), entry)) else "no")
PY
}

sealed_by_stash() {
	# STASH_PUBLIC -> one line: "sealed N" (this node sealed canonical block N as the stash), "other" (its seals are
	# another validator's), "old" (its sealed blocks are on the chain, but none the helper can attribute from state the
	# node still has), "fork" (none of its sealed blocks is on the chain), "none" (no seal in the log), "timeout", or
	# "logs <docker's message>" (the log cannot be read)
	local pub=${1#0x} lines rc=0 started=$SECONDS best_hash best epoch_start now_validators n h canon header vals res
	local seen="" canonical="" other=""
	# colour codes, if the node's log has them (a container run with a terminal)
	local ESC=$'\033'
	if command -v timeout >/dev/null 2>&1; then
		lines=$({ timeout "$SIGNER_LOG_TIMEOUT" docker logs --since "$SIGNER_LOG_WINDOW" --tail "$SIGNER_LOG_TAIL" "$CONTAINER" 2>&1; } \
			| sed -n -e "s/${ESC}\[[0-9;]*m//g" -e 's/.*Pre-sealed block for proposal at \([0-9][0-9]*\)\. Hash now \(0x[0-9a-f]\{64\}\).*/\1 \2/p') || rc=$?
	else
		lines=$({ docker logs --since "$SIGNER_LOG_WINDOW" --tail "$SIGNER_LOG_TAIL" "$CONTAINER" 2>&1; } \
			| sed -n -e "s/${ESC}\[[0-9;]*m//g" -e 's/.*Pre-sealed block for proposal at \([0-9][0-9]*\)\. Hash now \(0x[0-9a-f]\{64\}\).*/\1 \2/p') || rc=$?
	fi
	# a killed docker logs exits 1 (not timeout's 124), so a timeout is told apart by the time it took
	if [ "$rc" -ne 0 ] && [ $((SECONDS - started)) -ge "$SIGNER_LOG_TIMEOUT" ]; then printf 'timeout'; return 0; fi
	if [ "$rc" -ne 0 ]; then
		# docker's own error text, only if reading fails again (a working read would print the node's log instead)
		local err
		if err=$(docker logs --tail 1 "$CONTAINER" 2>&1 >/dev/null); then err="docker logs exit code $rc"; fi
		printf 'logs %s' "$(printf '%s\n' "$err" | tail -1 | cut -c1-200)"
		return 0
	fi
	[ -n "$lines" ] || { printf 'none'; return 0; }
	# everything below is read at one fixed best block, whose state every node has
	best_hash=$(rpc chain_getBlockHash '[]' | hex_result)
	best=$(rpc chain_getHeader "[\"$best_hash\"]" | sed -n 's/.*"number":"0x\([0-9a-f]*\)".*/\1/p')
	best=$((16#$best))
	epoch_start=$(rpc state_getStorage "[\"$EPOCH_START\",\"$best_hash\"]" | hex_result)
	# (previous, current) epoch start blocks, two little-endian u32; not stored yet (null) during the first session
	case "$epoch_start" in
		0x????????????????) epoch_start=$(python3 -I -c 'import sys; print(int.from_bytes(bytes.fromhex(sys.argv[1][10:18]), "little"))' "$epoch_start") ;;
		*) epoch_start=0 ;;
	esac
	now_validators=$(rpc state_getStorage "[\"$SESSION_VALIDATORS\",\"$best_hash\"]" | hex_result)
	while read -r n h; do
		[ -n "$n" ] && [ "$n" -le "$best" ] || continue
		seen=1
		canon=$(rpc chain_getBlockHash "[$n]" | hex_result)
		[ "$canon" = "$h" ] || continue
		canonical=1
		if [ "$n" -ge "$epoch_start" ]; then
			vals=$now_validators
		elif [ $((best - n)) -le "$RECENT_STATE_BLOCKS" ]; then
			vals=$(rpc_try state_getStorage "[\"$SESSION_VALIDATORS\",\"$h\"]" | hex_result)
			[ -n "$vals" ] || continue
		else
			continue
		fi
		header=$(rpc chain_getHeader "[\"$h\"]")
		res=0
		python3 -I - "$header" "$vals" "$pub" <<'PY' || res=$?
import json, sys
header, validators, want = sys.argv[1], sys.argv[2], sys.argv[3]
index = None
for log in json.loads(header)["digest"]["logs"]:
    b = bytes.fromhex(log[2:])
    # PreRuntime (6), engine "BABE", then a Vec<u8>: compact length (1 or 2 bytes), the PreDigest variant, authority_index
    if b[:5] == b"\x06BABE":
        data = b[5 + {0: 1, 1: 2}.get(b[5] & 3, 4):]
        if data and data[0] in (1, 2, 3):
            index = int.from_bytes(data[1:5], "little")
if index is None or not validators.startswith("0x"):
    sys.exit(2)
v = bytes.fromhex(validators[2:])
off = {0: 1, 1: 2, 2: 4}.get(v[0] & 3, 1)
entry = v[off + 32 * index:off + 32 * (index + 1)]
sys.exit(0 if entry == bytes.fromhex(want) else 1)
PY
		case "$res" in
			0) printf 'sealed %s' "$n"; return 0 ;;
			1) other=1 ;;
		esac
	done <<EOF
$(printf '%s\n' "$lines" | tail -n "$SIGNER_BLOCKS_CHECKED" | sort -rn)
EOF
	if [ -n "$other" ]; then printf 'other'
	elif [ -n "$canonical" ]; then printf 'old'
	elif [ -n "$seen" ]; then printf 'fork'
	else printf 'none'
	fi
}

signer_status() {
	# -> sealed_by_stash's answer for the stash
	local pub
	pub=$(stash_public "$STASH") || exit 1
	sealed_by_stash "$pub"
}

signer_problem() {
	# STATUS -> what it means and what to do, for a status other than "sealed N"
	case "$1" in
		none) say "this node's log shows no block that it sealed in the last $SIGNER_LOG_WINDOW (no 'Pre-sealed block' line). Run this only on the node that produces blocks for $STASH, not on a standby or a copy. If this is that node, its log level must include info lines (no -l warn), and a node started in the last few minutes may not have had a slot yet: wait 30 minutes and run it again" ;;
		other) say "the blocks this node sealed were produced for another validator, not $STASH. Run this on the node that produces blocks for $STASH" ;;
		old) say "no recent block from this node in the current session yet (its earlier blocks need old chain state that a pruned node no longer has). Wait 30 minutes and run it again" ;;
		fork) say "none of the blocks this node sealed recently is on the chain (they were dropped for other blocks). Wait 30 minutes and run it again; if it keeps happening, check that this node is in sync with the network" ;;
		timeout) say "reading this node's log took longer than $SIGNER_LOG_TIMEOUT seconds. Run it again; if it keeps happening, the container's log is very large: set up log rotation for it" ;;
		logs*) say "cannot read this node's log with docker logs (${1#logs }). The helper needs it to confirm that this node produces the blocks of $STASH: run it with sudo, on a container whose log driver supports reading (json-file, local or journald)" ;;
		*) say "unexpected answer from the log check: $1" ;;
	esac
}

current_keys() {
	# STASH -> its NextKeys hex; stops if the stash has none or if this node does not hold its four block-production keys
	local pub keys i t
	pub=$(stash_public "$STASH") || exit 1
	keys=$(map_value "$NEXT_KEYS_PREFIX" "$pub") || exit 1
	[ -n "$keys" ] || die "$STASH has no session keys on chain: give the stash address you validate with"
	[ "${#keys}" -eq $((KEY_COUNT * KEY_HEX_LEN)) ] || die "$STASH has session keys of an unexpected length (${#keys} hex characters)"
	i=0
	for t in $KEY_TYPES_HEX; do
		[ "$i" -lt 4 ] || break
		[ "$(has_key "$(key_at "$keys" $i)" "$t")" = true ] \
			|| die "this node's keystore does not hold the current $(printf '%s' "$KEY_NAMES" | cut -d' ' -f$((i + 1))) key of $STASH: this is not the node of that stash (or not its stash address). Nothing was changed"
		i=$((i + 1))
	done
	printf '%s' "$keys"
}

who_can_submit() {
	# STASH_PUBLIC -> says who can submit session.setKeys for the stash
	local pub=${1#0x} controller proxies line
	controller=$(map_value "$BONDED_PREFIX" "$pub") || exit 1
	proxies=$(map_value "$PROXIES_PREFIX" "$pub") || exit 1
	say "Submit it from the stash $STASH itself."
	if [ -n "$proxies" ]; then
		# (Vec<ProxyDefinition { delegate, proxy_type, delay }>, deposit): types Any (0) and NonTransfer (1) may call Session
		while read -r line; do
			[ -n "$line" ] || continue
			say "  or from its proxy $(address_of "${line%% *}") (type ${line#* }): in Polkadot.js, sign with that account and turn on \"use a proxy for this call\" with the stash as the proxied account"
		done <<IN
$(python3 -I - "$proxies" <<'PY'
import sys
b = bytes.fromhex(sys.argv[1])
mode = b[0] & 3
off = {0: 1, 1: 2, 2: 4}[mode]
count = {0: b[0] >> 2, 1: int.from_bytes(b[:2], "little") >> 2, 2: int.from_bytes(b[:4], "little") >> 2}[mode]
for i in range(count):
    d = b[off + 37 * i:off + 37 * (i + 1)]
    kind, delay = d[32], int.from_bytes(d[33:37], "little")
    if kind in (0, 1) and delay == 0:
        print(d[:32].hex(), {0: "Any", 1: "NonTransfer"}[kind])
PY
)
IN
	fi
	if [ -n "$controller" ] && [ "${controller:0:64}" != "$pub" ]; then
		say "Your stash's controller is $(address_of "${controller:0:64}"). Do NOT submit it from the controller: session keys belong to"
		say "the account that submits them, so from the controller they would not be your validator's keys."
	fi
}

insert_key() {
	find_node
	check_chain
	local keys fifth pub public status image platform call i t kpub name owner writer live ref ignored new_file rule bold plain
	keys=$(current_keys)
	say "stash $STASH: this node holds its current block-production keys"
	status=$(signer_status)
	case "$status" in
		sealed*) say "this node produces blocks for $STASH (it sealed block #${status#sealed })" ;;
		*) die "$(signer_problem "$status"). Nothing was changed" ;;
	esac
	fifth=$(key_at "$keys" 4)
	if [ "$(has_key "$fifth" "$DDC_KEY_TYPE_HEX")" = true ]; then
		say ""
		say "Nothing to do: the stash's ddcVerification key on chain ($fifth) is already in this node's keystore."
		say "Run: sudo bash $0 check --stash $STASH"
		exit 0
	fi

	# The new key file is written as the keystore folder's owner (who can create files in it) and then gets the owner and
	# mode of the node's live key files: the files of the stash's session keys on chain. Other files in the keystore (old keys
	# the chain no longer uses) are left alone and play no part.
	writer=$(stat -L -c '%u:%g' "$KEYSTORE") || die "cannot read the owner of $KEYSTORE. $SUPPORT"
	live="" i=0
	for t in $KEY_TYPES_HEX; do
		kpub=${keys:$((i * KEY_HEX_LEN)):$KEY_HEX_LEN}
		[ -s "$KEYSTORE/$t$kpub" ] && live="$live$KEYSTORE/$t$kpub"$'\n'
		i=$((i + 1))
	done
	[ -n "$live" ] || die "this node's keystore holds none of $STASH's session keys. $SUPPORT"
	ref=$(printf '%s' "$live" | while IFS= read -r f; do stat -L -c '%u:%g %a' "$f"; done | sort -u) || die "cannot read the owner of the key files in $KEYSTORE. $SUPPORT"
	[ "$(printf '%s\n' "$ref" | grep -c .)" -eq 1 ] || die "the key files of $STASH's session keys in $KEYSTORE have different owners or modes ($(printf '%s' "$ref" | tr '\n' ';' | sed 's/;$//; s/;/; /g')), so the helper cannot tell which user your node runs as. $SUPPORT"
	owner=${ref%% *}
	ignored=$(( $(find "$KEYSTORE" -mindepth 1 -maxdepth 1 -type f | grep -c .) - $(printf '%s' "$live" | grep -c .) ))
	[ "$ignored" -le 0 ] || say "ignoring $ignored key files in the keystore that the chain does not use for $STASH"
	# Key files are written 0600 by the key step. Without root the helper can neither give the new file another owner or
	# mode nor remove it again, so it then goes on only if the file needs neither.
	if [ "$(id -u)" -ne 0 ] && { [ "$owner" != "$writer" ] || [ "${ref#* }" != 600 ]; }; then
		die "the new key's file must get the owner and mode of your node's other key files ($ref), which needs root: run the helper with sudo. Nothing was changed"
	fi
	say "creating the new ddcVerification key in the node's keystore (owner $owner)"
	# The secret phrase never reaches a log, a host file or this shell. A throw-away container of the node's image, with
	# the node's volumes, no network and no log driver, generates the key and inserts it with the node's own binary.
	# Inside it the phrase lives in a bash variable and a 0600 file in that container's own /dev/shm (memory), which is
	# overwritten and disappears with the container. Only the public key comes back.
	image=$(docker inspect --format '{{.Config.Image}}' "$CONTAINER")
	platform=$(docker image inspect --format '{{.Os}}/{{.Architecture}}' "$image" 2>/dev/null || true)
	public=$(docker run --rm -i --log-driver none --network none --user "$writer" ${platform:+--platform "$platform"} --volumes-from "$CONTAINER" --entrypoint bash "$image" \
		-s -- "$CHAIN_ARG" "$KEYSTORE_IN" "$DDC_KEY_TYPE" <<'IN_CONTAINER'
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
# the exact folder the helper checks afterwards
/usr/local/bin/cere key insert --chain "$1" --keystore-path "$2" --key-type "$3" --scheme sr25519 --suri "$f" > /dev/null
printf '%s\n' "$pub"
IN_CONTAINER
) || die "could not create or insert the key. Nothing to submit"
	[[ $public =~ ^0x[0-9a-f]{64}$ ]] || die "unexpected answer from the key step. Nothing to submit"
	new_file="$KEYSTORE/$DDC_KEY_TYPE_HEX${public#0x}"
	[ "$(has_key "$public" "$DDC_KEY_TYPE_HEX")" = true ] || die "the key step reported success, but the new key's file is not in $KEYSTORE. Nothing to submit, and your node's existing keys are untouched; contact support before trying again"
	drop_new() {
		rm -f -- "$new_file" 2>/dev/null || true
		[ ! -e "$new_file" ] || die "the new key's file $new_file did not get the owner and mode of your node's other key files ($ref), and the helper could not remove it. Nothing was submitted: delete that file, then run the helper again with sudo, or contact Cere support"
	}
	if [ "$owner" != "$writer" ] && ! chown "$owner" "$new_file" 2>/dev/null; then
		drop_new
		die "could not give the new key's file the owner of your node's other key files ($owner), so the helper removed it again. $SUPPORT"
	fi
	if [ "$(stat -c '%a' "$new_file")" != "${ref#* }" ] && ! chmod "${ref#* }" "$new_file" 2>/dev/null; then
		drop_new
		die "could not give the new key's file the mode of your node's other key files (${ref#* }), so the helper removed it again. $SUPPORT"
	fi
	if [ "$(stat -c '%u:%g %a' "$new_file")" != "$ref" ]; then
		drop_new
		die "the new key's file did not get the owner and mode of your node's other key files ($ref), so the helper removed it again. $SUPPORT"
	fi

	call="0x${SET_KEYS_CALL_PREFIX}${keys:0:$((4 * KEY_HEX_LEN))}${public#0x}${EMPTY_PROOF}"
	say ""
	say "The node's keystore now holds the new ddcVerification key. The session keys to set (public keys):"
	i=0
	for name in $KEY_NAMES; do
		if [ "$i" -lt 4 ]; then say "    $name: $(key_at "$keys" $i)   (current, unchanged)"
		else say "    $name: $public   (new)"; fi
		i=$((i + 1))
	done
	say ""
	pub=$(stash_public "$STASH") || exit 1
	who_can_submit "$pub"
	# The link alone on its line, unindented, so a triple-click selects exactly it; bold only on a terminal without NO_COLOR.
	rule=$(printf '%78s' '' | tr ' ' '=')
	bold="" plain=""
	if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then bold=$'\033[1m' plain=$'\033[0m'; fi
	say ""
	say "$rule"
	say "${bold}OPEN THIS LINK IN YOUR BROWSER (Polkadot.js Apps, the session.setKeys call):${plain}"
	say ""
	say "${bold}$APPS_URL#/extrinsics/decode/$call${plain}"
	say ""
	say "$rule"
	say "In Polkadot.js Apps the link opens Developer > Extrinsics > Decode: it must show session.setKeys with the five keys"
	say "above and an empty proof (under encoding details: proof 00). Open the Submission tab, choose the account and"
	say "Submit Transaction."
	say ""
	say "CALL DATA, only if you paste it into Developer > Extrinsics > Decode instead of opening the link:"
	say "$call"
	say ""
	say "Then, after the next session change: sudo bash $0 check --stash $STASH"
	say "Only public keys were printed. The secret phrase was never shown, logged or written outside the short-lived key"
	say "container (no network, no log). No transaction was submitted."
}

check() {
	find_node
	check_chain
	local keys fifth held queued active listed verifying status block=""
	keys=$(current_keys)
	status=$(signer_status)
	case "$status" in
		sealed*) block=${status#sealed }; say "this node produces blocks for $STASH (it sealed block #$block)" ;;
		*) say "WARNING: $(signer_problem "$status"). The answers below are about THIS node's keystore." ;;
	esac
	fifth=$(key_at "$keys" 4)
	held=$(has_key "$fifth" "$DDC_KEY_TYPE_HEX")
	queued=$(in_queued "$fifth")
	active=$(in_vec "$VALIDATOR_SET" "$fifth")
	listed=$(in_vec "$INSPECTOR_WHITELIST" "$fifth")
	verifying=$(in_vec "$INSPECTORS_SET" "$fifth")
	say ""
	say "stash $STASH, ddcVerification key on chain: $fifth"
	say "    in this node's keystore:             $([ "$held" = true ] && echo yes || echo no)"
	say "    queued for the next session:         $queued"
	say "    active in this session:              $active"
	say "    on the inspector whitelist:          $listed"
	say "    verifying (active and whitelisted):  $verifying"
	say ""
	if [ -z "$block" ] && { [ "$status" = none ] || [ "$status" = other ]; }; then
		next_block "NEXT:" "Run this check on the node that produces blocks for $STASH, and insert the key only there."
	elif [ -z "$block" ]; then
		next_block "NEXT:" "See the WARNING at the top, then run check again."
	elif [ "$held" != true ]; then
		next_block "NEXT: the ddcVerification key on chain is not in this node's keystore." \
			"Either the call has not been submitted yet, or it was submitted with another key. Run:" \
			"sudo bash $0 insert-key --stash $STASH" \
			"and submit the call it prints from your stash (or a proxy it lists)."
	elif [ "$verifying" = yes ]; then
		next_block "DONE: your keys are set and this validator takes part in DDC verification. Nothing more to do."
	elif [ "$listed" = yes ]; then
		next_block "Your keys are set. Nothing more for you to do." \
			"Next: the key is on the inspector whitelist and starts verifying at the next session change (sessions" \
			"last 4 hours). Run check again if you want to follow it."
	elif [ "$active" = yes ]; then
		next_block "Your keys are set. Nothing more for you to do." \
			"Next: the key is active. Cere adds it to the inspector whitelist, and it starts verifying at the session" \
			"change after that (sessions last 4 hours). Run check again if you want to follow it."
	elif [ "$queued" = yes ]; then
		next_block "Your keys are set. Nothing more for you to do." \
			"Next: the key is queued and becomes active at the next session change (sessions last 4 hours). Then Cere" \
			"adds it to the inspector whitelist. Run check again if you want to follow it."
	else
		next_block "Your keys are set. Nothing more for you to do." \
			"Next: the chain queues the key at the next session change and makes it active at the one after. Sessions" \
			"last 4 hours, so this takes up to about 8 hours. Then Cere adds the key to the inspector whitelist. Run" \
			"check again if you want to follow it."
	fi
}

# next_block LABEL LINE...: check's next step between ruled lines, the label bold only on a terminal without NO_COLOR
next_block() {
	local rule bold="" plain="" label=$1
	shift
	rule=$(printf '%78s' '' | tr ' ' '=')
	if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then bold=$'\033[1m' plain=$'\033[0m'; fi
	say "$rule"
	say "${bold}${label}${plain}"
	printf '%s\n' "$@"
	say "$rule"
}

CMD="${1:-}"
[ $# -gt 0 ] && shift
STASH="" CONTAINER="" RPC="" DEV="" COMMAND="" CHAIN_ARG="" KEYSTORE_ARG="" BASE_ARG="" KEYSTORE="" KEYSTORE_IN=""
while [ $# -gt 0 ]; do
	case "$1" in
		--stash) STASH="${2:-}"; shift 2 ;;
		--container) CONTAINER="${2:-}"; shift 2 ;;
		--rpc) RPC="${2:-}"; shift 2 ;;
		--dev) DEV=1; shift ;;
		-h|--help) usage; exit 0 ;;
		*) usage; die "unknown option: $1" ;;
	esac
done
command -v curl >/dev/null 2>&1 || die "curl not found"
case "$CMD" in
	insert-key) [ -n "$STASH" ] || { usage; die "give --stash <your stash address>"; }; insert_key ;;
	check) [ -n "$STASH" ] || { usage; die "give --stash <your stash address>"; }; check ;;
	*) usage; exit 2 ;;
esac
