use orchest_provider_core::aliyun_asr::{parse_context, ContextRole};
use serde_json::json;

#[test]
fn parses_valid_simplified_context() {
    let messages = parse_context(&json!({
        "context": [
            {"role": "user", "text": "Orchest"},
            {"role": "assistant", "text": "好的"}
        ]
    }))
    .expect("valid context");

    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].role, ContextRole::User);
}

#[test]
fn passes_round_count_length_and_order_to_the_provider() {
    let mut messages = vec![json!({"role":"assistant","text":""})];
    for _ in 0..6 {
        messages.push(json!({"role":"user","text":"你".repeat(401)}));
    }
    let parsed = parse_context(&json!({"context":messages})).unwrap();
    assert_eq!(serde_json::to_value(parsed).unwrap(), json!(messages));
}

#[test]
fn missing_context_is_empty_and_malformed_context_fails() {
    assert!(parse_context(&json!({}))
        .expect("missing is empty")
        .is_empty());
    assert!(parse_context(&json!({"context": "bad"})).is_err());
    assert!(parse_context(&json!({"context": [{"role": "user", "text": 1}]})).is_err());
}
