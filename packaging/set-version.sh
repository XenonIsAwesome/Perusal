#!/usr/bin/env bash
# Writes a release version into the working tree (CI only, never committed): set-version.sh 1.2.3-rc.1
set -euo pipefail
cd "$(dirname "$0")/.."
V=$1
# the workspace version feeds the binary, the deb and the rpm
sed -i "s/^version = \".*\"/version = \"$V\"/" Cargo.toml
grep -m1 '^version' Cargo.toml
# browser extension versions must be plain numbers
sed -i "s/\"version\": \"[^\"]*\"/\"version\": \"${V%%-*}\"/" extension/manifest.base.json
grep '"version"' extension/manifest.base.json
