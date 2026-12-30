"""One local grant, two independent commits: store the window before acknowledging it."""
from collections import Counter
from contextlib import contextmanager
import json
import os
import sqlite3
import stat
import time

from feedback_contract import counters, validate
from feedback_report import require, unique


def encode(data):
    return json.dumps(data, sort_keys=True, separators=(",", ":"), allow_nan=False)


@contextmanager
def database(root, name, grant, create=False):
    path = root / name
    if create:
        path.touch(mode=0o600, exist_ok=False)
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1)
    require(info.st_uid == os.getuid() and not info.st_mode & 0o077)
    db = sqlite3.connect(path.absolute().as_uri() + "?mode=rw", uri=True, timeout=0.5)
    try:
        db.execute("PRAGMA trusted_schema=OFF")
        if create:
            with db:
                db.execute("CREATE TABLE registration (config TEXT NOT NULL)")
                db.execute("INSERT INTO registration VALUES (?)", (encode(grant),))
                db.execute("""CREATE TABLE windows (
                    end INTEGER PRIMARY KEY, packet TEXT NOT NULL,
                    pending INTEGER NOT NULL, conflict INTEGER NOT NULL)""")
                if name == "queue.sqlite":
                    db.execute("CREATE TABLE source (checked INTEGER, status TEXT, dropped INTEGER)")
                    db.execute("INSERT INTO source VALUES (0, 'missing', 0)")
        require(db.execute("SELECT config FROM registration").fetchall() == [(encode(grant),)])
        yield db
    finally:
        db.close()


def store(db, meta, packet, *, outgoing=False):
    """First write wins a revision. Only the authorized sender can issue a correction."""
    end = validate(packet, meta)["end"]
    previous = db.execute("SELECT packet, conflict FROM windows WHERE end=?", (end,)).fetchone()
    if previous:
        old = json.loads(previous[0], object_pairs_hook=unique)
        if old["revision"] > packet["revision"]:
            return "older"
        if old["revision"] == packet["revision"]:
            if previous[0] == encode(packet) and not previous[1]:
                return "duplicate"
            db.execute("UPDATE windows SET conflict=1 WHERE end=?", (end,))
            return "conflict"
    db.execute("INSERT OR REPLACE INTO windows VALUES (?, ?, ?, 0)",
               (end, encode(packet), int(outgoing)))
    return "stored"


def stage_receipt(db, meta, row):
    # Only a fresh, complete authority snapshot may replace a mutable receipt row.
    prev = db.execute("SELECT packet FROM windows WHERE end=?", (row["end"],)).fetchone()
    revision = 1
    if prev:
        old = json.loads(prev[0])
        if old["window"] == row:
            return
        revision = old["revision"] + 1
    store(db, meta, dict(schema=1, profile=meta, revision=revision, window=row), outgoing=True)


def flush(queue, history, grant, through):
    """Receiver transaction and sender acknowledgement deliberately do not share a commit."""
    meta = grant["profile"]
    period = meta["period"]
    cutoff = through - grant["history"] * period
    pending = queue.execute("SELECT end, packet FROM windows WHERE pending=1").fetchall()
    expired = sum(end <= cutoff for end, _ in pending)
    with history:
        history.execute("DELETE FROM windows WHERE end<=?", (cutoff,))
        # Separate metadata preserves the v1 packet and queue format. A legacy
        # window has no known first arrival, even when corrected after upgrade.
        if not history.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='arrivals'").fetchone():
            history.execute("CREATE TABLE arrivals (end INTEGER PRIMARY KEY, first_seen INTEGER, updated INTEGER)")
            history.execute("INSERT INTO arrivals(end) SELECT end FROM windows")
        history.execute("DELETE FROM arrivals WHERE end<=?", (cutoff,))
        now = int(time.time())
        for end, raw in pending:
            packet = json.loads(raw, object_pairs_hook=unique)
            require(validate(packet, meta)["end"] == end and grant["since"] < end <= through)
            if end > cutoff and store(history, meta, packet) == "stored":
                history.execute("""INSERT INTO arrivals VALUES (?, ?, ?)
                    ON CONFLICT(end) DO UPDATE SET updated=excluded.updated""", (end, now, now))
        for end, in queue.execute("SELECT end FROM windows WHERE conflict=1"):
            history.execute("UPDATE windows SET conflict=1 WHERE end=?", (end,))
    with queue:
        if expired:
            queue.execute("UPDATE source SET dropped=dropped+?", (expired,))
        queue.executemany("UPDATE windows SET pending=0 WHERE end=? AND packet=?", pending)


def summarize(history, queue, grant, through):
    """Recompute from distinct windows. A stale producer is independent of data coverage."""
    meta = grant["profile"]
    period = meta["period"]
    since = max(grant["since"], through - period * grant["history"])
    checked, source, dropped = queue.execute("SELECT * FROM source").fetchone()
    if checked and checked < through:
        source = "stale"
    return dict(profile=meta, source=source, dropped=dropped,
                **aggregate(history, meta, since, through, dropped))


def aggregate(history, meta, since, through, dropped=0):
    """Count the latest validated value per end in (since, through]."""
    expected = max(0, (through - since) // meta["period"])
    totals, bills = Counter(), {}
    valid = idle = conflicts = corrections = 0
    mismatch = False
    unit = {"receipts": "requests", "sdk": "started", "tasks": "tasks"}.get(meta["basis"])
    for end, raw, conflict in history.execute(
            "SELECT end, packet, conflict FROM windows WHERE end>? AND end<=?", (since, through)):
        if conflict:
            conflicts += 1
            continue
        packet = json.loads(raw, object_pairs_hook=unique)
        row = validate(packet, meta)
        require(row["end"] == end)
        c = counters(meta, row)
        valid += 1
        if meta["basis"] == "observations":
            idle += int(not any(c.values()))
        else:
            idle += int(c[unit] == 0 and c.get("registered", 0) == 0)
        corrections += int(packet["revision"] > 1)
        if meta["basis"] == "receipts" and c["replied"] != c["completed"]:
            mismatch = True
        totals.update(c)
        if row.get("billing"):
            b = row["billing"]
            bills.setdefault(b["currency"], Counter()).update(covered=b["covered"], micros=b["micros"])
    status = "warming" if not expected else "complete" if valid == expected else "partial"
    review = []
    if valid < expected:
        review.append("window_gap")
    if conflicts:
        review.append("revision_conflict")
    if dropped:
        review.append("queue_loss")
    if meta["basis"] == "receipts":
        if totals["registered"] < totals["requests"]:
            review.append("registration_gap")
        if totals["delivered"] < totals["registered"]:
            review.append("input_gap")
        if mismatch:
            review.append("reply_mismatch")
        if totals["unknown"]:
            review.append("unknown_state")
    elif meta["basis"] == "observations":
        if totals["write_conflicts"]:
            review.append("write_conflict")
        if totals["runs_with_gap"] or totals["interrupted_unknown"]:
            review.append("incomplete_observation")
    elif meta["basis"] == "sdk":
        if totals["accepted_truncation"]:
            review.append("accepted_truncation")
        if totals["runs_with_gap"] or totals["root_unknown"] or totals["write_errors"]:
            review.append("incomplete_observation")
        if totals["registered"] > totals["matched"]:
            review.append("registration_gap")
        if totals["with_model"] > totals["matched_model"]:
            review.append("model_evidence_gap")
        if totals["duplicates"] or totals["unmatched_observations"]:
            review.append("identity_mismatch")
    return dict(status=status, since=since, through=through,
                expected=expected, valid=valid, idle=idle, missing=expected-valid-conflicts,
                conflicts=conflicts, revised=corrections, totals=dict(totals),
                billing=bills or None, review=review)
