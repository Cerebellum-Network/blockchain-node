#!/usr/bin/env bash
# Builds target/release/wbuild/cere-runtime/cere_runtime.compact.compressed.wasm in a pinned linux/amd64 container
# with fixed paths (/build, /cargo), packages from a fixed Debian snapshot and no caches. Run from the repository root:
#   scripts/mainnet/build-runtime.sh <image@digest> [cargo features]
# Private git dependencies: export GIT_CONFIG_COUNT/KEY_0/VALUE_0 (passed to the container by name only).
set -euo pipefail
image=$1
features=${2:-}
docker run --rm --platform linux/amd64 \
  -v "$PWD":/build -w /build \
  -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/build/target \
  -e CARGO_NET_GIT_FETCH_WITH_CLI=true \
  -e GIT_CONFIG_COUNT -e GIT_CONFIG_KEY_0 -e GIT_CONFIG_VALUE_0 \
  -e FEATURES="$features" \
  "$image" \
  bash -c 'set -euo pipefail
    [ "$(uname -m)" = x86_64 ] || { echo "the build must run on x86_64, not $(uname -m)"; exit 1; }
    { rustc -V; cargo -V; } > /build/toolchain.txt
    scripts/mainnet/pinned-apt.sh /build/toolchain.txt
    rustup target add wasm32-unknown-unknown && rustup component add rust-src
    cargo build --locked --release -p cere-runtime ${FEATURES:+--features "$FEATURES"}'
