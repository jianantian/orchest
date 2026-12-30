"""Closed, versioned single-window summaries. No task identifiers or payloads."""
import argparse
import json
from pathlib import Path

from feedback_pull import coverage, receipt_row
from feedback_report import count, require, unique

ENTRY = {"galac": "coordinator", "motif": "creation", "murmur": "organize"}
BASES = ("receipts", "sdk", "tasks", "observations")
OBSERVATIONS = ("requests", "skipped", "full_pass", "partial_accept", "source_rejected",
                "pre_start_failed", "model_failed", "precondition_failed", "interrupted_unknown",
                "saved_full", "saved_partial", "write_conflicts", "save_failed",
                "runs", "model_retries", "runs_with_gap")
FINAL = ("accepted", "rejected", "partial", "unassessed", "pending")
TASKS = ("tasks", "skipped", "first_assessed", "first_pass", *FINAL,
         "kept_input", "validated", "write_conflicts")
INVALID = (ValueError, TypeError, KeyError, RecursionError, OverflowError)


def profile(data):
    require(type(data) is dict and set(data) == {
        "product", "entry", "environment", "samples", "sdk", "host", "policy", "basis", "period",
    })
    require(data["product"] in ENTRY and data["entry"] == ENTRY[data["product"]])
    require(data["environment"] in ("test", "staging", "production"))
    require(data["samples"] in ("synthetic", "usage"))
    require(data["basis"] in BASES)
    if data["basis"] == "observations":
        require(data["product"] == "murmur" and 5 <= count(data["period"]) <= 3600)
    require(0 < count(data["period"]) <= 86400 and 0 < count(data["policy"]) < 2**31)
    for key in ("sdk", "host"):
        v = data[key]
        require(type(v) is list and len(v) == 3 and all(count(x) < 10**9 for x in v))
    return data


def task_counts(row, meta):
    require(set(row) == {"schema", "end", "period", "sdk", "synthetic", "counts", "billing"})
    require(count(row["schema"]) == 1 and count(row["period"]) == meta["period"])
    require(row["sdk"] == meta["sdk"] and all(type(x) is int for x in row["sdk"]))
    require(row["synthetic"] is (meta["samples"] == "synthetic"))
    c = row["counts"]
    require(type(c) is dict and set(c) == set(TASKS))
    for value in c.values():
        count(value)
    eligible = c["tasks"] - c["skipped"]
    require(sum(c[k] for k in FINAL) == eligible)
    require(c["first_pass"] <= c["first_assessed"] <= eligible)
    require(c["kept_input"] <= eligible and c["write_conflicts"] <= c["validated"] <= eligible)
    require(c["write_conflicts"] + c["accepted"] <= eligible)
    bill = row["billing"]
    if bill is not None:
        require(type(bill) is dict and set(bill) == {"currency", "covered", "micros"})
        require(bill["currency"] in ("CNY", "USD"))
        require(0 < count(bill["covered"]) <= eligible)
        count(bill["micros"])


def validate(packet, expected):
    """Check metadata against the receiver's registration, never inferred from the payload."""
    require(type(packet) is dict and set(packet) == {"schema", "profile", "revision", "window"})
    require(count(packet["schema"]) == 1 and profile(packet["profile"]) == expected)
    require(0 < count(packet["revision"]) < 2**63)
    row = packet["window"]
    require(type(row) is dict and 0 < count(row["end"]) < 2**63)
    require(row["end"] % expected["period"] == 0)
    if expected["basis"] == "receipts":
        receipt_row(row)
    elif expected["basis"] == "sdk":
        require(packet["revision"] == 1)
        coverage(row, row["end"], expected["period"], expected["sdk"], expected["samples"] == "synthetic")
    elif expected["basis"] == "observations":
        require(packet["revision"] == 1 and set(row) == {"end", "previous", "observed", "counts"})
        p = expected["period"]
        start, stop = count(row["previous"]), count(row["observed"])
        require(row["end"] - p <= start < row["end"] <= stop < row["end"] + p)
        require(p <= stop - start <= p + 1)
        require(type(row["counts"]) is dict and set(row["counts"]) == set(OBSERVATIONS))
        for value in row["counts"].values():
            count(value)
    else:
        task_counts(row, expected)
    return row


def counters(meta, row):
    """Only additive counters. Keep the root/decision intersection for truncation review."""
    if meta["basis"] == "receipts":
        return {k: v for k, v in row.items() if k != "end"}
    if meta["basis"] in ("tasks", "observations"):
        return row["counts"]
    r = coverage(row, row["end"], meta["period"], meta["sdk"], meta["samples"] == "synthetic")
    return {"started": r["started"], "write_errors": r["write_errors"],
            "accepted_truncation": row["snapshot"]["outcomes"].get("truncated", {}).get("accepted", 0),
            **r["events"], **r["coverage"], **r["decisions"],
            **{"root_" + k: v for k, v in r["roots"].items()}}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("file", type=Path, help="JSON array of independent sample packets")
    args = parser.parse_args()
    try:
        with args.file.open("rb") as stream:
            raw = stream.read(131073)
        require(len(raw) <= 131072)
        packets = json.loads(raw, object_pairs_hook=unique)
        require(type(packets) is list and packets)
        for packet in packets:
            validate(packet, packet["profile"])
    except (*INVALID, OSError):
        parser.exit(1, "invalid feedback input\n")
    print(f"validated {len(packets)} windows")


if __name__ == "__main__":
    main()
