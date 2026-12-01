# Approve a risky tool invocation

An SDK consumer lets a read-only tool run directly and approves a side-effecting tool before dispatch.

## Sub-features

- `approval-read`: read-only `read_file` executes without an approval request.
- `approval-write`: `write_file` with `Approval::WhenRisky` requests approval.
- `approval-respond`: approve using the run handle and observe dispatch/completion.

## How to get to it (user POV)

Register tools with `ToolRegistry`, start the agent, consume `ApprovalRequested`,
and call `RunHandle::respond(request_id, RequestResponse::approve())`. The executable recipe is
`examples/rust/resilience/approval_when_risky_side_effect.rs`, Cargo example
`approval_when_risky_side_effect`.

## Driving it with control-orchest

Preconditions: successful Launch and Doctor. No real input files are needed.

- **Read/request/approve.** Run `"$CONTROL" drive --run "$RUN" --feature approval`.
  Require `[tool] read_file:`, exactly one `[approval] requested` for `write_file`,
  then `[tool] write_file:` with `(approved!)`, then `[run] completed: "All done."`.
- **Proof.** Keep `approval.action.json`, `approval.stdout.txt`, `approval.exit.json`,
  and passing `approval.result.json`. The ordered transcript shows the gate before
  execution; the built-in driver responds through the public handle.

## Gotchas

- These sample tools return JSON without reading `/tmp/data.txt` or writing `/tmp/out.txt`.
  Do not create these shared paths, or claim filesystem persistence from `written: true`.
- This entry auto-approves one request; rejection, cancellation, and other approval modes
  require separate journeys and are not covered.
