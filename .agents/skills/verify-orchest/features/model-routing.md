# Offline model routing

Use a Git checkout of identical source on macOS arm64, Linux arm64 GNU and
Linux x64 GNU. Install the [extended prerequisites](../SKILL.md#launch) and
OpenSSL CLI. Package builds may fetch dependencies. The drive uses only local
HTTP and WSS fixtures, requires no provider credentials and publishes nothing.
Run from the repository root on each platform in a fresh shell.

```sh
set -eu
CONTROL=.agents/skills/verify-orchest/scripts/control-orchest
RUN=$(mktemp -d /tmp/orchest-routing.XXXXXX)
echo "$RUN"
trap '"$CONTROL" cleanup --run "$RUN"' EXIT
"$CONTROL" launch --extended --run "$RUN"
"$CONTROL" doctor --run "$RUN"
"$CONTROL" drive --run "$RUN" --feature model-routing
```

Retain each printed directory after cleanup. Bring the three directories
together and pass their paths to the checker in any order.

```sh
SKILL=.agents/skills/verify-orchest
python3 -m unittest discover -s "$SKILL/tests"
python3 "$SKILL/scripts/routing_matrix.py" "$MAC_ARM" "$LINUX_ARM" "$LINUX_X64"
```

The checker requires identical Git revisions, source digests and SDK versions.
It compares recorded load paths and hashes against launch pins and rechecks
process IDs, wire transcripts, SDK outputs and request counts. Cleanup removes
binaries and packages. The drive checks their actual bytes before cleanup.
Use a fresh launch to test the bytes again. Keep the manifest and package
metadata, model-routing result and routing-* logs together.

Each language runs A, B, then A again in one process. OpenAI Chat, Aliyun
batch and streaming transcription, Volcengine image and video, and MiniMax music must send
the exact opaque model IDs. Volcengine TTS selects a resource and speaker.
The server holds the first speech completion and video query until B queries
its own video. Volcengine fixed-protocol ASR must reject an unsupported ID
before connecting. Any extra request, including a model listing, fails the
drive. Each consumer makes 27 calls including six WSS upgrades, three video
submissions and six video reads. Rust also opens three Volcengine Realtime
sessions. It closes A while B is active and verifies a second audio exchange
on B. The server checks both finish frames and the per-session model,
credentials, speaker and resource. A separate Python process imports a shadow
package to prove stale metadata and an unexpected load path are both rejected.

This verifies the listed SDK wire contracts against local fixtures. It gives
no evidence of vendor availability, account access or unexercised routes.

Pass `--bundle "$NEW_DIRECTORY"` to the matrix checker to preserve only the
JSON records needed for offline replay. The destination must be new. To replay
the [007 evidence](../../../../docs/iteration/model-routing/issues/007-artifact-verification/verification.md)
from the repository root, run

```sh
python3 .agents/skills/verify-orchest/scripts/routing_matrix.py \
  docs/iteration/model-routing/issues/007-artifact-verification/evidence/*.json
```

The manifests allow consistency checks. They do not authenticate the author
of a bundle. Preserve the original run directories for build and test logs.

### Supplementary provider checks

Run these from the checkout root. They exercise public Rust APIs against
local Chat and Messages, batch ASR, streaming and duplex TTS, and generation
servers. They check the outgoing model or resource, result, and applicable
usage or polling behavior.

```sh
cargo test --locked -p orchest-provider --all-features \
  --test chat_routes --test voice_routes --test gen_routes --test music_routes --test gen_task
```

### Competing services

Production has one service per provider and output. The ambiguity check
copies the sources to a temporary directory, adds two image services under
the fixture provider in reverse lexical order and builds a separate Rust
consumer, wheel and npm tarballs. The fixture never alters the checkout or
production registry. It runs the same inputs in all three languages.
Provide an empty directory and the extended build prerequisites.

```sh
AMB=$(mktemp -d /tmp/orchest-ambiguity.XXXXXX)
python3 .agents/skills/verify-orchest/tests/ambiguity.py "$AMB"
```

Each client must make zero requests for the seven rejected cases and
one request per explicit choice. The checker compares the selected paths
and results and rejects leaks of the test credential, prompt or endpoint.
Preserve the build logs and client outputs in `$AMB` separately from the
production matrix. The temporary wheel and npm packages are for tests only.

### Supplementary streaming ASR checks

On Linux with OpenSSL, run this after a successful drive and before cleanup.
Each standalone Rust client uses the same consumer manifest and lock file.
Only its process trusts the temporary certificate. These checks are separate
from the pinned binary matrix.

```sh
set -eu
probe=$(mktemp -d)
mkdir -p "$probe/src/bin"
cp "$RUN/scratch/consumer/Cargo.toml" "$RUN/scratch/consumer/Cargo.lock" "$probe/"
tests=.agents/skills/verify-orchest/tests
cp "$tests/volc_asr.rs" "$tests/stream_asr.rs" "$probe/src/bin/"
cargo build --locked --offline --manifest-path "$probe/Cargo.toml" --target-dir "$probe/target"
for name in volc_asr stream_asr; do
    python3 "$tests/$name.py" "$probe/target/debug/$name"
done
```
