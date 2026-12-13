"""Offline checks for the proof reader. No SDK or network required."""
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import routing
import routing_matrix


class ProofTests(unittest.TestCase):
    def test_binary_hash_and_version_are_both_required(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            exe = root / "routing"
            exe.write_bytes(b"original")
            manifest = {"artifacts": {"routing": hashlib.sha256(b"original").hexdigest()}}
            identity = {"path": str(exe), "version": "0.3.0"}
            packages = {"version": "0.3.0"}
            routing.verify_identity(root, "rust", identity, packages, manifest)
            with self.assertRaisesRegex(RuntimeError, "version"):
                routing.verify_identity(root, "rust", dict(identity, version="0.2.0"), packages, manifest)
            exe.write_bytes(b"replacement")
            with self.assertRaisesRegex(RuntimeError, "hash"):
                routing.verify_identity(root, "rust", identity, packages, manifest)

    def test_missing_and_unexpected_requests(self):
        records = []
        calls = []
        for phase in routing.PHASES:
            for op in routing.ROUTES:
                row = dict(phase=phase, operation=op)
                calls.append(row.copy())
                if op in routing.MEDIA:
                    row["assets"] = [dict(kind="url", role="primary", url=routing.asset(phase, op),
                                          media_type=routing.MEDIA[op][1])]
                elif op == "tts":
                    row["usage"] = dict(model="resource-" + routing.slot(phase),
                                        outcome="completed", billed_characters=6)
                else:
                    row["text"] = phase
                    if op == "chat":
                        row["usage"] = dict(input_tokens=7, output_tokens=2)
                records.append(row)
            calls.extend([dict(phase=phase, operation="query")] * 2)
        self.assertEqual(routing.validate(records, calls)["volcengine/video"], 9)
        for altered in [calls[1:], calls + calls[:1], calls + [dict(phase="B", operation="list")]]:
            with self.assertRaisesRegex(RuntimeError, "request counts"):
                routing.validate(records, altered)
        records[0]["usage"]["cost_usd"] = 0
        with self.assertRaisesRegex(RuntimeError, "usage"):
            routing.validate(records, calls)

    def test_wire_rejects_changed_id_and_unfinished_switch(self):
        calls = []
        for phase in routing.PHASES:
            target = routing.slot(phase)
            for path, op in routing.POST.items():
                calls.append(dict(phase=phase, operation=op, method="POST", path=f"/{target}{path}",
                                  model=f"Private/{target}/vNext:7"))
            calls.append(dict(phase=phase, operation="tts", method="GET", path=f"/{target}",
                              header="11101000", resource="resource-" + target, speaker="speaker-" + target))
        for phase in ("A", "B", "A", "B", "rollback", "rollback"):
            calls.append(dict(phase=phase, operation="query", method="GET",
                              path=f"/{routing.slot(phase)}{routing.VIDEO}/job-{phase}"))
        routing_matrix.verify_wire(calls)
        with self.assertRaisesRegex(RuntimeError, "wire model"):
            routing_matrix.verify_wire([dict(calls[0], model="Private/B/vNext:7"), *calls[1:]])
        calls[-5], calls[-4] = calls[-4], calls[-5]
        with self.assertRaisesRegex(RuntimeError, "in-flight"):
            routing_matrix.verify_wire(calls)

    def test_replay_and_reject_tampered_package(self):
        evidence = (Path(__file__).resolve().parents[4] /
                    "docs/iteration/model-routing/issues/007-artifact-verification/evidence")
        paths = [evidence / (name + ".json") for name in routing_matrix.PLATFORMS]
        routing_matrix.check_matrix([routing_matrix.read_run(path) for path in paths])
        data = json.loads(paths[0].read_text())
        data["packages.json"]["wheel_sha256"] = "0" * 64
        data["model-routing.result.json"]["packages"] = data["packages.json"]
        with tempfile.TemporaryDirectory() as tmp:
            bundle = Path(tmp) / "tampered.json"
            bundle.write_text(json.dumps(data))
            with self.assertRaisesRegex(RuntimeError, "metadata pin"):
                routing_matrix.read_run(bundle)

    def test_partial_duplicate_and_mixed_revision_matrix_rejected(self):
        entries = [dict(platform=platform, revision="a", source_sha256="b", version="0.3.0")
                   for platform in routing_matrix.PLATFORMS]
        routing_matrix.check_matrix(entries)
        for wrong in [entries[:1], entries + entries[:1], entries[:-1] + [dict(entries[-1], revision="c")],
                      entries[:-1] + [dict(entries[-1], source_sha256="c")]]:
            with self.assertRaises(RuntimeError):
                routing_matrix.check_matrix(wrong)


if __name__ == "__main__":
    unittest.main()
