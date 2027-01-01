"""Build and exercise competing image services without shipping fixture routes."""
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import runpy
import shutil
import sys
import tempfile
import threading

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
sys.path.insert(0, str(HERE.parent / "scripts"))
import extended
from routing import check

MODEL = "Private/A/vNext:7"
SERVICES = ["basic", "studio"]


def prepare(root):
    for name in ("Cargo.lock", "Cargo.toml", "package.json", "pyproject.toml", "README.md",
                 "LICENSE-APACHE", "LICENSE-MIT"):
        shutil.copy2(ROOT / name, root)
    for name in ("crates", "examples/demo", "js", "npm", "python", "scripts", ".agents/skills/verify-orchest"):
        shutil.copytree(ROOT / name, root / name, ignore=shutil.ignore_patterns("__pycache__", "target"))
    (root / "node_modules").symlink_to(ROOT / "node_modules", target_is_directory=True)
    tier = root / "crates/orchest-provider-visual/src/lib.rs"
    original = tier.read_text()
    check(original.count("pub fn gen_services()") == 1, "generation registration changed")
    tier.write_text(original.replace("pub fn gen_services()", "fn production_services()")
                    + (HERE / "ambiguity_services.rs").read_text())
    fixtures = root / ".agents/skills/verify-orchest/fixtures"
    for source, dest in (("ambiguity.rs", "routing.rs"), ("ambiguity.cjs", "routing.cjs"),
                         ("ambiguity_client.py", "routing.py")):
        shutil.copy2(HERE / source, fixtures / dest)


def run_matrix(run):
    scratch = run / "scratch"
    commands = {"rust": [scratch / "bin/routing"],
                "python": [scratch / "venv/bin/python", "-I", scratch / "routing.py"],
                "node": ["node", scratch / "typescript/routing.cjs"]}
    calls = []

    class Server(HTTPServer):
        connections = 0

        def get_request(self):
            client, address = super().get_request()
            self.connections += 1
            client.settimeout(5)
            return client, address

    class Handler(BaseHTTPRequestHandler):
        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            calls.append((self.path, body["model"], body["prompt"]))
            data = json.dumps({"data": [{"url": "https://assets.invalid" + self.path + ".png"}]}).encode()
            self.send_response(200)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    with Server(("127.0.0.1", 0), Handler) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            base = dict(provider="fixture", model=MODEL, output="image", prompt="private-prompt",
                        apiKey="private-key", apiUrl=f"http://127.0.0.1:{server.server_port}/private-endpoint")
            cases = [base, dict(base, apiKey=""), dict(base, service="unknown"), dict(base, output="video"),
                     dict(base, service=" "), dict(base, model=" "), dict(base, service="basic", apiKey="")]
            cases.extend(dict(base, service=name, prompt=name) for name in SERVICES)
            for name, command in commands.items():
                calls.clear()
                before = server.connections
                output = control["execute"](list(map(str, command)), scratch, run / name, 30,
                                            dict(os.environ, CASES=json.dumps(cases)))
                rows = [json.loads(line) for line in output.splitlines()]
                check(len(rows) == len(cases), "missing result")
                for index, expected in enumerate(["no_matching_provider"] * 4 + ["invalid_request"] * 2
                                                 + ["missing_api_key"]):
                    row = rows[index]
                    check(row["code"] == expected, f"{name} case {index} returned {row}")
                    check("private-" not in json.dumps(row), "sensitive request data in error")
                    if index < 2:
                        check(row["provider"] == "fixture" and row["model"] == MODEL, "missing identity")
                        check(row["metadata"] == dict(operation="image", reason="ambiguous_service",
                                                       services=SERVICES), "wrong candidates")
                    else:
                        check(row["metadata"] is None, "unexpected ambiguity")
                check(server.connections - before == 2, "unexpected connection during resolution")
                paths = [f"/private-endpoint/{s}/images/generations" for s in SERVICES]
                check(calls == [(path, MODEL, s) for path, s in zip(paths, SERVICES)], "unexpected wire calls")
                for row, path in zip(rows[-2:], paths):
                    check(row["assets"][0]["url"] == "https://assets.invalid" + path + ".png", "wrong service")
                print(name, "7 errors, 2 explicit selections, 2 requests")
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    run = Path(sys.argv[1]).resolve()
    control = runpy.run_path(str(HERE.parent / "scripts/control-orchest"))
    check(not any(run.iterdir()), "supply a new, empty evidence directory")
    (run / "scratch/bin").mkdir(parents=True)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        prepare(root)
        pins = extended.bootstrap(root, run, control["execute"], control["write"], control["digest"])
        control["write"](run / "fixture-pins.json", pins)
    check(all(control["digest"](run / name) == digest for name, digest in pins.items()),
          "fixture package changed after build")
    run_matrix(run)
