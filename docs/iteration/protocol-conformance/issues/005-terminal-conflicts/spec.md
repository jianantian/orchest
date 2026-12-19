# Reject contradictory stream terminals before tool dispatch

## Background

RC.4 review reproduced tool side effects after contradictory Chat and Messages stops, a Responses refusal followed by a tool snapshot, and an incomplete Responses function item.

## Goal and scope

Preserve terminal evidence across the stream. Fail before runtime tool dispatch on contradictions without changing route selection or retrying automatically.

## Acceptance criteria

- [x] Chat and Messages reject conflicting stop reasons in either order. Valid usage tails remain accepted.
- [x] Responses rejects calls after streamed refusal and non-completed function status in either the done item or terminal output. Keep compatible snapshots that omit optional status.
- [x] Real AgentRun tests prove one generation request, zero approvals, zero local and MCP tool executions and no continuation on invalid streams. Valid controls execute once and finish the second turn.
- [ ] Recheck workspace tests, lints, independent replay and RC.4 release gates.

## Regression evidence

Before the fix, all four negative test groups dispatched a local tool. The expanded suite covers 40 runs across a local counter and an approval-gated MCP server. Each invalid run must fail after one model request with zero approvals, dispatches and executions. Each valid run must complete in two requests with exactly one execution.

A separate public consumer replayed the original four malformed streams with a file-writing tool. None wrote a journal or requested another turn. Normal controls wrote the expected journal and requested a second turn.

Workspace tests passed (1,524 passed, 11 ignored), along with formatting, Clippy, lint, installed Python and Node package tests, offline routing and restart. Both version checks and the eight-crate dry run passed. The lockfile still produces a registry warning for yanked pin-project-lite 0.2.17. The failure fixtures use loopback HTTP only.
