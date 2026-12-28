"""Read one trusted local producer's latest snapshot. No history, paths or payloads in output."""
import argparse
import json
import os
import time
from pathlib import Path

ROOTS = {"end_turn", "truncated", "other_stop", "failed", "cancelled", "aborted", "waiting", "unknown"}
DECISIONS = {"accepted", "rejected", "unassessed"}
EVENTS = {"model_retries", "tool_dispatches", "compactions", "runs_with_gap"}


def require(condition):
    if not condition:
        raise ValueError("invalid snapshot")


def count(value):
    require(type(value) is int and 0 <= value < 2**64)
    return value


def unique(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs))
    return result


def summarize(snapshot):
    require(type(snapshot) is dict and set(snapshot) == {
        "schema", "sdk", "synthetic", "started", "active", "outcomes", "events", "write_errors",
    })
    require(count(snapshot["schema"]) == 1 and type(snapshot["synthetic"]) is bool)
    sdk = snapshot["sdk"]
    require(type(sdk) is list and len(sdk) == 3 and all(count(v) < 2**32 for v in sdk))
    started, active = count(snapshot["started"]), count(snapshot["active"])
    classified = started - active
    outcomes = snapshot["outcomes"]
    require(type(outcomes) is dict and outcomes.keys() <= ROOTS)
    totals = {name: 0 for name in DECISIONS}
    roots = {}
    for name, row in outcomes.items():
        require(type(row) is dict and row.keys() <= DECISIONS)
        for decision, value in row.items():
            totals[decision] += count(value)
        roots[name] = sum(row.values())
    require(sum(roots.values()) == classified)
    events = snapshot["events"]
    require(type(events) is dict and events.keys() == EVENTS)
    require(count(events["runs_with_gap"]) <= classified)
    signals = []
    if outcomes.get("truncated", {}).get("accepted"):
        signals.append("accepted_truncation")
    if roots.get("unknown") or events["runs_with_gap"] or snapshot["write_errors"]:
        signals.append("incomplete_observation")
    return {
        "status": "observed" if started else "idle",
        "sdk": sdk, "synthetic": snapshot["synthetic"],
        "started": started, "active": active, "roots": roots,
        "decisions": totals, "assessed": classified - totals["unassessed"],
        "events": {name: count(events[name]) for name in EVENTS},
        "write_errors": count(snapshot["write_errors"]), "review": signals,
    }


def read_report(path, max_age):
    try:
        with path.open("rb") as stream:
            # Check the same inode we read, even while the producer replaces its file.
            age = time.time() - os.fstat(stream.fileno()).st_mtime
            if age < 0 or age > max_age:
                return {"status": "stale"}
            data = stream.read(16385)
        require(len(data) <= 16384)
        return summarize(json.loads(data, object_pairs_hook=unique))
    except FileNotFoundError:
        return {"status": "missing"}
    except OSError:
        return {"status": "unavailable"}
    except (ValueError, RecursionError):
        return {"status": "invalid"}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--max-age-seconds", type=int, required=True)
    args = parser.parse_args()
    if args.max_age_seconds <= 0:
        parser.error("max age must be positive")
    result = read_report(args.path, args.max_age_seconds)
    print(json.dumps(result, sort_keys=True))
    raise SystemExit(0 if result["status"] in ("observed", "idle") else 1)
