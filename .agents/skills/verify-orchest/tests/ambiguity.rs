use orchest_provider::gen::generate;
use serde_json::{json, Value};

#[tokio::main]
async fn main() {
    let cases: Vec<Value> = serde_json::from_str(&std::env::var("CASES").unwrap()).unwrap();
    for input in cases {
        let row = match generate(input).await {
            Ok(result) => json!({"assets":result.assets}),
            Err(error) => json!({"code":error.code,"provider":error.provider,"model":error.model,
                "metadata":error.diagnostic_metadata,"message":error.message}),
        };
        println!("{row}");
    }
}
