//! Chat options for preflighted routes.
use super::*;
use crate::ThinkingLevel;
pub(super) fn profile(direct: bool, replay: Option<&'static str>) -> &'static dyn ProviderProfile {
    match replay {
        Some("reasoning_content") => &ExactChat(Some("reasoning_content")),
        Some("reasoning") => &ExactChat(Some("reasoning")),
        _ if direct => &DirectChat,
        _ => &ExactChat(None),
    }
}
struct DirectChat;
impl ProviderProfile for DirectChat {
    fn validate_functions(
        &self,
        _: &ResolvedModel<'_>,
        _: ThinkingLevel,
        _: bool,
    ) -> Result<(), ModelError> {
        Ok(())
    }
    fn chat_token_limit_field(&self) -> &'static str {
        "max_completion_tokens"
    }
    fn chat_content_after_results(&self) -> bool {
        true
    }
    fn chat_input_audio(&self) -> bool {
        true
    }
    fn chat_image_input(&self, _: &ResolvedModel<'_>) -> ImageInputSupport {
        ImageInputSupport::Supported
    }
}

/// Chat compatibility fields are restricted to known replay dialects.
struct ExactChat(Option<&'static str>);
impl ProviderProfile for ExactChat {
    fn validate_functions(
        &self,
        _: &ResolvedModel<'_>,
        _: ThinkingLevel,
        _: bool,
    ) -> Result<(), ModelError> {
        Ok(())
    }
    fn chat_content_after_results(&self) -> bool {
        true
    }
    fn chat_input_audio(&self) -> bool {
        true
    }
    fn chat_image_input(&self, _: &ResolvedModel<'_>) -> ImageInputSupport {
        ImageInputSupport::Supported
    }
    fn lower_options(
        &self,
        cx: &ResolvedModel<'_>,
        opts: &RequestOptions,
        body: &mut Value,
    ) -> Vec<OptionAdjustment> {
        let changes = CANONICAL_CHAT.lower_options(cx, opts, body);
        if opts.thinking != ThinkingLevel::Off {
            body["reasoning_effort"] = json!(crate::reasoning::name(opts.thinking));
        }
        changes
    }
    fn chat_sse_reasoning(
        &self,
        _: &ResolvedModel<'_>,
    ) -> (Option<&'static str>, Option<&'static str>) {
        (self.0, None)
    }
    fn replay_reasoning(
        &self,
        _: &ResolvedModel<'_>,
        msg: &mut Value,
        blocks: &[ContentBlock],
    ) -> Result<(), ModelError> {
        if let Some(key) = self.0 {
            let text: String = blocks
                .iter()
                .filter_map(|b| match b {
                    ContentBlock::Thinking { text: Some(t), .. } => Some(t.as_str()),
                    _ => None,
                })
                .collect();
            if !text.is_empty() {
                msg[key] = json!(text);
            }
        }
        Ok(())
    }
}
