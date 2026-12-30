#!/usr/bin/env bash
# Checks which migrations the cere runtime wires, by reading runtime/cere/src/lib.rs.
#   unwired  (staging): neither the Executive's Migrations tuple nor pallet_migrations' Migrations
#                       names any of the Mainnet release migrations
#   release  (release/mainnet-*): the Executive's tuple is exactly RELEASE_TUPLE, in order; it names no
#                       Unreleased aggregate and no ddc-payouts migration; pallet_migrations' Migrations is ()
# Exits 1 on any mismatch.
set -euo pipefail

readonly LIB="${LIB:-runtime/cere/src/lib.rs}"
# module paths that only the Mainnet release migrations use
readonly RELEASE_MARKERS='session_keys::|mainnet_switch::|legacy_billing::|hold_reindex::|scheduler_cleanup::|v2_v7::|v1_v5::|v0_v3::'
readonly RELEASE_TUPLE='pallet_ddc_clusters_gov::migrations::EnsureNoOpenProposals<Runtime>
pallet_ddc_clusters::migrations::v8::MigrateToV8<Runtime>'
# the migrations runtime 80800 ran on Mainnet (ExecutedOnMainnet80800), which no later release may wire again
readonly FORBIDDEN_IN_RELEASE='Unreleased|pallet_ddc_payouts::migrations::|migrations::UpgradeSessionKeys|session_keys::|mainnet_switch::|legacy_billing::|hold_reindex::|scheduler_cleanup::|pool3_fix::|v2_v7::|v1_v5::|v0_v3::|clusters_gov::migrations::v1::|v4::MigrateToV4|RemoveUnbondedNodePairs|RemovePallet|Remove(ChainBridge|Erc721|Erc20|PoolWithdrawalFix)'

fail() { echo "FAIL: $*" >&2; exit 1; }

# the Executive's tuple: the top-level `type Migrations = (...);`, comment lines dropped, one entry per line
executive_tuple() {
	awk '/^type Migrations = \(/ { p = 1; next } p && /^\);/ { exit } p' "$LIB" |
		sed 's|//.*||' | tr -d ' \t\n' | tr ',' '\n' | grep -v '^$' || true
}

# pallet_migrations' Migrations outside benchmarks, as one line
mbm_list() {
	awk '/^impl polkadot_sdk::pallet_migrations::Config for Runtime/ { p = 1 }
		p && /#\[cfg\(not\(feature = "runtime-benchmarks"\)\)\]/ { q = 1; next }
		q { print; if ($0 ~ /;[[:space:]]*$/) exit }' "$LIB" | sed 's|//.*||' | tr -d ' \t\n'
}

grep -q '^	AllPalletsWithSystem,$' "$LIB" && grep -A1 '^	AllPalletsWithSystem,$' "$LIB" | grep -q '^	Migrations,$' ||
	fail "the Executive does not take the top-level Migrations tuple"

tuple=$(executive_tuple)
[ -n "$tuple" ] || fail "no top-level 'type Migrations = (' tuple found in $LIB"
mbm=$(mbm_list)
[ -n "$mbm" ] || fail "no pallet_migrations Migrations found in $LIB"

echo "Executive Migrations:"; printf '  %s\n' $tuple
echo "pallet_migrations Migrations: $mbm"

case "${1:-}" in
	unwired)
		if printf '%s\n' "$tuple" "$mbm" | grep -Eq "$RELEASE_MARKERS"; then
			fail "a Mainnet release migration is wired: $(printf '%s\n' "$tuple" "$mbm" | grep -E "$RELEASE_MARKERS" | tr '\n' ' ')"
		fi
		echo "OK: no Mainnet release migration is wired"
		;;
	release)
		[ "$tuple" = "$(printf '%s\n' "$RELEASE_TUPLE" | tr -d ' ')" ] ||
			fail "the Executive's tuple is not the release list; expected: $(printf '%s ' $RELEASE_TUPLE)"
		if printf '%s\n' "$tuple" | grep -Eq "$FORBIDDEN_IN_RELEASE"; then fail "the tuple names a forbidden migration"; fi
		[ "$mbm" = "typeMigrations=();" ] || fail "pallet_migrations' Migrations is not (): $mbm"
		echo "OK: the release tuple is wired exactly, and no multi-block migration is"
		;;
	*) echo "usage: $0 unwired|release" >&2; exit 2 ;;
esac
