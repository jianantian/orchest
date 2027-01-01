# Real provider, streamed response, and tool side effect

A Rust SDK consumer sends a real authenticated request through the provider umbrella,
executes a model-selected tool, and receives the final streamed response.

## Sub-features

- `live-request`: resolve configured model and credentials through the public provider factory.
- `live-tool`: dispatch `record_probe` with the requested nonce and persist its journal.
- `live-stream`: receive model text chunks and token usage before successful completion.
- `live-readback`: independently read the actual journal and compare callback input/output.

## How to get to it (user POV)

Use `orchest_provider::create_adapter_from_config`, register a Tool, call
`AgentRun::start`, and consume RuntimeEvents. The runnable consumer is
`fixtures/consumer.rs` in mode `live`, built by Launch as `verify-orchest-consumer`.

## Driving it with control-orchest

Preconditions: `launch --extended`, passing doctor, and nonempty real provider
credentials. The default is `deepseek/deepseek-flash` with `DEEPSEEK_API_KEY` from
the environment or repo `.env`. All overrides and time/token bounds are in SKILL.md.
For OpenAI acceptance, prefer `VERIFY_MODEL=openai/responses/gpt-6-luna` with
`OPENAI_API_KEY` and the official endpoint. Keep explicit model overrides intact.

- **Drive.** Run `"$CONTROL" drive --run "$RUN" --feature live-provider`.
  Require exactly two completed model calls separated by exactly one `record_probe` start/completion with the
  generated nonce, second-turn streamed Text content containing that nonce, positive token
  usage, and one successful `run_completed` with a normal terminal stop reason.
- **Read back.** The harness opens the real `journal.json` after the consumer
  exits. It must contain exactly the nonce returned by the tool event. A copied
  `live-provider.journal.jsonl` survives scratch cleanup.
- **Proof.** Retain `live-provider.provider.json`, `.action.json`, `.stdout.txt`,
  `.stderr.txt`, `.exit.json`, `.observed.json`, and `.result.json`.

## Gotchas

- Missing credentials, HTTP errors, timeout, truncated completion, missing text
  chunks, or failure to invoke the tool must fail. Do not replace the provider with
  a local HTTP fixture, return a canned response, or silently change models.
- Actual API calls incur provider charges; output is bounded to 1024 tokens per
  completion and 4 Rust steps. No retries are configured.
- This proves one configured model/endpoint, not every vendor or modality.
