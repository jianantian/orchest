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
        _: &[ToolDef],
        _: &RequestOptions,
        _: Option<mpsc::Sender<StreamEvent>>,
    ) -> Result<ModelResponse, ModelError> {
        self.messages.lock().unwrap().push(messages.to_vec());
        let done = messages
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
                vec![ContentBlock::Text("done".into())]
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
