//! One observer per primary stream. The host owns the text buffer and display.
use orchest::{
    events::{MessageDelta, RuntimeEvent},
    model::{StopReason, StreamEvent},
};

#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Change<'a> {
    /// Replace any previous preview with an empty one.
    Start {
        message_id: &'a str,
    },
    Append {
        text: &'a str,
    },
    /// Freeze the preview. Only the root outcome can authorize delivery.
    End,
    Discard,
}

#[derive(Default)]
pub struct Preview {
    id: Option<String>,
    ended: bool,
}

impl Preview {
    /// Clear even an ended preview on EOF, failure or replacement by a root result.
    pub fn clear(&mut self) -> Option<Change<'static>> {
        self.id.take().map(|_| Change::Discard)
    }

    pub fn observe<'a>(&mut self, event: &'a RuntimeEvent) -> Option<Change<'a>> {
        use RuntimeEvent as E;
        match event {
            E::MessageStarted { message_id, .. } => {
                self.id = Some(message_id.clone());
                self.ended = false;
                Some(Change::Start { message_id })
            }
            E::MessageUpdated { message_id, delta }
                if !self.ended && self.id.as_ref() == Some(message_id) =>
            {
                match delta {
                    MessageDelta::Text { text } => Some(Change::Append { text }),
                    MessageDelta::ToolUseArgs { .. } => self.clear(),
                    _ => None,
                }
            }
            E::MessageEnded {
                message_id,
                stop_reason,
                ..
            } if !self.ended && self.id.as_ref() == Some(message_id) => {
                if matches!(stop_reason, Some(StopReason::EndTurn)) {
                    self.ended = true;
                    Some(Change::End)
                } else {
                    self.clear()
                }
            }
            E::ModelStreamChunk {
                delta: StreamEvent::ToolUseStart { .. },
            }
            | E::ToolCallStarted { .. }
            | E::ModelRetry { .. }
            | E::RunRestarted { .. }
            | E::RunAborted { .. }
            | E::RunFailed { .. }
            | E::RunCompleted { .. }
            | E::RequestOpened { .. } => self.clear(),
            // Do not descend into child wrappers or append raw text a second time.
            _ => None,
        }
    }
}
