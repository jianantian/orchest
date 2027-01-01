#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
cargo build --locked -p orchest --example protocol_audit --message-format=json-render-diagnostics |
    python3 -c 'import json, sys
for line in sys.stdin:
    event = json.loads(line)
    if event.get("executable") and event["target"]["name"] == "protocol_audit":
        print(event["executable"])' > "$out/path"
python3 scripts/protocol-audit/audit.py "$out" "$(cat "$out/path")"
python3 -B scripts/protocol-audit/routing.py "$(cat "$out/path")"
