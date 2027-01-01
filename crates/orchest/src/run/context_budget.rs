//! Local cl100k estimates over protocol values. Provider framing and media
//! expansion are unknown. Never put serialized content into a diagnostic.
use super::ModelConfig;
use crate::model::{Message, ToolDef};

#[derive(Clone, Copy, Debug)]
pub(super) struct ContextBudget {
    pub window: u64,
    pub messages: u64,
    pub tools: u64,
    pub output: Option<u32>,
}

pub(super) fn tokens<T: serde::Serialize + ?Sized>(value: &T) -> u64 {
    serde_json::to_string(value)
        .map(|s| crate::tokenizer::count_tokens(&s) as u64)
        .unwrap_or(u64::MAX)
}

pub(super) fn bounded_tokens<T: serde::Serialize + ?Sized>(value: &T, available: u64) -> u64 {
    serde_json::to_string(value)
        .map(|s| {
            let bytes = s.len() as u64;
            if bytes <= available {
                bytes
            } else {
                crate::tokenizer::count_tokens(&s) as u64
            }
        })
        .unwrap_or(u64::MAX)
}

impl ContextBudget {
    pub fn estimate(model: &ModelConfig, messages: &[Message], tools: &[ToolDef]) -> Option<Self> {
        // The runtime resolves the window from the adapter at startup. The
        // catalog's maximum output capability is not a default request size.
        let window = model.spec.context_window_size?;
        let mut estimate = Self {
            window,
            messages: 0,
            tools: if tools.is_empty() { 0 } else { tokens(tools) },
            output: model.options.max_tokens.or(model.spec.max_tokens),
        };
        // A cl100k token consumes at least one byte. When even the byte
        // ceiling fits, avoid BPE. Near the limit always use the real count.
        estimate.messages = bounded_tokens(messages, estimate.available());
        Some(estimate)
    }

    pub fn available(self) -> u64 {
        self.window
            .saturating_sub(self.tools)
            .saturating_sub(u64::from(self.output.unwrap_or_default()))
    }

    pub fn fits(self) -> bool {
        self.available() > 0 && self.messages <= self.available()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ContentBlock, MediaSource, Role};

    #[test]
    fn inclusive_boundary_and_exhaustion() {
        let b = ContextBudget {
            window: 1000,
            messages: 700,
            tools: 100,
            output: Some(200),
        };
        assert!(b.fits());
        assert!(!ContextBudget { messages: 701, ..b }.fits());
        for window in [0, 300] {
            assert!(!ContextBudget {
                window,
                messages: 0,
                ..b
            }
            .fits());
        }
        assert!(!ContextBudget {
            window: u64::MAX,
            tools: u64::MAX,
            ..b
        }
        .fits());
    }

    #[test]
    fn actual_request_only_and_unknown_limits() {
        let mut model = ModelConfig::default();
        assert!(ContextBudget::estimate(&model, &[], &[]).is_none());
        model.spec.context_window_size = Some(1000);
        let input = [Message {
            role: Role::User,
            content: vec![ContentBlock::Image {
                source: MediaSource::Url {
                    url: "https://example.org/private".into(),
                },
                detail: None,
            }],
        }];
        let tools = [ToolDef {
            name: "secret".into(),
            description: String::new(),
            input_schema: serde_json::json!({"type":"object"}),
        }];
        let b = ContextBudget::estimate(&model, &input, &tools).unwrap();
        assert_eq!(b.output, None);
        assert!(b.tools > 0 && b.messages > tokens(&[] as &[Message]));
        let diagnostic = format!("{b:?}");
        assert!(!diagnostic.contains("private") && !diagnostic.contains("secret"));
        model.spec.max_tokens = Some(222);
        let summary = ContextBudget::estimate(&model, &input, &[]).unwrap();
        assert_eq!(summary.tools, 0);
        assert_eq!(summary.output, Some(222));
        model.options.max_tokens = Some(123);
        assert_eq!(
            ContextBudget::estimate(&model, &input, &[])
                .unwrap()
                .available(),
            877
        );
    }
}
