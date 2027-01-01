"""Local, single-source feedback reader for private POSIX directories."""
import argparse
import json
import os
import re
import stat
import tempfile
import time
from pathlib import Path

from feedback_report import count, require, summarize, unique


def private(path):
    info = path.lstat()
    require(stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid() and not info.st_mode & 0o077)


def enabled(inbox):
    try:
        info = (inbox / "enabled").lstat()
        return stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid() and info.st_size == 0
    except FileNotFoundError:
        return False


def coverage(data, end, period, sdk, synthetic):
    require(type(data) is dict and set(data) == {
        "end", "period", "snapshot", "registered", "matched", "with_model",
        "matched_model", "duplicates",
    })
    require(count(data["end"]) == end and count(data["period"]) == period)
    report = summarize(data["snapshot"])
    require(report["synthetic"] is synthetic and report["sdk"] == sdk and report["active"] == 0)
    total, matched, model, both, repeats = (
        count(data[key]) for key in ("registered", "matched", "with_model", "matched_model", "duplicates")
    )
    require(matched <= min(total, report["started"]) and both <= min(model, matched))
    require(matched - both <= total - model)
    report["coverage"] = {
        "registered": total, "matched": matched, "with_model": model, "matched_model": both,
        "unmatched_observations": report["started"] - matched, "duplicates": repeats,
    }
    if total and not report["started"]:
        report["status"] = "unobserved"
    if total > matched:
        report["review"].append("registration_gap")
    if model > both:
        report["review"].append("model_evidence_gap")
    if repeats or report["started"] > matched:
        report["review"].append("identity_mismatch")
    return report


def read_private(path, limit):
    require(stat.S_ISREG(path.lstat().st_mode))
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        info = os.fstat(stream.fileno())
        require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1)
        require(info.st_uid == os.getuid() and not info.st_mode & 0o077)
        raw = stream.read(limit + 1)
    require(len(raw) <= limit)
    return json.loads(raw, object_pairs_hook=unique)


def read_window(inbox, end, period, sdk, synthetic):
    try:
        path = inbox / f"window-{end}.json"
        return coverage(read_private(path, 16384), end, period, sdk, synthetic)
    except FileNotFoundError:
        return {"status": "missing"}
    except OSError:
        return {"status": "unavailable"}
    except (ValueError, RecursionError):
        return {"status": "invalid"}


def collect(inbox, now, period, slots, sdk, synthetic, prune=False):
    # Rebuild from immutable slots. No offsets, accumulated rates or copies of prior reports.
    through = now - now % period
    oldest = through - (slots - 1) * period
    try:
        private(inbox)
        granted = enabled(inbox)
        if prune:
            # Only for a dedicated spool whose owner grants cleanup of this namespace.
            for path in inbox.iterdir():
                match = re.fullmatch(r"window-([1-9][0-9]{0,18})\.json", path.name)
                if match and (not granted or int(match[1]) < oldest):
                    if stat.S_ISREG(path.lstat().st_mode):
                        path.unlink(missing_ok=True)
        if not granted:
            return {"status": "disabled"}
        windows = [
            {"end": end, **read_window(inbox, end, period, sdk, synthetic)}
            for end in range(oldest, through + 1, period)
        ]
        if not enabled(inbox):
            return {"status": "disabled"}
        # Availability of a batch is independent of the coverage within that batch.
        complete = all(w["status"] in ("observed", "idle", "unobserved") for w in windows)
        return {"status": "complete" if complete else "partial", "period": period,
                "through": through, "windows": windows}
    except (OSError, ValueError):
        return {"status": "unavailable"}


RECEIPT_STATES = ("running", "completed", "failed", "cancelled", "unknown")
RECEIPT_COUNTERS = (*RECEIPT_STATES, "requests", "registered", "delivered", "replied")


def receipt_row(row):
    require(type(row) is dict and set(row) == {"end", *RECEIPT_COUNTERS})
    for value in row.values():
        count(value)
    total = row["registered"]
    require(total == sum(row[key] for key in RECEIPT_STATES))
    require(row["requests"] >= total >= max(row["delivered"], row["replied"]))


def receipts(batch, since, through, until, period, slots, sdk, synthetic):
    require(type(batch) is dict and set(batch) == {
        "schema", "sdk", "synthetic", "since", "through", "until", "period", "windows",
    })
    require(count(batch["schema"]) == 1 and batch["synthetic"] is synthetic)
    require(batch["sdk"] == sdk and all(type(v) is int for v in batch["sdk"]))
    require(count(batch["period"]) == period and count(batch["since"]) == since)
    require(count(batch["until"]) == until)
    end = count(batch["through"])
    require(since < end <= through and end % period == 0)
    if end < through:
        return {"status": "stale", "through": end}
    start = max(since, end - period * slots)
    windows = batch["windows"]
    require(type(windows) is list and len(windows) == (end - start) // period)
    for index, row in enumerate(windows, 1):
        receipt_row(row)
        require(row["end"] == start + index * period)
    counters = RECEIPT_COUNTERS
    totals = {key: sum(row[key] for row in windows) for key in counters}
    review = []
    if totals["requests"] > totals["registered"]:
        review.append("registration_gap")
    if totals["registered"] > totals["delivered"]:
        review.append("input_gap")
    if any(row["completed"] != row["replied"] for row in windows):
        review.append("reply_mismatch")
    if totals["unknown"]:
        review.append("unknown_state")
    # Only validated fixed keys and numbers can cross the local boundary.
    return {**batch, "status": "complete", "basis": "receipts", "model_calls": "unavailable",
            "totals": totals, "review": review}


def collect_receipts(inbox, now, period, slots, sdk, synthetic, until, prune=False):
    """Re-read one mutable cohort snapshot. Never add it to earlier polls."""
    try:
        private(inbox)
        path = inbox / "receipts.json"
        if now >= until or not enabled(inbox):
            if prune:
                path.unlink(missing_ok=True)
            return {"status": "disabled"}
        marker = (inbox / "enabled").lstat()
        require(marker.st_nlink == 1 and until <= marker.st_ctime_ns // 10**9 + 7 * 86400)
        since = (marker.st_ctime_ns // (period * 10**9) + 1) * period
        through = now - now % period
        if through <= since:
            return {"status": "warming"}
        report = receipts(read_private(path, 131072), since, through, until, period,
                          slots, sdk, synthetic)
        if not enabled(inbox) or (inbox / "enabled").lstat().st_ctime_ns != marker.st_ctime_ns:
            return {"status": "disabled"}
        return report
    except FileNotFoundError:
        return {"status": "missing"}
    except OSError:
        return {"status": "unavailable"}
    except (ValueError, RecursionError):
        return {"status": "invalid"}


def replace_report(destination, report):
    private(destination)
    fd, name = tempfile.mkstemp(dir=destination)
    try:
        with os.fdopen(fd, "w") as output:
            json.dump(report, output, sort_keys=True, separators=(",", ":"))
        os.replace(name, destination / "report.json")
    finally:
        Path(name).unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inbox", type=Path)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--period", required=True, type=int, help="host window length in seconds")
    parser.add_argument("--slots", required=True, type=int)
    parser.add_argument("--sdk", required=True)
    parser.add_argument("--samples", required=True, choices=("synthetic", "usage"))
    parser.add_argument("--basis", choices=("sdk", "receipts"), default="sdk")
    parser.add_argument("--until", type=int, help="receipts only, grant expiry in Unix seconds")
    parser.add_argument("--poll", type=int, default=0, help="poll seconds, 0 for one pass")
    parser.add_argument("--prune", action="store_true", help="remove expired or withdrawn window files")
    args = parser.parse_args()
    if not re.fullmatch(r"[0-9]{1,9}\.[0-9]{1,9}\.[0-9]{1,9}", args.sdk):
        parser.error("expected a numeric SDK version")
    if not (0 < args.period <= 86400 and 0 < args.slots <= 1440 and 0 <= args.poll <= 86400):
        parser.error("invalid timing or retention")
    if args.basis == "receipts":
        if args.until is None or args.slots > 360:
            parser.error("receipts require --until and at most 360 windows")
    elif args.until is not None:
        parser.error("--until requires --basis receipts")
    sdk = list(map(int, args.sdk.split(".")))
    while True:
        params = (args.inbox, int(time.time()), args.period, args.slots, sdk, args.samples == "synthetic")
        if args.basis == "receipts":
            report = collect_receipts(*params, args.until, args.prune)
        else:
            report = collect(*params, args.prune)
        try:
            replace_report(args.destination, report)
        except (OSError, ValueError):
            raise SystemExit("cannot replace private feedback report") from None
        if not args.poll or (args.basis == "receipts" and report["status"] == "disabled"):
            return
        delay = args.poll if args.until is None else min(args.poll, max(0, args.until - time.time()))
        time.sleep(delay)


if __name__ == "__main__":
    main()
