# align function, schema and continuation contracts across LLM APIs

## Background

The three APIs have distinct tool controls, output formats and replay requirements. Model availability must not define protocol encoders.

## Goal and scope

Expose portable typed controls and preserve protocol-specific reasoning, content and continuation state. Keep capability selection with the deployment.

## Acceptance criteria

- [x] Map named, required, automatic and disabled tool selection, strict functions, parallel controls and schema output to each dialect or reject incompatible combinations locally.
- [x] Preserve Responses reasoning summaries, encrypted replay and assistant phase. Preserve empty signed and redacted Messages blocks in order.
- [x] Cover multimodal inputs and protocol-specific options without routing on model prefixes or altering model catalogs.
