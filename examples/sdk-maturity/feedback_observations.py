"""Turn adjacent, authorized process observations into immutable interval packets."""
from collections import Counter
import json

from feedback_contract import OBSERVERS
from feedback_pull import read_private
from feedback_report import require
from feedback_store import encode, store


def stage(queue, source, grant, now, through):
    """Caller commits the high water mark and the corresponding packet together."""
    meta = grant["profile"]
    adapter = OBSERVERS[meta["product"]]
    try:
        raw = read_private(source / adapter.filename(meta), 16384)
    except FileNotFoundError:
        return "missing"
    point = adapter.project(raw, grant, now)
    if point is None:
        return "disabled"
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
        if point["started"] != old["started"] or point.get("fraction") != old.get("fraction"):
            require(point["started"] >= old["at"])
            status = "restart"
        else:
            require(point["expires"] == old["expires"])
            changes = {}
            for name in old["parts"].keys() | point["parts"].keys():
                change = Counter(point["parts"].get(name, {}))
                change.subtract(old["parts"].get(name, {}))
                require(all(n >= 0 for n in change.values()))
                changes[name] = change
            require(point["errors"] >= old["errors"] and point["missed"] >= old["missed"])
            elapsed = point["at"] - old["at"]
            if elapsed < p:
                # The host also publishes on exit. Never seal a short interval.
                return "short"
            status = "gap"
            if (end - p <= old["at"] < end and elapsed <= p + 1
                    and point["errors"] == old["errors"] and point["missed"] == old["missed"]):
                row = dict(end=end, previous=old["at"], observed=point["at"],
                           counts=adapter.interval(changes))
                store(queue, meta, dict(schema=1, profile=meta, revision=1, window=row), outgoing=True)
                status = "observed"
    queue.execute("INSERT OR REPLACE INTO baseline VALUES (1, ?, ?)", (encode(point), status))
    return status
