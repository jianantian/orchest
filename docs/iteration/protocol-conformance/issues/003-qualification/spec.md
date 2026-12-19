# qualify protocol fixtures and stage 0.3.0-rc.4

## Background

Protocol conformance must be testable without buying access to specific models.

## Goal and scope

Exercise synthetic protocol fixtures as a public Rust consumer and stage lockstep candidate packages.

## Acceptance criteria

- [x] Verify request shape, multi-call continuation, malformed streams, errors, usage and event lifecycle with local fixtures.
- [x] Document supported and unsupported features, compatibility and independent live evidence.
- [x] Check formatting, lint, workspace tests, SDK packaging and the eight-crate dry run. Do not publish in this step.
