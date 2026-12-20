# Implementation plan

Read the protocol conformance PRD, ADR-0002, CONVENTIONS.md and the existing tests for orchest-protocol types and options, chat, messages, responses and routing.

Change orchest-protocol types and options, chat, messages, responses and routing in dependency order.

1. Map named, required, automatic and disabled tool selection, strict functions, parallel controls and schema output to each dialect or reject incompatible combinations locally.
2. Preserve Responses reasoning summaries, encrypted replay and assistant phase. Preserve empty signed and redacted Messages blocks in order.
3. Cover multimodal inputs and protocol-specific options without routing on model prefixes or altering model catalogs.
