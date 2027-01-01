# Implementation plan

Read the #439 counterexamples, the three stream decoders, AgentRun dispatch and the public consumer test.

1. Preserve the audit inputs and pre-change verdicts. Use an isolated process per local or MCP probe.
2. Keep Chat choice, Messages blocks and Responses items in distinct decoders. A common post-hoc validator cannot recover lost wire identities.
3. Share unambiguous JSON and SSE handling. Check the entire batch at the runtime boundary before approval.
4. Require the loopback matrix in CI. Compare the original audit, independent variants, runtime tests, packages and live two-turn runs on the integrated candidate.
