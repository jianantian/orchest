#!/usr/bin/env bash
# Build a standalone downstream consumer. Reuse the public-API integration tests.
set -euo pipefail
out=$(cd "${1:?candidate directory}" && pwd)
src="$out/source/crates"
here=$(cd "$(dirname "$0")" && pwd)
version=$(node -p 'require(process.argv[1]).version' "$out/source/package.json")
mkdir -p "$out/rust/examples" "$out/rust/tests/fixtures" "$out/rust/src/bin"
cp "$out/source/examples/rust/resilience/host_diagnostics.rs" "$out/rust/examples/"
cp "$here/inspect.rs" "$out/rust/src/bin/"
cd "$out/rust"
cat > Cargo.toml <<TOML
[workspace]
[package]
name = "sdk-consumer"
edition = "2021"
version = "0.0.0"
[features]
default = ["sqlite-session", "http", "atif", "session-evidence"]
atif = ["orchest/atif"]
session-evidence = ["orchest/session-evidence"]
sqlite-session = ["orchest/sqlite-session"]
http = ["orchest-provider/http"]
[dependencies]
orchest = { version = "=$version" }
orchest-protocol = "=$version"
orchest-storage = "=$version"
orchest-provider = { version = "=$version", features = ["stream", "visual"] }
serde_json = "1"
serde = { version = "1", features = ["derive"] }
async-trait = "0.1"
tokio = { version = "1", features = ["full"] }
tempfile = "3"
uuid = { version = "1", features = ["v4"] }
rusqlite = { version = "0.39", features = ["bundled"] }
TOML
cp -R "$src"/orchest/tests/{model_failure.rs,tool_rejection.rs,skill_access.rs,host_controls.rs,host_completion.rs,model_attempt.rs,model_attempt,trajectory.rs,committed_results.rs,structured_completion.rs,durable_approval.rs,approval_recovery.rs,approval_recovery,approval_support,protocol_mcp.rs} tests/
cp -R "$src"/orchest/tests/fixtures/{approval,sdk-runtime-events.json} tests/fixtures/
cp -R "$src"/orchest-provider/tests/{discovery.rs,chat_routes.rs,model_protocols.rs,model_protocols} tests/
cp "$out/source/Cargo.lock" Cargo.lock
consumer() { cargo --offline --config "$out/mirror.toml" "$@"; }
consumer tree > "$out/rust.tree"
python3 "$here/check-lock.py" "$out" Cargo.lock rust
consumer build --locked --bin inspect
cp "${CARGO_TARGET_DIR:-target}/debug/inspect" "$out/inspect"
consumer test --locked
consumer test --locked --example host_diagnostics
export ORCHEST_TEST_PYTHON="$out/venv/bin/python" ORCHEST_TEST_NODE="$out/node/node_modules/orchest-sdk"
consumer test --locked --test approval_recovery --test committed_results -- --ignored --exact cross_language cross_language_denied cross_language_results
