# OpenAI request token limit

## Background

OpenAI Chat Completions documents `max_tokens` as deprecated. A live request for `gpt-6.3-astra` through Orchest fails with `unsupported_parameter`. A request to the same endpoint with `max_completion_tokens` succeeds.

## Scope

Keep the SDK's output limit option and translate it at the provider boundary. Select the wire field from the resolved endpoint without using the model ID.

## Acceptance criteria

- [x] Official OpenAI Chat Completions sends `max_completion_tokens` for configured defaults and per-request limits, including model IDs absent from the catalog.
- [x] Custom OpenAI-compatible endpoints and other Chat profiles keep their token limit field.
- [x] An explicit `openai/gpt-6.3-astra` request completes through the production adapter.

## Plan

1. Extend the OpenAI request serialization tests to cover the official and
   custom endpoints.
2. Let the provider profile choose the token limit field at construction.
3. Run provider tests and repeat the live request through the production adapter.

## Verification

The request serialization test failed on the old implementation and passed
with the provider-specific field. The production adapter completed a live
request for `openai/gpt-6.3-astra` and returned `OK`.
