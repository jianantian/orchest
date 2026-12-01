# Discover a tool before calling it

An SDK consumer exposes a large registry progressively, then invokes the tool returned by search.

## Sub-features

- `discovery-initial`: only `search_tools` is initially exposed to the model.
- `discovery-search`: find `send_email_17` among 30 registered tools.
- `discovery-call`: dispatch the discovered tool and complete the run.

## How to get to it (user POV)

Enable `AgentConfig::builder(...).enable_tool_search()`, register the catalog,
and start the agent. See `examples/rust/resilience/tool_search_discovery.rs`,
Cargo example `tool_search_discovery`.

## Driving it with control-orchest

Preconditions: successful Launch and Doctor; the example creates its full catalog.

- **Search/call.** Run `"$CONTROL" drive --run "$RUN" --feature discovery`.
  Require `[run] started search_tools`, `[run] started send_email_17`, the tool's
  invocation with `ops@example.com` and subject `Discovery worked`, then completion
  `"Discovered and called send_email_17."`. The example asserts initial exposure and
  subsequent availability through the public ModelAdapter arguments.
- **Proof.** Preserve `discovery.action.json`, `discovery.stdout.txt`,
  `discovery.exit.json`, and `discovery.result.json` across cleanup.

## Gotchas

- `send_email_17` is an in-process sample Tool returning JSON; no email is sent.
- Search is a runtime capability here; this is not an MCP transport verification.
- Different ranking queries and unsuccessful discovery need additional journeys.
