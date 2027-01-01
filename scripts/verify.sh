#!/usr/bin/env bash
# Local pre-merge checks. Keep these in sync with .github/workflows/ci.yml.
set -euo pipefail
cd "$(dirname "$0")/.."

export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
# Match CI when uv already has Python 3.12. Respect explicit PyO3 settings.
if [[ -z "${PYO3_PYTHON:-}" && -z "${VIRTUAL_ENV:-}" && -z "${CONDA_PREFIX:-}" ]] &&
   interpreter=$(uv python find --offline --no-python-downloads 3.12 2>/dev/null); then
  export PYO3_PYTHON="$interpreter"
fi

set -x
"${PYO3_PYTHON:-python3}" -B -S -m unittest discover -s examples/sdk-maturity -p 'test_feedback*.py'
cargo fmt --check
bash scripts/lint-check.sh
bash scripts/check-ts-event-wire-naming.sh
bash scripts/check-ts-event-variants.sh
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
bash scripts/verify-sdk.sh
bash scripts/check-message-preview.sh
