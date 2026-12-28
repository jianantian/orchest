#!/usr/bin/env bash
# Exercise the published SDK in a fresh consumer, outside the Rust workspace.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
tests="$here/../../crates/orchest/tests"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
unset PYTHONPATH PYTHONHOME NODE_PATH PYTHONOPTIMIZE
uv venv --python 3.12 .venv
export ORCHEST_TEST_PYTHON="$PWD/.venv/bin/python"
uv pip install --python "$ORCHEST_TEST_PYTHON" 'orchest-py==0.8.0'
echo '{"private":true}' > package.json
npm install --ignore-scripts --no-audit --no-fund --include=optional --save-exact orchest-sdk@0.8.0
export ORCHEST_TEST_NODE="$PWD/node_modules/orchest-sdk"
"$ORCHEST_TEST_PYTHON" -c 'import orchest, importlib.metadata as m; assert m.version("orchest-py") == "0.8.0"'
node -e 'require("orchest-sdk"); require("node:assert/strict").equal(require("./node_modules/orchest-sdk/package.json").version,"0.8.0")'

mkdir tests
cp -R "$tests"/{host_controls.rs,host_completion.rs,atomic_completion.rs,committed_results.rs,durable_approval.rs,approval_support} tests/
cat > Cargo.toml <<'TOML'
[workspace]
[package]
name = "sdk-maturity"
version = "0.0.0"
edition = "2021"

[features]
default = ["sqlite-session"]
sqlite-session = ["orchest/sqlite-session"]

[dependencies]
orchest = "=0.8.0"
orchest-protocol = "=0.8.0"
async-trait = "0.1"
serde_json = "1"
tempfile = "3"
uuid = { version = "1", features = ["v4"] }
tokio = { version = "1", features = ["full"] }
TOML
cargo metadata --format-version 1 > resolved.json
"$ORCHEST_TEST_PYTHON" - <<'PY'
import json
from pathlib import Path
packages = [p for p in json.loads(Path("resolved.json").read_text())["packages"]
            if p["name"].split("-")[0] == "orchest"]
assert {"orchest", "orchest-protocol"} <= {p["name"] for p in packages}
for p in packages:
    assert p["source"] == "registry+https://github.com/rust-lang/crates.io-index", p["name"]
    assert p["version"] == "0.8.0", p["name"]
PY
# Run the cross-language SQLite test too. It is ignored in workspace-only runs.
cargo test --locked --tests -- --include-ignored
