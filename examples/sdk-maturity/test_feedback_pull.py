import json
import os
import tempfile
import unittest
from pathlib import Path

from feedback_pull import collect, replace_report


@unittest.skipUnless(os.name == "posix", "private POSIX handoff")
class FeedbackPull(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.inbox = Path(directory.name)
        self.enabled = self.inbox / "enabled"
        self.enabled.touch()
        self.path = self.inbox / "window-120.json"
        self.sample = {
            "period": 60, "end": 120, "registered": 4, "matched": 2,
            "with_model": 3, "matched_model": 2, "duplicates": 1,
            "snapshot": {
                "schema": 1, "sdk": [0, 8, 0], "synthetic": True,
                "started": 3, "active": 0, "write_errors": 0,
                "outcomes": {"end_turn": {"accepted": 2}, "failed": {"unassessed": 1}},
                "events": {"compactions": 0, "tool_dispatches": 2, "model_retries": 0,
                           "runs_with_gap": 0},
            },
        }
        self.write(self.sample)

    def write(self, data):
        self.path.write_text(json.dumps(data))
        self.path.chmod(0o600)

    def pull(self, now=121, sdk=(0, 8, 0), synthetic=True, prune=False):
        return collect(self.inbox, now, 60, 2, list(sdk), synthetic, prune)

    def test_replay_rebuild_expiry_and_revocation(self):
        result = self.pull()
        self.assertEqual(result, self.pull(172))
        self.assertEqual(result["status"], "partial")
        missing, latest = result["windows"]
        self.assertEqual(missing, {"status": "missing", "end": 60})
        self.assertEqual(latest["review"], ["registration_gap", "model_evidence_gap", "identity_mismatch"])
        self.assertEqual(latest["coverage"]["unmatched_observations"], 1)
        output = self.inbox / "reports"
        output.mkdir(mode=0o700)
        replace_report(output, result)
        self.assertEqual(json.loads((output / "report.json").read_text()), result)
        self.assertEqual(self.pull(180)["windows"][0], latest)
        self.assertEqual(self.pull(240, prune=True)["windows"][0]["status"], "missing")
        self.assertFalse(self.path.exists())
        self.write(self.sample)
        self.enabled.unlink()
        replace_report(output, self.pull(prune=True))
        self.assertEqual(json.loads((output / "report.json").read_text()), {"status": "disabled"})
        self.assertFalse(self.path.exists())

    def test_refuse_mismatched_versions_environments_and_links(self):
        for result in (self.pull(synthetic=False), self.pull(sdk=(0, 6, 0))):
            self.assertEqual(result["windows"][-1]["status"], "invalid")
        self.path.chmod(0o644)
        self.assertEqual(self.pull()["windows"][-1]["status"], "invalid")
        target = self.path.rename(self.inbox / "private")
        target.chmod(0o600)
        self.path.symlink_to(target)
        self.assertEqual(self.pull()["windows"][-1]["status"], "invalid")
        self.pull(240, prune=True)
        self.assertTrue(target.is_file())
        self.assertTrue(self.path.is_symlink())

    def test_invalid_data_never_reaches_the_report(self):
        for update in [{"matched": 4}, {"matched_model": 0}, {"end": 60}, {"period": 30},
                       {"card": "private"}, {"snapshot": {**self.sample["snapshot"], "run_id": "private"}},
                       {"snapshot": {**self.sample["snapshot"], "active": 1}}]:
            self.write({**self.sample, **update})
            result = self.pull()
            self.assertEqual(result["windows"][-1], {"end": 120, "status": "invalid"})
            self.assertNotIn("private", json.dumps(result))

    def test_zero_denominator_is_a_report_and_not_a_percentage(self):
        snapshot = self.sample["snapshot"]
        snapshot.update(started=0, outcomes={})
        snapshot["events"]["tool_dispatches"] = 0
        self.sample.update(registered=0, matched=0, with_model=0, matched_model=0, duplicates=0)
        self.write(self.sample)
        result = self.pull()["windows"][-1]
        self.assertEqual(result["status"], "idle")
        self.assertEqual(result["coverage"]["registered"], 0)
        self.assertEqual(result["review"], [])
        self.sample.update(registered=2, with_model=1)
        self.write(self.sample)
        result = self.pull()["windows"][-1]
        self.assertEqual(result["status"], "unobserved")
        self.assertEqual(result["review"], ["registration_gap", "model_evidence_gap"])
