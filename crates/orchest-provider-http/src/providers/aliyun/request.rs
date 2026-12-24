//! Aliyun (Qwen) Chat endpoint normalization. The request body is built by the
//! shared [`ChatAdapter`](crate::chat). The service root carries the
//! `/compatible-mode/v1` prefix (not a bare `/v1`), so a root without a version
//! suffix gets the full compatible-mode path appended.

pub(super) fn normalize_chat_url(value: &str) -> String {
    let trimmed = value.trim().trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/chat/completions")
    } else {
        format!("{trimmed}/compatible-mode/v1/chat/completions")
    }
}
