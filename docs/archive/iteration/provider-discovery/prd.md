# Provider discovery and reasoning

Rust callers enumerate model offerings on demand, route a Go conversation with explicit identity, and check which effort can be sent without conversion. Provider facts and wire options stay distinct. Listing never gates an explicit request. Product policy, credential storage and scheduling belong to callers.

1. [DeepSeek](issues/001-deepseek/spec.md) · #426
2. [OpenCode Go](issues/002-opencode-go/spec.md) · #427
3. [Reasoning](issues/003-reasoning/spec.md) · #428

Use local HTTP fixtures and the workspace release gates. Record live service status separately.

## Verification

[PR #429](https://github.com/jianantian/orchest/pull/429) merged at
`a24d7db`. Local workspace tests passed (1,495), as did Clippy, formatting,
lint and the eight-crate dry run. The external Rust consumer exercised
12 tests against packaged sources. [CI](https://github.com/jianantian/orchest/actions/runs/50124848735)
and [SDK packages](https://github.com/jianantian/orchest/actions/runs/50124848722)
passed on the PR head. HTTP fixtures covered DeepSeek and Go discovery,
concurrent Go sessions, tool results and reasoning on both streamed steps.
Live paid inference was not run. Go supports Chat Completions only.
