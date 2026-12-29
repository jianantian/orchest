import copy
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from feedback_contract import INVALID, counters, validate


def samples():
    return json.loads(Path(__file__).with_name("feedback_samples.json").read_text())


class Contract(unittest.TestCase):
    def test_workloads(self):
        def summary(item):
            meta = item["profile"]
            return counters(meta, validate(item, meta))
        before, after, stages, draft, organize = map(summary, samples())
        self.assertEqual((before["registered"], after["registered"]), (2, 3))
        self.assertEqual((after["requests"], after["replied"], after["failed"]), (3, 2, 1))
        self.assertEqual((stages["started"], stages["model_retries"]), (3, 1))
        self.assertEqual((draft["tasks"], draft["kept_input"], draft["unassessed"]), (1, 1, 1))
        self.assertEqual((organize["tasks"], organize["skipped"], organize["accepted"]), (2, 1, 0))
        self.assertEqual(organize["write_conflicts"], 1)

    def test_rejects_wrong_registration_and_payloads(self):
        for original in samples():
            for field, value in [("samples", "usage"), ("sdk", [0, 8, 0]), ("entry", "private"),
                                 ("policy", True), ("period", 61), ("environment", "production")]:
                changed = copy.deepcopy(original)
                changed["profile"][field] = value
                with self.assertRaises(INVALID):
                    validate(changed, original["profile"])
            for field, value in [("end", 130), ("end", True), ("prompt", "private")]:
                changed = copy.deepcopy(original)
                changed["window"][field] = value
                with self.assertRaises(INVALID):
                    validate(changed, original["profile"])

    def test_totals_and_unknown_billing(self):
        for key, value in (("first_pass", 2), ("tasks", 1), ("rejected", -1),
                           ("partial", True), ("validated", 0), ("first_assessed", 2)):
            item = samples()[-1]
            item["window"]["counts"][key] = value
            with self.assertRaises(INVALID):
                validate(item, item["profile"])
        item = samples()[-1]
        bill = {"covered": 1, "currency": "USD", "micros": 40}
        item["window"]["billing"] = bill
        validate(item, item["profile"])
        bill["covered"] = 2
        with self.assertRaises(INVALID):
            validate(item, item["profile"])

    def test_rejects_cumulative_and_unsealed(self):
        item = samples()[2]
        for key, value in [("revision", 2), ("window", item["window"]["snapshot"])]:
            with self.assertRaises(INVALID):
                validate(dict(item, **{key: value}), item["profile"])
        item["window"]["snapshot"]["active"] = 1
        with self.assertRaises(INVALID):
            validate(item, item["profile"])

    def test_cli_rejects_duplicate_keys_without_echo(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "sensitive"
            path.write_text('[{"note":"private","note":0}]')
            r = subprocess.run([sys.executable, "-B", Path(__file__).with_name("feedback_contract.py"),
                                path], capture_output=True)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (1, b"", b"invalid feedback input\n"))
