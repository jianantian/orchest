#!/usr/bin/env bash
# Compile the same consumer outside the workspace for each published baseline.
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$work/target}"
for version in 0.6.0 0.8.0; do
    echo "Testing crates.io $version"
    mkdir "$work/$version"
    cp scripts/protocol-audit/{audit.py,probe.rs,routing.py} "$work/$version/"
    cat > "$work/$version/Cargo.toml" <<EOF
[workspace]
[package]
name = "self-hosted"
version = "0.0.0"
edition = "2021"

[[bin]]
name = "protocol_audit"
path = "probe.rs"

[dependencies]
orchest = "=$version"
orchest-provider = { version = "=$version", features = ["llm"] }
orchest-protocol = "=$version"
async-trait = "0.1"
serde_json = "1"
tokio = { version = "1", features = ["full"] }
EOF
    (
        cd "$work/$version"
        cargo metadata --format-version 1 | python3 -c '
import json, sys
for pkg in json.load(sys.stdin)["packages"]:
    if pkg["name"].split("-")[0] == "orchest":
        if (pkg["version"] != sys.argv[1] or
                pkg["source"] != "registry+https://github.com/rust-lang/crates.io-index"):
            sys.exit("Unexpected SDK dependency: " + pkg["id"])
' "$version"
        cargo build --locked --message-format=json-render-diagnostics > build.jsonl
        python3 -B routing.py | tee results.txt
    )
done
diff -u "$work/0.6.0/results.txt" "$work/0.8.0/results.txt"
