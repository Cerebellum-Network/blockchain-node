#!/usr/bin/env bash
# Tests for the parts of upgrade-check.sh that never need a node. Run: bash upgrade-check-test.sh
set -u
readonly SCRIPT="$(dirname "$0")/upgrade-check.sh"
readonly KEY_A=00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff
readonly KEY_B=ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100
readonly PASSWORD=Zz9-not-a-real-password
# sorts away from its flag: after "--x" in C, before "--node-key" where punctuation is ignored
readonly KEY_FIRST=0000000000000000000000000000000000000000000000000000000000000001

for f in command_words secret_words mask_words command_drift env_file_value compose_service_block expand_vars compose_command database_passed drop_removed_no_telemetry; do
	def=$(awk -v f="$f() {" '$0 == f { p = 1 } p { print } p && $0 == "}" { exit }' "$SCRIPT")
	[ -n "$def" ] || { echo "FAIL: $f not found in $SCRIPT"; exit 1; }
	eval "$def"
done

failures=0
check() { # name running rendered expected-substring
	local out
	out=$(command_drift "$(command_words "$2")" "$(command_words "$3")")
	if printf '%s' "$out" | grep -Fq -e "$KEY_A" -e "$KEY_B" -e "$PASSWORD" -e "$KEY_FIRST"; then
		echo "FAIL $1: a secret is printed: $out"; failures=$((failures + 1))
	elif ! printf '%s' "$out" | grep -Fq -- "$4"; then
		echo "FAIL $1: expected '$4' in: $out"; failures=$((failures + 1))
	else
		echo "ok   $1"
	fi
}

for locale in C en_US.UTF-8; do
	export LC_ALL=$locale
	check "$locale: a removed flag is named" "--a --pruning archive --b" "--a --b" "only in the running one: --pruning archive"
	check "$locale: reordered words" "--a --b" "--b --a" "different order"
	check "$locale: an added flag beside an unchanged key" "--node-key $KEY_A --a" "--a --x 1 --node-key $KEY_A" "Only in the new command: --x 1"
	check "$locale: a changed key" "--a --node-key $KEY_A" "--a --node-key $KEY_B" "Only in the new command: <redacted>"
	check "$locale: keys in --flag=value form" "--node-key=$KEY_A --a" "--node-key=$KEY_B --x" "--node-key=<redacted>"
	check "$locale: several secrets" "--node-key $KEY_A --password $PASSWORD --a" "--node-key $KEY_B --password $PASSWORD --b" "<redacted>"
	check "$locale: a key that sorting moves away from its flag" "--a" "--a --node-key $KEY_FIRST --x 1" "<redacted>"
done
# rendering the compose command: one-line, YAML block (archive-1's shape) and YAML list forms
fixtures=$(mktemp -d)
trap 'rm -rf "$fixtures"' EXIT
export LC_ALL=C
compose_file() { # NAME COMMAND-LINES -> path of a compose file with service node and that command
	printf 'services:\n  node:\n    image: cerebellumnetwork/pos-node:${VERSION}\n%s\n    volumes:\n      - ./data:/data\n' "$2" > "$fixtures/$1.yml"
	printf '%s' "$fixtures/$1.yml"
}
env_file() { # NAME CUSTOM_PARAMETERS -> path of an env file
	printf 'VERSION=8.8.0\nLOG_LEVEL=info\nNODE_NAME=archive-1\nSPEC_PATH=mainnet\nCUSTOM_PARAMETERS=%s\n' "$2" > "$fixtures/$1.env"
	printf '%s' "$fixtures/$1.env"
}
expect() { # name expected actual
	if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: expected [$2], got [$3]"; failures=$((failures + 1)); fi
}
db() { # FILE ENV -> pass or fail, as pre_compose decides for --database rocksdb
	local cc form text items=""
	cc=$(compose_command "$1" node); form=${cc%%$'\t'*}; text=${cc#*$'\t'}
	[ "$form" = list ] && items="$text"
	text=$(printf '%s' "$text" | tr '\037' ' ' | tr -d "\"'")
	if database_passed rocksdb "$2" "$text" "$items"; then echo pass; else echo fail; fi
}
block='    command: |-
        /usr/local/bin/cere
            --base-path /data
            -l "${LOG_LEVEL}"
            --name "${NODE_NAME}"
            --chain /cereio/spec-data/${SPEC_PATH}/customSpecRaw.json
            --telemetry-url '"'"'wss://telemetry.polkadot.io/submit/ 0'"'"'
            --rpc-port 9944 --unsafe-rpc-external
            ${CUSTOM_PARAMETERS}
             --pruning archive --rpc-methods=unsafe'
f=$(compose_file block "$block")
expect "block: form" block "$(compose_command "$f" node | cut -f1)"
rendered=$(expand_vars "$(compose_command "$f" node | cut -f2 | tr -d "\"'")" "$(env_file b1 '--database rocksdb')")
# the arguments compose gives the container for this block (it splits the rendered string into words)
docker_args='/usr/local/bin/cere --base-path /data -l info --name archive-1 --chain /cereio/spec-data/mainnet/customSpecRaw.json --telemetry-url wss://telemetry.polkadot.io/submit/ 0 --rpc-port 9944 --unsafe-rpc-external --database rocksdb --pruning archive --rpc-methods=unsafe'
expect "block: renders the arguments compose passes" "$(command_words "$docker_args" | tr '\n' ' ')" "$(command_words "$rendered" | tr '\n' ' ')"
expect "block: --database from CUSTOM_PARAMETERS" pass "$(db "$f" "$(env_file b2 '--database rocksdb')")"
expect "block: no --database" fail "$(db "$f" "$(env_file b3 '')")"
f=$(compose_file block-inline "${block/            \$\{CUSTOM_PARAMETERS\}/            --database rocksdb}")
expect "block: --database written in the block" pass "$(db "$f" "$(env_file b4 '')")"
f=$(compose_file folded '    command: >-
      /usr/local/bin/cere --base-path /data
      ${CUSTOM_PARAMETERS}')
expect "folded block: --database from CUSTOM_PARAMETERS" pass "$(db "$f" "$(env_file b5 '--database rocksdb')")"
f=$(compose_file flow '    command: ["/usr/local/bin/cere", "--base-path", "/data", "--database", "rocksdb"]')
expect "flow list: form" list "$(compose_command "$f" node | cut -f1)"
expect "flow list: --database as two items" pass "$(db "$f" "$(env_file l1 '')")"
f=$(compose_file flow-custom '    command: ["/usr/local/bin/cere", "--base-path", "/data", "${CUSTOM_PARAMETERS}"]')
expect "flow list: CUSTOM_PARAMETERS is one argument, not a flag and a value" fail "$(db "$f" "$(env_file l2 '--database rocksdb')")"
f=$(compose_file seq '    command:
      - /usr/local/bin/cere
      - --base-path
      - /data
      - --database=rocksdb')
expect "block sequence: --database=rocksdb" pass "$(db "$f" "$(env_file l3 '')")"
expect "block sequence: no --database" fail "$(db "$(compose_file seq2 '    command:
      - /usr/local/bin/cere
      - --base-path
      - /data')" "$(env_file l4 '')")"
f=$(compose_file line '    command: bash -c "/usr/local/bin/cere --base-path /data --node-key ${NODE_KEY} ${CUSTOM_PARAMETERS}"')
expect "one line: form" line "$(compose_command "$f" node | cut -f1)"
expect "one line: --database from CUSTOM_PARAMETERS" pass "$(db "$f" "$(env_file s1 '--database rocksdb')")"
expect "one line: no --database" fail "$(db "$f" "$(env_file s2 '')")"

# a recreate may drop --no-telemetry; nothing else changes the comparison
nt() { command_words "$(drop_removed_no_telemetry "$1" "$2")"; }
expect "--no-telemetry dropped by the recreate" "$(command_words "--a --b")" "$(nt "--a --no-telemetry --b" "--a --b")"
expect "--no-telemetry at the end, dropped" "$(command_words "--a")" "$(nt "--a --no-telemetry" "--a")"
expect "--no-telemetry kept by the recreate" "$(command_words "--a --no-telemetry")" "$(nt "--a --no-telemetry" "--a --no-telemetry")"
expect "a longer flag is not --no-telemetry" "$(command_words "--a --no-telemetry-x")" "$(nt "--a --no-telemetry-x" "--a")"

[ "$failures" -eq 0 ] && echo "all passed"
[ "$failures" -eq 0 ]
