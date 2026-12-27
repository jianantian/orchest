#!/usr/bin/env bash
# Replay only the synthetic test stream. Never export live events here.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export ORCHEST_PREVIEW_TRACE="$work/trace.json"
cargo test --locked -p orchest --test message_preview
cd examples/message-preview
python3 -B - <<'PY'
import json, os
from preview import Preview

with open(os.environ["ORCHEST_PREVIEW_TRACE"], encoding="utf-8") as f:
    for name, rows in json.load(f).items():
        preview = Preview()
        for index, (event, expected) in enumerate(rows):
            actual = preview.clear() if event is None else preview.observe(event)
            if actual != expected:
                raise AssertionError((name, index, expected, actual))
        print("Python", name, len(rows))
PY
node <<'JS'
const assert = require("node:assert/strict");
const { Preview } = require("./preview.cjs");
const traces = JSON.parse(require("node:fs").readFileSync(process.env.ORCHEST_PREVIEW_TRACE, "utf8"));
for (const [name, rows] of Object.entries(traces)) {
  const preview = new Preview();
  rows.forEach(([event, expected], i) => {
    const actual = event === null ? preview.clear() : preview.observe(event);
    assert.deepEqual(actual, expected, name + " row " + i);
  });
  console.log("Node", name, rows.length);
}
JS
