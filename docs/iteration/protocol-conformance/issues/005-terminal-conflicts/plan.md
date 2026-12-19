# Implementation plan

Review the shared wire validation, Chat SSE parser, Messages block lifecycle, Responses stream and AgentRun dispatch.

1. Reproduce terminal conflicts in crates/orchest/tests/protocol_mcp.rs with local and MCP counters. Keep the published consumer test runnable.
2. Reject contradictory stop evidence, remember refusals and check both function snapshots before dispatch.
3. Replay the original counterexamples and positive controls. Check the workspace and dry-run the candidate.
