"""Deterministic replay through the real relay, without a host database or network."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import feedback_daily as daily
from feedback_relay import comparison, enroll, tick
from feedback_store import database, encode
from test_feedback_contract import samples

START = 1767225600  # 2026-01-01 UTC
P = 7200
DAY = daily.DAY


def task(i, revision=1, missing_bill=False):
    # 10 eligible tasks across 9 active windows, then two empty windows.
    packet = samples()[3]
    packet["revision"] = revision
    row = packet["window"]
    ids = [1, 2] if i == 1 else [i+1] if 2 <= i <= 9 else []
    counts = dict.fromkeys(row["counts"], 0)
    counts.update(tasks=len(ids), first_assessed=sum(j <= 8 for j in ids),
                  first_pass=sum(j <= 6 for j in ids), accepted=sum(j <= 8 for j in ids),
                  rejected=sum(j > 8 for j in ids))
    row["counts"] = counts
    if ids and not missing_bill:
        row["billing"] = dict(currency="USD", covered=len(ids), micros=len(ids)*1_600_000)
    return packet


class Daily(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name)
        self.root = self.base / "current"
        self.now = START - 1
        clock = patch("time.time", side_effect=lambda: self.now)
        stamp = patch("feedback_relay.marker", return_value=(START-1)*10**9)
        for mock in (clock, stamp):
            mock.start()
            self.addCleanup(mock.stop)

    def init(self, index=3, root=None, slots=48, **changes):
        meta = dict(samples()[index]["profile"], period=P)
        meta.update(changes)
        return enroll(root or self.root, meta, slots, slots, START + 5*DAY)

    def write(self, i, packet, root=None):
        root = root or self.root
        g = json.loads((root / "grant.json").read_text())
        profile = packet["profile"] = g["profile"]
        row = packet["window"]
        end = START + i*profile["period"]
        row.update(period=profile["period"], end=end)
        if profile["basis"] == "sdk":
            packet = row
        else:
            row["sdk"] = profile["sdk"]
        file = root / "source" / f"window-{end}.json"
        file.write_text(encode(packet))
        file.chmod(0o600)

    def run_day(self, now, root=None):
        self.now = now
        root = root or self.root
        tick(root, "send")
        tick(root, "receive", with_daily=True)
        return json.loads((root / "daily.json").read_text())["days"]

    def test_plan_replay_two_days_and_late_correction(self):
        self.init()
        for i in range(1, 12):
            self.write(i, task(i))
            self.run_day(START+i*P)
        day, = self.run_day(START+DAY)
        self.assertEqual((day["date"], day["coverage"], day["idle"], day["missing"]),
                         ("2026-01-01", [11, 12], 2, 1))
        self.assertEqual(day["late"], 0)
        self.assertEqual(day["review"], ["window_gap"])
        m = day["measures"]
        self.assertEqual((m["first_pass"], m["first_coverage"]), ([6, 8], [8, 10]))
        self.assertEqual((m["final_pass"], m["final_coverage"]), ([8, 10], [10, 10]))
        self.assertEqual(m["cost_per_accepted"], dict(currency="USD", micros_per_accepted=[16000000, 8]))
        for i in range(13, 25):
            self.write(i, task(10))
        now = START+2*DAY
        _, second = self.run_day(now)
        self.assertEqual((second["idle"], second["coverage"]), (12, [12, 12]))
        self.write(12, task(12))  # midnight belongs to day one
        self.write(9, task(9, 2, missing_bill=True))
        changed, same = self.run_day(now+1)
        self.assertEqual(same, second)
        self.assertEqual((changed["late"], changed["revised"], changed["updated"]), (1, 1, now+1))
        self.assertEqual(changed["coverage"], [12, 12])
        self.assertEqual(changed["measures"]["billing_coverage"], [9, 10])
        self.assertIsNone(changed["measures"]["cost_per_accepted"])
        self.assertEqual(changed["review"], ["incomplete_billing"])
        self.assertEqual(self.run_day(now+2), [changed, same])
        self.assertIn("首次合格 6/8", (self.root / "daily.md").read_text(encoding="utf-8"))
        for path in self.root.glob("daily.*"):
            self.assertFalse(path.stat().st_mode & 0o077)

    def test_mixed_currency_pending_or_no_acceptance(self):
        self.init()
        self.write(1, task(1))
        packet = task(2)
        packet["window"]["billing"]["currency"] = "CNY"
        self.write(2, packet)
        row, = self.run_day(START+2*P)
        self.assertEqual(set(row["billing"]), {"CNY", "USD"})
        self.assertIsNone(row["measures"]["cost_per_accepted"])
        packet = task(2, 2)
        packet["window"]["counts"].update(accepted=0, pending=1)
        self.write(2, packet)
        row, = self.run_day(START+2*P)
        self.assertIsNone(row["measures"]["cost_per_accepted"])
        self.assertEqual(row["measures"]["final_coverage"], [2, 3])
        self.write(1, task(9, 2))
        self.write(2, task(9, 3))
        row, = self.run_day(START+2*P)
        self.assertEqual(row["measures"]["final_pass"], [0, 2])
        self.assertIsNone(row["measures"]["cost_per_accepted"])

    def test_product_denominators(self):
        for index in (2, 3, 4):
            root = self.base / str(index)
            self.init(index, root)
            self.write(1, samples()[index], root)
            row, = self.run_day(START+P, root)
            self.assertFalse(row["closed"])
            m = row["measures"]
            if index == 2:
                self.assertEqual(m["retries_per_run"], [1, 3])
                self.assertNotIn("final_pass", m)
            elif index == 3:
                self.assertIsNone(m["first_pass"])
                self.assertEqual(m["first_coverage"], [0, 1])
            else:
                self.assertEqual(m["final_pass"], [0, 1])
                self.assertIn("write_conflict", row["review"])

    def test_conflict_retention_and_unknown_timing(self):
        g = self.init(slots=3)
        self.write(1, task(1))
        self.write(2, task(2))
        self.run_day(START+2*P)
        with database(self.root, "history.sqlite", g) as db, db:
            db.execute("DROP TABLE arrivals")  # upgrade from v1
        self.write(2, task(1))
        row, = self.run_day(START+3*P)
        self.assertEqual((row["timing_unknown"], row["late"], row["conflicts"]), (1, 0, 1))
        row, = self.run_day(START+4*P)
        self.assertEqual((row["expired"], row["missing"], row["coverage"]), (1, 2, [0, 4]))
        self.assertIn("retention_gap", row["review"])
        self.assertFalse(row["measures"])
        self.assertEqual(len(self.run_day(START+2*DAY)), 1)

    def test_midnight_without_divisible_period_and_partial_start(self):
        # Last closure before midnight and first closure afterwards, with a 7-hour period.
        period = 7*3600
        g = self.init(period=period)
        stop = (START+DAY)//period*period
        days = self.run_day(stop+period)
        self.assertEqual([row["date"] for row in days], ["2026-01-01", "2026-01-02"])
        self.assertEqual((days[0]["through"], days[1]["since"]), (stop, stop))
        self.assertEqual(sum(d["expected"] for d in days), (stop+period-g["since"])//period)
        self.assertEqual(days[0]["partial_start"], bool(START % period))

    def test_unavailable_and_disabled_reports(self):
        self.init()
        self.assertEqual(self.run_day(START), [])
        day, = self.run_day(START+P)
        self.assertEqual((day["missing"], day["idle"], day["totals"]), (1, 0, {}))
        tick(self.root, "receive")
        self.assertFalse(list(self.root.glob("daily.*")))
        original = daily.publish

        def withdraw(root, report):
            original(root, report)
            self.now = START+5*DAY

        with patch("feedback_daily.publish", side_effect=withdraw):
            self.assertEqual(tick(self.root, "receive", with_daily=True), "disabled")
        self.assertFalse(list(self.root.glob("daily.*")))

    def test_version_comparison_and_grant_boundaries(self):
        other = self.base / "other"
        self.init()
        self.init(root=other, sdk=[0, 8, 0], host=[1, 0, 1])
        for root in (self.root, other):
            self.write(1, task(1), root)
            self.run_day(START+DAY, root)
        date = "2026-01-01"
        out = comparison(other, date, self.root, date)
        self.assertIn("host_changed", out["warnings"])
        self.assertIn("incomplete_windows", out["warnings"])
        self.assertEqual(out["before"]["profile"]["sdk"], [0, 8, 0])
        a = out["after"]
        pair = (a["profile"], a["day"])
        for field, value in (("environment", "production"), ("samples", "usage"), ("basis", "sdk"),
                             ("product", "galac"), ("policy", 2), ("period", 60), ("entry", "other")):
            with self.assertRaises(ValueError):
                daily.compare(pair, (dict(a["profile"], **{field: value}), a["day"]))
        for changed in (dict(closed=False), dict(expired=1), dict(partial_start=True)):
            with self.assertRaises(ValueError):
                daily.compare(pair, (a["profile"], dict(a["day"], **changed)))
        tick(other, "revoke")
        with self.assertRaises(FileNotFoundError):
            comparison(other, date, self.root, date)
        self.assertFalse(list(other.glob("daily.*")))
        self.now = START+5*DAY
        self.assertEqual(tick(self.root, "send"), "disabled")
        self.assertFalse(list(self.root.glob("daily.*")))
