"""Exercise the local receipt reader with synthetic counts and a simulated clock."""
import json
import os
import tempfile
from pathlib import Path

from feedback_pull import collect_receipts, replace_report


def demo(root):
    inbox, reports = root / "inbox", root / "reports"
    inbox.mkdir(mode=0o700)
    reports.mkdir(mode=0o700)
    marker = inbox / "enabled"
    marker.touch(mode=0o600)
    period = 60
    since = (marker.stat().st_ctime_ns // (period * 10**9) + 1) * period
    until = since + 3600
    end = since + period
    source = inbox / "receipts.json"

    def publish(rows):
        # Stand-in for a single host-side aggregate, never a live database.
        data = dict(schema=1, sdk=[0, 10, 0], synthetic=True, period=period,
                    since=since, until=until, through=rows[-1]["end"], windows=rows)
        with tempfile.NamedTemporaryFile(mode="w", dir=inbox, delete=False) as output:
            json.dump(data, output)
        os.replace(output.name, source)

    def read(now, expected):
        result = collect_receipts(inbox, now, period, 2, [0, 10, 0], True, until, prune=True)
        replace_report(reports, result)
        report = json.loads((reports / "report.json").read_bytes())
        if report["status"] != expected:
            raise RuntimeError("unexpected feedback status")
        print(expected, *report.get("review", []))
        return report

    read(end, "missing")
    first = dict(end=end, requests=3, registered=2, delivered=2, replied=1,
                 running=0, completed=1, failed=1, cancelled=0, unknown=0)
    publish([first])
    if read(end, "complete")["review"] != ["registration_gap"]:
        raise RuntimeError("missed the registration gap")
    read(end + period, "stale")

    # The late reply corrects the original cohort. The next window was idle.
    first.update(registered=3, delivered=3, completed=2, replied=2)
    empty = dict.fromkeys(first, 0)
    empty["end"] = end + period
    publish([first, empty])
    recovered = read(end + period, "complete")
    totals = recovered["totals"]
    if (recovered["review"] or totals["registered"] != 3 or totals["failed"] != 1
            or recovered != read(end + period, "complete")):
        raise RuntimeError("unexpected reconciliation or duplicate counts")
    print("registered 3/3, replied 2, failed 1")
    marker.unlink()
    if read(end + period, "disabled") != {"status": "disabled"} or source.exists():
        raise RuntimeError("withdrawal did not clear local counts")


if __name__ == "__main__":
    if os.name != "posix":
        raise SystemExit("use a trusted local POSIX filesystem")
    with tempfile.TemporaryDirectory() as directory:
        demo(Path(directory))
