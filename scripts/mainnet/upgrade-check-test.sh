#!/usr/bin/env bash
# Tests for the parts of upgrade-check.sh that never need a node. Run: bash upgrade-check-test.sh
set -u
readonly SCRIPT="$(dirname "$0")/upgrade-check.sh"
readonly KEY_A=00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff
readonly KEY_B=ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100
readonly PASSWORD=Zz9-not-a-real-password
# sorts away from its flag: after "--x" in C, before "--node-key" where punctuation is ignored
readonly KEY_FIRST=0000000000000000000000000000000000000000000000000000000000000001

for f in command_words secret_words mask_words command_drift; do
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
[ "$failures" -eq 0 ] && echo "all passed"
[ "$failures" -eq 0 ]
