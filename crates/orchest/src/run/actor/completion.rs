//! A tool can propose a root result. Only the actor can commit it, after the
//! whole batch has settled. Never infer success from the shape of a receipt.
use super::{truncate_output, AgentRunState, ContentBlock, Role, ToolOutput, Value};

#[derive(Default)]
pub(super) struct BatchCompletion {
    succeeded: usize,
    selected: Option<Proposal>,
    blocked: bool,
}

struct Proposal {
    index: usize,
    receipt: Value,
    output: Value,
}

impl BatchCompletion {
    pub(super) fn observe(&mut self, index: usize, output: &ToolOutput, limit: Option<u64>) {
        match output {
            ToolOutput::Complete { receipt, output } => {
                if self.selected.is_some()
                    || limit.is_some_and(|max| truncate_output(output.clone(), max) != *output)
                {
                    self.blocked = true;
                } else {
                    self.selected = Some(Proposal {
                        index,
                        receipt: receipt.clone(),
                        output: output.clone(),
                    });
                }
            }
            ToolOutput::Immediate(_) | ToolOutput::Structured { .. } => {}
            ToolOutput::AsyncJob(_) | ToolOutput::Handoff(_) => return,
        }
        self.succeeded += 1;
    }

    pub(super) fn output(
        self,
        state: &AgentRunState,
        results: &[ContentBlock],
        expected: usize,
        continuing: bool,
    ) -> Option<Value> {
        let Proposal {
            index,
            receipt,
            output,
        } = self.selected?;
        if self.blocked || self.succeeded != expected || results.len() != expected {
            return None;
        }
        // An approval resumes only its own call. The original batch may also
        // have peers which were refused or closed without a dispatch.
        if continuing {
            let request = state
                .log
                .messages()
                .iter()
                .rev()
                .find(|m| m.role == Role::Assistant)?;
            if request
                .content
                .iter()
                .filter(|b| matches!(b, ContentBlock::ToolUse { .. }))
                .count()
                != 1
            {
                return None;
            }
        }
        let ContentBlock::ToolResult { content, .. } = results.get(index)? else {
            return None;
        };
        // A truncated or rewritten receipt no longer confirms the original
        // proposal. Preserve the effective receipt for the next model turn.
        if *content != receipt {
            return None;
        }
        let valid = match &state.result_validator {
            None => output.is_string(),
            Some(schema) => output.is_object() && schema.is_valid(&output),
        };
        valid.then_some(output)
    }
}
