#!/usr/bin/env bash
# usage: check-ddcp-rev.sh <contract Cargo.lock> <root Cargo.lock>
set -euo pipefail
src() {
  awk '/^\[\[package\]\]$/{n=""} /^name = "ddc-primitives"$/{n=1} n && /^source = /{print; n=""}' "$1"
}
a=$(src "$1"); b=$(src "$2")
[[ $(printf '%s\n' "$a" | grep -c .) -eq 1 && $(printf '%s\n' "$b" | grep -c .) -eq 1 ]] \
  || { echo "expected exactly one git ddc-primitives entry in each lock"; printf 'contract: %s\nroot:     %s\n' "$a" "$b"; exit 1; }
[[ "$a" == "$b" ]] || { printf 'ddc-primitives rev differs\ncontract: %s\nroot:     %s\n' "$a" "$b"; exit 1; }
echo "ok: $a"
