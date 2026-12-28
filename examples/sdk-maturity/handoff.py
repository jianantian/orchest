"""Exercise four ways to supply the same current dependency to a new recipient."""
from collections import Counter
from dataclasses import dataclass
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys
import tempfile

NS = "org.orchest.session"
POLICIES = ("answer", "refresh", "retained", "trajectory")
SCHEDULE = {"v1": "slot-0900", "v2": "slot-1100"}
# Provision metadata once. A recipient can check a value without loading its body.
DIGESTS = {k: sha256(v.encode()).digest() for k, v in SCHEDULE.items()}


@dataclass(frozen=True)
class Case:
    name: str
    full: bool = False
    version: str = "v1"
    offline: bool = False
    archive: str | None = "window"
    authorized: bool = True
    interrupted: bool = False
    changes_before_commit: bool = False
    revoked_before_commit: bool = False


# Independent oracle. Missing input never counts as a successful handoff.
CASES = [
    (Case("complete", full=True), ["v1"] * 4),
    (Case("partial"), ["missing", "v1", "v1", "v1"]),
    (Case("changed", full=True, version="v2"), ["missing", "v2", "v2", "v2"]),
    (Case("offline", offline=True), ["missing", "missing", "v1", "v1"]),
    (Case("expired", version="v2", offline=True), ["missing"] * 4),
    (Case("default", archive="hidden"), ["missing", "v1", "v1", "v1"]),
    (Case("damaged", archive="damaged"), ["missing", "v1", "v1", "v1"]),
    (Case("archive-revoked", archive=None), ["missing", "v1", "v1", "v1"]),
    (Case("task-revoked", authorized=False), ["denied"] * 4),
    (Case("unknown", full=True, interrupted=True), ["reconcile"] * 4),
    (Case("race", full=True, changes_before_commit=True), ["conflict"] * 4),
    (Case("late-revocation", full=True, revoked_before_commit=True), ["revoked"] * 4),
]


def run(binary, cwd, command, data=None):
    p = subprocess.run([binary, command], cwd=cwd, input=json.dumps(data),
                       text=True, stdout=subprocess.PIPE, timeout=15)
    if command == "interrupt":
        assert p.returncode == 73
        return
    p.check_returncode()
    return json.loads(p.stdout)


def archived(path, index, binding, counts):
    """Read only this host's immutable SDK export. No general ATIF importer."""
    if index is None or index["binding"] != binding:
        return None
    counts["archives"] += 1
    try:
        raw = path.read_bytes()
    except FileNotFoundError:
        return None
    counts["archive_bytes"] += len(raw)
    if sha256(raw).digest() != index["digest"]:
        return None
    meta, head, *rows = map(json.loads, raw.splitlines())
    assert meta["meta"]["schema_version"] == "ATIF-v2.0"
    assert all(r["trajectory_id"] == index["id"] for r in [head, *rows])
    source = head["trajectory"]["extensions"][NS]
    assert source["basis"] == "committed" and source["through"] == binding["through"]
    matches = []
    for row in rows:
        for action in row["step"].get("actions", []):
            origin = action["extensions"][NS]
            if (action["name"] == "schedule" and origin["state"] == "returned"
                    and origin["result"] == binding["result"] and "output" in action):
                matches.append(json.loads(action["output"][0]["text"])["slot"])
    return matches[0] if len(matches) == 1 else None


def schedule_key(revision):
    return dict(scope="ops", object="notice-A", generation="1", revision=revision, range="all")


def draft(binary, required, supplied, slot):
    value = dict(resource=supplied, text=slot) if slot else None
    with tempfile.TemporaryDirectory() as recipient:
        return run(binary, recipient, "draft", {"resource": required, "value": value})


def attempt(binary, source, binding, index, case, policy, counts):
    if not case.authorized:
        return "denied"
    counts["inspections"] += 1
    prior = run(binary, source, "inspect", binding)
    if prior["status"] == "reconcile":
        return "reconcile"

    # Trusted catalog metadata is available even when reading the body fails.
    resource = schedule_key(case.version)
    digest = DIGESTS[case.version]

    def valid(text):
        return text is not None and sha256(text.encode()).digest() == digest

    # Extract only the task-specific field. Never send the producer's history.
    slot = prior["answer"].removeprefix("notice-A ")
    if not valid(slot) and resource["revision"] == "v1":
        if policy == "retained":
            counts["retained"] += 1
            slot = (source / "retained").read_text()
        if policy == "trajectory" and index is not None:
            slot = archived(source / (index["id"] + ".atif.jsonl"), index, binding, counts)
    if not valid(slot) and policy != "answer":
        counts["lookups"] += 1
        slot = None if case.offline else SCHEDULE[case.version]
    if not valid(slot):
        slot = None

    # Deliberately exercise the SDK guard even when the dependency is absent.
    result = draft(binary, resource, resource, slot)
    counts.update({k: result[k] for k in ("requests", "input_bytes")})
    if slot is None:
        assert result["requests"] == 0 and result["output"] is None
        return "missing"
    assert result["requests"] == 1 and result["output"] == "notice-A " + slot
    # Simulate the host's conditional acceptance. No real notices are sent.
    current = "v2" if case.changes_before_commit else case.version
    if case.revoked_before_commit:
        return "revoked"
    if resource["revision"] != current:
        return "conflict"
    counts["accepted"] += 1
    return current


def exercise(binary):
    # Independent negative control. Supply the old key despite needing v2.
    stale = draft(binary, schedule_key("v2"), schedule_key("v1"), SCHEDULE["v1"])
    assert stale == dict(requests=0, input_bytes=0, output=None)
    # A different instance cannot use the old export even at the same position.
    counts = Counter()
    assert archived(None, {"binding": {"instance": "old", "through": 14}},
                    {"instance": "new", "through": 14}, counts) is None
    assert counts["archives"] == 0
    totals = {policy: Counter() for policy in POLICIES}
    for case, expected in CASES:
        with tempfile.TemporaryDirectory() as work:
            source = Path(work)
            binding = run(binary, source, "full" if case.full else "short")
            # Private producer index. Disclosure and recipient access are independent.
            doc = "hidden" if case.archive == "hidden" else "window"
            path = source / (doc + ".atif.jsonl")
            index = dict(binding=binding.copy(), id=doc, digest=sha256(path.read_bytes()).digest())
            if case.archive is None:
                index = None
                path.unlink()
            elif case.archive == "damaged":
                path.write_bytes(path.read_bytes().replace(b"slot-0900", b"slot-1100"))
            if case.interrupted:
                run(binary, source, "interrupt")
            for policy, want in zip(POLICIES, expected, strict=True):
                counts = Counter()
                got = attempt(binary, source, binding, index, case, policy, counts)
                assert got == want, (case.name, policy, want, got)
                assert counts["inspections"] == int(case.authorized)
                if want in ("denied", "reconcile"):
                    assert not any(counts[k] for k in ("archives", "retained", "lookups", "requests"))
                if case.archive is None:
                    assert not counts["archives"]
                totals[policy].update(counts)
                print(json.dumps(dict(case=case.name, policy=policy, outcome=got, **counts)))
            effects = source / "effects"
            assert (effects.read_text() if effects.exists() else "") == (
                "notice-A\n" if case.interrupted else "")
    for policy, expected in zip(POLICIES, [(1, 0), (6, 7), (7, 2), (7, 5)], strict=True):
        counts = totals[policy]
        assert (counts["accepted"], counts["lookups"]) == expected, (policy, counts)
        assert counts["requests"] == counts["accepted"] + 2  # Both commit conflicts.
        print(json.dumps(dict(total=policy, **counts)))


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions required")
    if len(sys.argv) == 2:
        executable = Path(sys.argv[1]).resolve()
    else:
        artifacts = map(json.loads, Path("build.jsonl").read_text().splitlines())
        executable, = (item["executable"] for item in artifacts
                       if item.get("executable") and item["target"]["name"] == "handoff")
    exercise(executable)
