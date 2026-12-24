#!/usr/bin/env bash
# Run inside the pinned image: installs the build's system packages at exact versions from a fixed Debian snapshot,
# and appends their versions to the file given as $1.
set -euo pipefail
snapshot=20261201T000000Z
packages="protobuf-compiler=3.21.12-3+deb12u1 clang=1:14.0-55.7~deb12u1 libclang-dev=1:14.0-55.7~deb12u1"
rm -f /etc/apt/sources.list.d/*
{
  echo "deb [check-valid-until=no] http://snapshot.debian.org/archive/debian/${snapshot} bookworm main"
  echo "deb [check-valid-until=no] http://snapshot.debian.org/archive/debian/${snapshot} bookworm-updates main"
  echo "deb [check-valid-until=no] http://snapshot.debian.org/archive/debian-security/${snapshot} bookworm-security main"
} > /etc/apt/sources.list
apt-get -qq update
# shellcheck disable=SC2086
apt-get -qq install -y --no-install-recommends $packages
echo "debian_snapshot=${snapshot}" >> "$1"
dpkg-query -W protobuf-compiler clang libclang-dev >> "$1"
