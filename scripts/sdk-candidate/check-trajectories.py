"""Validate synthetic upgrade archives against the three readers' confirmed facts."""
import json
from pathlib import Path
import sys

import atif


def inspect(path):
    data = path.read_bytes()
    errors = atif.validate(data)
    assert not errors, (path, errors)
    rows = [json.loads(line) for line in data.splitlines()]
    assert all(row["trajectory_id"] == path.name.split(".")[0] for row in rows[1:])
    origin = rows[1]["trajectory"]["extensions"]["org.orchest.session"]
    assert origin["basis"] == "committed"
    assert all("content" not in row["step"] and "actions" not in row["step"] for row in rows[2:])
    return origin, [row["step"] for row in rows[2:]]


def check(case):
    page = json.loads((case / "rust.json").read_bytes())["page"]
    before, old_steps = inspect(case / "before.atif.jsonl")
    after, steps = inspect(case / "after.atif.jsonl")
    assert before["through"] < after["through"] == page["through"]
    assert old_steps and steps[:len(old_steps)] == old_steps
    assert not any("terminal" in note for note in before["notes"])
    terminal, = [note for note in after["notes"] if "terminal" in note]
    result, = page["results"]
    assert terminal["seq"] == result["seq"] > before["through"]
    assert terminal["terminal"] == result["outcome"]["kind"] == "completed"
    assert terminal["start"] == result["start_seq"] and terminal["work"] == result["work_seq"]


cases = sorted(Path(sys.argv[1]).glob("*/*/rust.json"))
assert cases, "no completed upgrade cases"
for case in cases:
    check(case.parent)
print(f"Verified {len(cases)} before/after pairs against committed results.")
