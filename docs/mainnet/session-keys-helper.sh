#!/usr/bin/env bash
# Sets up the ddcVerification ("cer!") session key of a Cere Mainnet validator, on the validator's own server.
#
#   rotate --stash <address>   the node creates a new set of session keys (author_rotateKeys); the helper checks the
#                              set has all five keys and that the node's keystore holds them, and prints the
#                              session.setKeys call for the stash to sign in Polkadot.js Apps
#   check  --stash <address>   where the stash's ddcVerification key stands: on chain, active, whitelisted, verifying
#
# Both first check that this node is the one producing blocks for the stash: its own log must show a block it sealed
# that is on the chain, with the stash as the block's BABE author, read from state every node keeps (the current
# session's validators, or the block's own state if it is recent). rotate stops otherwise; check warns.
#
# docs/mainnet/session-keys-simple.md explains them. The helper talks only to the node's own RPC. It never reads,
# prints or stores a secret key, and it never submits a transaction.
set -euo pipefail
# a STOP inside $(...) ends the caller too
shopt -s inherit_errexit

readonly MAINNET_GENESIS="0x81443836a9a24caaa23f1241897d1235717535711d1d3fe24eae4fdc942c092c"
readonly MIN_SPEC_VERSION=80800
readonly APPS_URL="https://polkadot.js.org/apps/?rpc=wss%3A%2F%2Frpc.mainnet.cere.network%2Fws"
readonly IMAGE_REPO="cerebellumnetwork/pos-node"
readonly DEFAULT_RPC_PORT=9944
# session.setKeys: Session is pallet 10 in the runtime, setKeys its call 0
readonly SET_KEYS_CALL_PREFIX="0a00"
# an empty `proof` (Bytes): compact length 0
readonly EMPTY_PROOF="00"
# SessionKeys order on runtime 80800: grandpa, babe, im_online, authority_discovery, ddc_verification
readonly KEY_NAMES="grandpa babe imOnline authorityDiscovery ddcVerification"
readonly KEY_TYPES="gran babe imon audi cer!"
readonly KEY_COUNT=5
readonly KEY_HEX_LEN=64
# twox128(pallet) ++ twox128(item)
readonly NEXT_KEYS_PREFIX="0xcec5070d609dd3497f72bde07fc96ba04c014e6bf8b8c2c011e7290b85696bb3"
readonly QUEUED_KEYS="0xcec5070d609dd3497f72bde07fc96ba0e0cdd062e6eaf24295ad4ccfc41d4609"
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
	cat <<'EOF'
usage: sudo bash session-keys-helper.sh rotate --stash <stash address>
       sudo bash session-keys-helper.sh check  --stash <stash address>
options:
  --container <name>   the node container, if the helper finds more than one
  --rpc <url>          the node's RPC URL, instead of finding it from the container's settings
  --dev                testing only: accept a chain other than Cere Mainnet
EOF
}

rpc() {
	# METHOD PARAMS_JSON -> the "result" of the node's RPC as JSON text; stops on an RPC error
	local out
	out=$(curl -s -m 30 -H 'Content-Type: application/json' \
		-d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$1\",\"params\":$2}" "$RPC") \
		|| die "nothing answers on the node's RPC at $RPC. Check that the node is running and has finished starting (docker ps; docker logs --tail 20 <container>)"
	case "$out" in
		*'"error"'*)
			case "$out" in
				*nsafe*) die "the node's RPC refuses $1 (it allows only safe methods). The node must run with --rpc-methods unsafe on an RPC port reachable only from this server" ;;
				*) die "the node's RPC answered $1 with an error: $(printf '%s' "$out" | sed -n 's/.*"message":"\([^"]*\)".*/\1/p')" ;;
			esac ;;
	esac
	printf '%s' "$out" | sed -n 's/.*"result":\(.*\)}$/\1/p'
}

rpc_try() {
	# METHOD PARAMS_JSON -> the "result" of the node's RPC, or nothing if it answers with an error (e.g. pruned state)
	local out
	out=$(curl -s -m 30 -H 'Content-Type: application/json' \
		-d "{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"$1\",\"params\":$2}" "$RPC") || return 0
	case "$out" in *'"error"'*) return 0 ;; esac
	printf '%s' "$out" | sed -n 's/.*"result":\(.*\)}$/\1/p'
}

hex_result() { tr -d '"'; }

find_rpc() {
	command -v docker >/dev/null 2>&1 || die "docker not found: run this on the server that runs your node"
	if [ -z "$CONTAINER" ]; then
		local found
		found=$(docker ps --format '{{.Names}} {{.Image}}' | awk -v r="$IMAGE_REPO" 'index($2, r) == 1 {print $1}' \
			| while read -r c; do docker inspect --format '{{json .Config.Cmd}} {{json .Args}}' "$c" | grep -q -- '--validator' && printf '%s\n' "$c"; done)
		[ -n "$found" ] || die "no running $IMAGE_REPO container with --validator on this server. Give --container <name>"
		[ "$(printf '%s\n' "$found" | wc -l)" -eq 1 ] || die "more than one validator container: $(printf '%s' "$found" | tr '\n' ' '). Give --container <name>"
		CONTAINER=$found
	fi
	[ -z "$RPC" ] || { say "node: container $CONTAINER, RPC $RPC"; return 0; }
	local cmd port host_port ip
	cmd=$(docker inspect --format '{{json .Config.Cmd}} {{json .Args}}' "$CONTAINER") || die "no container $CONTAINER"
	port=$(printf '%s' "$cmd" | sed -n 's/.*--rpc-port[= ]\([0-9][0-9]*\).*/\1/p' | head -1)
	port=${port:-$DEFAULT_RPC_PORT}
	host_port=$({ docker port "$CONTAINER" "$port/tcp" 2>/dev/null || true; } | sed -n 's/^\(0\.0\.0\.0\|127\.0\.0\.1\):\([0-9][0-9]*\)$/\2/p' | head -1)
	if [ -n "$host_port" ]; then
		RPC="http://127.0.0.1:$host_port"
	else
		ip=$(docker inspect --format '{{range .NetworkSettings.Networks}}{{.IPAddress}} {{end}}' "$CONTAINER" | awk '{print $1}')
		[ -n "$ip" ] || die "cannot find how to reach the RPC of $CONTAINER (no published port, no container address). Give --rpc <url>"
		RPC="http://$ip:$port"
	fi
	say "node: container $CONTAINER, RPC $RPC"
}

check_chain() {
	local genesis spec health
	genesis=$(rpc chain_getBlockHash '[0]' | hex_result)
	if [ "$genesis" != "$MAINNET_GENESIS" ]; then
		[ -n "$DEV" ] || die "this node is not on Cere Mainnet (genesis $genesis)"
		say "WARNING (--dev): not Cere Mainnet (genesis $genesis); the Polkadot.js link below points at Mainnet" >&2
	fi
	spec=$(rpc state_getRuntimeVersion '[]' | sed -n 's/.*"specVersion":\([0-9][0-9]*\).*/\1/p')
	[ -n "$spec" ] || die "cannot read the runtime version from the node"
	[ "$spec" -ge "$MIN_SPEC_VERSION" ] || die "the node's best block runs runtime $spec; this key needs $MIN_SPEC_VERSION or higher. If the node is still syncing, wait until it has caught up"
	health=$(rpc system_health '[]')
	case "$health" in *'"isSyncing":true'*) die "the node is still syncing: wait until it has caught up, then run this again" ;; esac
	say "runtime $spec, node in sync"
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

next_keys() {
	# STASH_PUBLIC -> its Session::NextKeys as hex (no 0x), or nothing
	local pub=${1#0x} page start="" key="" all
	printf '%s' "$pub" | grep -qE '^[0-9a-f]{64}$' || die "no public key to look up"
	while :; do
		page=$(rpc state_getKeysPaged "[\"$NEXT_KEYS_PREFIX\",$KEYS_PAGE_SIZE${start:+,\"$start\"}]")
		all=$(printf '%s' "$page" | grep -o '"0x[0-9a-f]*"' | tr -d '"' || true)
		key=$(printf '%s\n' "$all" | grep -i "$pub\$" | head -1 || true)
		[ -n "$key" ] && break
		[ "$(printf '%s\n' "$all" | grep -c .)" -lt "$KEYS_PAGE_SIZE" ] && return 0
		start=$(printf '%s\n' "$all" | tail -1)
	done
	rpc state_getStorage "[\"$key\"]" | hex_result | sed 's/^0x//'
}

key_at() { printf '0x%s' "${1:$(($2 * KEY_HEX_LEN)):$KEY_HEX_LEN}"; }

has_key() {
	# PUBLIC TYPE -> true/false: does the node's keystore hold it
	rpc author_hasKey "[\"$1\",\"$2\"]"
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
	if command -v timeout >/dev/null 2>&1; then
		lines=$({ timeout "$SIGNER_LOG_TIMEOUT" docker logs --since "$SIGNER_LOG_WINDOW" --tail "$SIGNER_LOG_TAIL" "$CONTAINER" 2>&1; } \
			| sed -n 's/.*Pre-sealed block for proposal at \([0-9][0-9]*\)\. Hash now \(0x[0-9a-f]\{64\}\).*/\1 \2/p') || rc=$?
	else
		lines=$({ docker logs --since "$SIGNER_LOG_WINDOW" --tail "$SIGNER_LOG_TAIL" "$CONTAINER" 2>&1; } \
			| sed -n 's/.*Pre-sealed block for proposal at \([0-9][0-9]*\)\. Hash now \(0x[0-9a-f]\{64\}\).*/\1 \2/p') || rc=$?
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
	keys=$(next_keys "$pub") || exit 1
	[ -n "$keys" ] || die "$STASH has no session keys on chain: give the stash address you validate with (6…)"
	[ "${#keys}" -eq $((KEY_COUNT * KEY_HEX_LEN)) ] || die "$STASH has session keys of an unexpected length (${#keys} hex characters)"
	i=0
	for t in gran babe imon audi; do
		[ "$(has_key "$(key_at "$keys" $i)" "$t")" = true ] \
			|| die "this node does not hold the current $t key of $STASH: this is not the node of that stash (or not its stash address). Nothing was changed"
		i=$((i + 1))
	done
	printf '%s' "$keys"
}

rotate() {
	find_rpc
	check_chain
	local keys fifth blob i t name call
	keys=$(current_keys)
	say "stash $STASH: this node holds its current block-production keys"
	local status
	status=$(signer_status)
	case "$status" in
		sealed*) say "this node produces blocks for $STASH (it sealed block #${status#sealed })" ;;
		*) die "$(signer_problem "$status"). Nothing was changed" ;;
	esac
	fifth=$(key_at "$keys" 4)
	if [ "$(has_key "$fifth" 'cer!')" = true ]; then
		say ""
		say "Nothing to do: the stash's ddcVerification key on chain ($fifth) is already in this node's keystore."
		say "Run: sudo bash $0 check --stash $STASH"
		exit 0
	fi

	say "asking the node for a new set of session keys (author_rotateKeys)"
	blob=$(rpc author_rotateKeys '[]' | hex_result)
	blob=${blob#0x}
	printf '%s' "$blob" | grep -qE '^[0-9a-f]+$' || die "unexpected answer from author_rotateKeys"
	[ "${#blob}" -eq $((KEY_COUNT * KEY_HEX_LEN)) ] \
		|| die "the node made $(( ${#blob} / KEY_HEX_LEN )) keys, not $KEY_COUNT: its best block runs an older runtime. Nothing to submit"
	[ "$(rpc author_hasSessionKeys "[\"0x$blob\"]")" = true ] || die "the node's keystore does not hold the new keys. Nothing to submit"
	set -- $KEY_TYPES
	i=0
	for t in "$@"; do
		[ "$(has_key "$(key_at "$blob" $i)" "$t")" = true ] || die "the node's keystore does not hold the new $t key. Nothing to submit"
		i=$((i + 1))
	done

	call="0x${SET_KEYS_CALL_PREFIX}${blob}${EMPTY_PROOF}"
	say ""
	say "The node made five new session keys and holds them in its keystore (public keys):"
	i=0
	for name in $KEY_NAMES; do
		say "    $name: $(key_at "$blob" $i)"
		i=$((i + 1))
	done
	say ""
	say "Sign this session.setKeys call with the stash $STASH:"
	say ""
	say "    $APPS_URL#/extrinsics/decode/$call"
	say ""
	say "In Polkadot.js Apps the link opens Developer > Extrinsics > Decode: it must show session.setKeys with the five keys"
	say "above and proof 0x. Choose the stash account, open the Submission tab and Submit Transaction."
	say "Call data, if you prefer to paste it: $call"
	say ""
	say "Then, after the next session change: sudo bash $0 check --stash $STASH"
	say "Only public keys were printed. No transaction was submitted."
}

check() {
	find_rpc
	check_chain
	local keys fifth held queued active listed verifying
	keys=$(current_keys)
	local status block=""
	status=$(signer_status)
	case "$status" in
		sealed*) block=${status#sealed }; say "this node produces blocks for $STASH (it sealed block #$block)" ;;
		*) say "WARNING: $(signer_problem "$status"). The answers below are about THIS node's keystore." ;;
	esac
	fifth=$(key_at "$keys" 4)
	held=$(has_key "$fifth" 'cer!')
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
		say "Next: run this check on the node that produces blocks for $STASH, and rotate only there."
	elif [ -z "$block" ]; then
		say "Next: see the WARNING at the top, then run check again."
	elif [ "$held" != true ]; then
		say "Next: the key on chain is not this node's. Run: sudo bash $0 rotate --stash $STASH, and sign the call it prints."
	elif [ "$verifying" = yes ]; then
		say "Done: this validator takes part in DDC verification."
	elif [ "$listed" = yes ]; then
		say "Next: wait for the next session change (sessions last 4 hours); it starts verifying then."
	elif [ "$active" = yes ] || [ "$queued" = yes ]; then
		say "Next: Cere adds the key to the inspector whitelist. It is in use from the next session after that."
	else
		say "Next: wait for the next session change (sessions last 4 hours), then run check again."
	fi
}

CMD="${1:-}"
[ $# -gt 0 ] && shift
STASH="" CONTAINER="" RPC="" DEV=""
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
	rotate|check) [ -n "$STASH" ] || { usage; die "give --stash <your stash address>"; }; "$CMD" ;;
	*) usage; exit 2 ;;
esac
