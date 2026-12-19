# reject incomplete tool calls and preserve stream terminal states

## Background

Chat and Messages decode UTF-8 per network chunk. A malformed tool input can become an empty object, and abnormal stops can enter the tool phase.

## Goal and scope

Share byte-safe SSE decoding. Normalize errors, refusal, usage and terminal tool validation across the three adapters and AgentRun.

## Acceptance criteria

- [x] Split UTF-8 and CRLF across chunks, accept comments and preserve text and usage.
- [x] Reject malformed arguments, missing or repeated call IDs, unfinished blocks and abnormal tool stops before execution. Valid empty object arguments remain valid.
- [x] Surface refusal and distinguish incomplete, failed and in-stream errors through bound adapters without leaking upstream payloads.
