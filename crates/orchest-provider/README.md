# orchest-provider

The provider registry for [Orchest](https://github.com/jianantian/orchest). Select LLM, ASR, TTS, realtime
and image/video generation providers by **capability query** or **identity
pick**. The implementation crates and wire dialects stay behind this crate.

```rust
use orchest_provider::Registry;
use orchest_protocol::Modality;

let reg = Registry::with_builtin(); // whatever features enable
let candidates = reg.chat().accepts([Modality::Text, Modality::Image]).thinking().list();
let _ = reg.asr().provider("volcengine").bidirectional().select();
let _ = reg.chat().id("openai/gpt-5.4").select();
```

## Features

The default feature set registers no providers. Features choose which
implementations get compiled in:

| Feature | Pulls in |
| --- | --- |
| `http` | REST/SSE providers |
| `stream` | WebSocket providers |
| `visual` | signed/polled image and video generation |
| `llm`, `decision` | `http` |
| `asr`, `tts` | `http` + `stream` |
| `realtime` | `stream` |
| `gen` | `http` + `visual` |
| `testing` | deterministic in-process `Asr`/`Tts` fakes |

Custom providers can be registered through `Registry::register_*`.

## List models for one account

Enable `llm` or `http`. Use `ModelDiscovery` when you want to show the models
visible to an OpenAI or Anthropic API key. Pass the key explicitly and create
a new instance for each account or deployment.

```rust
use orchest_provider::discovery::ModelDiscovery;
use orchest_protocol::ProtocolError;
use std::time::Duration;

async fn show_models(key: &str) -> Result<(), ProtocolError> {
    let mut models = ModelDiscovery::new("anthropic", key)?
        .with_timeout(Duration::from_secs(10));
    while let Some(page) = models.next_page().await? {
        for model in page.models {
            println!("{} {}", page.provider, model.id);
        }
    }
    Ok(())
}
```

Use `"openai"` for [OpenAI's single list](https://developers.openai.com/api/reference/resources/models/methods/list).
[Anthropic](https://platform.claude.com/docs/en/api/models/list) uses cursors.
Each call fetches at most one page. Only `None` means the list has ended.
To use a private deployment, call `.with_endpoint("https://gateway.example/v1/models")?`
before fetching the first page. Use a trusted full URL without credentials,
query parameters or a fragment. The client sends your key to this address.

The page identifies the provider and endpoint. Keep the account association
in your application. Listing a model does not establish access to a particular
operation. Missing fields remain unknown. Discovery never changes the offline
`list_models` or `find_model` results. You can call an explicit model ID even
when discovery fails or omits it.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

### Online discovery

Use a fresh client for each credential. The static catalog and explicit chat
routes remain usable without calling the listing endpoint.

```rust
use orchest_provider::discovery::ModelDiscovery;
async fn list(key: &str) -> Result<(), orchest_protocol::ProtocolError> {
    let mut client = ModelDiscovery::new("deepseek", key)?;
    while let Some(page) = client.next_page().await? {
        for model in page.models {
            println!("{} {:?}", model.id, model.effort);
        }
    }
    Ok(())
}
```

[DeepSeek metadata](https://api-docs.deepseek.com/api/list-models/) is optional.
An omitted effort or protocol field indicates unknown support.

### OpenCode Go (Rust, Chat Completions)

Use a Go key and a stable conversation ID. Create another adapter for another
conversation. Pass the raw discovered ID after the explicit protocol.

```rust
let mut list = orchest_provider::discovery::ModelDiscovery::new("opencode-go", &key)?;
let page = list.next_page().await?;
let adapter = orchest_provider::create_opencode_go_adapter(
    orchest_provider::ProviderRuntimeConfig {
        model: format!("opencode-go/chat/{id}"), api_key: Some(key),
        api_url: None, api_key_env: None, max_tokens: None,
    }, Default::default(), "example/1.0", &conversation_id)?;
```

The Go listing can include other model types. Select only models that support
Chat Completions and the tools you use. Messages and Responses are unsupported.
Local HTTP fixtures cover concurrent sessions, streaming and tool results.
Live subscription inference is unverified.

### Preview a reasoning choice

For OpenAI, DeepSeek and OpenCode Go Chat, check the same options you will
pass to the agent. Supply a page from the same deployment and credentials or
use `None` for catalog evidence only.

```rust
use orchest_protocol::ThinkingLevel;
let mut agent = orchest::run::AgentConfig::new("example", Default::default());
agent.model.options.thinking = ThinkingLevel::High;
let plan = orchest_provider::reasoning::preflight(&config, page.as_ref(), &agent.model.options)?;
if !plan.exact() {
    return Err(format!("cannot send {:?} exactly: {:?}", plan.requested, plan.wire).into());
}
// Start the agent with this config and adapter.
```

The SDK default Medium sends high to DeepSeek. Off sends an explicit disable
there, but omits effort on canonical Chat, which does not guarantee thinking
is off. Fixed indicates no adjustable effort, Unknown means no evidence.
The preview reports wire fields only. It cannot confirm internal model behavior.
