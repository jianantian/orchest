# Model protocol routing (#432)

## Background
Go advertises only Responses for gpt-6-luna. RC2 loses the api map and recommendation, ties Responses to the OpenAI service and guesses routes from model names.

## Goal and scope
Expose opt-in Rust routing through orchest-provider. Keep model IDs opaque. Providers own credentials, deployment endpoints and session headers. Protocol adapters own the wire format, replay and accounting. Product filters and budgets stay with the caller.

## Acceptance criteria
- [x] Preserve api and recommended_api in discovery. Describe per-route limits and capabilities. Scope metadata to the deployment. Unknown or missing routes cannot grant capabilities or select destinations.
- [x] Intersect each route with streaming, functions, input modality and exact effort. Honor explicit selection or fail before I/O. Prefer compatible recommendations then Responses, Messages, Chat. Preserve SDK default, omission, explicit disable and exact levels.
- [x] Exercise three, two and one route offerings including disjoint capabilities and no outbound request on rejection.
- [x] Keep the chosen adapter immutable across retries, tool continuation and discovery refresh. Exercise streamed calls, matching results, reasoning replay, usage and redaction on each protocol.
- [x] Preserve RC2 Chat and direct OpenAI callers. Verify isolated endpoints and credentials.
- [x] Run opt-in Go Responses on gpt-6-luna with stable client and session when credentials are available.
- [x] Document migration and stage synchronized RC3 packages for downstream verification.

## Live verification

On 2026-12-19, both `live_go_luna` and `live_openai_luna` passed with `gpt-6-luna`. The Go test discovered Responses, streamed a function call at Medium effort and returned the matching tool result using the same client and session. Both responses reported usage and one terminal event each.
