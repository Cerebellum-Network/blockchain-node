#!/usr/bin/env bash
# Builds the Mainnet release runtime with the locked dependencies and prints what is needed to freeze it:
# the blake2-256 of the bytes set_code submits, its version, its host-function imports and the sha256
# of the dac.wasm it embeds. Refuses to build unless Cargo.lock pins ddc-dac-host at DAC_HOST_REV.
set -euo pipefail

DAC_HOST_REV="${DAC_HOST_REV:-6511aa81a45d4c539411fd29db734a26ac29f67f}"
LOCK="${LOCK:-Cargo.lock}"
TARGET_DIR="${CARGO_TARGET_DIR:-target}"
WBUILD="$TARGET_DIR/release/wbuild/cere-runtime"

sources=$(awk '/^name = "ddc-dac-host"$/ {getline; getline; print}' "$LOCK")
count=$(printf '%s\n' "$sources" | grep -c '^source = ' || true)
if [ "$count" -ne 1 ]; then
  echo "FAIL: $LOCK holds $count ddc-dac-host packages, expected 1" >&2
  exit 1
fi
case "$sources" in
  *"#$DAC_HOST_REV\"") echo "ddc-dac-host locked at $DAC_HOST_REV" ;;
  *) echo "FAIL: ddc-dac-host is not locked at $DAC_HOST_REV: $sources" >&2; exit 1 ;;
esac

if [ "${SKIP_BUILD:-}" != "1" ]; then
  cargo build --release --locked -p cere-runtime
fi

checkout=$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/git/checkouts/ddc-dac-host-*/"${DAC_HOST_REV:0:7}" | head -1)
python3 "$(dirname "$0")/hw_inspect.py" \
  --submitted "$WBUILD/cere_runtime.compact.compressed.wasm" \
  --compact "$WBUILD/cere_runtime.compact.wasm" \
  --dac-wasm "$checkout/src/dac.wasm" \
  ${EXPECT_DAC_SHA256:+--expect-dac-sha256 "$EXPECT_DAC_SHA256"}
