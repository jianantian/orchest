"""Build isolated SDK consumers and verify public cross-boundary behavior."""
import json
import os
import platform
from pathlib import Path
import re
import shlex
import shutil
import sqlite3
import uuid
from urllib.parse import urlsplit

FEATURES = ("live-provider", "restart", "python-binding", "typescript-binding", "model-routing")


def credentials(root):
    config = {}
    source = root / ".env"
    if source.exists():
        for line in source.read_text().splitlines():
            match = re.match(r"(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.*)", line.strip())
            if match:
                tokens = shlex.split(match[2], comments=True)
                config[match[1]] = " ".join(tokens)
    config.update(os.environ)
    model = config.get("VERIFY_MODEL", "deepseek/deepseek-flash")
    provider = model.split("/", 1)[0]
    key_name = config.get("VERIFY_KEY_ENV", f"{provider.upper()}_API_KEY")
    key = config.get("VERIFY_API_KEY") or config.get(key_name)
    if not key:
        raise RuntimeError(f"Missing nonempty {key_name}; configure it or VERIFY_API_KEY. No mock fallback.")
    endpoint = config.get("VERIFY_API_URL") or config.get(f"{provider.upper()}_API_URL")
    if endpoint:
        parts = urlsplit(endpoint)
        if parts.scheme != "https" or not parts.hostname or parts.username or parts.password or parts.query or parts.fragment:
            raise RuntimeError("Live evidence requires an HTTPS endpoint without embedded credentials/query/fragment")
        if parts.hostname in ("localhost", "127.0.0.1", "::1"):
            raise RuntimeError("Live provider cannot be replaced by a loopback fixture")
    env = {"VERIFY_MODEL": model, "VERIFY_API_KEY": key}
    if endpoint:
        env["VERIFY_API_URL"] = endpoint
    return env, {"model": model, "key_source": key_name, "endpoint": endpoint or "provider default",
                 "live_network": True, "mock_fallback": False}


def bootstrap(root, run, execute, write, digest):
    scratch = run / "scratch"
    fixtures = root / ".agents/skills/verify-orchest/fixtures"
    project = scratch / "consumer"
    (project / "src").mkdir(parents=True)
    shutil.copy2(fixtures / "consumer.rs", project / "src/main.rs")
    (project / "src/bin").mkdir()
    shutil.copy2(fixtures / "routing.rs", project / "src/bin/routing.rs")
    version = json.loads((root / "package.json").read_text())["version"]
    dependencies = (
        f'[package]\nname="verify-orchest-consumer"\nversion="{version}"\nedition="2021"\n'
        '[workspace]\n[dependencies]\n'
        f'orchest={{path={json.dumps(str(root / "crates/orchest"))},version="={version}",features=["sqlite-session"]}}\n'
        f'orchest-provider={{path={json.dumps(str(root / "crates/orchest-provider"))},version="={version}",features=["llm","asr","tts","gen"]}}\n'
        f'orchest-protocol={{path={json.dumps(str(root / "crates/orchest-protocol"))},version="={version}"}}\n'
        'tokio={version="1",features=["full"]}\nasync-trait="0.1"\nserde_json="1"\n'
    )
    (project / "Cargo.toml").write_text(dependencies)
    shutil.copy2(root / "Cargo.lock", project / "Cargo.lock")
    # New consumer has its own package entry. Seed from the workspace lock,
    # permit missing dependency downloads, and retain the resulting consumer lock.
    built = execute(["cargo", "build", "--manifest-path", str(project / "Cargo.toml"),
                     "--target-dir", str(root / "target"), "--message-format=json"], root, run / "build-consumer", 600)
    shutil.copy2(project / "Cargo.lock", run / "consumer.Cargo.lock")
    binaries = {row["target"]["name"]: row["executable"]
                for row in map(json.loads, built.splitlines()) if row.get("executable")}
    for name in ("verify-orchest-consumer", "routing"):
        shutil.copy2(binaries[name], scratch / "bin" / name)
    python = str(root / ".venv/bin/python") if (root / ".venv/bin/python").exists() else "python3"
    execute(["uv", "venv", "--python", python, str(scratch / "venv")], root, run / "build-venv", 120)
    interpreter = str(scratch / "venv/bin/python")
    execute(["maturin", "build", "--locked", "--interpreter", interpreter,
             "--out", str(scratch / "wheels")], root, run / "build-wheel", 600)
    wheels = list((scratch / "wheels").glob("*.whl"))
    if len(wheels) != 1:
        raise RuntimeError("Expected exactly one built wheel")
    execute(["uv", "pip", "install", "--python", interpreter, "--no-deps", str(wheels[0])], root,
            run / "install-wheel", 120)
    execute([interpreter, "-c", "import orchest; print(orchest.__file__)"], scratch, run / "import-wheel", 30)
    execute(["uv", "pip", "install", "--python", interpreter, "pytest"], root, run / "install-pytest", 120)
    execute([interpreter, "-m", "pytest", str(root / "python/tests"), "-q"], scratch,
            run / "python-package-tests", 120)

    output = execute(["cargo", "build", "--locked", "-p", "orchest-node", "--message-format=json"],
                     root, run / "build-node", 600)
    addon = None
    for line in output.splitlines():
        artifact = json.loads(line)
        if artifact.get("target", {}).get("name") == "orchest_node":
            for name in artifact.get("filenames", []):
                if Path(name).suffix in (".dylib", ".so", ".dll"):
                    addon = Path(name)
    if addon is None:
        raise RuntimeError("Cargo did not report the Node addon")
    key = {("Darwin", "arm64"): "darwin-arm64", ("Linux", "x86_64"): "linux-x64-gnu",
           ("Linux", "aarch64"): "linux-arm64-gnu"}.get((platform.system(), platform.machine()))
    if key is None:
        raise RuntimeError("No supported native package for this platform")
    package = scratch / "node-package"
    package.mkdir()
    for name in ("package.json", "LICENSE-MIT", "LICENSE-APACHE"):
        shutil.copy2(root / name, package / name)
    shutil.copytree(root / "js", package / "js")
    shutil.copytree(root / "npm", package / "npm")
    (package / "scripts").mkdir()
    shutil.copy2(root / "scripts/pack-node-sdk.sh", package / "scripts/pack-node-sdk.sh")
    shutil.copy2(addon, package / f"orchest_node.{key}.node")
    execute(["bash", str(package / "scripts/pack-node-sdk.sh"), str(scratch / "packages")],
            package, run / "pack-node", 120)
    archives = sorted((scratch / "packages").glob("*.tgz"))
    if len(archives) != 2:
        raise RuntimeError("Expected main and current-platform npm archives")
    consumer = scratch / "typescript"
    consumer.mkdir()
    (consumer / "package.json").write_text('{"name":"verify-orchest-user","private":true,"type":"commonjs"}')
    execute(["npm", "install", "--offline", "--ignore-scripts", "--no-audit", "--no-fund", *map(str, archives)],
            consumer, run / "install-node", 120)
    shutil.copy2(fixtures / "binding.ts", consumer / "binding.ts")
    execute([str(root / "node_modules/.bin/tsc"), "--strict", "--module", "node16", "--moduleResolution",
             "node16", "--target", "ES2022", "--types", "node", "--typeRoots", str(root / "node_modules/@types"),
             "--outDir", "dist", "binding.ts"], consumer, run / "typecheck-binding", 120)
    # Tests are verification scaffolding, not published package contents. Copy
    # them beside the installed wrapper so their existing relative imports use
    # this run's addon rather than an old addon in the checkout.
    installed = consumer / "node_modules/orchest-sdk"
    shutil.copytree(root / "js/tests", installed / "js/tests")
    shutil.copy2(root / "crates/orchest/tests/fixtures/sdk-runtime-events.json", installed / "js/tests/sdk-runtime-events.json")
    shutil.copytree(root / "crates/orchest/tests/fixtures", installed / "crates/orchest/tests/fixtures")
    execute(["node", "--test", *map(str, sorted((installed / "js/tests").glob("*.test.cjs")))],
            consumer, run / "node-package-tests", 90,
            dict(os.environ, ORCHEST_NODE_TEST_PACKAGE=str(installed)))
    shutil.copy2(fixtures / "binding.py", scratch / "binding.py")
    # Hash installed public package code and the staged consumer as well as binaries.
    shutil.copy2(fixtures / "routing.py", scratch / "routing.py")
    shutil.copy2(fixtures / "routing.cjs", consumer / "routing.cjs")
    paths = [scratch / "bin/routing", scratch / "routing.py", consumer / "routing.cjs",
             wheels[0], *archives, run / "packages.json", scratch / "bin/verify-orchest-consumer", scratch / "binding.py",
             consumer / "dist/binding.js", consumer / "binding.ts"]
    paths.extend((consumer / "node_modules/orchest-sdk").rglob("*"))
    paths.extend((consumer / f"node_modules/orchest-sdk-{key}").rglob("*"))
    paths.extend((scratch / "venv/lib").glob("python*/site-packages/orchest/*"))
    paths.extend((scratch / "venv/lib").glob("python*/site-packages/orchest_py.libs/*"))
    write(run / "packages.json", {"version": version, "wheel": wheels[0].name, "wheel_sha256": digest(wheels[0]),
          "npm_archives": [{"name": archive.name, "sha256": digest(archive)} for archive in archives],
          "platform": key, "build": "local debug; not registry/release validation"})
    return {str(p.relative_to(run)): digest(p) for p in paths if p.is_file()}


def events(output):
    records = [json.loads(line) for line in output.splitlines() if line.strip()]
    normalized = []
    for record in records:
        event = record.get("event")
        if event is None:
            continue
        if "type" not in event:
            kind, payload = next(iter(event.items()))
            event = {"type": re.sub(r"(?<!^)(?=[A-Z])", "_", kind).lower(), **payload}
        normalized.append(event)
    return records, normalized


def validate_live(output, nonce, journal, write, prefix, *, two_turns=False):
    records, observed = events(output)
    kinds = [e["type"] for e in observed]
    if any(k in kinds for k in ("run_failed", "run_aborted", "tool_call_failed")):
        raise RuntimeError("Live run emitted a failure; see event transcript")
    required = ["run_started", "model_call_started", "tool_call_started", "tool_call_completed", "run_completed"]
    missing = [kind for kind in required if kind not in kinds]
    if missing:
        raise RuntimeError(f"Missing required live lifecycle events: {missing}")
    positions = [kinds.index(kind) for kind in required]
    if positions != sorted(positions) or kinds.count("run_completed") != 1:
        raise RuntimeError("Invalid live event lifecycle")
    started = [e for e in observed if e["type"] == "tool_call_started" and e["tool"] == "record_probe"]
    completed = [e for e in observed if e["type"] == "tool_call_completed" and e["tool"] == "record_probe"]
    if len(started) != 1 or len(completed) != 1 or started[0]["input"] != {"nonce": nonce}:
        raise RuntimeError("Expected exactly one real callback with the requested nonce")
    if completed[0]["output"] != {"nonce": nonce}:
        raise RuntimeError("Tool result did not survive the language boundary")
    final = next(e for e in observed if e["type"] == "run_completed")
    if nonce not in str(final["output"]) or final.get("stop_reason") not in ("EndTurn", "StopSequence", "end_turn", "stop_sequence"):
        raise RuntimeError("Missing nonce in successful terminal model output")
    stream_events = observed
    if two_turns:
        turn = ["model_call_started", "model_call_completed"]
        sequence = turn + ["tool_call_started", "tool_call_completed"] + turn + ["run_completed"]
        if [kind for kind in kinds if kind in sequence] != sequence:
            raise RuntimeError("Expected two model calls separated by exactly one tool execution")
        second = kinds.index("model_call_started", kinds.index("tool_call_completed"))
        stream_events = observed[second:kinds.index("model_call_completed", second)]
    text_chunks = []
    for e in stream_events:
        if e["type"] != "model_stream_chunk":
            continue
        delta = e.get("delta", {})
        text = (delta.get("Text") or delta.get("text")) if isinstance(delta, dict) else None
        if text:
            text_chunks.append(text["delta"])
    if nonce not in "".join(text_chunks):
        raise RuntimeError("No streamed model text containing the nonce")
    usage = [e["tokens"] for e in observed if e["type"] == "model_call_completed"]
    if not usage or sum(u["input_tokens"] + u["output_tokens"] for u in usage) <= 0:
        raise RuntimeError("Provider did not report token usage")
    rows = [json.loads(line) for line in journal.read_text().splitlines()]
    if rows != [{"nonce": nonce}]:
        raise RuntimeError("Independent journal readback did not match exactly one callback")
    shutil.copy2(journal, prefix.with_suffix(".journal.jsonl"))
    proof = {"nonce": nonce, "text_chunks": len(text_chunks), "usage": usage,
             "tool_calls": 1, "run_id": next(e["run_id"] for e in observed if e["type"] == "run_started"), "identity": next(r["identity"] for r in records if "identity" in r)}
    write(prefix.with_suffix(".observed.json"), proof)
    return proof


def read_session(db, session_id="verify-restart"):
    with sqlite3.connect(f"file:{db}?mode=ro", uri=True) as connection:
        if connection.execute("PRAGMA integrity_check").fetchone()[0] != "ok":
            raise RuntimeError("SQLite integrity check failed")
        metadata = connection.execute("SELECT schema_version,meta_json FROM session_meta WHERE session_id=?", (session_id,)).fetchone()
        rows = connection.execute("SELECT seq,event_json FROM session_events WHERE session_id=? ORDER BY seq", (session_id,)).fetchall()
    if metadata is None or metadata[0] != "2" or not rows:
        raise RuntimeError("Expected a nonempty Session v2 log with schema 2 metadata")
    events = [json.loads(value) for _, value in rows]
    if [seq for seq, _ in rows] != list(range(1, len(rows) + 1)) or [e["seq"] for e in events] != [seq for seq, _ in rows]:
        raise RuntimeError("Session event sequence has gaps/repeats or disagrees with the row key")
    return {"meta": json.loads(metadata[1]), "events": events}


def retain_database(source, destination):
    with sqlite3.connect(f"file:{source}?mode=ro", uri=True) as reader, sqlite3.connect(destination) as copy:
        reader.backup(copy)


def verify_log_extension(before, after):
    prefix = before["events"]
    if len(after["events"]) <= len(prefix) or after["events"][:len(prefix)] != prefix:
        raise RuntimeError("Resume replaced prior log entries instead of appending")
    def budget(state):
        return [e["kind"]["budget_used"] for e in state["events"] if e["kind"]["type"] == "step_ended"][-1]["tokens_used"]
    if budget(after) <= budget(before):
        raise RuntimeError("Resumed usage did not grow in the durable event log")


def drive(root, run, feature, work, env, execute, write):
    if feature == "model-routing":
        import routing
        return routing.drive(root, run, work, env, execute, write)
    binary = str(run / "scratch/bin/verify-orchest-consumer")
    nonce = "orchest-" + uuid.uuid4().hex
    env["VERIFY_NONCE"] = nonce
    if feature == "restart":
        first = execute([binary, "save"], work, run / "restart-save", 60, env)
        def inspect(label):
            data = json.loads(execute([binary, "inspect"], work, run / f"restart-inspect-{label}", 60, env))
            raw = read_session(work / "session.sqlite")
            if data["events"] != raw["events"] or data["meta"] != raw["meta"]:
                raise RuntimeError("Public log projection does not match independent SQLite rows")
            write(run / f"restart.{label}.json", data)
            return data
        before = inspect("before")
        # execute waits for process exit; the second process gets no nonce.
        del env["VERIFY_NONCE"]
        second = execute([binary, "resume"], work, run / "restart-resume", 60, env)
        after = inspect("after")
        verify_log_extension(before, after)
        before_projection, after_projection = before["projection"], after["projection"]
        a, first_events = events(first)
        b, second_events = events(second)
        identity_a = next(r["identity"] for r in a if "identity" in r)
        identity_b = next(r["identity"] for r in b if "identity" in r)
        if identity_a["pid"] == identity_b["pid"] or identity_a["run_id"] != identity_b["run_id"]:
            raise RuntimeError("Not separate processes resuming the same run ID")
        if before_projection["run_id"] != after_projection["run_id"] or before_projection["run_id"] != identity_a["run_id"]:
            raise RuntimeError("On-disk run identity changed")
        if after_projection["budget_used"]["tokens_used"] <= before_projection["budget_used"]["tokens_used"]:
            raise RuntimeError("Resumed budget was not persisted")
        if len(after_projection["messages"]) <= len(before_projection["messages"]):
            raise RuntimeError("Resumed history did not grow")
        if {"precondition": "missing_store_rejected"} not in b:
            raise RuntimeError("Missing-store rejection was not exercised")
        if not any(e["type"] == "run_completed" and e["output"] == f"restored:{nonce}" for e in second_events):
            raise RuntimeError("Restart did not recall the original history marker")
        if not any(e["type"] == "run_completed" for e in first_events):
            raise RuntimeError("Initial process did not complete")
        retain_database(work / "session.sqlite", run / "restart.sqlite")
        return {"scope": "real SQLite; deterministic model; process exit and reopen (not crash recovery)",
                "save": identity_a, "resume": identity_b, "tokens_before": before_projection["budget_used"]["tokens_used"],
                "tokens_after": after_projection["budget_used"]["tokens_used"]}

    selected, provider = credentials(root)
    env.update(selected)
    write(run / f"{feature}.provider.json", provider)
    proofs = []
    saved = None
    for mode in (["live"] if feature == "live-provider" else ["sync", "stream", "async", "resume"]):
        if mode in ("async", "resume"):
            env["VERIFY_DB"] = str(work / "binding.sqlite")
        if mode == "resume":
            del env["VERIFY_NONCE"]
        cwd = work / mode
        cwd.mkdir()
        prefix = run / (feature if mode == "live" else f"{feature}-{mode}")
        if feature == "live-provider":
            command = [binary, "live"]
        elif feature == "python-binding":
            command = [str(run / "scratch/venv/bin/python"), str(run / "scratch/binding.py"), mode]
        else:
            command = ["node", str(run / "scratch/typescript/dist/binding.js"), mode]
        journal = cwd / ("journal.json" if mode == "live" else "journal.jsonl")
        try:
            output = execute(command, cwd, prefix, 120, env)
        finally:
            if journal.exists():
                shutil.copy2(journal, prefix.with_suffix(".journal.jsonl"))
        proof = validate_live(output, nonce, journal, write, prefix, two_turns=mode == "live")
        if feature == "python-binding":
            package_path = Path(proof["identity"]["module"])
            if not package_path.is_relative_to(run / "scratch/venv"):
                raise RuntimeError("Python imported outside the installed run wheel")
        if feature == "typescript-binding":
            package_path = Path(proof["identity"]["package"])
            if not package_path.is_relative_to(run / "scratch/typescript/node_modules/orchest-sdk"):
                raise RuntimeError("TypeScript loaded outside the installed npm package")
        if mode in ("async", "resume"):
            records, _ = events(output)
            if {"waited": "run_completed"} not in records:
                raise RuntimeError("Async Run.wait did not observe the terminal event after EOF")
            state = read_session(work / "binding.sqlite", "verify-binding")
            write(prefix.with_suffix(".session.json"), state)
            if mode == "async":
                saved = state
            else:
                verify_log_extension(saved, state)
                previous = proofs[-1]["run_id"]
                if proof["run_id"] != previous or proof["identity"]["pid"] == proofs[-1]["identity"]["pid"]:
                    raise RuntimeError("Binding restart did not resume the same run in a new process")
                retain_database(work / "binding.sqlite", run / f"{feature}.sqlite")
        proofs.append(proof)
    return {"scope": "live provider, real callback journal, public consumer APIs", "provider": provider, "paths": proofs}
