#!/usr/bin/env bash
# Operate exclusively on a committed snapshot, preserving the host checkout.
set -euo pipefail
out=$(cd "${1:?candidate directory}" && pwd)
host=${2:?galac checkout}
here=$(cd "$(dirname "$0")" && pwd)
version=$(cat "$out/VERSION")
(cd "$out/packages" && shasum -a 256 -c ../SHA256SUMS)
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$out/host-target}"
git -C "$host" rev-parse --verify --end-of-options "${3:-HEAD}^{commit}" > "$out/host.commit"
mkdir "$out/host"
git -C "$host" archive "$(cat "$out/host.commit")" | tar -xf - -C "$out/host"
cd "$out/host"
python3 - "$version" <<'PY'
from pathlib import Path
import re, sys
p = Path('crates/galac-server/Cargo.toml')
pins = re.compile(r'(?m)^(orchest(?:-protocol|-provider)? = (?:\{ version = )?"=)([^"]+)"')
text = p.read_text()
versions = [v for _, v in pins.findall(text)]
if len(versions) != 3 or len(set(versions)) != 1 or versions[0] not in ('0.4.0','0.5.0','0.6.0','0.7.0'):
    raise SystemExit(f'expected three matching 0.4.0, 0.5.0, 0.6.0 or 0.7.0 pins, got {versions}')
print(f'galac-server: {versions[0]} -> {sys.argv[1]}')
p.write_text(pins.sub(lambda m: m[1]+sys.argv[1]+'"', text))
PY
cargo --offline --config "$out/mirror.toml" tree -p galac-server > "$out/host.tree"
python3 "$here/check-lock.py" "$out" Cargo.lock host
cargo --offline --config "$out/mirror.toml" test --locked -p galac-server --lib 'agents::'
cargo --offline --config "$out/mirror.toml" test --locked -p galac-server --test it -- \
  v116_agents:: v116_product_channel::the_product_tool_channel_and_the_orchest_tools_read_the_same_project_memory
