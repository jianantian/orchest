"""External, offline ATIF v2 projection of authorized Orchest execution segments."""

from copy import deepcopy
import json
from pathlib import Path
import re
import sys

import atif

NS = "org.orchest.session"
HEADER = {"type": "meta", "meta": {"schema_version": "ATIF-v2.0", "document_type": "trajectories"}}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def extension(value):
    return {"extensions": {NS: value}}


def evidence(obj):
    return obj["extensions"][NS]


def message(segment, fact, calls):
    origin = {"seq": fact["seq"]}
    if "accepted" in fact:
        origin["accepted"] = fact["accepted"]
    step = {"source": fact["role"], **extension(origin)}
    # Only trusted host-provided step usage. Session budget snapshots are cumulative.
    if "metrics" in fact:
        metrics = fact["metrics"]
        require(set(metrics) == {"input_tokens", "output_tokens"} and
                all(type(v) is int and v >= 0 for v in metrics.values()), "unsupported usage")
        step["metrics"] = metrics
    for index, part in enumerate(fact["parts"]):
        if "omitted" in part:
            origin.setdefault("omitted", []).append([index, part["omitted"]])
            continue
        if "text" in part:
            block = {"type": "text", "text": part["text"]}
        else:
            key = part["call"]
            require(key == f"e{fact['seq']}b{index}" and key not in calls, "bad call origin")
            action_id = f"{segment}-{key}"
            action = {"action_id": action_id, "name": part["name"],
                      **extension({"call": key, "arguments": "withheld", "state": "proposed"})}
            step.setdefault("actions", []).append(action)
            calls[key] = action
            block = {"type": "action", "action_id": action_id}
        step.setdefault("content", []).append(block)
    return step


def project(sources):
    records = [HEADER]
    paths = {}
    for source in sources:
        key = source["segment"]
        require(re.fullmatch(r"[A-Za-z0-9_-]{1,64}", key) and key not in paths, "bad segment key")
        notes, steps, calls = [], [], {}
        info = {"through": source["through"], "notes": notes}
        path = {"agent": {"name": "Orchest"}, **extension(info)}
        # A host-attested fork at the end of a fixed parent cut. Child input is suffix only.
        if "fork_of" in source:
            parent = source["fork_of"]
            require(parent in paths and paths[parent], "missing fork prefix")
            path.update(parent_trajectory_id=parent, parent_reason="fork",
                        parent_step_id=len(paths[parent]))
            for step in deepcopy(paths[parent]):
                if "original_trajectory_id" not in step:
                    step.update(original_trajectory_id=parent, original_trajectory_reason="fork")
                steps.append(step)
        last = 0
        for fact in source["facts"]:
            seq = fact["seq"]
            require(last < seq <= source["through"], "unordered or out of range")
            last = seq
            if "role" in fact:
                steps.append(message(key, fact, calls))
            elif "dispatch" in fact:
                origin = evidence(calls[fact["dispatch"]])
                require(origin["state"] == "proposed", "duplicate dispatch")
                origin.update(dispatch=seq, state="dispatched")
            elif "result" in fact:
                action = calls[fact["result"]]
                origin = evidence(action)
                require("result" not in origin, "duplicate result")
                state = fact["state"]
                require(state in ("returned", "unknown", "not_started"), "invalid result state")
                if state == "not_started":
                    require("dispatch" not in origin, "contradictory dispatch")
                if state == "returned":
                    require("dispatch" in origin, "unproven dispatch")
                    if "output" in fact:
                        action["output"] = [{"type": "text", "text": fact["output"]}]
                    else:
                        origin["output"] = "withheld"
                origin.update(result=seq, state=state)
            else:
                if "terminal" in fact:
                    detail = {"completed": "stop", "failed": "failure", "aborted": "cancel"}
                    require(set(fact) == {"seq", "start", "work", "terminal", detail[fact["terminal"]]},
                            "unsupported terminal")
                else:
                    require(set(fact) in ({"seq", "gap"}, {"seq", "boundary"}), "unsupported fact")
                notes.append(fact)
        path["step_count"] = len(steps)
        if steps:
            path["first_step_id"] = 1
        records.append({"type": "trajectory", "trajectory_id": key, "trajectory": path})
        for step_id, step in enumerate(steps, 1):
            step["step_id"] = step_id
            records.append({"type": "step", "trajectory_id": key, "step": step})
        paths[key] = steps
    return records


def encode(records):
    return b"".join((json.dumps(row, ensure_ascii=False, allow_nan=False, sort_keys=True,
                                 separators=(",", ":")) + "\n").encode() for row in records)


def recover(step):
    """Invert the step mapping for source accounting, without replaying the runtime."""
    meta = evidence(step)
    parts = []
    msg = {"seq": meta["seq"], "role": step["source"], "parts": parts}
    if "accepted" in meta:
        msg["accepted"] = meta["accepted"]
    if "metrics" in step:
        msg["metrics"] = step["metrics"]
    actions = {a["action_id"]: a for a in step.get("actions", [])}
    for block in step.get("content", []):
        if block["type"] == "text":
            parts.append({"text": block["text"]})
            continue
        action = actions.pop(block["action_id"])
        ref = evidence(action)
        key = ref["call"]
        parts.append({"call": key, "name": action["name"]})
        if "dispatch" in ref:
            yield {"seq": ref["dispatch"], "dispatch": key}
        if "result" in ref:
            result = {"seq": ref["result"], "result": key, "state": ref["state"]}
            if "output" in action:
                result["output"] = action["output"][0]["text"]
            yield result
    require(not actions, "unreferenced action")
    for index, kind in meta.get("omitted", []):
        parts.insert(index, {"omitted": kind})
    yield msg


def verify(sources, data):
    require(not atif.validate(data), "ATIF validation failed")
    records = [json.loads(line) for line in data.splitlines()]
    recovered = {}
    for row in records:
        key = row.get("trajectory_id")
        if row["type"] == "trajectory":
            require(key not in recovered, "duplicate segment")
            recovered[key] = list(evidence(row["trajectory"])["notes"])
        if row["type"] == "step" and "original_trajectory_id" not in row["step"]:
            recovered[key].extend(recover(row["step"]))
    for source in sources:
        facts = sorted(recovered[source["segment"]], key=lambda f: f["seq"])
        require(facts == source["facts"], "source coverage or association mismatch")
        require([f["seq"] for f in facts if "terminal" in f] == source["terminals"],
                "committed result mismatch")
    # Restrict comparison to this producer profile, including inherited steps and
    # every optional field. A valid ATIF document may still add unauthorized data.
    require(data == encode(project(sources)), "unexpected content or lineage")


def main():
    sources = [json.loads(line) for line in sys.stdin if line.strip()]
    require(sources, "no authorized source")
    if len(sys.argv) == 3 and sys.argv[1] == "--check":
        verify(sources, Path(sys.argv[2]).read_bytes())
    else:
        require(len(sys.argv) == 1, "usage: adapter.py [--check file]")
        data = encode(project(sources))
        verify(sources, data)
        sys.stdout.buffer.write(data)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, TypeError, KeyError, IndexError, OSError, atif.AtifError):
        sys.exit("Export refused. Check source, coverage, lineage and permissions.")
