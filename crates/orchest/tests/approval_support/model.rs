use super::*;
#[async_trait]
impl ModelAdapter for FakeHost {
    fn provider_name(&self) -> &str {
        "mock"
    }
    fn model_name(&self) -> &str {
        "mock"
    }
    fn capabilities(&self) -> ModelCapabilities {
        Default::default()
    }
    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDef],
        options: &RequestOptions,
        tx: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        if self.structured {
            assert!(options.generation.as_ref().unwrap().output_schema.is_some());
        }
        let summary = self.summary.filter(|_| tx.is_none());
        if summary.is_some() {
            self.summaries.lock().unwrap().push(messages.to_vec());
        } else {
            self.messages.lock().unwrap().push(messages.to_vec());
        }
        let done = summary.is_some()
            || tools.is_empty()
            || messages
                .iter()
                .flat_map(|m| &m.content)
                .any(|b| matches!(b, ContentBlock::ToolResult { .. }));
        let ids = if self.multiple {
            vec!["b", "d"]
        } else {
            vec!["b"]
        };
        Ok(ModelResponse {
            usage: TokenUsage::default(),
            option_adjustments: vec![],
            stop_reason: if done {
                StopReason::EndTurn
            } else {
                StopReason::ToolUse
            },
            content: if done {
                vec![ContentBlock::Text(
                    summary
                        .unwrap_or(if self.structured {
                            r#"{"ack":true}"#
                        } else {
                            "done"
                        })
                        .into(),
                )]
            } else {
                ids.into_iter()
                    .map(|id| ContentBlock::ToolUse {
                        id: id.into(),
                        name: "send".into(),
                        input: json!({"value":"original"}),
                    })
                    .collect()
            },
        })
    }
}
