#!/usr/bin/env bash
# Builds target/release/wbuild/cere-runtime/cere_runtime.compact.compressed.wasm in a pinned container with fixed
# paths (/build, /cargo) and no caches, so anyone gets the same bytes. Run from the repository root:
#   scripts/mainnet/build-runtime.sh <image@digest> [cargo features]
# Private git dependencies: export GIT_CONFIG_COUNT/KEY_0/VALUE_0 (passed to the container by name only).
set -euo pipefail
image=$1
features=${2:-}
docker run --rm \
  -v "$PWD":/build -w /build \
  -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/build/target \
  -e CARGO_NET_GIT_FETCH_WITH_CLI=true \
  -e GIT_CONFIG_COUNT -e GIT_CONFIG_KEY_0 -e GIT_CONFIG_VALUE_0 \
  -e FEATURES="$features" \
  "$image" \
  bash -c 'set -euo pipefail
    apt-get -qq update && apt-get -qq install -y --no-install-recommends protobuf-compiler clang libclang-dev
    rustup target add wasm32-unknown-unknown && rustup component add rust-src
    { rustc -V; cargo -V; } > /build/toolchain.txt
    cargo build --locked --release -p cere-runtime ${FEATURES:+--features "$FEATURES"}'
