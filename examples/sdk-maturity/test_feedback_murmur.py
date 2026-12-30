import copy
from datetime import datetime, timezone
import json
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import patch

from feedback_contract import validate
from feedback_relay import enroll, tick, QUEUE, HISTORY
from feedback_store import database


def utc(seconds):
    return datetime.fromtimestamp(seconds, timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


class Murmur(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name) / "scope"
        self.path = self.root / "source" / "snapshot.json"
        self.meta = dict(product="murmur", entry="organize", environment="test", samples="synthetic",
                         basis="observations", sdk=[0, 10, 0], host=[0, 1, 0], policy=1, period=5)
        self.g = enroll(self.root, self.meta, 8, 12, int(time.time()) + 300)
        self.t = self.g["since"] + 2

    def snapshot(self, offset, saved=0, skipped=0):
        row = dict(requests=saved+skipped, in_flight=0, precondition_failed=0, interrupted_unknown=0,
                   skipped=dict(unchanged_fingerprint=skipped), validation=dict(full_pass=saved),
                   persistence=dict(saved=saved), delivered=dict(full=saved, partial=0, unsaved=0))
        n = 3 * saved
        runs = dict(started=n, active=0, outcomes=dict(end_turn=dict(accepted=n)), diagnostics={},
                    events=dict(model_retries=0, tool_dispatches=0, compactions=0, runs_with_gap=0))
        call = dict(pre_start={}, terminal=dict(ok=n), json_parse=dict(ok=n), structure_check=dict(ok=n))
        return dict(schema=1, status="ok", sdk=[0, 10, 0], environment="test", samples="synthetic",
                    window=dict(started_at=utc(self.t-2), snapshot_at=utc(self.t+offset), period_secs=5,
                                expires_at=utc(self.g["until"]), missed_windows=0),
                    write_errors=0, sdk_runs={"murmur-organizer": runs}, model_calls=dict(structured=call),
                    spine_tasks=dict(review=row))

    def poll(self, offset, data=None, action="send"):
        if data is not None:
            self.path.write_text(json.dumps(data))
            self.path.chmod(0o600)
        with patch("time.time", return_value=self.t+offset):
            return tick(self.root, action, with_daily=True)

    def report(self, offset):
        self.poll(offset, action="receive")
        return json.loads((self.root / "report.json").read_text())

    def test_warm_start_repoll_restart_and_daily(self):
        self.assertEqual(self.poll(0), "missing")
        for i, saved, skipped in [(0, 7, 2), (5, 8, 2), (10, 8, 3), (15, 8, 3)]:
            data = self.snapshot(i, saved, skipped)
            for _ in range(2):
                self.assertEqual(self.poll(i, data), "observed" if i else "warming")
        self.assertEqual(self.poll(16, self.snapshot(16, 9, 3)), "short")
        r = self.report(16)
        self.assertEqual(self.report(16), r)
        self.assertEqual((r["valid"], r["missing"], r["idle"]), (3, 0, 1))
        c = r["totals"]
        self.assertEqual((c["requests"], c["skipped"], c["saved_full"], c["runs"]), (2, 1, 1, 3))
        days = json.loads((self.root / "daily.json").read_text())["days"]
        self.assertTrue(all(d["measures"] == {} and d["billing"] is None for d in days))
        self.assertIn("首次合格率和费用未知", (self.root / "daily.md").read_text())

    def test_late_poll_gap_reset_and_stale(self):
        self.assertEqual(self.poll(3, self.snapshot(0, 1)), "warming")
        self.assertEqual(self.poll(8, self.snapshot(5, 2)), "observed")
        self.assertEqual(self.poll(10), "stale")
        self.assertEqual(self.poll(15, self.snapshot(15, 4)), "gap")
        self.assertEqual(self.poll(20, self.snapshot(20, 3)), "invalid")
        self.assertEqual(self.poll(25, self.snapshot(25, 5)), "gap")
        for i in (30, 35):
            data = self.snapshot(i, 1 if i == 30 else 2)
            data["window"]["started_at"] = utc(self.t+26)
            self.assertEqual(self.poll(i, data), "restart" if i == 30 else "observed")
        r = self.report(35)
        self.assertEqual((r["valid"], r["missing"], r["totals"]["requests"]), (2, 5, 2))

    def test_in_flight_across_ticks_and_missing_publication(self):
        self.poll(0, self.snapshot(0))
        data = self.snapshot(5)
        data["spine_tasks"]["review"].update(requests=1, in_flight=1)
        self.poll(5, data)
        self.poll(10, self.snapshot(10, 1))
        data = self.snapshot(15, 2)
        data["window"]["missed_windows"] = 1
        self.assertEqual(self.poll(15, data), "gap")
        data["window"]["snapshot_at"] = utc(self.t+20)
        data["write_errors"] = 1
        self.assertEqual(self.poll(20, data), "gap")
        r = self.report(20)
        self.assertEqual((r["idle"], r["missing"], r["totals"]["saved_full"]), (0, 2, 1))

    def test_invalid_input_never_retained(self):
        self.poll(0, self.snapshot(0))
        for path, value in [
            ("samples", "usage"), ("environment", "production"), ("sdk", [0, 9, 0]),
            ("window.snapshot_at", utc(self.t+6)), ("window.started_at", utc(self.t-10)),
            ("window.expires_at", utc(self.g["until"]-1)), ("window.expires_at", None),
            ("window.period_secs", 60), ("spine_tasks.review.requests", True),
            ("spine_tasks.review.delivered.full", 2), ("sdk_runs.murmur-organizer.active", -1),
            ("model_calls.structured.json_parse.note", "forbidden-sentinel"),
            ("spine_tasks.review.skipped.note", "forbidden-sentinel"), ("text", "forbidden-sentinel"),
        ]:
            data = self.snapshot(5, 1)
            target = data
            *fields, last = path.split(".")
            for k in fields:
                target = target[k]
            target[last] = value
            self.assertEqual(self.poll(5, data), "invalid", path)
        self.path.chmod(0o644)
        self.assertEqual(self.poll(5), "invalid")
        self.assertEqual(self.report(5)["valid"], 0)
        for name in (QUEUE, HISTORY, "report.json", "daily.md", "daily.json"):
            self.assertNotIn(b"forbidden-sentinel", (self.root / name).read_bytes())

    def test_adjust_conflict_and_unrelated_library_runs(self):
        self.poll(0, self.snapshot(0))
        data = self.snapshot(5, 1)
        data["sdk_runs"]["murmur-library"] = data["sdk_runs"]["murmur-organizer"]
        row = data["spine_tasks"].pop("review")
        row.update(persistence=dict(conflict=1), delivered=dict(full=0, partial=0, unsaved=1))
        data["spine_tasks"]["adjust"] = row
        self.assertEqual(self.poll(5, data), "observed")
        r = self.report(5)
        self.assertEqual((r["totals"]["runs"], r["totals"]["saved_full"]), (3, 0))
        self.assertIn("write_conflict", r["review"])

    def test_packet_and_revocation(self):
        self.poll(0, self.snapshot(0))
        self.poll(5, self.snapshot(5, 1))
        self.report(5)
        with database(self.root, HISTORY, self.g) as db:
            packet = json.loads(db.execute("SELECT packet FROM windows").fetchone()[0])
        for key, value in (("observed", self.t+10), ("previous", self.t-5), ("billing", None)):
            invalid = copy.deepcopy(packet)
            invalid["window"][key] = value
            with self.assertRaises(ValueError):
                validate(invalid, self.meta)
        (self.path.parent / "enabled").unlink()
        self.assertEqual(self.poll(6), "disabled")
        self.assert_disabled()

    def assert_disabled(self):
        for name in (QUEUE, HISTORY, "grant.json", "daily.json", "daily.md"):
            self.assertFalse((self.root / name).exists())
        self.assertEqual(json.loads((self.root / "report.json").read_text()), {"status": "disabled"})

    def test_expiry(self):
        self.poll(0, self.snapshot(0))
        self.assertEqual(self.poll(300, action="receive"), "disabled")
        self.assert_disabled()

    def test_publisher_disabled(self):
        self.poll(0, self.snapshot(0))
        self.assertEqual(self.poll(5, dict(status="disabled")), "invalid")
        disabled = dict(schema=1, status="disabled", sdk=[0, 10, 0], environment="test",
                        samples="synthetic", snapshot_at=utc(self.t+5))
        self.assertEqual(self.poll(5, disabled), "disabled")
        self.assert_disabled()
