#!/usr/bin/env bash
# Check public imports from consumer directories outside the checkout.
set -euo pipefail
cd "$(dirname "$0")/.."
python_work=${1:?Python test directory with venv and tests}
node_work=${2:?Node consumer directory with installed packages}
(
  cd "$python_work"
  venv/bin/python -I -m mypy --strict --warn-unreachable tests/approval_wait_types.py
)
cp js/tests/approval-wait-types.ts "$node_work/"
node_modules/.bin/tsc --ignoreConfig --strict --target ES2022 --module Node16 \
  --types node --typeRoots "$PWD/node_modules/@types" --noEmit "$node_work/approval-wait-types.ts"
