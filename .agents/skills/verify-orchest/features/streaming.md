# Streaming

## Sub-features

Thinking boundaries, text delivery, and stream completion.

## How to get to it (user POV)

Call `AgentRun::start` and receive `RuntimeEvent::ModelStreamChunk` events.

## Driving it with Cargo

Run `cargo test -p orchest --test e2e_validation e2e_thinking_boundaries_preserve_order -- --exact`.
Expect thinking start, the delta `checking`, thinking end, text `done`, then stream completion.

## Gotchas

The fixture emits thinking events. A final answer alone cannot verify their order.
