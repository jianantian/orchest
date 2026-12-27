#!/usr/bin/env bash
# Include only SDK archives, registry metadata and the standalone host checks.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$(cd "${1:?candidate directory}" && pwd)
(cd "$out/packages" && shasum -a 256 -c ../SHA256SUMS)
version=$(cat "$out/VERSION")
platform=$(node -p 'process.platform + "-" + process.arch')
archive="$out/orchest-$version-$platform.tar.gz"
export COPYFILE_DISABLE=1
tar -czf "$archive" -C "$out" packages index VERSION SHA256SUMS tree \
  -C "$here" README.md host.sh registry.py check-lock.py
shasum -a 256 "$archive"
