# Implementation plan

Read the protocol conformance PRD, ADR-0002, CONVENTIONS.md and the existing tests for public provider tests, consumer verification, guides, changelogs and release manifests.

Change public provider tests, consumer verification, guides, changelogs and release manifests in dependency order.

1. Verify request shape, multi-call continuation, malformed streams, errors, usage and event lifecycle with local fixtures.
2. Document supported and unsupported features, compatibility and independent live evidence.
3. Check formatting, lint, workspace tests, SDK packaging and the eight-crate dry run. Do not publish in this step.
