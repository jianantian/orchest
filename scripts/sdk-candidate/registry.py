"""Offline crates.io mirror. Add the candidate archives and Cargo's own index records."""
import hashlib
import json
import os
from pathlib import Path
import sys

out = Path(sys.argv[1]).resolve()
registry = out / 'registry'
home = Path(os.environ.get('CARGO_HOME', Path.home() / '.cargo')) / 'registry'
cache = home / 'cache' / 'index.crates.io-1949cf8c6b5b557f'
index = home / 'index' / cache.name / '.cache'
if not cache.is_dir() or not index.is_dir():
    raise SystemExit('Prime the standard crates.io sparse cache with cargo fetch first')
registry.mkdir()
for archive in cache.glob('*.crate'):
    (registry / archive.name).symlink_to(archive)
# Sparse cache v3 is NUL-delimited. Mirror JSON records only. Cargo still
# validates archive checksums, including the host lockfile's checksums.
for file in index.rglob('*'):
    if not file.is_file():
        continue
    entries = [s for s in file.read_bytes().split(b'\0') if s.startswith(b'{"name":')]
    if entries:
        target = registry / 'index' / file.relative_to(index)
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(b'\n'.join(entries) + b'\n')
version = (out / 'VERSION').read_text().strip()
archives = list((out / 'packages').glob('*.crate'))
assert len(archives) == 8, archives
for archive in archives:
    name = archive.name.removesuffix(f'-{version}.crate')
    path = Path('index/or/ch') / name
    entry = json.loads((out / path).read_bytes())
    assert entry['name'] == name and entry['vers'] == version
    assert entry['cksum'] == hashlib.sha256(archive.read_bytes()).hexdigest()
    (registry / archive.name).symlink_to(archive)
    dest = registry / path
    dest.parent.mkdir(parents=True, exist_ok=True)
    with dest.open('a') as f:
        f.write(json.dumps(entry) + '\n')
(out / 'mirror.toml').write_text(
    '[source.crates-io]\nreplace-with = "candidate"\n[source.candidate]\nlocal-registry = '
    + json.dumps(str(registry)) + '\n')
