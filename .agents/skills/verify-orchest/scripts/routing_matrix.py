"""Recheck retained routing evidence and require three matching native package sets."""
import argparse
import hashlib
import json
from pathlib import Path

from routing import PHASES, POST, VIDEO, check, slot, validate

PLATFORMS = {"linux-x64-gnu", "linux-arm64-gnu", "darwin-arm64"}


def check_matrix(entries):
    check(len(entries) == len(PLATFORMS) and {e["platform"] for e in entries} == PLATFORMS,
          "expected one run for each supported platform")
    for key in ("revision", "source_sha256", "version"):
        check(len({e[key] for e in entries}) == 1, f"mixed {key} in routing evidence")


def verify_wire(calls):
    paths = {op: path for path, op in POST.items()}
    for call in calls:
        phase, op = call["phase"], call["operation"]
        check(phase in PHASES, "invalid phase")
        target = slot(phase)
        if op == "tts":
            method, path = "GET", f"/{target}"
            check(call["resource"] == "resource-" + target and call["header"] == "11101000"
                  and call["speaker"] == "speaker-" + target, "wrong resource or binary protocol")
        elif op == "realtime":
            method, path = "GET", f"/omni/{target}"
            check(call["model"] == f"Private/{target}/vNext:7", "wrong realtime model")
        elif op == "streaming":
            method, path = "GET", f"/asr/{target}"
            check(call["model"] == f"Private/{target}/vNext:7", "wrong streaming ASR model")
        elif op == "query":
            method, path = "GET", f"/{target}{VIDEO}/job-{phase}"
        else:
            check(op in paths, "unexpected request")
            method, path = "POST", f"/{target}{paths[op]}"
            check(call["model"] == f"Private/{target}/vNext:7", "wrong wire model")
        check((call["method"], call["path"]) == (method, path), "wrong endpoint")
    sequence = [(call["phase"], call["operation"]) for call in calls]
    operations = [*paths, "tts"]
    if any(kind == "streaming" for _, kind in sequence):
        operations.append("streaming")
    if any(kind == "realtime" for _, kind in sequence):
        operations.append("realtime")
    for op in operations:
        check([phase for phase, kind in sequence if kind == op] == list(PHASES), "wrong switch order")
    queries = [phase for phase, kind in sequence if kind == "query"]
    check(queries[:2] == ["A", "B"] and queries[-2:] == ["rollback", "rollback"],
          "missing in-flight video switch")


def read_run(run):
    # A compact JSON bundle preserves the same evidence after scratch cleanup.
    bundle = json.loads(run.read_text()) if run.is_file() else None

    def read(name):
        return bundle[name] if bundle is not None else json.loads((run / name).read_text())

    def lines(name):
        if bundle is not None:
            return list(bundle[name])
        return [json.loads(s) for s in (run / name).read_text().splitlines() if s.strip()]

    proof = read("model-routing.result.json")
    manifest = read("manifest.json")
    packages = read("packages.json")
    check(proof["passed"] and proof["packages"] == packages and manifest["extended"], "incomplete drive")
    check(proof["stale_package"]["rejected"] and proof["stale_package"]["same_version_wrong_path_rejected"],
          "missing stale package control")
    check(proof["fixed_asr"] == "invalid_request before connect", "missing fixed protocol check")
    for key in ("revision", "source_sha256"):
        check(proof[key] == manifest[key], f"mismatched {key}")
    pins = manifest["artifacts"]
    metadata = (json.dumps(packages, indent=2) + "\n").encode()
    check(pins["packages.json"] == hashlib.sha256(metadata).hexdigest(), "wrong package metadata pin")
    check(pins["scratch/wheels/" + packages["wheel"]] == packages["wheel_sha256"], "wrong wheel pin")
    check(len(packages["npm_archives"]) == 2, "missing npm archive")
    for archive in packages["npm_archives"]:
        check(pins["scratch/packages/" + archive["name"]] == archive["sha256"], "wrong npm pin")
    counts = {}
    for name in ("rust", "python", "node"):
        consumer = proof["consumers"][name]
        prefix = "routing-" + name
        status = read(prefix + ".exit.json")
        records = lines(prefix + ".stdout.txt")
        identity = records.pop(0)["identity"]
        check(status["exit_code"] == 0 and status["pid"] == identity["pid"] and identity == consumer["identity"],
              f"wrong {name} process")
        check(identity["version"] == packages["version"] and
              (name != "node" or identity["nativeVersion"] == packages["version"]), "mixed SDK versions")
        check(records.pop(0) == {"fixed_asr": "invalid_request"}, "missing fixed ASR rejection")
        for field in (["path"] if name == "rust" else ["path", "native"]):
            path = identity[field]
            relative = str(Path(path).relative_to(Path(read(prefix + ".action.json")["cwd"]).parents[1]))
            check(pins[relative] == consumer["loaded_sha256"][path], f"mismatched {name} hash")
        calls = lines(prefix + ".requests.jsonl")
        verify_wire(calls)
        counts[name] = validate(records, calls, realtime=name == "rust")
        check(counts[name] == consumer["requests"], "request evidence disagrees with result")
    return dict(platform=packages["platform"], version=packages["version"], revision=proof["revision"],
                source_sha256=proof["source_sha256"], requests=counts)


def bundle_run(run):
    """Retain only the records required to replay the matrix check."""
    read_run(run)
    files = {name: json.loads((run / name).read_text())
             for name in ("manifest.json", "packages.json", "model-routing.result.json")}
    for name in ("rust", "python", "node"):
        for suffix in ("action.json", "exit.json", "stdout.txt", "requests.jsonl"):
            path = run / f"routing-{name}.{suffix}"
            if suffix.endswith(".json"):
                files[path.name] = json.loads(path.read_text())
            else:
                files[path.name] = [json.loads(line) for line in path.read_text().splitlines() if line.strip()]
    return files


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", nargs="+", type=Path)
    parser.add_argument("--bundle", type=Path, help="write replayable JSON files into a new directory")
    args = parser.parse_args()
    entries = [read_run(run) for run in args.runs]
    check_matrix(entries)
    if args.bundle:
        args.bundle.mkdir()
        for run, entry in zip(args.runs, entries):
            path = args.bundle / (entry["platform"] + ".json")
            path.write_text(json.dumps(bundle_run(run), indent=2) + "\n")
    print(json.dumps(sorted(entries, key=lambda e: e["platform"]), indent=2))
