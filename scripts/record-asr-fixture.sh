#!/usr/bin/env bash
# scripts/record-asr-fixture.sh <dialect> <standard.pcm|standard.wav> [options]
# Generate the input with scripts/make-asr-audio.sh. See tests/fixtures/asr/README.md.
# The recorder reads keys from the environment, never from a command argument.
set -euo pipefail
if [[ $# -lt 2 ]]; then
    sed -n '2,4p' "$0"
    exit 2
fi
dialect=$1
case "$dialect" in
    aliyun|deepgram|elevenlabs|soniox|volcengine) ;;
    *) echo "unknown dialect" >&2; exit 2 ;;
esac
audio=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
shift 2
options=()
while [[ $# -gt 0 ]]; do
    case "$1" in
        --model|--api-url|--key-env|--access-key-env|--chunk-ms|--option|--request-option)
            options+=("$1" "${2:?missing option value}") ;;
        *) echo "unexpected recorder option" >&2; exit 2 ;;
    esac
    shift 2
done
cd "$(dirname "$0")/.."
dir="crates/orchest-provider-stream/tests/fixtures/asr/$dialect"
candidate=$(mktemp "$dir/.candidate-XXXXXXXX")
trap 'rm -f "$candidate"' EXIT
cargo run -q -p orchest-provider-stream --features record-fixtures \
    --example record_asr_fixture -- --dialect "$dialect" --audio "$audio" \
    --out "$candidate" --finalize-at-ms 1300 ${options[@]+"${options[@]}"}
ORCHEST_ASR_CANDIDATE=${candidate##*/} cargo test -p orchest-provider-stream \
    --test asr_contract -- "${dialect}_meets_the_contract" --exact
mv -f "$candidate" "$dir/recorded.jsonl"
