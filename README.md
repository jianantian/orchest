# Orchest

[![CI](https://github.com/jianantian/orchest/actions/workflows/ci.yml/badge.svg)](https://github.com/jianantian/orchest/actions/workflows/ci.yml)

**Skill-first agent runtime.** Rust core, Python/TypeScript SDKs.  
Aligns with the [Anthropic Agent Skills](https://agentskills.io) open standard.

Orchest is the engine, not the product — it handles the agent loop, state management, event streaming, tool dispatch, and skill loading. You bring the tools, the system prompt, and the model adapter.

---

## Design

- **Skill-first** — progressive disclosure via filesystem-organized `SKILL.md` packages
- **MCP-native** — MCP is a transport protocol for tools, not a separate tool type
- **Provider-agnostic** — Anthropic, OpenAI, DeepSeek, OpenRouter, Vercel AI Gateway, Fireworks through a single `ModelAdapter` trait
- **Streaming by default** — every model response chunk and tool result is an event
- **Minimal core** — the runtime does loop + state + events; capabilities live in tools and skills

Tool / MCP / Skill are distinct layers:
| Layer | What | Role |
|-------|------|------|
| Tool | Capability | What the model can invoke |
| MCP | Protocol | How tools are discovered and connected |
| Skill | Knowledge | How-to instructions, references, optional bundled scripts |

---

## Quick start

### Choose your package version

| You use | Packages | Availability |
|---------|----------|----------------|
| Rust | `orchest`, `orchest-provider`, and the other Rust crates | [Rust 0.10.0](https://github.com/jianantian/orchest/releases/tag/v0.10.0) |
| Python or Node.js | `orchest-py` (PyPI), `orchest-sdk` (npm) | [Python and Node SDK 0.10.0](https://github.com/jianantian/orchest/releases/tag/sdk-v0.10.0) |

Rust hosts that construct or destructure failure events should review the new optional `diagnostic` field. For 0.10.0, see the [upgrade guide](docs/releases/0.10.0.md), [Skill permissions](docs/guide/skill-permissions.md) and [Rust run controls](docs/guide/run-controls.md).

After a disconnect, [read committed results](docs/guide/committed-results.md) from a durable Session in Rust, Python or Node.js. Rust hosts can opt into the `atif` feature to [archive ATIF v2.0 trajectories](docs/guide/trajectories.md).

Use the [root run result](docs/guide/run-completion.md) to read a validated JSON object or final text. The [preview examples](examples/message-preview/README.md) show how to discard an interrupted stream. Rust adapters can [correlate model attempts](docs/guide/host-diagnostics.md) with host admission records.

Starting with `0.3.0`, Rust, Python, and Node.js use the same release version. See the [0.3.0 migration guide](docs/guide/migration-0.3.0.md) before upgrading persisted sessions. The [SDK changelog](./CHANGELOG-SDK.md) lists the Rust version used for each released SDK.

### Rust

Install the Rust crates from [crates.io](https://crates.io/crates/orchest/0.10.0).

```toml
[dependencies]
orchest = "0.10"
orchest-provider = { version = "0.10", features = ["llm"] }
tokio = { version = "1", features = ["full"] }
async-trait = "0.1"
serde_json = "1"
```

`orchest-provider` features select which providers are compiled in (`llm` pulls only the REST tier). The [Rust quickstart](./docs/guide/quickstart.md) walks from zero to a running agent with a tool and the event stream.

### Python and TypeScript

The SDKs are published as [`orchest-py`](https://pypi.org/project/orchest-py/) on PyPI and [`orchest-sdk`](https://www.npmjs.com/package/orchest-sdk) on npm, with prebuilt binaries, so no Rust toolchain is needed:

| Platform | Python (3.11+) | Node.js (18+) |
|----------|----------------|---------------|
| Linux x86_64 (glibc 2.28+) | prebuilt wheel | prebuilt addon |
| Linux arm64 (glibc 2.28+) | prebuilt wheel | prebuilt addon |
| macOS arm64 | prebuilt wheel | prebuilt addon |
| Anything else (Windows, Intel macOS, musl/Alpine) | pip builds the sdist; needs a Rust toolchain | not supported; loading fails with an error naming the platform |

Orchest is at version 0.x. A minor release may change the Python or TypeScript API. See [`CHANGELOG-SDK.md`](./CHANGELOG-SDK.md).

`orchest-py` imports as `orchest`, like the unrelated `orchest` package from orchest.io; the two cannot be installed in the same environment.

Set `ANTHROPIC_API_KEY` before running these examples. They use a Run without
tools and print only a complete, non-empty text answer. For one structured
model request, see [atomic completion](docs/guide/run-completion.md).
For interactive tools, handle requests while consuming events.

### Python

```bash
pip install orchest-py
```

```python
import asyncio
from orchest import Agent

agent = Agent(
    name="assistant",
    model="anthropic/claude-sonnet-4-6",
    system_prompt="You are a helpful assistant.",
    api_key_env="ANTHROPIC_API_KEY",
)

async def main():
    async with await agent.start_run("What is 2 + 2?") as run:
        async for _ in run:
            pass
        end = await run.wait()
    if end["type"] != "run_completed":
        raise RuntimeError(end["type"])
    text = end["output"]
    if end["stop_reason"] != "EndTurn" or not isinstance(text, str) or not text.strip():
        raise RuntimeError(f"Unaccepted text ({end['stop_reason']})")
    print(text)

asyncio.run(main())
```

### TypeScript

```bash
npm install orchest-sdk
```

```typescript
import { Agent } from "orchest-sdk";

const agent = new Agent({
  name: "assistant",
  model: "anthropic/claude-sonnet-4-6",
  systemPrompt: "You are a helpful assistant.",
  apiKeyEnv: "ANTHROPIC_API_KEY",
});

async function main() {
  const run = await agent.startRun("What is 2 + 2?");
  try {
    for await (const _ of run) { /* drain events */ }
    const end = await run.wait();
    if (end.type !== "run_completed") throw Error(end.type);
    if (end.stop_reason !== "EndTurn" || typeof end.output !== "string" || !end.output.trim()) {
      throw Error("Unaccepted text (" + end.stop_reason + ")");
    }
    console.log(end.output);
  } finally {
    await run.close();
  }
}

main().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
```

For [cancellation and approvals](docs/guide/run-controls.md), keep reading
after requesting cancellation. Check the root outcome before closing.
To recover a saved answer, [read committed results](docs/guide/committed-results.md)
without starting another turn.

### Provider format

For a self-hosted Responses or Messages endpoint with a known model ID, Rust
hosts can [bind the API root and raw model ID directly](docs/guide/model-protocols.md)
without listing models.

The built-in provider registry uses `provider/model` syntax:

| Prefix | Provider |
|--------|----------|
| `anthropic/` | Anthropic (Claude) |
| `openai/` | OpenAI (GPT, o-series) |
| `deepseek/` | DeepSeek |
| `openrouter/` | OpenRouter (any routed model) |
| `vercel/` | Vercel AI Gateway (any routed model, e.g. `vercel/openai/gpt-5.4`) |
| `fireworks/` | Fireworks AI (`fireworks/<name>` or `fireworks/accounts/<account>/models/<name>`) |

API keys are read from the standard env vars (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `AI_GATEWAY_API_KEY` for Vercel, `FIREWORKS_API_KEY`, etc.) or passed explicitly.

---

## Project structure

```
crates/
  orchest/                # Pure Rust — run loop, tool registry, skill loading, events
  orchest-protocol/       # Unified protocol spine (adapter traits, capabilities, streaming/error model)
  orchest-provider-core/  # Shared building blocks: HTTP client, auth, OSS, SSE, WS, telemetry, pricing
  orchest-provider-http/  # LLM (Anthropic, OpenAI, DeepSeek, OpenRouter, Vercel, Fireworks, Volcengine, Minimax) + one-shot ASR
  orchest-provider-stream/# Streaming ASR/TTS + omni realtime (WebSocket tier)
  orchest-provider-visual/# Image/video generation (signed/polled tier)
  orchest-provider/       # Umbrella facade + registry — the provider surface consumers depend on
  orchest-storage/        # Object storage (Aliyun OSS, Tencent COS) for asset persistence
  orchest-py/             # PyO3 binding
  orchest-node/           # napi-rs binding
python/
  orchest/           # Python package with typed stubs
js/                        # TypeScript SDK with native bindings
examples/                  # Runnable demos (Python, TypeScript, Rust)
docs/                      # Design docs, iteration PRDs, polaris principles
skills/                    # Example skill packages
```

---

## Development

```bash
# Rust
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check

# Python SDK from source
uvx maturin develop
.venv/bin/python -m pytest python/tests/ -v

# Node.js SDK from source
npm install && npm run build:native
npm test
```

See [`AGENTS.md`](./AGENTS.md) for conventions, [`WORKFLOW.md`](./WORKFLOW.md) for the development workflow.

---

## SDK feedback

For local coverage checks, follow the [host feedback guide](docs/guide/feedback.md).
The optional helpers live in this repository. Installing the SDK does not
enable collection or upload data.

[Open an issue](https://github.com/jianantian/orchest/issues/new) with your language,
SDK version and package source, a minimal sanitized example, and the expected and
actual results. For retries or recovery, include request and tool counts if available.
Keep credentials, private endpoints, user content and raw traces out of reports.

## Documentation

| Document | Audience |
|----------|----------|
| [`docs/polaris/overview.md`](./docs/polaris/overview.md) | Everyone — concepts and philosophy |
| [`docs/guide/quickstart.md`](./docs/guide/quickstart.md) | New users — zero to a running Rust agent |
| [`docs/guide/sdk-python.md`](./docs/guide/sdk-python.md) | Python users — `orchest-py` package guide |
| [`docs/guide/sdk-typescript.md`](./docs/guide/sdk-typescript.md) | TypeScript users — `orchest-sdk` guide |
| [`docs/polaris/`](./docs/polaris/) | Contributors — design principles, non-goals, observability contract |
| [`docs/iteration/direction.md`](./docs/iteration/direction.md) | Contributors — forward direction, milestones, success metrics |
| [`docs/iteration/`](./docs/iteration/) | Contributors — per-version PRDs and issue specs |
| [`docs/review/`](./docs/review/) | Contributors — code review findings |
| [`AGENTS.md`](./AGENTS.md) | AI agents and contributors — working conventions |

---

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in Orchest by you, as defined in the Apache-2.0
license, shall be dual licensed as above, without any additional terms or
conditions.
