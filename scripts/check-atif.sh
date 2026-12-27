#!/usr/bin/env bash
# Use only the temporary synthetic Rust fixture. No host session or provider.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export ORCHEST_ATIF_TEST_SOURCE="$work/cuts.jsonl"
cargo test --locked -p orchest-atif-example
"${ATIF_PYTHON:-python3}" -B -m unittest discover -s examples/atif -v
