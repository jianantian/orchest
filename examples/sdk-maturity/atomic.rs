//! Atomic JSON completion followed by a separate host acceptance check.
use orchest::{
    atomic::{complete, CompletionRequest},
    model::{ProviderRuntimeConfig, RequestOptions, ResponseFormat},
};
use orchest_provider::create_adapter_from_config;
use serde_json::{json, Value};

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let model = create_adapter_from_config(ProviderRuntimeConfig {
        model: "deepseek/deepseek-flash".into(),
        api_url: Some(args.next().unwrap()),
        api_key: Some("loopback".into()),
        api_key_env: None,
        max_tokens: None,
    })
    .unwrap();
    for case in args {
        let request = CompletionRequest {
            system: None,
            user: case.clone(),
            options: RequestOptions {
                response_format: ResponseFormat::JsonObject,
                ..Default::default()
            },
            retry_policy: None,
        };
        let row = match complete(model.as_ref(), request).await {
            Ok(raw) => {
                let object: Value = serde_json::from_str(&raw).unwrap();
                let route = object["route"].as_str().filter(|s| *s == "review");
                json!([case, "ok", route])
            }
            Err(error) => json!([case, error.code, null]),
        };
        println!("{row}");
    }
}
