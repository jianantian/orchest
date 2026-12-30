"""Motif 0.10.0 chat evidence. Requests start immediately, results accrue on drop."""
from collections import Counter
from datetime import datetime, timezone
import re

from feedback_report import count, require

ENTRIES = ("guided", "studio")
FIRST = ("first_accepted", "first_rejected", "first_unassessed", "first_failed")
FINAL = ("final_original", "final_new", "final_edit", "final_conversation", "final_rejected", "final_failed")
SSE = ("sse_queued", "sse_closed", "sse_not_attempted")
RUNS = ("chat_runs", "elevate_runs", "arrange_runs", "review_runs", "other_runs")
ROOTS = ("completed", "truncated", "other_stop", "failed", "cancelled", "aborted", "waiting", "unknown")
RESULTS = tuple(f"root_{root}" for root in ROOTS)
FIELDS = ("requests", "finished", *FIRST, *FINAL, *SSE, *RUNS, *RESULTS, "brief_calls", "degraded",
          "model_completions", "model_retries", "incomplete_usage", "bill_known", "bill_unknown", "micro_usd")
PAIRS = {f"{a}.{b}" for a in FIRST for b in FINAL}
OUTCOMES = {f"{stage}.root_{root}.{decision}" for stage in RUNS for root in ROOTS
            for decision in ("accepted", "rejected", "unassessed")}
SOURCE = ((set(FIELDS) - {"finished", "micro_usd", *RESULTS}) | {"active"} | OUTCOMES |
          {pair + suffix for pair in PAIRS for suffix in ("", ".micro_usd", ".bill_unknown")})


def check_profile(meta):
    require(meta["sdk"] == [0, 10, 0] and count(meta["period"]) == 60)


def environment(meta):
    return "local" if meta["environment"] == "test" else meta["environment"]


def filename(meta):
    source = "synthetic" if meta["samples"] == "synthetic" else "real"
    return f"motif-0.10.0-{environment(meta)}-{source}.json"


def timestamp(raw):
    # chrono emits RFC3339 with up to nine fractional digits.
    require(type(raw) is str and len(raw) <= 35)
    match = re.fullmatch(r"(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)(?:\.(\d{1,9}))?(?:Z|\+00:00)", raw)
    require(match)
    dt = datetime.fromisoformat(match[1]).replace(tzinfo=timezone.utc)
    return int(dt.timestamp()), int((match[2] or "").ljust(9, "0"))


def validate_summary(c):
    finished = c["finished"]
    for group in (FIRST, FINAL, SSE, ("bill_known", "bill_unknown")):
        require(sum(c[k] for k in group) == finished)
    require(sum(c[k] for k in RUNS) == sum(c[k] for k in RESULTS))
    require(c["degraded"] <= finished and c["final_failed"] <= c["bill_unknown"])
    require(c["bill_known"] <= c["model_completions"] + c["brief_calls"])
    require(c["bill_known"] or not c["micro_usd"])
    if not c["bill_unknown"]:
        require(not (c["model_retries"] or c["incomplete_usage"]))
        require(c["root_completed"] == sum(c[k] for k in RUNS))
    if not finished:
        require(not any(v for k, v in c.items() if k != "requests"))


def summary(c):
    # Check both the cumulative point and the difference. A new charge for a
    # previously finished request cannot masquerade as a second billed turn.
    stages, results = Counter(), Counter()
    for k, v in c.items():
        if k in OUTCOMES:
            stage, result, _ = k.split(".")
            stages[stage] += v
            results[result] += v
    require(all(stages[stage] == c[stage] for stage in RUNS))
    for label in (*FIRST, *FINAL):
        require(sum(c[p] for p in PAIRS if label in p.split(".")) == c[label])
    for pair in PAIRS:
        known = c[pair] - c[pair + ".bill_unknown"]
        require(known >= 0)
        if known:
            require(pair + ".micro_usd" in c)
        else:
            require(not c[pair + ".micro_usd"])
        if pair.endswith(".final_failed"):
            require(known == 0)
    require(sum(c[p + ".bill_unknown"] for p in PAIRS) == c["bill_unknown"])
    out = {k: c[k] for k in FIELDS}
    out.update(results)
    out["micro_usd"] = sum(c[p + ".micro_usd"] for p in PAIRS)
    validate_summary(out)
    return out


def project(data, grant, now):
    meta = grant["profile"]
    require(type(data) is dict and set(data) == {"sdk", "environment", "synthetic", "from", "to", "entries"})
    require(data["sdk"] == "0.10.0" and data["environment"] == environment(meta))
    require(data["synthetic"] is (meta["samples"] == "synthetic"))
    started, fraction = timestamp(data["from"])
    at, _ = timestamp(data["to"])
    require(grant["stamp"] < started * 10**9 + fraction and started < at <= now < grant["until"])
    entries = data["entries"]
    require(type(entries) is dict and entries.keys() <= set(ENTRIES))
    parts = {}
    for name, row in entries.items():
        require(type(row) is dict and row.keys() <= SOURCE and {"requests", "active"} <= row.keys())
        require(all(count(value) < 2**64 - 1 for value in row.values()))
        # active is a gauge. Only starts and finishes may be differenced.
        c = Counter(row)
        c["finished"] = count(c["requests"] - c.pop("active"))
        summary(c)
        parts[name] = c
    return dict(started=started, fraction=fraction, at=at, parts=parts, expires=None, missed=0, errors=0)


def interval(changes):
    return {f"{entry}.{k}": v for entry in ENTRIES
            for k, v in summary(changes.get(entry, Counter())).items()}


def validate_counts(c):
    require(set(c) == {f"{entry}.{k}" for entry in ENTRIES for k in FIELDS})
    for entry in ENTRIES:
        validate_summary({k: c[f"{entry}.{k}"] for k in FIELDS})


def review(totals):
    for entry in ENTRIES:
        for key in ("bill_unknown", "incomplete_usage", "sse_closed", "degraded", "final_failed"):
            if totals[f"{entry}.{key}"]:
                yield f"{entry}.{key}"
