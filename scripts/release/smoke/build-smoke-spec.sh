#!/usr/bin/env bash
# Builds smoke-2.raw.json and smoke-4.raw.json: local chains on the Cere Mainnet runtime (spec 73158) with
# dev keys only, for the release smoke test and the local upgrade network.
#
# The runtime is the v7.3.16 release asset. Its sha256 is pinned below; the same bytes are Mainnet's `:code`
# (length 1,847,225, blake2-256 0x113284359d1c23e282718c8806d2d61ec3f75b50048c2a77fbab1adc2a65393a, read at
# Mainnet block #28,199,608, 0xa92f3c33b84130a4e8e0fd0ad5d512f5e9ee7642d27d122aa54a5acccfaa1b55).
#
# Usage: build-smoke-spec.sh [--runtime <wasm>] [--out <dir>]
#   --runtime  use a local wasm instead of downloading the release asset (it must still match the pin)
#   --out      output directory (default: ./out)
# CHAIN_SPEC_BUILDER may point at a chain-spec-builder binary; it must be version 16.0.0.
set -euo pipefail

readonly RUNTIME_URL="https://github.com/Cerebellum-Network/blockchain-node/releases/download/v7.3.16/cere_runtime-v73158.compact.compressed.wasm"
readonly RUNTIME_SHA256="752f7b4f67ca5ec05c34e10ed1ba7ee7cd90e0757d768553e91ae8271c5349cb"
readonly CHAIN_SPEC_BUILDER_VERSION="16.0.0"
readonly CHAIN_NAME="Cere Smoke"
# Any id not starting with `cere_dev` runs on the cere (Mainnet) runtime: node/service picks cere-dev only
# for ids starting with `cere_dev` (IdentifyVariant::is_cere_dev) and the cere runtime otherwise.
readonly CHAIN_ID="cere_smoke"
readonly PROTOCOL_ID="cere-smoke"
readonly PROPERTIES="tokenSymbol=CERE,tokenDecimals=10,ss58Format=54"
readonly VALIDATOR_COUNTS=(2 4)

here="$(cd "$(dirname "$0")" && pwd)"
runtime=""
out="./out"
while [ $# -gt 0 ]; do
	case "$1" in
		--runtime) runtime="$2"; shift 2 ;;
		--out) out="$2"; shift 2 ;;
		*) echo "unknown option: $1" >&2; exit 2 ;;
	esac
done

sha256_of() {
	if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | awk '{print $1}'
	else shasum -a 256 "$1" | awk '{print $1}'; fi
}

mkdir -p "$out"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

if [ -z "$runtime" ]; then
	runtime="$work/cere_runtime-v73158.compact.compressed.wasm"
	curl -fsSL -o "$runtime" "$RUNTIME_URL"
fi
actual_sha="$(sha256_of "$runtime")"
if [ "$actual_sha" != "$RUNTIME_SHA256" ]; then
	echo "refusing: runtime sha256 is $actual_sha, pinned $RUNTIME_SHA256" >&2
	exit 1
fi
echo "runtime sha256 $actual_sha (pinned)"

csb="${CHAIN_SPEC_BUILDER:-}"
if [ -z "$csb" ]; then
	cargo install staging-chain-spec-builder --version "$CHAIN_SPEC_BUILDER_VERSION" --locked --root "$work/tools" >&2
	csb="$work/tools/bin/chain-spec-builder"
fi
csb_version="$("$csb" --version | awk '{print $2}')"
if [ "$csb_version" != "$CHAIN_SPEC_BUILDER_VERSION" ]; then
	echo "refusing: chain-spec-builder is $csb_version, need $CHAIN_SPEC_BUILDER_VERSION" >&2
	exit 1
fi

for n in "${VALIDATOR_COUNTS[@]}"; do
	plain="$work/smoke-$n.json"
	"$csb" -c "$plain" create -n "$CHAIN_NAME" -i "$CHAIN_ID" -t local --properties "$PROPERTIES" \
		-r "$runtime" patch "$here/smoke-patch-$n.json" >/dev/null
	jq --arg p "$PROTOCOL_ID" '.protocolId = $p' "$plain" > "$plain.tmp" && mv "$plain.tmp" "$plain"
	"$csb" -c "$out/smoke-$n.raw.json" convert-to-raw "$plain" >/dev/null
	echo "wrote $out/smoke-$n.raw.json"
done

(cd "$out" && for n in "${VALIDATOR_COUNTS[@]}"; do
	printf '%s  %s\n' "$(sha256_of "smoke-$n.raw.json")" "smoke-$n.raw.json"
done) > "$out/SHA256SUMS"
cat "$out/SHA256SUMS"
