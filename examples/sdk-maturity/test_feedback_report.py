import json
import os
import tempfile
import unittest
from pathlib import Path

from feedback_report import read_report


class FeedbackReport(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name) / "snapshot.json"
        self.data = {
            "schema": 1, "sdk": [0, 8, 0], "synthetic": True, "started": 0, "active": 0,
            "outcomes": {}, "write_errors": 0,
            "events": {"compactions": 0, "tool_dispatches": 0, "model_retries": 0, "runs_with_gap": 0},
        }

    def write(self):
        self.path.write_text(json.dumps(self.data))

    def test_silence_is_not_idle(self):
        self.assertEqual(read_report(self.path, 60), {"status": "missing"})
        self.write()
        self.assertEqual(read_report(self.path, 60)["status"], "idle")
        os.utime(self.path, (1, 1))
        self.assertEqual(read_report(self.path, 60), {"status": "stale"})

    def test_repeated_read_and_review_signals(self):
        self.data.update(started=3, active=1, outcomes={
            "truncated": {"accepted": 1}, "unknown": {"unassessed": 1},
        })
        self.write()
        report = read_report(self.path, 60)
        self.assertEqual(read_report(self.path, 60), report)
        self.assertEqual(report["assessed"], 1)
        self.assertEqual(report["review"], ["accepted_truncation", "incomplete_observation"])

    def test_reject_bad_counters_and_unknown_fields_without_echo(self):
        for delta in ({"started": 1}, {"active": -1}, {"sdk": [0, True, 0]},
                      {"outcomes": {"secret": {}}}, {"prompt": "secret"}, {"events": []}):
            self.path.write_text(json.dumps({**self.data, **delta}))
            self.assertEqual(read_report(self.path, 60), {"status": "invalid"})
        for raw in ('{"schema":1,"schema":1}', '{', 'x' * 17000):
            self.path.write_text(raw)
            self.assertEqual(read_report(self.path, 60), {"status": "invalid"})
