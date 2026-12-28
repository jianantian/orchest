"""Run each stage in a fresh process. Retain the inputs, lock and raw samples."""
import argparse
import json
import os
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

# Measure 800 to 100,000 events and tool bodies from 128 B to 64 KiB.
CASES = [(100, 128), (1000, 128), (12500, 128),
         (100, 16384), (1000, 16384), (1000, 65536)]
STAGES = ("seed", "empty", "last", "all", "catchup", "split", "race", "restart")


def build(out, lock, source):
    for name in ("Cargo.toml", "readback.rs", "foreground.rs", "measure.py"):
        shutil.copy(Path(__file__).with_name(name), out)
    if source:
        with (out / "Cargo.toml").open("a") as manifest:
            print("\n[patch.crates-io]", file=manifest)
            print("orchest = { path = " + json.dumps(str(source / "crates/orchest")) + " }",
                  file=manifest)
    if lock:
        shutil.copy(lock, out / "Cargo.lock")
    else:
        subprocess.run(["cargo", "generate-lockfile"], cwd=out, check=True)
    # Cargo needs to replace two registry entries with paths for a source build.
    flags = [] if source else ["--locked"]
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", *flags, "--format-version", "1"], cwd=out))
    packages = {p["name"]: p for p in metadata["packages"] if p["name"].split("-")[0] == "orchest"}
    if set(packages) != {"orchest", "orchest-protocol"}:
        raise RuntimeError("Unexpected SDK dependencies")
    for name, package in packages.items():
        expected = "registry+https://github.com/rust-lang/crates.io-index"
        if source:
            expected = None
            if Path(package["manifest_path"]).resolve() != source / "crates" / name / "Cargo.toml":
                raise RuntimeError(f"Unexpected candidate path for {name}")
        if package["version"] != "0.8.0" or package["source"] != expected:
            raise RuntimeError(f"Unexpected SDK dependency: {name}")
    subprocess.run(["cargo", "build", "--locked", "--release"], cwd=out, check=True)
    return Path(metadata["target_directory"]) / "release/readback"


def stage(binary, name, turns, size):
    # wait4 reports only this child. The build and other cases cannot raise its peak.
    args = [str(binary), name, str(turns), str(size)]
    with tempfile.TemporaryFile() as capture:
        pid = os.posix_spawn(args[0], args, os.environ,
                             file_actions=[(os.POSIX_SPAWN_DUP2, capture.fileno(), 1)])
        _, status, usage = os.wait4(pid, 0)
        if status:
            raise subprocess.CalledProcessError(os.waitstatus_to_exitcode(status), args)
        capture.seek(0)
        row = json.load(capture)
    row.update(stage=name, turns=turns, tool_bytes=size,
               rss_bytes=usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024),
               inblock=usage.ru_inblock, oublock=usage.ru_oublock,
               db_bytes=Path("fixture.sqlite").stat().st_size)
    return row


def summary(row):
    fields = []
    for key, values in row.items():
        if key.endswith("_us") and isinstance(values, list):
            p95 = sorted(values)[(len(values) * 95 - 1) // 100]
            fields.append(f"{key[:-3]} {statistics.median(values)/1000:.2f}/{p95/1000:.2f}")
        elif key.endswith("_us"):
            fields.append(f"{key[:-3]} {values/1000:.2f}")
    print(row["turns"], row["tool_bytes"], row["stage"],
          f'{row["rss_bytes"]/2**20:.1f} MiB', *fields, flush=True)


def journeys(args):
    if args.foreground:
        policies = ["idle", "once", "poll"]
        for trial in range(args.repeats or 5):
            for turns, size in [(67, 128), (8334, 128), (667, 16384)]:
                for policy in policies:
                    yield turns, size, ("history", f"cancel-{policy}", f"resume-{policy}"), {
                        "trial": trial + 1, "policy": policy}
            policies.append(policies.pop(0))
        return
    cases = [(12500, 128), (1000, 65536)] if args.profile else CASES
    stages = ("seed", "snapshot", "restore", "first", "last", "all", "race", "restart") if args.profile else STAGES
    for turns, size in cases:
        yield turns, size, stages, {}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("output", type=Path, help="new directory for source, lock and samples")
    parser.add_argument("--source", type=Path, help="compare an Orchest source checkout")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--foreground", action="store_true", help="exercise foreground controls")
    parser.add_argument("--repeats", type=int, help="foreground trials per policy (default 5)")
    mode.add_argument("--profile", action="store_true", help="compare equal call counts")
    parser.add_argument("--lock", type=Path, help="reuse a previous Cargo.lock")
    args = parser.parse_args()
    if args.repeats is not None and (not args.foreground or args.repeats < 1):
        parser.error("--repeats requires --foreground and a positive count")
    if sys.platform not in ("darwin", "linux"):
        parser.error("RSS conversion supports macOS and Linux")
    out = args.output.resolve()
    out.mkdir()
    source = args.source.resolve() if args.source else None
    binary = build(out, args.lock, source)
    info = {"sdk": "source" if source else "registry", "platform": platform.platform(), "python": platform.python_version(),
            "rustc": subprocess.check_output(["rustc", "-V"], text=True).strip()}
    (out / "system.json").write_text(json.dumps(info) + "\n")
    print("turns tool_bytes stage peak_RSS operation median_ms/p95_ms")
    with (out / "samples.jsonl").open("x") as log:
        for turns, size, stages, labels in journeys(args):
            with tempfile.TemporaryDirectory() as work:
                previous = Path.cwd()
                try:
                    os.chdir(work)
                    for name in stages:
                        row = stage(binary, name, turns, size)
                        row.update(labels)
                        print(json.dumps(row), file=log, flush=True)
                        summary(row)
                finally:
                    os.chdir(previous)


if __name__ == "__main__":
    main()
