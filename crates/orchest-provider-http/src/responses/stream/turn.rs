//! Bind wire evidence to a response, output slot and function call. A missing
//! optional field is compatible with earlier evidence, a different value is not.
use super::{field, invalid, require_completed};
use crate::{ContentBlock, ModelError, StreamEvent};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Turn {
    response_id: Option<String>,
    items: HashMap<usize, Item>,
    indices: HashMap<String, usize>,
}

#[derive(Default)]
struct Item {
    id: Option<String>,
    kind: Option<String>,
    phase: Option<String>,
    added: bool,
    done: bool,
    call: Option<Call>,
}

struct Call {
    id: String,
    name: String,
    initial: Option<String>,
    arguments: String,
    sealed: bool,
}

fn bind(target: &mut Option<String>, value: Option<&Value>) -> Result<(), ModelError> {
    if let Some(value) = value {
        let text = value
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(invalid)?;
        if target.as_deref().is_some_and(|prior| prior != text) {
            return Err(invalid());
        }
        target.get_or_insert_with(|| text.into());
    }
    Ok(())
}

impl Call {
    fn check(&self, v: &Value) -> Result<(), ModelError> {
        if v.get("call_id").is_some_and(|id| id != &self.id)
            || v.get("name").is_some_and(|name| name != &self.name)
        {
            return Err(invalid());
        }
        Ok(())
    }

    fn seal(&mut self, v: &Value) -> Result<(), ModelError> {
        self.check(v)?;
        // Some endpoints repeat a complete snapshot on added and in deltas.
        if let Some(initial) = self.initial.take() {
            if self.arguments.is_empty() {
                self.arguments = initial;
            } else if initial != self.arguments {
                return Err(invalid());
            }
        }
        if v.get("arguments")
            .is_some_and(|args| args != &self.arguments)
        {
            return Err(invalid());
        }
        self.sealed = true;
        Ok(())
    }
}

impl Turn {
    fn slot(
        &mut self,
        index: usize,
        item: &Value,
        event_id: Option<&Value>,
    ) -> Result<&mut Item, ModelError> {
        let slot = self.items.entry(index).or_default();
        bind(&mut slot.kind, item.get("type"))?;
        if item["type"] == "message" {
            if item.get("role").is_some_and(|role| role != "assistant") {
                return Err(invalid());
            }
            if !item["phase"].is_null() {
                bind(&mut slot.phase, item.get("phase"))?;
                if !matches!(slot.phase.as_deref(), Some("commentary" | "final_answer")) {
                    return Err(invalid());
                }
            }
        }
        bind(&mut slot.id, event_id)?;
        bind(&mut slot.id, item.get("id"))?;
        if let Some(id) = &slot.id {
            if *self.indices.entry(id.clone()).or_insert(index) != index {
                return Err(invalid());
            }
        }
        Ok(slot)
    }

    pub(super) fn observe(&mut self, kind: &str, v: &Value) -> Result<(), ModelError> {
        let response = &v["response"];
        bind(&mut self.response_id, v.get("response_id"))?;
        bind(&mut self.response_id, response.get("id"))?;
        if matches!(
            kind,
            "response.cancelled" | "response.canceled" | "response.error"
        ) || !v["error"].is_null()
            || !response["error"].is_null()
            || !response["incomplete_details"].is_null()
            || !v["item"]["error"].is_null()
            || (kind != "response.completed"
                && response
                    .get("status")
                    .is_some_and(|s| s != "in_progress" && s != "queued"))
        {
            return Err(invalid());
        }
        if !matches!(
            kind,
            "response.output_item.added" | "response.output_item.done"
        ) && v.get("output_index").is_none()
            && v.get("item_id").is_none()
        {
            return Ok(());
        }
        let index = super::index(v)?;
        let item = &v["item"];
        let slot = self.slot(index, item, v.get("item_id"))?;
        if slot.done {
            return Err(invalid());
        }
        match kind {
            "response.output_item.added" => {
                field(item, "type")?;
                if slot.added {
                    return Err(invalid());
                }
                if item["status"] != "in_progress" {
                    require_completed(item)?;
                }
                slot.added = true;
            }
            "response.output_item.done" => {
                field(item, "type")?;
                require_completed(item)?;
                slot.done = true;
            }
            _ => {
                let expected = match kind.split('.').nth(1) {
                    Some("function_call_arguments") => "function_call",
                    Some("output_text" | "content_part" | "refusal") => "message",
                    Some(
                        "reasoning_summary_text" | "reasoning_summary_part" | "reasoning_text",
                    ) => "reasoning",
                    _ => return Ok(()),
                };
                if slot.kind.get_or_insert_with(|| expected.into()) != expected {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }

    pub(super) fn start(&mut self, index: usize, item: &Value) -> Result<StreamEvent, ModelError> {
        let id = field(item, "call_id")?.to_owned();
        let name = field(item, "name")?.to_owned();
        if self
            .items
            .values()
            .filter_map(|s| s.call.as_ref())
            .any(|c| c.id == id)
        {
            return Err(invalid());
        }
        let initial = item
            .get("arguments")
            .map(|_| field(item, "arguments"))
            .transpose()?
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        self.items.get_mut(&index).ok_or_else(invalid)?.call = Some(Call {
            id: id.clone(),
            name: name.clone(),
            initial,
            arguments: String::new(),
            sealed: false,
        });
        Ok(StreamEvent::ToolUseStart { id, name })
    }

    fn call(&mut self, index: usize) -> Result<&mut Call, ModelError> {
        self.items
            .get_mut(&index)
            .and_then(|slot| slot.call.as_mut())
            .ok_or_else(invalid)
    }

    pub(super) fn arguments(
        &mut self,
        index: usize,
        v: &Value,
        done: bool,
    ) -> Result<Option<StreamEvent>, ModelError> {
        let call = self.call(index)?;
        if call.sealed {
            return Err(invalid());
        }
        if done {
            field(v, "arguments")?;
            call.seal(v)?;
            return Ok(None);
        }
        call.check(v)?;
        let delta = field(v, "delta")?;
        call.arguments.push_str(delta);
        Ok(Some(StreamEvent::ToolUseArgsChunk {
            id: call.id.clone(),
            delta: delta.into(),
        }))
    }

    pub(super) fn end(&mut self, index: usize, item: &Value) -> Result<StreamEvent, ModelError> {
        let call = self.call(index)?;
        field(item, "call_id")?;
        call.seal(item)?;
        Ok(StreamEvent::ToolUseEnd {
            id: call.id.clone(),
        })
    }

    pub(super) fn reconcile(
        &mut self,
        index: usize,
        item: &Value,
    ) -> Result<Option<String>, ModelError> {
        require_completed(item)?;
        let slot = self.slot(index, item, None)?;
        if !item["error"].is_null() || (slot.added && !slot.done) {
            return Err(invalid());
        }
        Ok(slot.phase.take())
    }

    pub(super) fn tool_use(
        &mut self,
        index: usize,
        item: &Value,
    ) -> Result<ContentBlock, ModelError> {
        let call = self.call(index)?;
        call.check(item)?;
        if field(item, "arguments")? != call.arguments {
            return Err(invalid());
        }
        let input = crate::wire::parse_json(&call.arguments).map_err(|_| invalid())?;
        if !input.is_object() {
            return Err(invalid());
        }
        Ok(ContentBlock::ToolUse {
            id: field(item, "call_id")?.into(),
            name: field(item, "name")?.into(),
            input,
        })
    }

    pub(super) fn len(&self) -> usize {
        self.items.len()
    }
}
