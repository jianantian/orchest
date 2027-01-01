//! Opt-in controls for one model request. Omission preserves the provider defaults.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ToolChoice {
    Auto,
    None,
    Required,
    Named(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningSummary {
    Auto,
    Concise,
    Detailed,
}

/// A structured result schema, independent of strict function arguments.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutputSchema {
    pub name: String,
    pub schema: crate::JsonSchema,
}

/// These apply to each completion, including subsequent tool turns.
/// A parallel call request controls model output, never runtime scheduling.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GenerationOptions {
    pub tool_choice: Option<ToolChoice>,
    pub parallel_tool_calls: Option<bool>,
    pub strict_tools: Option<bool>,
    pub output_schema: Option<OutputSchema>,
    /// Request a visible summary on Responses. Does not expose hidden reasoning.
    pub reasoning_summary: Option<ReasoningSummary>,
    /// Chat and Messages stop strings.
    pub stop: Vec<String>,
}
