#!/usr/bin/env bash
# Test the same public contracts outside this workspace against a registry package.
set -euo pipefail
cd "$(dirname "$0")"
version=${1:?supply the exact published version}
shift
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]] || exit 2
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp -R src tests "$tmp/"
cp ../../../Cargo.lock "$tmp/"
cat Cargo.toml - > "$tmp/Cargo.toml" <<TOML

[workspace]
[workspace.package]
edition = "2021"
rust-version = "1.87"
[workspace.dependencies]
orchest = "=$version"
TOML
cd "$tmp"
# Source replacement and workspace builds must not race in one target directory.
export CARGO_TARGET_DIR="$PWD/target"
export CARGO_PROFILE_DEV_DEBUG=0
export CARGO_INCREMENTAL=0
cargo "$@" test --test contract
cargo "$@" tree --locked -p orchest-session-contract --depth 1
