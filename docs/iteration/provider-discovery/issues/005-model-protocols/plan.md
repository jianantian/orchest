# Plan
1. Read ADR-0002, discovery, provider entries, Chat and Messages adapters, OpenAI Responses, Go and public SDK tests.
2. Add discovery fields, deployment-scoped Rust preflight and immutable adapter construction behind the provider facade.
3. Move Responses transport configuration to providers. Wire Go to all three shared codecs with fixed paths and isolated headers.
4. Add public routing matrix, HTTP fixtures, live round trips and migration guide. Update release manifests and verify workspace and candidate packages.
