#!/usr/bin/env bash
# Build isolated, unpublished archives from a commit (or an explicit staged tree).
set -euo pipefail
cd "$(dirname "$0")/../.."
src=$(git rev-parse --verify "${3:-HEAD}^{tree}")
mkdir "${1:?new output directory}"
out=$(cd "$1" && pwd)
mkdir "$out"/{source,packages}
git archive "$src" | tar -xf - -C "$out/source"
version=${2:-$(node -p 'require(process.argv[1]).version' "$out/source/package.json")}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]] || exit 2
printf '%s\n' "$src" > "$out/tree"
printf '%s\n' "$version" > "$out/VERSION"
cd "$out/source"
if [[ $version == *-rc.* ]]; then
python3 - "$version" <<'PY'
from pathlib import Path
import json, re, sys
v = sys.argv[1]
old = json.loads(Path('package.json').read_text())['version']
for p in [Path('Cargo.toml'), Path('crates/orchest-py/Cargo.toml'), Path('crates/orchest-node/Cargo.toml'), Path('package.json'), Path('package-lock.json'), *Path('npm').glob('*/package.json')]:
    # Only touch the workspace version, internal constraints and npm SDK pins.
    s = p.read_text()
    if p.name == 'Cargo.toml':
        s = re.sub(r'(?m)^(version = "|orchest[\w-]* = .*version = "=?)' + re.escape(old) + '"',
                   lambda m: m[1] + v + '"', s)
    else:
        obj = json.loads(s)
        for entry in [obj, obj.get('packages', {}).get('', {})]:
            if entry.get('version') == old:
                entry['version'] = v
            for name in entry.get('optionalDependencies', {}):
                if name.startswith('orchest-sdk-'):
                    entry['optionalDependencies'][name] = v
        s = json.dumps(obj, indent=2) + '\n'
    p.write_text(s)
PY
bash scripts/release-check.sh --skip-changelog "v$version"
bash scripts/sdk-release-check.sh --skip-changelog "sdk-v$version"
else
  # A stable rehearsal must use committed manifests and complete release notes.
  bash scripts/release-check.sh "v$version"
  bash scripts/sdk-release-check.sh "sdk-v$version"
fi
cargo metadata --offline --format-version 1 > /dev/null
cargo package --offline --locked --no-verify --target-dir "$out/pack" \
  -p orchest -p orchest-protocol -p orchest-provider -p orchest-storage \
  -p orchest-provider-core -p orchest-provider-http -p orchest-provider-stream -p orchest-provider-visual
cp "$out/pack/package/"*.crate "$out/packages/"
cp -R "$out/pack/package/tmp-registry/index" "$out/index"
uv venv --python "${PYO3_PYTHON:-3.12}" "$out/venv"
uv pip install --python "$out/venv/bin/python" 'maturin>=1.9,<2' pytest 'mypy>=1.15,<3'
"$out/venv/bin/maturin" build --release --locked --interpreter "$out/venv/bin/python" --out "$out/packages"
npm install --no-save --no-audit --no-fund
npm run build:native
scripts/pack-node-sdk.sh "$out/packages"
(cd "$out/packages" && shasum -a 256 * > ../SHA256SUMS)
