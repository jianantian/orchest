#!/usr/bin/env bash
set -euo pipefail
out=$(cd "${1:?candidate directory}" && pwd)
(cd "$out/packages" && shasum -a 256 -c ../SHA256SUMS)
cd "$out/source"
python="$out/venv/bin/python"
uv pip install --python "$python" --no-deps "$out"/packages/*.whl
uv venv --python "$python" "$out/old"
uv pip install --python "$out/old/bin/python" --only-binary :all: 'orchest-py==0.4.0'
mkdir "$out/node"
(
  cd "$out/node"
  echo '{"private":true}' > package.json
  npm install --offline --no-audit --no-fund --ignore-scripts "$out"/packages/*.tgz
  node -e 'const v = require("../source/package.json").version;
    for (const pkg of ["orchest-sdk", ...Object.keys(require("../source/package.json").optionalDependencies).filter(n=>n.includes(process.platform+"-"+process.arch))])
      require("node:assert/strict").equal(require("./node_modules/"+pkg+"/package.json").version,v);
    require("orchest-sdk");'
)
fixtures=(crates/orchest/tests/fixtures/{sdk-runtime-events.json,sdk-session-evidence.py,sdk-tts-server.py})
cp -R python/tests "$out/tests"
cp "${fixtures[@]}" "$out/tests/"
sdk="$out/node/node_modules/orchest-sdk"
mkdir -p "$sdk/js/tests"
cp js/tests/*.test.cjs "${fixtures[@]}" "$sdk/js/tests/"
bash scripts/check-sdk-wait-types.sh "$out" "$out/node"
(cd "$out" && "$python" -I -m pytest tests -q)
(
  cd "$sdk"
  export PATH="$out/venv/bin:$PATH" PYTHON="$python" ORCHEST_NODE_TEST_PACKAGE="$sdk"
  node --test js/tests/*.test.cjs
  node --expose-gc --test js/tests/evidence-gc.test.cjs
)
