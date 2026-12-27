"""Source accounting tests for the offline example, including valid but misleading ATIF."""
from copy import deepcopy
import json
import os
from pathlib import Path
import unittest

import atif
from adapter import encode, evidence, project, verify


def sample():
    return {"segment": "demo", "through": 10, "terminals": [10], "facts": [
        {"seq": 1, "boundary": "launch"},
        {"seq": 3, "role": "user", "accepted": 2, "parts": [{"omitted": "content"}]},
        {"seq": 4, "role": "agent", "parts": [
            {"call": "e4b0", "name": "check"}, {"text": "between"}, {"call": "e4b2", "name": "check"}]},
        {"seq": 5, "dispatch": "e4b0"},
        {"seq": 6, "dispatch": "e4b2"},
        {"seq": 7, "result": "e4b2", "state": "returned", "output": "second"},
        {"seq": 8, "result": "e4b0", "state": "returned", "output": "first"},
        {"seq": 9, "role": "agent", "parts": [{"text": "answer"}]},
        {"seq": 10, "terminal": "completed", "start": 1, "work": 3, "stop": "EndTurn"},
    ]}


class AdapterTest(unittest.TestCase):
    def checked(self, sources):
        rows = project(sources)
        verify(sources, encode(rows))
        return rows

    def test_multiple_actions_and_input(self):
        rows = self.checked([sample()])
        self.assertEqual(len(rows), 5)
        self.assertEqual(evidence(rows[2]["step"])["accepted"], 2)
        actions = rows[3]["step"]["actions"]
        self.assertEqual([a["output"][0]["text"] for a in actions], ["first", "second"])
        self.assertNotIn(b"metrics", encode(rows))
        self.assertTrue(all("arguments" not in a for a in actions))

    def test_valid_format_can_lose_or_invent_evidence(self):
        source = sample()
        for change in ("loss", "duplicate", "swap", "arguments", "terminal"):
            with self.subTest(change=change):
                rows = project([source])
                trajectory = rows[1]["trajectory"]
                a, b = rows[3]["step"]["actions"]
                if change == "loss":
                    rows.pop()
                    trajectory["step_count"] -= 1
                elif change == "duplicate":
                    rows.append(deepcopy(rows[-1]))
                    rows[-1]["step"]["step_id"] += 1
                    trajectory["step_count"] += 1
                elif change == "swap":
                    a["output"], b["output"] = b["output"], a["output"]
                elif change == "arguments":
                    a["arguments"] = {"extra": "private"}
                else:
                    evidence(trajectory)["notes"].pop()
                data = encode(rows)
                self.assertFalse(atif.validate(data))
                with self.assertRaises(ValueError):
                    verify([source], data)

    def test_fork_usage_counts_native_steps_once(self):
        parent = sample()
        parent["facts"][-2]["metrics"] = {"input_tokens": 5, "output_tokens": 3}
        child = {"segment": "retry", "through": 1, "fork_of": "demo", "terminals": [],
                 "facts": [{"seq": 1, "role": "agent", "parts": [{"text": "revision"}],
                            "metrics": {"input_tokens": 7, "output_tokens": 2}}]}
        rows = self.checked([parent, child])
        measured = [r["step"] for r in rows if "metrics" in r.get("step", {})]
        self.assertEqual(len(measured), 3)
        native = [s["metrics"] for s in measured if "original_trajectory_id" not in s]
        self.assertEqual(sum(m["input_tokens"] for m in native), 12)
        self.assertEqual(sum(m["output_tokens"] for m in native), 5)
        self.assertNotIn(b"cost", encode(rows))
        with self.assertRaises(ValueError):
            project([child])
        # Revoke permission to the parent answer, including all inherited copies.
        parent["facts"][-2]["parts"] = [{"omitted": "content"}]
        with self.assertRaises(ValueError):
            verify([parent, child], encode(rows))
        self.assertNotIn(b"answer", encode(self.checked([parent, child])))

    def test_gap_and_non_dispatch_do_not_imply_success(self):
        source = sample()
        source["facts"][3:7] = [
            {"seq": 5, "result": "e4b0", "state": "not_started"},
            {"seq": 6, "gap": "unlinked_result"},
        ]
        actions = self.checked([source])[3]["step"]["actions"]
        self.assertEqual([evidence(a)["state"] for a in actions], ["not_started", "proposed"])
        self.assertTrue(all("output" not in a for a in actions))
        source["facts"][3]["state"] = "returned"
        with self.assertRaises(ValueError):
            project([source])

    def test_bad_cut_or_coverage(self):
        for key, value in (("terminals", []), ("through", 9), ("segment", "file:///secret")):
            with self.assertRaises(ValueError):
                self.checked([{**sample(), key: value}])
        source = sample()
        source["facts"].reverse()
        with self.assertRaises(ValueError):
            project([source])
        with self.assertRaises(ValueError):
            project([sample(), sample()])

    def test_only_terminals_and_empty_cut(self):
        source = {"segment": "empty", "through": 0, "terminals": [], "facts": []}
        self.assertEqual(len(self.checked([source])), 2)
        source.update(through=4, terminals=[2, 4], facts=[
            {"seq": 1, "boundary": "launch"},
            {"seq": 2, "terminal": "failed", "failure": "Other", "start": 1, "work": None},
            {"seq": 3, "boundary": "launch"},
            {"seq": 4, "terminal": "aborted", "cancel": None, "start": 3, "work": None},
        ])
        self.assertEqual(len(self.checked([source])), 2)

    @unittest.skipUnless(os.environ.get("ORCHEST_ATIF_TEST_SOURCE"), "run scripts/check-atif.sh")
    def test_sqlite_reader(self):
        cuts = Path(os.environ["ORCHEST_ATIF_TEST_SOURCE"]).read_bytes().splitlines()
        before, after, restricted = [json.loads(line) for line in cuts]
        old = self.checked([before])[-1]["step"]["actions"]
        rows = self.checked([after])
        new = rows[-1]["step"]["actions"]
        self.assertEqual([evidence(a)["state"] for a in old], ["dispatched", "unknown"])
        self.assertEqual(old[0]["action_id"], new[0]["action_id"])
        self.assertEqual(new[0]["output"][0]["text"], "verified")
        self.assertNotIn("output", new[1])
        self.assertNotIn(b"secret", encode(rows))
        self.assertNotIn(b"verified", encode(self.checked([restricted])))
        with self.assertRaises(ValueError):
            verify([restricted], encode(rows))

    @unittest.skipUnless(os.environ.get("ORCHEST_ATIF_TEST_DOCS"), "run scripts/check-atif.sh")
    def test_native_sdk_documents(self):
        directory = Path(os.environ["ORCHEST_ATIF_TEST_DOCS"])
        cuts = Path(os.environ["ORCHEST_ATIF_TEST_SOURCE"]).read_bytes().splitlines()
        for name in ("hidden", "visible", "failed", "chat", "before", "after", "restricted"):
            with self.subTest(name=name):
                data = (directory / f"{name}.atif.jsonl").read_bytes()
                self.assertFalse(atif.validate(data))
                if name in ("before", "after", "restricted"):
                    index = ("before", "after", "restricted").index(name)
                    rows = [json.loads(line) for line in data.splitlines()]
                    # The SDK additionally attests durability and the enclosing step.
                    self.assertEqual(evidence(rows[1]["trajectory"]).pop("basis"), "committed")
                    self.assertEqual(evidence(rows[2]["step"]).pop("step_start"), 2)
                    verify([json.loads(cuts[index])], encode(rows))
