# Implementation plan

Read the protocol conformance PRD, ADR-0002, CONVENTIONS.md and the existing tests for sse, messages/response, responses/stream, routing/bind and run/actor.

Change sse, messages/response, responses/stream, routing/bind and run/actor in dependency order.

1. Split UTF-8 and CRLF across chunks, accept comments and preserve text and usage.
2. Reject malformed arguments, missing or repeated call IDs, unfinished blocks and abnormal tool stops before execution. Valid empty object arguments remain valid.
3. Surface refusal and distinguish incomplete, failed and in-stream errors through bound adapters without leaking upstream payloads.
