#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$(cd "${1:?candidate directory}" && pwd)
fixture="$out/source/crates/orchest/tests/fixtures/sdk-runtime-events.json"
version=$(node -p 'require(process.argv[1]).version.replace("-rc.", "rc")' "$out/source/package.json")
work=$(mktemp -d "$out/upgrade.XXXXXXXX")
echo "$work"
for scenario in waiting corrected unknown deny cancel changed-policy; do
  dir="$work/$scenario"
  mkdir -m 700 "$dir"
  status=0
  "$out/old/bin/python" -I "$here/upgrade.py" seed "$scenario" "$dir" "$fixture" 0.4.0 || status=$?
  if [[ $scenario == unknown ]]; then test "$status" = 73; else test "$status" = 0; fi
  "$out/inspect" "$dir/db" > "$dir/rust.json"
  node "$here/inspect.cjs" "$out/node/node_modules/orchest-sdk" "$dir/db" > "$dir/node.json"
  "$out/venv/bin/python" -I "$here/upgrade.py" upgrade "$scenario" "$dir" "$fixture" "$version"
  "$out/inspect" "$dir/db" > "$dir/rust.json"
  node "$here/inspect.cjs" "$out/node/node_modules/orchest-sdk" "$dir/db" > "$dir/node.json"
  "$out/venv/bin/python" -I "$here/upgrade.py" check "$scenario" "$dir" "$fixture" "$version"
done
