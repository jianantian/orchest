"""Opt-in same-user POSIX feedback relay. One fresh private directory per grant."""
import argparse
from contextlib import contextmanager, ExitStack
import fcntl
import json
import os
from pathlib import Path
import re
import secrets
import sqlite3
import time

import feedback_daily as daily
import feedback_observations
from feedback_contract import BASES, ENTRY, INVALID, profile
from feedback_pull import collect_receipts, enabled, private, read_private, replace_report
from feedback_report import count, require
from feedback_store import database, encode, flush, stage_receipt, store, summarize

QUEUE = "queue.sqlite"
HISTORY = "history.sqlite"
MAGIC = b"orchest-feedback-relay-v1"


def marker(root):
    source = root / "source"
    if not source.exists():
        return None
    private(source)
    if not enabled(source):
        return None
    st = (source / "enabled").lstat()
    return st.st_ctime_ns if st.st_nlink == 1 else None


def enroll(root, meta, slots, history, until):
    profile(meta)
    require(1 <= count(slots) <= 360 and slots <= count(history) <= 4096)
    p = meta["period"]
    now = int(time.time())
    require((now // p + 2) * p < count(until) <= now + 7 * 86400)
    root.mkdir(mode=0o700)
    (root / "lock").write_bytes(MAGIC)
    (root / "lock").chmod(0o600)
    source = root / "source"
    source.mkdir(mode=0o700)
    (source / "enabled").touch(mode=0o600)
    stamp = marker(root)
    since = (stamp // (p * 10**9) + 1) * p
    if since + p >= until:
        (source / "enabled").unlink()
        raise ValueError("grant too short")
    grant = dict(scope=secrets.token_hex(16), profile=meta, stamp=stamp, since=since,
                 slots=slots, history=history, until=until)
    for name in (QUEUE, HISTORY):
        with database(root, name, grant, create=True):
            pass
    with os.fdopen(os.open(root / "grant.json", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as fp:
        fp.write(encode(grant))
    return grant


def revoke(root):
    # Caller holds the grant lock. Never follow links or delete host source records.
    source = root / "source"
    if source.exists():
        private(source)
        (source / "enabled").unlink(missing_ok=True)
    daily.remove(root)
    replace_report(root, {"status": "disabled"})
    for name in (QUEUE, HISTORY):
        for suffix in ("", "-journal", "-wal", "-shm"):
            (root / (name + suffix)).unlink(missing_ok=True)
    for file in source.iterdir() if source.exists() else ():
        if re.fullmatch(r"receipts\.json|window-[0-9]+\.json", file.name):
            file.unlink(missing_ok=True)
    (root / "grant.json").unlink(missing_ok=True)
    return "disabled"


def stage_files(queue, source, grant, through):
    meta = grant["profile"]
    period = meta["period"]
    start = max(grant["since"], through - grant["slots"] * period)
    found = 0
    invalid = False
    for end in range(start + period, through + 1, period):
        try:
            packet = read_private(source / f"window-{end}.json", 16384)
            if meta["basis"] == "sdk":
                packet = dict(schema=1, profile=meta, revision=1, window=packet)
            require(packet["window"]["end"] == end)
            store(queue, meta, packet, outgoing=True)
            found += 1
        except FileNotFoundError:
            continue
        except INVALID:
            # Do not lose independent valid windows to one malformed input.
            invalid = True
    if invalid:
        return "invalid"
    return "observed" if found else "missing"


def stage(queue, root, grant, now, through):
    meta = grant["profile"]
    source = root / "source"
    period = meta["period"]
    cutoff = through - period * grant["slots"]
    with queue:
        checked, = queue.execute("SELECT checked FROM source").fetchone()
        require(through >= checked)
        lost, = queue.execute("SELECT count(*) FROM windows WHERE end<=? AND pending=1", (cutoff,)).fetchone()
        queue.execute("DELETE FROM windows WHERE end<=?", (cutoff,))
        queue.execute("UPDATE source SET dropped=dropped+?", (lost,))
    try:
        if meta["basis"] != "receipts":
            for file in source.iterdir():
                match = re.fullmatch(r"window-([0-9]{1,19})\.json", file.name)
                if match and int(match[1]) <= cutoff:
                    file.unlink(missing_ok=True)
        with queue:
            if meta["basis"] == "observations":
                status = feedback_observations.stage(queue, source, grant, now, through)
            elif through <= grant["since"]:
                status = "warming"
            elif meta["basis"] == "receipts":
                result = collect_receipts(source, now, period, grant["slots"], meta["sdk"],
                                          meta["samples"] == "synthetic", grant["until"])
                status = result["status"]
                if status == "complete":
                    for row in result["windows"]:
                        stage_receipt(queue, meta, row)
            else:
                status = stage_files(queue, source, grant, through)
    except INVALID:
        status = "invalid"
    except OSError:
        status = "unavailable"
    with queue:
        queue.execute("UPDATE source SET checked=?,status=?", (through, status))
    return status


@contextmanager
def locked(root):
    """Serialize two maintenance workers, never the host's request path."""
    private(root)
    with os.fdopen(os.open(root / "lock", os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as lock:
        require(lock.read(len(MAGIC) + 1) == MAGIC)
        deadline = time.monotonic() + 2
        while True:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except BlockingIOError:
                if time.monotonic() >= deadline:
                    raise
                time.sleep(0.02)
        yield


def active(root, grant):
    return time.time() < grant["until"] and marker(root) == grant["stamp"]


def comparison(root, before, other, after):
    # Hold both grants, in deterministic order. Do not read or persist exported reports.
    with ExitStack() as stack:
        grants = {}
        for path in sorted({root, other}):
            stack.enter_context(locked(path))
            grant = read_private(path / "grant.json", 4096)
            require(active(path, grant))
            profile(grant["profile"])
            grants[path] = grant
        now = int(time.time())

        def select(path, date):
            grant = grants[path]
            with database(path, HISTORY, grant) as history:
                row, = [d for d in daily.days(history, grant, now) if d["date"] == date]
            return grant["profile"], row

        result = daily.compare(select(root, before), select(other, after))
        require(all(active(path, g) for path, g in grants.items()))
        return result


def tick(root, action, *, with_daily=False):
    require(action in ("send", "receive", "revoke"))
    with locked(root):
        if action == "revoke" or not (root / "grant.json").exists():
            return revoke(root)
        grant = read_private(root / "grant.json", 4096)
        if not active(root, grant):
            return revoke(root)
        now = int(time.time())
        period = profile(grant["profile"])["period"]
        through = now - now % period
        with database(root, QUEUE, grant) as queue:
            if action == "send":
                status = stage(queue, root, grant, now, through)
            else:
                with database(root, HISTORY, grant) as history:
                    flush(queue, history, grant, through)
                    report = summarize(history, queue, grant, through)
                    status = report["status"]
                    if with_daily:
                        digest = dict(rule=daily.RULE, generated=now, profile=grant["profile"],
                                      source=report["source"], dropped=report["dropped"],
                                      days=daily.days(history, grant, now))
        stopped = grant["profile"]["basis"] == "observations" and status == "disabled"
        if stopped or not active(root, grant):
            return revoke(root)
        if action == "receive":
            if with_daily:
                daily.publish(root, digest)
            else:
                daily.remove(root)
            replace_report(root, report)
        return status if active(root, grant) else revoke(root)


def version(raw):
    if not re.fullmatch(r"[0-9]{1,9}(\.[0-9]{1,9}){2}", raw):
        raise argparse.ArgumentTypeError("expected three numeric components")
    return list(map(int, raw.split(".")))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(dest="action", required=True)
    init = actions.add_parser("init", help="create a new grant and its source directory")
    init.add_argument("directory", type=Path)
    init.add_argument("--product", choices=ENTRY, required=True)
    init.add_argument("--environment", choices=("test", "staging", "production"), required=True)
    init.add_argument("--basis", choices=BASES, required=True)
    init.add_argument("--samples", choices=("synthetic", "usage"), required=True)
    for option in ("sdk", "host"):
        init.add_argument("--" + option, type=version, required=True)
    for option in ("period", "slots", "history", "until", "policy"):
        init.add_argument("--" + option, type=int, required=True)
    for action in ("send", "receive", "revoke"):
        sub = actions.add_parser(action)
        sub.add_argument("directory", type=Path)
        if action != "revoke":
            sub.add_argument("--poll", type=int, default=0)
        if action == "receive":
            sub.add_argument("--daily", action="store_true", help="also replace private UTC daily summaries")
    compare = actions.add_parser("compare", help="compare two authorized UTC dates, output to stdout only")
    compare.add_argument("directory", type=Path)
    compare.add_argument("before")
    compare.add_argument("other", type=Path)
    compare.add_argument("after")
    a = parser.parse_args()
    os.umask(0o077)
    if a.action == "compare":
        print(json.dumps(comparison(a.directory, a.before, a.other, a.after), sort_keys=True))
        return
    if a.action == "init":
        meta = {k: vars(a)[k] for k in ("product", "environment", "basis", "samples", "sdk",
                                       "host", "policy", "period")}
        meta["entry"] = ENTRY[a.product]
        grant = enroll(a.directory, meta, a.slots, a.history, a.until)
        print(json.dumps({"since": grant["since"], "until": grant["until"]}))
        return
    delay = 1
    poll = getattr(a, "poll", 0)
    require(0 <= poll <= 86400)
    while True:
        try:
            status = tick(a.directory, a.action, with_daily=getattr(a, "daily", False))
        except (*INVALID, OSError, sqlite3.Error):
            status = "unavailable"
        print(status, flush=True)
        if not poll or status == "disabled":
            return int(status in ("unavailable", "invalid"))
        delay = min(delay * 2, 30) if status == "unavailable" else 1
        sleep = max(poll, delay)
        try:
            deadline = read_private(a.directory / "grant.json", 4096)["until"]
            sleep = min(sleep, max(0.1, deadline - time.time()))
        except (*INVALID, OSError):
            pass
        time.sleep(sleep)


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (*INVALID, OSError, sqlite3.Error):
        raise SystemExit("feedback operation unavailable")
