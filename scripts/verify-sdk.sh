#!/usr/bin/env bash
# Test the installed packages on this host, following .github/workflows/sdk.yml.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
fixtures=(crates/orchest/tests/fixtures/{sdk-runtime-events.json,sdk-session-evidence.py,sdk-tts-server.py})

uv venv --python "${PYO3_PYTHON:-3.12}" "$work/venv"
python="$work/venv/bin/python"
uv pip install --python "$python" 'maturin>=1.9,<2' pytest 'mypy>=1.15,<3'
"$work/venv/bin/maturin" build --release --locked --interpreter "$python" --out "$work/wheels"
uv pip install --python "$python" --no-deps "$work"/wheels/*.whl
cp -R python/tests "$work/tests"
cp "${fixtures[@]}" "$work/tests/"
(cd "$work" && "$python" -I -m pytest tests -q)

npm install --no-save --no-audit --no-fund
npm run typecheck
npm run emit:types
for file in index.d.ts load-native.d.ts; do
  diff -u "js/$file" "target/types/$file"
done
npm run build:native
platform=$(node -p 'process.platform + "-" + process.arch + (process.platform === "linux" ? "-gnu" : "")')
test -f "orchest_node.$platform.node"
scripts/pack-node-sdk.sh "$work/packages"
mkdir "$work/node"
(
  cd "$work/node"
  echo '{"private":true}' > package.json
  npm install --offline --ignore-scripts --no-audit --no-fund \
    "$work"/packages/orchest-sdk-[0-9]*.tgz "$work"/packages/orchest-sdk-"$platform"-*.tgz
  test -d "node_modules/orchest-sdk-$platform"
)
bash scripts/check-sdk-wait-types.sh "$work" "$work/node"
sdk="$work/node/node_modules/orchest-sdk"
mkdir -p "$sdk/js/tests"
cp js/tests/*.test.cjs "${fixtures[@]}" "$sdk/js/tests/"
(
  cd "$sdk"
  export PATH="$work/venv/bin:$PATH" PYTHON="$python" ORCHEST_NODE_TEST_PACKAGE="$sdk"
  node --test js/tests/*.test.cjs
  node --expose-gc --test js/tests/evidence-gc.test.cjs
)

ORCHEST_TEST_PYTHON="$python" ORCHEST_TEST_NODE="$sdk" \
  cargo test --locked -p orchest --features sqlite-session \
    --test approval_recovery --test committed_results -- --ignored --exact cross_language cross_language_denied cross_language_results
