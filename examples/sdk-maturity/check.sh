#!/usr/bin/env bash
# Exercise the published SDK in a fresh consumer, outside the Rust workspace.
set -euo pipefail
if [[ $# -gt 1 || ($# -eq 1 && $1 != --guides) ]]; then
    echo "usage: bash check.sh [--guides]" >&2
    exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
tests="$here/../../crates/orchest/tests"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
unset PYTHONPATH PYTHONHOME NODE_PATH PYTHONOPTIMIZE
unset ORCHEST_APPROVAL_POINT ORCHEST_APPROVAL_DIR ORCHEST_APPROVAL_READY
export NO_PROXY="${NO_PROXY:-},127.0.0.1,localhost" no_proxy="${no_proxy:-},127.0.0.1,localhost"
uv venv --python 3.12 .venv
export ORCHEST_TEST_PYTHON="$PWD/.venv/bin/python"
echo '{"private":true}' > package.json
# Use the independent candidate registry only when explicitly requested.
if [[ -n ${ORCHEST_CANDIDATE_DIR:-} ]]; then
    candidate=$ORCHEST_CANDIDATE_DIR
    [[ $(cat "$candidate/VERSION") == 0.11.0 ]]
    (cd "$candidate/packages" && shasum -a 256 -c ../SHA256SUMS)
    mkdir .cargo
    cp "$candidate/mirror.toml" .cargo/config.toml
    cp "$candidate/source/Cargo.lock" Cargo.lock
    uv pip install --python "$ORCHEST_TEST_PYTHON" --no-index "$candidate"/packages/*.whl
    node_sdk=("$candidate"/packages/*.tgz)
else
    uv pip install --python "$ORCHEST_TEST_PYTHON" 'orchest-py==0.11.0'
    node_sdk=(orchest-sdk@0.11.0)
fi
npm install --ignore-scripts --no-audit --no-fund --include=optional --save-exact \
    "${node_sdk[@]}" typescript@7.0.2 @types/node@26.6.2
export ORCHEST_TEST_NODE="$PWD/node_modules/orchest-sdk"
"$ORCHEST_TEST_PYTHON" -c 'import orchest, importlib.metadata as m; assert m.version("orchest-py") == "0.11.0"'
node -e 'require("orchest-sdk"); require("node:assert/strict").equal(require("./node_modules/orchest-sdk/package.json").version,"0.11.0")'

cp "$here"/{delivery.ts,delivery.py,delivery.rs,feedback.rs,feedback_window.rs,atomic.ts,atomic.py,atomic.rs,check.py,handoff.rs,handoff.py} .
cp "$here"/{feedback_report.py,feedback_pull.py,feedback_demo.py,test_feedback_report.py,test_feedback_pull.py} .
cp "$here"/../../scripts/protocol-audit/{audit.py,probe.rs,routing.py} .
mkdir -p tests/fixtures
cp -R "$tests"/fixtures/{approval,sdk-runtime-events.json} tests/fixtures/
./node_modules/.bin/tsc --strict --target es2022 --module node16 --types node delivery.ts atomic.ts
cp "$tests"/{host_controls.rs,host_completion.rs,atomic_completion.rs,committed_results.rs} tests/
cp -R "$tests"/{durable_approval.rs,approval_support,approval_recovery.rs,approval_recovery} tests/
cat > Cargo.toml <<'TOML'
[workspace]
[package]
name = "sdk-maturity"
version = "0.0.0"
edition = "2021"

[[bin]]
name = "delivery"
path = "delivery.rs"

[[bin]]
name = "atomic"
path = "atomic.rs"

[[bin]]
name = "handoff"
path = "handoff.rs"

[[bin]]
name = "protocol_audit"
path = "probe.rs"

[features]
default = ["sqlite-session"]
sqlite-session = ["orchest/sqlite-session"]

[dependencies]
orchest = { version = "=0.11.0", features = ["atif"] }
orchest-protocol = "=0.11.0"
orchest-provider = { version = "=0.11.0", features = ["llm"] }
async-trait = "0.1"
serde_json = "1"
tempfile = "3"
uuid = { version = "1", features = ["v4"] }
rusqlite = { version = "0.39", features = ["bundled"] }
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
    assert p["version"] == "0.11.0", p["name"]
PY
# Include installed-package recovery and readback cases ignored in workspace runs.
cargo test --locked --tests -- --include-ignored
cargo build --locked --bins --message-format=json > build.jsonl
"$ORCHEST_TEST_PYTHON" -m unittest test_feedback_report test_feedback_pull
"$ORCHEST_TEST_PYTHON" feedback_demo.py
"$ORCHEST_TEST_PYTHON" check.py
"$ORCHEST_TEST_PYTHON" handoff.py
"$ORCHEST_TEST_PYTHON" routing.py
if [[ ${1:-} == --guides ]]; then
    cp "$here/guides.py" .
    "$ORCHEST_TEST_PYTHON" guides.py "$here/../.."
fi
