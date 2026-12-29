use super::*;
pub struct FakeTool(pub Arc<FakeHost>, pub ToolMetadata);
#[async_trait]
impl Tool for FakeTool {
    fn name(&self) -> &str {
        "send"
    }
    fn description(&self) -> &str {
        "fixture"
    }
    fn input_schema(&self) -> &Value {
        &Value::Null
    }
    fn output_schema(&self) -> Option<&Value> {
        None
    }
    fn metadata(&self) -> &ToolMetadata {
        &self.1
    }
    async fn execute(&self, input: Value, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        if let Some(dir) = &self.0.journal {
            assert_eq!(input, json!({"value":"effective-secret"}));
            let mut file = tokio::fs::File::create(dir.join(uuid::Uuid::new_v4().to_string()))
                .await
                .unwrap();
            use tokio::io::AsyncWriteExt;
            file.write_all(b"sent").await.unwrap();
            file.sync_all().await.unwrap();
            match std::env::var("ORCHEST_APPROVAL_POINT").as_deref() {
                Ok("effect") => {
                    tokio::fs::write(dir.parent().unwrap().join("ready"), "ready")
                        .await
                        .unwrap();
                    std::future::pending::<()>().await;
                }
                Ok("retry") => {
                    let mut e = ToolError::transient("ambiguous");
                    e.retry = orchest::tool::RetryHint::Caution;
                    return Err(e);
                }
                _ => (),
            }
        }
        self.0.calls.lock().unwrap().push(input);
        if self.0.complete {
            return Ok(ToolOutput::Complete {
                receipt: json!({"status":"sent"}),
                output: json!("confirmed"),
            });
        }
        Ok(ToolOutput::Immediate(json!("sent")))
    }
}
