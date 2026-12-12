# OpenAI request token limit

## Background

OpenAI Chat Completions documents `max_tokens` as deprecated. A live request for `gpt-6.3-astra` through Orchest fails with `unsupported_parameter`. A request to the same endpoint with `max_completion_tokens` succeeds.

## Scope

Keep the SDK's output limit option and translate it at the provider boundary. The OpenAI Chat profile uses the same wire field at its default and custom URLs.

## Acceptance criteria

- [x] The OpenAI Chat profile sends `max_completion_tokens` for configured defaults and per-request limits, including model IDs absent from the catalog.
- [x] A custom URL on the OpenAI Chat profile uses the same field as the default URL.
- [x] An explicit `openai/gpt-6.3-astra` request completes through the production adapter.

## Plan

1. Extend the OpenAI request serialization tests to cover the default and custom URLs.
2. Let the provider profile choose the token limit field during request encoding.
3. Run provider tests and repeat the live request through the production adapter.

## Verification

The request serialization test failed on the old implementation and passed
with the provider-specific field. The production adapter completed a live
request for `openai/gpt-6.3-astra` and returned `OK`.
