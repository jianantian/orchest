from datetime import datetime, timezone
from collections import Counter
import json
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import patch

from feedback_contract import profile, validate
import feedback_motif as motif
from feedback_relay import enroll, tick, QUEUE, HISTORY
from feedback_store import database


def stamp(t):
    return datetime.fromtimestamp(t, timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.123456789+00:00")


def draft(n=1):
    return {"requests": n, "active": 0, "first_accepted": n, "final_new": n,
            "first_accepted.final_new": n, "first_accepted.final_new.micro_usd": 5000*n,
            "sse_queued": n, "bill_known": n, "brief_calls": n, "model_completions": 4*n,
            **{f"{k}_runs": n for k in ("chat", "elevate", "arrange", "review")},
            "chat_runs.root_completed.unassessed": n, "elevate_runs.root_completed.accepted": n,
            "arrange_runs.root_completed.accepted": n, "review_runs.root_completed.accepted": n}


def retry():
    return {"requests": 1, "active": 0, "first_accepted": 1, "final_original": 1,
            "first_accepted.final_original": 1, "first_accepted.final_original.bill_unknown": 1,
            "sse_queued": 1, "bill_unknown": 1, "model_completions": 1, "model_retries": 1,
            "chat_runs": 1, "chat_runs.root_completed.unassessed": 1, "degraded": 1}


class Motif(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name) / "scope"
        self.meta = dict(product="motif", entry="creation", environment="test", samples="synthetic",
                         basis="observations", sdk=[0, 10, 0], host=[0, 1, 0], policy=1, period=60)
        self.g = enroll(self.root, self.meta, 10, 12, int(time.time()) + 3600)
        self.t = self.g["since"] + 62
        self.path = self.root / "source" / "motif-0.10.0-local-synthetic.json"

    def snapshot(self, i, **entries):
        return {"sdk": "0.10.0", "from": stamp(self.t-60), "to": stamp(self.t+i*60),
                "environment": "local", "synthetic": True, "entries": entries}

    def poll(self, i, data=None, action="send"):
        if data is not None:
            self.path.write_text(json.dumps(data))
            self.path.chmod(0o600)
        with patch("time.time", return_value=self.t+i*60+1):
            return tick(self.root, action, with_daily=True)

    def report(self, i):
        self.poll(i, action="receive")
        return json.loads((self.root / "report.json").read_text())

    def test_separate_entries_replay_and_idle(self):
        studio = draft()
        studio["sse_closed"] = studio.pop("sse_queued")
        for i in range(3):
            data = self.snapshot(i, guided=draft(7)) if not i else self.snapshot(i, guided=draft(8), studio=studio)
            for _ in range(2):
                self.assertEqual(self.poll(i, data), "observed" if i else "warming")
        r = self.report(2)
        self.assertEqual(self.report(2), r)
        self.assertEqual((r["valid"], r["missing"], r["idle"]), (2, 1, 1))
        self.assertEqual(r["totals"]["guided.requests"], 1)
        self.assertEqual(r["totals"]["studio.requests"], 1)
        self.assertIn("studio.sse_closed", r["review"])
        self.assertIsNone(r["billing"])
        text = (self.root / "daily.md").read_text()
        self.assertIn("根运行 4 · brief 调用 1", text)
        self.assertIn("0.005 USD", text)
        self.assertIn("接收端关闭 1", text)

    def test_cross_window_finish_and_unknown_cost(self):
        self.poll(0, self.snapshot(0))
        self.poll(1, self.snapshot(1, guided=dict(requests=1, active=1)))
        self.poll(2, self.snapshot(2, guided=retry()))
        r = self.report(2)
        self.assertEqual((r["valid"], r["idle"]), (2, 0))
        with database(self.root, HISTORY, self.g) as db:
            first, last = [json.loads(p)["window"]["counts"] for p, in db.execute(
                "SELECT packet FROM windows ORDER BY end")]
        self.assertEqual((first["guided.requests"], first["guided.finished"]), (1, 0))
        self.assertEqual((last["guided.requests"], last["guided.finished"]), (0, 1))
        self.assertEqual((last["guided.degraded"], last["guided.final_original"]), (1, 1))
        self.assertIn("guided.bill_unknown", r["review"])
        daily = json.loads((self.root / "daily.json").read_text())["days"][-1]["measures"]["guided"]
        self.assertEqual(daily["usage_coverage"], [0, 1])
        self.assertIsNone(daily["known_micro_usd"])
        self.assertEqual(daily["first_parse"], [1, 1])

    def test_degraded_turn_distinguishes_failed_roots_and_kept_draft(self):
        fallback = retry()
        del fallback["model_retries"]
        fallback.update({"model_completions": 3, "brief_calls": 1, "elevate_runs": 1,
                         "elevate_runs.root_completed.rejected": 1, "arrange_runs": 1,
                         "arrange_runs.root_truncated.unassessed": 1, "review_runs": 1,
                         "review_runs.root_failed.unassessed": 1})
        mixed = Counter(draft())
        mixed.update(fallback)
        self.poll(0, self.snapshot(0))
        self.poll(1, self.snapshot(1, guided=draft()))
        self.poll(2, self.snapshot(2, guided=mixed))
        r = self.report(2)
        c = r["totals"]
        self.assertEqual((c["guided.requests"], c["guided.degraded"], c["guided.final_original"]), (2, 1, 1))
        self.assertEqual((c["guided.root_completed"], c["guided.root_truncated"], c["guided.root_failed"]),
                         (6, 1, 1))
        self.assertEqual((c["guided.bill_known"], c["guided.bill_unknown"], c["guided.micro_usd"]), (1, 1, 5000))
        self.assertIsNone(r["billing"])

    def test_price_only_change_never_rebills_a_previous_turn(self):
        self.poll(0, self.snapshot(0, guided=draft()))
        row = draft()
        row["first_accepted.final_new.micro_usd"] += 1
        self.assertEqual(self.poll(1, self.snapshot(1, guided=row)), "invalid")
        self.assertEqual(self.report(1)["valid"], 0)

    def test_wrong_registration_body_and_aggregate_rejected(self):
        for mismatch in (dict(period=30), dict(sdk=[0, 9, 0])):
            with self.assertRaises(ValueError):
                profile({**self.meta, **mismatch})
        self.assertEqual(motif.filename({**self.meta, "environment": "production", "samples": "usage"}),
                         "motif-0.10.0-production-real.json")
        for field, value in [("sdk", "0.9.0"), ("synthetic", False), ("environment", "production"),
                             ("from", stamp(self.t-180)), ("to", stamp(self.t+60)), ("entries", {"secret": {}})]:
            self.assertEqual(self.poll(0, {**self.snapshot(0), field: value}), "invalid")
        for field, value in [
            ("active", 2), ("sse_closed", 1), ("bill_unknown", 1), ("degraded", 2),
            ("first_accepted.final_new", 2), ("model_retries", 1), ("review_runs", False),
            ("chat_runs.root_failed.unassessed", 1), ("chat_runs.root_completed.unassessed", 0),
            ("first_accepted.final_new.micro_usd", -1), ("private-sentinel", "private-sentinel"),
        ]:
            row = {**draft(), field: value}
            self.assertEqual(self.poll(0, self.snapshot(0, guided=row)), "invalid", field)
        row = draft()
        del row["first_accepted.final_new.micro_usd"]
        self.assertEqual(self.poll(0, self.snapshot(0, guided=row)), "invalid")
        self.assertFalse(self.report(1)["totals"])
        for filename in (QUEUE, HISTORY, "report.json", "daily.json", "daily.md"):
            self.assertNotIn(b"private-sentinel", (self.root / filename).read_bytes())

    def test_gap_restart_rollback_and_revoke(self):
        self.poll(0, self.snapshot(0, guided=draft(2)))
        self.assertEqual(self.poll(1, self.snapshot(1, guided=draft(1), studio=draft(4))), "invalid")
        self.assertEqual(self.poll(2, self.snapshot(2, guided=draft(4))), "gap")
        for i in (3, 4):
            data = self.snapshot(i, guided=draft(i-2))
            data["from"] = stamp(self.t+121)
            self.assertEqual(self.poll(i, data), "restart" if i == 3 else "observed")
        self.assertEqual(self.report(4)["totals"]["guided.requests"], 1)
        with database(self.root, HISTORY, self.g) as db:
            packet = json.loads(db.execute("SELECT packet FROM windows").fetchone()[0])
        packet["window"]["counts"]["guided.finished"] = 2
        with self.assertRaises(ValueError):
            validate(packet, self.meta)
        (self.path.parent / "enabled").unlink()
        self.assertEqual(self.poll(4), "disabled")
        for name in (QUEUE, HISTORY, "daily.json", "daily.md"):
            self.assertFalse((self.root / name).exists())
        self.assertTrue(self.path.exists())
