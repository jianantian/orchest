#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$(cd "${1:?candidate directory}" && pwd)
fixture="$out/source/crates/orchest/tests/fixtures/sdk-runtime-events.json"
version=$(node -p 'require(process.argv[1]).version.replace("-rc.", "rc")' "$out/source/package.json")
work=$(mktemp -d "$out/upgrade.XXXXXXXX")
echo "$work"
for baseline in 0.4.0 0.5.0 0.6.0 0.7.0 0.8.0 0.9.0 0.10.0; do
  echo "Recovering $baseline sessions with $version"
  old="$work/$baseline"
  uv venv --python "$out/venv/bin/python" "$old"
  uv pip install --python "$old/bin/python" --only-binary :all: "orchest-py==$baseline"
  scenarios=(waiting corrected unknown deny cancel changed-policy)
  if [[ $baseline != 0.4.0 ]]; then scenarios+=(managed); fi
  for scenario in "${scenarios[@]}"; do
    dir="$work/$baseline/$scenario"
    mkdir -m 700 "$dir"
    status=0
    "$old/bin/python" -I "$here/upgrade.py" seed "$scenario" "$dir" "$fixture" "$baseline" || status=$?
    if [[ $scenario == unknown ]]; then test "$status" = 73; else test "$status" = 0; fi
    "$out/inspect" "$dir" > "$dir/rust.json"
    through=$(node -p 'require(process.argv[1]).page.through' "$dir/rust.json")
    node "$here/inspect.cjs" "$out/node/node_modules/orchest-sdk" "$dir/db" > "$dir/node.json"
    "$out/venv/bin/python" -I "$here/upgrade.py" upgrade "$scenario" "$dir" "$fixture" "$version"
    "$out/inspect" "$dir" "$through" > "$dir/rust.json"
    node "$here/inspect.cjs" "$out/node/node_modules/orchest-sdk" "$dir/db" > "$dir/node.json"
    "$out/venv/bin/python" -I "$here/upgrade.py" check "$scenario" "$dir" "$fixture" "$version"
    "$old/bin/python" -I "$here/upgrade.py" recheck "$scenario" "$dir" "$fixture" "$baseline"
  done
done
if [[ -n ${ATIF_PYTHON:-} ]]; then
  "$ATIF_PYTHON" -I "$here/check-trajectories.py" "$work"
fi
