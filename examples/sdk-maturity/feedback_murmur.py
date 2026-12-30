"""Project Murmur's local v1 process counters into independent observation intervals."""
from collections import Counter
from datetime import datetime, timezone
import json

from feedback_contract import OBSERVATIONS
from feedback_pull import read_private
from feedback_report import count, require, summarize
from feedback_store import encode, store


def keys(obj, names, *, sparse=False):
    allowed = set(names.split())
    require(type(obj) is dict and (obj.keys() <= allowed if sparse else obj.keys() == allowed))


def group(obj, names):
    keys(obj, names, sparse=True)
    return sum(count(n) for n in obj.values())


def timestamp(value):
    require(type(value) is str and len(value) == 20)
    fmt = "%Y-%m-%dT%H:%M:%SZ"
    dt = datetime.strptime(value, fmt).replace(tzinfo=timezone.utc)
    require(dt.strftime(fmt) == value)
    return int(dt.timestamp())


def task(row):
    keys(row, "requests in_flight precondition_failed interrupted_unknown skipped validation persistence delivered")
    requests, active = count(row["requests"]), count(row["in_flight"])
    pre, interrupted = count(row["precondition_failed"]), count(row["interrupted_unknown"])
    skipped = group(row["skipped"], "empty_sources unchanged_fingerprint")
    validated = group(row["validation"], "full_pass partial_accept source_rejected pre_start_failed model_failed")
    persisted = group(row["persistence"], "saved conflict save_failed")
    d, v, w = row["delivered"], row["validation"], row["persistence"]
    keys(d, "full partial unsaved")
    full, partial, unsaved = (count(d[k]) for k in ("full", "partial", "unsaved"))
    require(full + partial == w.get("saved", 0) and persisted == full + partial + unsaved)
    require(full <= v.get("full_pass", 0) and partial <= v.get("partial_accept", 0))
    require(persisted <= v.get("full_pass", 0) + v.get("partial_accept", 0))
    # A guard may be interrupted between validation and persistence.
    require(skipped + pre + validated <= requests)
    require(skipped + pre + interrupted + active + persisted <= requests)
    return dict(requests=requests, skipped=skipped, precondition_failed=pre,
                interrupted_unknown=interrupted, **v, saved_full=full, saved_partial=partial,
                write_conflicts=w.get("conflict", 0), save_failed=w.get("save_failed", 0))


def project(data, grant, now):
    meta = grant["profile"]
    require(type(data) is dict and count(data["schema"]) == 1)
    require(data["sdk"] == meta["sdk"] and all(type(x) is int for x in data["sdk"]))
    require(data["samples"] == meta["samples"] and data["environment"] == meta["environment"])
    if data["status"] == "disabled":
        keys(data, "schema status sdk environment samples snapshot_at")
        require(grant["stamp"] // 10**9 < timestamp(data["snapshot_at"]) <= now)
        return None
    keys(data, "schema status sdk environment samples window write_errors sdk_runs model_calls spine_tasks")
    require(data["status"] == "ok")
    w = data["window"]
    keys(w, "started_at snapshot_at period_secs expires_at missed_windows")
    require(count(w["period_secs"]) == meta["period"])
    started, at, expires = (timestamp(w[k]) for k in ("started_at", "snapshot_at", "expires_at"))
    require(grant["stamp"] // 10**9 < started <= at <= now < grant["until"] <= expires)
    require(expires <= started + 7 * 86400)
    keys(data["spine_tasks"], "review adjust", sparse=True)
    parts = {k: task(v) for k, v in data["spine_tasks"].items()}
    keys(data["sdk_runs"], "murmur-organizer murmur-library", sparse=True)
    for name, row in data["sdk_runs"].items():
        keys(row, "started active outcomes diagnostics events")
        group(row["diagnostics"], "model_transport model_timeout model_http model_stream model_unknown tool_batch unknown")
        fields = {k: row[k] for k in ("started", "active", "outcomes", "events")}
        sdk = summarize(dict(schema=1, sdk=meta["sdk"], synthetic=meta["samples"] == "synthetic",
                             write_errors=0, **fields))
        if name == "murmur-organizer":
            parts["runs"] = dict(runs=sdk["started"], model_retries=sdk["events"]["model_retries"],
                                 runs_with_gap=sdk["events"]["runs_with_gap"])
    keys(data["model_calls"], "structured analyze_with_images", sparse=True)
    for row in data["model_calls"].values():
        keys(row, "pre_start terminal json_parse structure_check")
        group(row["pre_start"], "input_too_large config_missing config_invalid")
        total = group(row["terminal"], "ok timeout cancelled truncated failed unknown")
        require(group(row["json_parse"], "ok invalid_json unassessed") == total)
        require(group(row["structure_check"], "ok invalid_structure unassessed") == total)
    return dict(started=started, at=at, expires=expires, parts=parts,
                missed=count(w["missed_windows"]), errors=count(data["write_errors"]))


def stage(queue, source, grant, now, through):
    """Caller commits the high water mark and the corresponding packet together."""
    try:
        raw = read_private(source / "snapshot.json", 16384)
    except FileNotFoundError:
        return "missing"
    point = project(raw, grant, now)
    if point is None:
        return "disabled"
    meta = grant["profile"]
    p = meta["period"]
    if point["at"] < grant["since"]:
        return "warming"
    queue.execute("CREATE TABLE IF NOT EXISTS baseline (id INTEGER PRIMARY KEY, point TEXT, status TEXT)")
    prior = queue.execute("SELECT point, status FROM baseline WHERE id=1").fetchone()
    # A poll may cross a UTC tick after the producer wrote the file.
    end = point["at"] // p * p
    if now - point["at"] >= p or end <= through - p * grant["slots"]:
        return "stale"
    status = "warming"
    if prior:
        old = json.loads(prior[0])
        if point == old:
            return prior[1]
        require(point["at"] > old["at"] and point["started"] >= old["started"])
        if point["started"] != old["started"]:
            require(point["started"] >= old["at"])
            status = "restart"
        else:
            require(point["expires"] == old["expires"])
            delta = Counter()
            for name in old["parts"].keys() | point["parts"].keys():
                change = Counter(point["parts"].get(name, {}))
                change.subtract(old["parts"].get(name, {}))
                require(all(n >= 0 for n in change.values()))
                delta.update(change)
            require(point["errors"] >= old["errors"] and point["missed"] >= old["missed"])
            elapsed = point["at"] - old["at"]
            if elapsed < p:
                # The host also publishes on exit. Never seal a short interval.
                return "short"
            status = "gap"
            if (end - p <= old["at"] < end and elapsed <= p + 1
                    and point["errors"] == old["errors"] and point["missed"] == old["missed"]):
                row = dict(end=end, previous=old["at"], observed=point["at"],
                           counts={k: delta[k] for k in OBSERVATIONS})
                store(queue, meta, dict(schema=1, profile=meta, revision=1, window=row), outgoing=True)
                status = "observed"
    queue.execute("INSERT OR REPLACE INTO baseline VALUES (1, ?, ?)", (encode(point), status))
    return status
