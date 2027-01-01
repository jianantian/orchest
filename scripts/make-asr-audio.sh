#!/usr/bin/env bash
# Recreate the #353 sample locally on macOS. No microphone or cloud service.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
phrase() {
    say -v Samantha -r 155 -o "$work/$1.aiff" "$2"
    ffmpeg -loglevel error -i "$work/$1.aiff" -ar 16000 -ac 1 -f s16le "$work/$1.pcm"
}
phrase first 'Hello world'
phrase second 'How are you?'
python3 - "$work" "${1:?output .pcm path required}" <<'PY'
import hashlib, pathlib, sys
work, output = map(pathlib.Path, sys.argv[1:])
pcm = bytearray(6500 * 32)
for name, start, limit in [('first', 200, 1300), ('second', 4500, 6500)]:
    chunk = (work / (name + '.pcm')).read_bytes()
    offset = start * 32
    if not chunk or offset + len(chunk) > limit * 32:
        raise SystemExit('unexpected voice duration')
    pcm[offset:offset+len(chunk)] = chunk
print(hashlib.sha256(pcm).hexdigest())
with output.open('xb') as f:
    f.write(pcm)
PY
