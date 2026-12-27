#!/usr/bin/env bash
# Exercise the public crates as an external consumer with no path overrides.
set -euo pipefail
version=${1:?expected a published version}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]] || exit 2
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
mkdir src tests
cat >Cargo.toml <<TOML
[package]
name = "orchest-registry-consumer"
version = "0.0.0"
edition = "2021"
[features]
default = ["http"]
http = ["orchest-provider/http"]
[dependencies]
orchest = "=$version"
orchest-protocol = "=$version"
orchest-storage = "=$version"
orchest-provider = { version = "=$version", features = ["stream", "visual"] }
tokio = { version = "1", features = ["full"] }
serde_json = "1"
async-trait = "0.1"
TOML
cat >src/lib.rs <<'RS'
#[test]
fn configure_run() {
    let mut agent = orchest::run::AgentConfig::new("example", Default::default());
    agent.model.options.thinking = orchest_protocol::ThinkingLevel::High;
    assert_eq!(agent.model.options.thinking, orchest_protocol::ThinkingLevel::High);
}
RS
cp "$root"/crates/orchest-provider/tests/{discovery,chat_routes,model_protocols}.rs tests/
cp -R "$root"/crates/orchest-provider/tests/model_protocols tests/
cp "$root"/crates/orchest/tests/protocol_mcp.rs tests/
if [[ "$version" == 0.5.* ]]; then
  cp "$root"/crates/orchest/tests/host_controls.rs tests/
fi
cargo test
