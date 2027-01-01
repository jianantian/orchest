import copy
import json
import os
from pathlib import Path
import sqlite3
import tempfile
import time
import unittest
from unittest.mock import patch

from feedback_relay import enroll, tick, QUEUE, HISTORY
from feedback_store import database, encode, store
from test_feedback_contract import samples


class Relay(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.parent = Path(d.name)

    def start(self, index=0, name="scope", slots=3, history=4):
        self.root = self.parent / name
        self.source = self.root / "source"
        self.item = samples()[index]
        self.meta = copy.deepcopy(self.item["profile"])
        self.grant = enroll(self.root, self.meta, slots, history, int(time.time()) + 3600)
        self.since = self.grant["since"]
        self.end = self.since + 60

    def run_at(self, action, delta=0):
        with patch("feedback_relay.time.time", return_value=self.end + delta):
            return tick(self.root, action)

    def write(self, path, data):
        path.write_text(encode(data))
        path.chmod(0o600)

    def receipt(self, rows, delta=0):
        through = self.end + delta
        data = dict(schema=1, period=60, since=self.since, until=self.grant["until"],
                    through=through, synthetic=True, sdk=[0, 9, 0],
                    windows=[dict(r, end=through - (len(rows)-i-1)*60) for i, r in enumerate(rows)])
        self.write(self.source / "receipts.json", data)

    def report(self, delta=0):
        self.run_at("receive", delta)
        return json.loads((self.root / "report.json").read_text())

    def sample(self, revision=1):
        item = copy.deepcopy(self.item)
        item["revision"] = revision
        item["window"]["end"] = self.end
        self.write(self.source / f"window-{self.end}.json",
                   item["window"] if self.meta["basis"] == "sdk" else item)
        self.run_at("send")

    def test_receipts_missing_late_ack_loss_and_stale(self):
        self.start()
        self.assertEqual(self.report(-60)["status"], "warming")
        self.assertEqual(self.report()["missing"], 1)
        self.assertEqual(self.run_at("send"), "missing")
        before, after = [x["window"] for x in samples()[:2]]
        self.receipt([before])
        self.run_at("send")
        self.assertIn("registration_gap", self.report()["review"])
        self.receipt([after])
        self.run_at("send")
        # Fail only the acknowledgement, after the receiver commits.
        with database(self.root, QUEUE, self.grant) as db:
            db.execute("""CREATE TRIGGER lost BEFORE UPDATE OF pending ON windows
                        BEGIN SELECT RAISE(ABORT, 'lost'); END""")
        with self.assertRaises(sqlite3.IntegrityError):
            self.report()
        with database(self.root, QUEUE, self.grant) as db:
            db.execute("DROP TRIGGER lost")
        for _ in range(2):
            self.run_at("send")
            r = self.report()
            self.assertEqual((r["revised"], r["totals"]["requests"], r["totals"]["replied"]), (1, 3, 2))
        self.assertEqual(self.run_at("send", 60), "stale")
        self.assertEqual(self.report(60)["missing"], 1)
        idle = {k: 0 for k in after}
        self.receipt([after, idle], 60)
        self.run_at("send", 60)
        r = self.report(60)
        self.assertEqual((r["valid"], r["idle"], r["missing"]), (2, 1, 0))

    def test_motif_and_murmur(self):
        for i, unit, n in [(2, "started", 3), (3, "tasks", 1), (4, "tasks", 2)]:
            self.start(i, str(i))
            self.sample()
            r = self.report()
            self.assertEqual((r["valid"], r["totals"][unit]), (1, n))
            self.assertIsNone(r["billing"])
            if i == 2:
                self.assertEqual(r["totals"]["model_retries"], 1)
            if i == 4:
                self.assertEqual(r["totals"]["accepted"], 0)

    def test_older_and_conflicting_revisions(self):
        self.start(4)
        self.sample(2)
        self.report()
        self.item["window"]["billing"] = {"currency": "USD", "covered": 1, "micros": 9}
        self.sample(1)
        self.assertIsNone(self.report()["billing"])
        self.sample(2)
        r = self.report()
        self.assertEqual((r["conflicts"], r["valid"], r["totals"]), (1, 0, {}))
        self.sample(3)
        self.assertEqual(self.report()["billing"]["USD"]["micros"], 9)
        # A delayed copy reaching the receiver cannot reverse an accepted correction.
        with database(self.root, HISTORY, self.grant) as db, db:
            self.item["window"]["end"] = self.end
            self.assertEqual(store(db, self.meta, self.item), "older")

    def test_sealed_window_cannot_change(self):
        self.start(2)
        self.sample()
        self.item["window"]["snapshot"]["events"]["compactions"] = 1
        self.sample()
        self.assertEqual(self.report()["review"], ["window_gap", "revision_conflict"])

    def test_bounded_queue_and_retention(self):
        self.start(0, slots=1, history=2)
        row = self.item["window"]
        for delta in (0, 60, 120):
            self.receipt([row], delta)
            self.run_at("send", delta)
        with database(self.root, QUEUE, self.grant) as db:
            self.assertEqual(db.execute("SELECT count(*) FROM windows").fetchone()[0], 1)
        r = self.report(120)
        self.assertEqual((r["expected"], r["valid"], r["missing"], r["dropped"]), (2, 1, 1, 2))
        self.assertIn("queue_loss", r["review"])
        self.assertEqual(self.report(240)["totals"], {})

    def test_no_raw_data_or_bad_scope(self):
        self.start()
        self.receipt([dict(self.item["window"], body="sensitive")])
        self.assertEqual(self.run_at("send"), "invalid")
        self.assertEqual(self.report()["source"], "invalid")
        for f in (QUEUE, HISTORY, "report.json"):
            self.assertNotIn(b"sensitive", (self.root / f).read_bytes())
        old = self.root
        self.start(0, "other")
        os.replace(old / QUEUE, self.root / QUEUE)
        with self.assertRaises(ValueError):
            self.report()
        (self.root / QUEUE).unlink()
        with self.assertRaises(FileNotFoundError):
            self.run_at("send")

    def test_bad_task_window_does_not_block_next_one(self):
        self.start(3)
        self.write(self.source / f"window-{self.end}.json", dict(self.item, body="sensitive"))
        self.item["window"]["end"] = self.end + 60
        self.write(self.source / f"window-{self.end + 60}.json", self.item)
        self.assertEqual(self.run_at("send", 60), "invalid")
        r = self.report(60)
        self.assertEqual((r["valid"], r["missing"], r["totals"]["tasks"]), (1, 1, 1))

    def test_revoke_during_publication(self):
        self.start(3)
        self.sample()
        from feedback_pull import replace_report

        def withdraw(root, report):
            replace_report(root, report)
            (self.source / "enabled").unlink(missing_ok=True)

        with patch("feedback_relay.replace_report", side_effect=withdraw):
            self.assertEqual(self.report(), {"status": "disabled"})
        self.assertFalse((self.root / HISTORY).exists())

    def test_receiver_rechecks_source_and_version(self):
        self.start(3)
        self.sample()
        with database(self.root, QUEUE, self.grant) as db, db:
            self.item["window"]["end"] = self.end
            self.item["profile"]["policy"] += 1
            db.execute("UPDATE windows SET packet=?", (encode(self.item),))
        with self.assertRaises(ValueError):
            self.report()
        with database(self.root, HISTORY, self.grant) as db:
            self.assertEqual(db.execute("SELECT count(*) FROM windows").fetchone()[0], 0)

    def test_revoke_expire_and_marker_replacement(self):
        for mode in ("revoke", "expire", "replace"):
            self.start(3, mode)
            self.sample()
            self.assertEqual(self.report()["valid"], 1)
            if mode == "replace":
                (self.source / "enabled").unlink()
                (self.source / "enabled").touch()
            if mode == "revoke":
                self.run_at("revoke")
            self.assertEqual(self.report(3700 if mode == "expire" else 0), {"status": "disabled"})
            self.assertEqual(list(self.root.glob("*.sqlite*")), [])
            self.assertEqual(list(self.source.iterdir()), [])
            (self.source / "enabled").touch()
            self.assertEqual(self.run_at("send"), "disabled")
            self.assertFalse((self.root / QUEUE).exists())


if __name__ == "__main__":
    unittest.main()
