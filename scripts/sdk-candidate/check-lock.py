"""Require the matching archives in the downstream Cargo lockfile."""
from pathlib import Path
import hashlib
import re
import sys

out, lock = Path(sys.argv[1]), Path(sys.argv[2])
version = (out / 'VERSION').read_text().strip()
expected = {p.name.removesuffix(f'-{version}.crate'): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in (out / 'packages').glob('*.crate')}
assert len(expected) == 8
wanted = set(expected) if sys.argv[3] == 'rust' else {
    'orchest', 'orchest-protocol', 'orchest-provider', 'orchest-provider-core', 'orchest-provider-http'}
found = set()
for record in lock.read_text().split('[[package]]')[1:]:
    fields = dict(re.findall(r'^(name|version|checksum|source) = "([^"]+)"$', record, re.M))
    name = fields['name']
    if name not in expected:
        continue
    assert name not in found and fields['version'] == version, fields
    assert fields['source'] == 'registry+https://github.com/rust-lang/crates.io-index', fields
    assert fields['checksum'] == expected[name], fields
    found.add(name)
assert found == wanted, (found, wanted)
print(f'{lock}: {len(found)} registry checksums match {version}')
