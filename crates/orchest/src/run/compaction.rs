//! Context compaction: summarize old messages to reduce context window usage.

use std::sync::Arc;

use tokio::sync::mpsc;

use crate::events::RuntimeEvent;
use crate::model::{ContentBlock, Message, ModelAdapter, Role, TokenUsage};
#[cfg(feature = "session-evidence")]
use crate::session::evidence::{
    AttemptObservation, AttemptOutcome, CompactionObservation, CompactionOutcome,
};

use super::config::{AgentConfig, RunId};
use super::{AttemptPurpose, ModelAttempt};

use super::context_budget::{tokens, ContextBudget};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rejection {
    Disabled,
    AttemptLimit,
    Cancelled,
    HookBlocked,
    NoSafeBoundary,
    ProtectedTooLarge,
    SummaryTooLarge,
    SummaryFailed,
    InvalidSummary,
    CandidateTooLarge,
}

pub(super) struct Candidate {
    pub messages: Vec<Message>,
    pub removed: usize,
    pub summary_tokens: u32,
}

impl Candidate {
    pub fn event(&self) -> RuntimeEvent {
        RuntimeEvent::ContextCompacted {
            removed_messages: self.removed,
            summary_tokens: self.summary_tokens,
        }
    }
}

pub(super) fn due(
    config: &AgentConfig,
    last: Option<u32>,
    step: u32,
    usage: &TokenUsage,
    count: usize,
) -> bool {
    let Some(settings) = &config.runtime.compaction else {
        return false;
    };
    let Some(window) = config.model.spec.context_window_size else {
        return false;
    };
    window > 0
        && (0.0..=1.0).contains(&settings.threshold)
        && last.is_none_or(|last| step.saturating_sub(last) >= 5)
        && (usage.input_tokens.saturating_add(usage.output_tokens) as f32 / window as f32)
            >= settings.threshold
        && count > settings.recent_messages.saturating_add(1)
}

// Tool results are user-role messages but belong to their preceding
// assistant call. Trailing user corrections must remain outside the summary.
fn protected_start(history: &[Message]) -> usize {
    history
        .iter()
        .rposition(|m| m.role == Role::Assistant)
        .map_or(0, |i| {
            let results = history[i + 1..]
                .iter()
                .take_while(|m| {
                    !m.content.is_empty()
                        && m.content
                            .iter()
                            .all(|b| matches!(b, ContentBlock::ToolResult { .. }))
                })
                .count();
            i + 1 + results
        })
}

// A cut may never separate a tool group. Only fully settled groups are
// eligible for summarization. Preserve trailing user corrections verbatim.
fn split(history: &[Message], recent: usize, available: u64) -> Result<usize, Rejection> {
    use std::collections::HashSet;
    let mut open = HashSet::new();
    let mut cuts = Vec::new();

    for (i, m) in history.iter().enumerate() {
        for block in &m.content {
            match block {
                ContentBlock::ToolUse { id, .. } if !open.insert(id) => {
                    return Err(Rejection::NoSafeBoundary)
                }
                ContentBlock::ToolResult { tool_use_id, .. } if !open.remove(tool_use_id) => {
                    return Err(Rejection::NoSafeBoundary)
                }
                _ => {}
            }
        }
        if open.is_empty() {
            cuts.push(i + 1);
        }
    }
    if !open.is_empty() {
        return Err(Rejection::NoSafeBoundary);
    }
    let limit = protected_start(history);
    cuts.retain(|&n| n <= limit);
    if cuts.is_empty() {
        return Err(Rejection::NoSafeBoundary);
    }
    let target = history.len().saturating_sub(recent);
    // Work backwards once, stopping as soon as the preferred tail fits.
    // There is no need to tokenize the prefix that will be summarized.
    let mut end = history.len();
    let mut remaining = available;
    let mut fallback = None;
    for n in cuts.into_iter().rev().chain(std::iter::once(0)) {
        for m in &history[n..end] {
            remaining = remaining.saturating_sub(tokens(m));
            if remaining == 0 {
                return fallback.ok_or(Rejection::ProtectedTooLarge);
            }
        }
        if n == 0 {
            return Err(Rejection::NoSafeBoundary);
        }
        if n <= target {
            return Ok(n);
        }
        fallback = Some(n);
        end = n;
    }
    Err(Rejection::NoSafeBoundary)
}

fn summary_input(messages: &[Message]) -> Result<[Message; 1], Rejection> {
    let transcript = messages
        .iter()
        .map(serde_json::to_string)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| Rejection::SummaryTooLarge)?
        .join("\n");
    let prompt = crate::prompts::COMPACTION_SUMMARY_PROMPT.replace("{history}", &transcript);
    Ok([Message {
        role: Role::User,
        content: vec![ContentBlock::Text(prompt)],
    }])
}

pub(super) struct Request<'a> {
    pub config: &'a AgentConfig,
    pub model: &'a Arc<dyn ModelAdapter>,
    pub history: &'a [Message],
    pub tx: &'a mpsc::Sender<RuntimeEvent>,
    pub run_id: RunId,
    pub step: u32,
    pub budget: ContextBudget,
    pub used: u64,
}

pub(super) async fn prepare(
    request: Request<'_>,
    #[cfg(feature = "session-evidence")] mut evidence: Option<&mut CompactionObservation>,
) -> Result<Candidate, Rejection> {
    let Request {
        config,
        model,
        history,
        tx,
        run_id,
        step,
        budget,
        used,
    } = request;
    let settings = config
        .runtime
        .compaction
        .as_ref()
        .ok_or(Rejection::NoSafeBoundary)?;
    #[cfg(feature = "session-evidence")]
    if let Some(e) = &mut evidence {
        e.start();
    }
    let mut ctx = crate::hook::CompactHookContext {
        run_id,
        messages: history.to_vec(),
        token_count: used.min(u32::MAX as u64) as u32,
    };
    let action = crate::hook::runner::run_before_compact(&config.hooks, &mut ctx, tx).await;
    if config
        .context
        .as_ref()
        .is_some_and(|c| !c.granted() || !c.allow_summary || ctx.messages != history)
    {
        return Err(Rejection::HookBlocked);
    }
    let messages = ctx.messages;
    let system = |m: &&Message| m.role == Role::System;
    let pending = &history[protected_start(history)..];
    if !matches!(action, crate::hook::HookAction::Continue)
        || !history
            .iter()
            .filter(system)
            .eq(messages.iter().filter(system))
        || !messages.ends_with(pending)
    {
        #[cfg(feature = "session-evidence")]
        if let Some(e) = &mut evidence {
            e.outcome(CompactionOutcome::HookBlocked);
        }
        return Err(Rejection::HookBlocked);
    }
    #[cfg(feature = "session-evidence")]
    if let Some(e) = &mut evidence {
        e.outcome(CompactionOutcome::NoSafeBoundary);
    }
    let non_system: Vec<_> = messages
        .iter()
        .filter(|m| m.role != Role::System)
        .cloned()
        .collect();
    let available = messages
        .iter()
        .filter(system)
        .fold(budget.available(), |n, m| n.saturating_sub(tokens(m)));
    let mut split_at = split(&non_system, settings.recent_messages, available)?;
    let mut input = summary_input(&non_system[..split_at])?;
    let oversized = |input: &[Message]| {
        ContextBudget::estimate(&config.model, input, &[]).is_some_and(|b| !b.fits())
    };
    if oversized(&input) {
        // A small recent_messages target can select too much for the summary
        // request. Try the smallest fitting prefix without calling the model.
        let shorter = split(&non_system, non_system.len(), available)
            .map_err(|_| Rejection::SummaryTooLarge)?;
        if shorter >= split_at {
            return Err(Rejection::SummaryTooLarge);
        }
        split_at = shorter;
        input = summary_input(&non_system[..split_at])?;
        if oversized(&input) {
            return Err(Rejection::SummaryTooLarge);
        }
    }
    let identity = ModelAttempt::new(run_id, step, 0, AttemptPurpose::CompactionSummary);
    #[cfg(feature = "session-evidence")]
    let old_messages = &non_system[..split_at];
    #[cfg(feature = "session-evidence")]
    let attempt = evidence.as_mut().map(|evidence| {
        evidence.start_summary(
            identity,
            model.as_ref(),
            (old_messages, &input),
            &config.model.options,
        )
    });
    let complete = model.complete(&input, &[], &config.model.options, None);
    #[cfg(feature = "session-evidence")]
    let complete = AttemptObservation::adapter_scope(attempt, complete);
    let summary_response = identity.scope(complete).await;
    #[cfg(feature = "session-evidence")]
    if let Some(attempt) = attempt {
        attempt.returned(&summary_response);
        attempt.finish(if summary_response.is_ok() {
            AttemptOutcome::Returned
        } else {
            AttemptOutcome::AdapterError
        });
    }
    #[cfg(feature = "session-evidence")]
    if let Some(evidence) = &mut evidence {
        if summary_response.is_ok() {
            evidence.outcome(CompactionOutcome::SummaryReturned);
            evidence.record_selection(&messages, split_at, !config.hooks.is_empty());
        } else {
            evidence.outcome(CompactionOutcome::SummaryFailed);
        }
    }

    let response = summary_response.map_err(|_| Rejection::SummaryFailed)?;
    if !matches!(
        response.stop_reason,
        crate::model::StopReason::EndTurn | crate::model::StopReason::StopSequence
    ) || response.content.iter().any(|b| {
        matches!(
            b,
            ContentBlock::ToolUse { .. } | ContentBlock::ToolResult { .. }
        )
    }) {
        return Err(Rejection::InvalidSummary);
    }
    let summary = response
        .content
        .iter()
        .filter_map(|b| match b {
            ContentBlock::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect::<String>();
    if summary.trim().is_empty() {
        return Err(Rejection::InvalidSummary);
    }
    let mut replacement = Some(Message {
        role: Role::User,
        content: vec![ContentBlock::Text(format!(
            "{}{summary}",
            crate::prompts::COMPACTION_SUMMARY_PREFIX
        ))],
    });
    let mut compacted = Vec::new();
    let mut remaining = split_at;
    for message in messages {
        if message.role == Role::System || remaining == 0 {
            compacted.push(message);
        } else {
            remaining -= 1;
            compacted.extend(replacement.take());
        }
    }
    if super::context_budget::bounded_tokens(&compacted, budget.available()) > budget.available() {
        return Err(Rejection::CandidateTooLarge);
    }
    Ok(Candidate {
        removed: history.len().saturating_sub(compacted.len()),
        messages: compacted,
        summary_tokens: response.usage.output_tokens.min(u32::MAX as u64) as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    use async_trait::async_trait;

    use crate::model::{
        ModelCapabilities, ModelError, ModelResponse, RequestOptions, StopReason, StreamEvent,
        ToolDef,
    };

    use crate::run::CompactionConfig;

    #[allow(clippy::too_many_arguments)] // justified: tests vary model, history, usage and cooldown independently without building a run actor
    async fn maybe_compact_context(
        config: &AgentConfig,
        model: &Arc<dyn ModelAdapter>,
        messages: &mut Vec<Message>,
        tx: &mpsc::Sender<RuntimeEvent>,
        last: &mut Option<u32>,
        step: u32,
        usage: &TokenUsage,
        run_id: RunId,
        #[cfg(feature = "session-evidence")] evidence: Option<&mut CompactionObservation>,
    ) {
        if !due(config, *last, step, usage, messages.len()) {
            return;
        }
        let budget = ContextBudget::estimate(&config.model, messages, &[]).unwrap();
        if let Ok(candidate) = prepare(
            Request {
                config,
                model,
                history: messages,
                tx,
                run_id,
                step: 0,
                budget,
                used: usage.input_tokens,
            },
            #[cfg(feature = "session-evidence")]
            evidence,
        )
        .await
        {
            let _ = tx.send(candidate.event()).await;
            *messages = candidate.messages;
            *last = Some(step);
        }
    }

    /// Minimal mock that returns a fixed summary text.
    struct SummaryMock {
        call_count: Arc<AtomicU32>,
    }

    #[async_trait]
    impl ModelAdapter for SummaryMock {
        fn provider_name(&self) -> &str {
            "mock"
        }
        fn model_name(&self) -> &str {
            "mock-model"
        }
        fn capabilities(&self) -> ModelCapabilities {
            ModelCapabilities::default()
        }
        async fn complete(
            &self,
            _messages: &[Message],
            _tools: &[ToolDef],
            _options: &RequestOptions,
            _tx: Option<mpsc::Sender<StreamEvent>>,
        ) -> Result<ModelResponse, ModelError> {
            self.call_count.fetch_add(1, Ordering::SeqCst);
            Ok(ModelResponse {
                content: vec![ContentBlock::Text("test summary".into())],
                usage: TokenUsage {
                    output_tokens: 5,
                    ..Default::default()
                },
                stop_reason: StopReason::EndTurn,
                option_adjustments: vec![],
            })
        }
    }

    #[test]
    fn cut_keeps_parallel_results_and_pending_corrections_together() {
        let mut calls = assistant_tool_use_msg("one");
        calls.content.extend(assistant_tool_use_msg("two").content);
        let mut results = user_tool_result_msg("two");
        results.content.extend(user_tool_result_msg("one").content);
        let history = [
            user_msg("old"),
            calls,
            results,
            user_msg("change"),
            user_msg("again"),
        ];
        assert_eq!(split(&history, 3, 1000), Ok(1));
        assert_eq!(split(&history, 0, 1000), Ok(3));
        let tail = tokens(&history[3]) + tokens(&history[4]);
        assert_eq!(split(&history, 3, tail + 1), Ok(3));
        assert_eq!(split(&history, 0, tail), Err(Rejection::ProtectedTooLarge));
        assert_eq!(
            split(&history[..2], 0, 1000),
            Err(Rejection::NoSafeBoundary)
        );
    }

    fn budget_none() -> crate::budget::BudgetConfig {
        crate::budget::BudgetConfig {
            max_tokens: None,
            max_tool_calls: None,
            max_duration: None,
            max_cost_usd: None,
        }
    }

    fn make_config(threshold: f32, recent: usize, context_window: Option<u64>) -> AgentConfig {
        AgentConfig {
            name: "test-agent".into(),
            system_prompt: "system".into(),
            model: crate::run::ModelConfig {
                spec: crate::model::ModelSpec {
                    provider: "mock".into(),
                    model: "mock".into(),
                    api_key_env: None,
                    api_url: None,
                    max_tokens: None,
                    context_window_size: context_window,
                },
                options: RequestOptions::default(),
            },
            budget: budget_none(),
            skills: crate::run::SkillsConfig::default(),
            runtime: crate::run::RuntimeConfig {
                compaction: Some(CompactionConfig {
                    threshold,
                    recent_messages: recent,
                }),
                ..Default::default()
            },
            hooks: vec![],
            retry_policy: None,
            handoffs: vec![],
            durable_approval: None,
            input_gate: Default::default(),
            session_writer: Default::default(),
            resume_condition: None,
            execution_description: Default::default(),
            context: None,
            session_store: None,
            session_id: None,
            #[cfg(feature = "session-evidence")]
            session_evidence: None,
            checkpoint_policy: Default::default(),
            supervision_strategy: Default::default(),
        }
    }

    fn user_msg(text: &str) -> Message {
        Message {
            role: Role::User,
            content: vec![ContentBlock::Text(text.into())],
        }
    }

    fn assistant_msg(text: &str) -> Message {
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::Text(text.into())],
        }
    }

    fn assistant_tool_use_msg(id: &str) -> Message {
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: id.into(),
                name: "fake_tool".into(),
                input: serde_json::json!({}),
            }],
        }
    }

    fn user_tool_result_msg(id: &str) -> Message {
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: id.into(),
                content: serde_json::json!({"ok": true}),
            }],
        }
    }

    /// Every ToolResult in `messages` must have its ToolUse earlier in the
    /// sequence (the Anthropic wire constraint the boundary alignment guards).
    fn assert_no_orphan_tool_result(messages: &[Message]) {
        let mut seen_tool_uses = std::collections::HashSet::new();
        for message in messages {
            for block in &message.content {
                match block {
                    ContentBlock::ToolUse { id, .. } => {
                        seen_tool_uses.insert(id.clone());
                    }
                    ContentBlock::ToolResult { tool_use_id, .. } => {
                        assert!(
                            seen_tool_uses.contains(tool_use_id),
                            "orphan tool_result for {tool_use_id} in {messages:?}"
                        );
                    }
                    _ => {}
                }
            }
        }
    }

    #[tokio::test]
    async fn no_compaction_when_disabled() {
        let config = AgentConfig {
            name: "test-agent".into(),
            system_prompt: "s".into(),
            model: crate::run::ModelConfig::default(),
            budget: budget_none(),
            skills: crate::run::SkillsConfig::default(),
            runtime: crate::run::RuntimeConfig {
                compaction: None,
                ..Default::default()
            },
            hooks: vec![],
            retry_policy: None,
            handoffs: vec![],
            durable_approval: None,
            input_gate: Default::default(),
            session_writer: Default::default(),
            resume_condition: None,
            execution_description: Default::default(),
            context: None,
            session_store: None,
            session_id: None,
            #[cfg(feature = "session-evidence")]
            session_evidence: None,
            checkpoint_policy: Default::default(),
            supervision_strategy: Default::default(),
        };
        let call_count = Arc::new(AtomicU32::new(0));
        let model: Arc<dyn ModelAdapter> = Arc::new(SummaryMock {
            call_count: call_count.clone(),
        });
        let (tx, _rx) = mpsc::channel(16);
        let mut messages = vec![user_msg("a"), assistant_msg("b")];
        let mut last = None;
        let usage = TokenUsage {
            input_tokens: 900,
            output_tokens: 100,
            ..Default::default()
        };

        maybe_compact_context(
            &config,
            &model,
            &mut messages,
            &tx,
            &mut last,
            10,
            &usage,
            crate::run::RunId::new(),
            #[cfg(feature = "session-evidence")]
            None,
        )
        .await;

        assert_eq!(messages.len(), 2, "messages should be unchanged");
        assert_eq!(
            call_count.load(Ordering::SeqCst),
            0,
            "model should not be called"
        );
    }

    #[tokio::test]
    async fn no_compaction_below_threshold() {
        let config = make_config(0.8, 2, Some(1000));
        let call_count = Arc::new(AtomicU32::new(0));
        let model: Arc<dyn ModelAdapter> = Arc::new(SummaryMock {
            call_count: call_count.clone(),
        });
        let (tx, _rx) = mpsc::channel(16);
        let mut messages = vec![
            user_msg("a"),
            assistant_msg("b"),
            user_msg("c"),
            assistant_msg("d"),
        ];
        let mut last = None;
        // 30% usage — below 80% threshold
        let usage = TokenUsage {
            input_tokens: 200,
            output_tokens: 100,
            ..Default::default()
        };

        maybe_compact_context(
            &config,
            &model,
            &mut messages,
            &tx,
            &mut last,
            10,
            &usage,
            crate::run::RunId::new(),
            #[cfg(feature = "session-evidence")]
            None,
        )
        .await;

        assert_eq!(
            messages.len(),
            4,
            "messages should be unchanged below threshold"
        );
        assert_eq!(call_count.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn compaction_triggers_above_threshold() {
        let config = make_config(0.8, 2, Some(1000));
        let call_count = Arc::new(AtomicU32::new(0));
        let model: Arc<dyn ModelAdapter> = Arc::new(SummaryMock {
            call_count: call_count.clone(),
        });
        let (tx, mut rx) = mpsc::channel(16);
        let mut messages = vec![
            user_msg("a"),
            assistant_msg("b"),
            user_msg("c"),
            assistant_msg("d"),
            user_msg("e"),
        ];
        let mut last = None;
        // 90% usage — above 80% threshold
        let usage = TokenUsage {
            input_tokens: 800,
            output_tokens: 100,
            ..Default::default()
        };

        maybe_compact_context(
            &config,
            &model,
            &mut messages,
            &tx,
            &mut last,
            10,
            &usage,
            crate::run::RunId::new(),
            #[cfg(feature = "session-evidence")]
            None,
        )
        .await;

        assert_eq!(
            call_count.load(Ordering::SeqCst),
            1,
            "model should be called once"
        );
        // Should keep recent_messages=2 non-system messages + 1 summary
        // Original: 5 non-system messages, keep last 2, add 1 summary = 3
        assert_eq!(messages.len(), 3);
        // First message should be the summary
        let summary_text = match &messages[0].content[0] {
            ContentBlock::Text(t) => t.clone(),
            _ => panic!("expected text"),
        };
        assert!(
            summary_text.contains("test summary"),
            "summary should contain mock text"
        );
        assert_eq!(last, Some(10));

        // Should emit ContextCompacted event
        let event = rx.try_recv().expect("should have event");
        assert!(matches!(event, RuntimeEvent::ContextCompacted { .. }));
    }

    #[tokio::test]
    async fn no_compaction_too_few_messages() {
        // recent_messages=5, only 3 non-system messages → not enough to compact
        let config = make_config(0.5, 5, Some(1000));
        let call_count = Arc::new(AtomicU32::new(0));
        let model: Arc<dyn ModelAdapter> = Arc::new(SummaryMock {
            call_count: call_count.clone(),
        });
        let (tx, _rx) = mpsc::channel(16);
        let mut messages = vec![user_msg("a"), assistant_msg("b"), user_msg("c")];
        let mut last = None;
        let usage = TokenUsage {
            input_tokens: 900,
            output_tokens: 100,
            ..Default::default()
        };

        maybe_compact_context(
            &config,
            &model,
            &mut messages,
            &tx,
            &mut last,
            10,
            &usage,
            crate::run::RunId::new(),
            #[cfg(feature = "session-evidence")]
            None,
        )
        .await;

        assert_eq!(messages.len(), 3);
        assert_eq!(call_count.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn no_compaction_within_cooldown() {
        let config = make_config(0.5, 1, Some(1000));
        let call_count = Arc::new(AtomicU32::new(0));
        let model: Arc<dyn ModelAdapter> = Arc::new(SummaryMock {
            call_count: call_count.clone(),
        });
        let (tx, _rx) = mpsc::channel(16);
        let mut messages = vec![
            user_msg("a"),
            assistant_msg("b"),
            user_msg("c"),
            assistant_msg("d"),
        ];
        // Last compaction was at step 8, current step is 10 → only 2 steps apart (< 5)
        let mut last = Some(8);
        let usage = TokenUsage {
            input_tokens: 900,
            output_tokens: 100,
            ..Default::default()
        };

        maybe_compact_context(
            &config,
            &model,
            &mut messages,
            &tx,
            &mut last,
            10,
            &usage,
            crate::run::RunId::new(),
            #[cfg(feature = "session-evidence")]
            None,
        )
        .await;

        assert_eq!(messages.len(), 4);
        assert_eq!(call_count.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn empty_messages_no_crash() {
        let config = make_config(0.5, 2, Some(1000));
        let call_count = Arc::new(AtomicU32::new(0));
        let model: Arc<dyn ModelAdapter> = Arc::new(SummaryMock {
            call_count: call_count.clone(),
        });
        let (tx, _rx) = mpsc::channel(16);
        let mut messages: Vec<Message> = vec![];
        let mut last = None;
        let usage = TokenUsage {
            input_tokens: 900,
            output_tokens: 100,
            ..Default::default()
        };

        maybe_compact_context(
            &config,
            &model,
            &mut messages,
            &tx,
            &mut last,
            10,
            &usage,
            crate::run::RunId::new(),
            #[cfg(feature = "session-evidence")]
            None,
        )
        .await;

        assert!(messages.is_empty());
        assert_eq!(call_count.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn compaction_keeps_tool_use_with_tool_result_at_boundary() {
        // recent=3 puts the count-based cut between the assistant ToolUse and
        // its ToolResult; the split must be pulled back so the pair survives.
        let config = make_config(0.5, 3, Some(1000));
        let call_count = Arc::new(AtomicU32::new(0));
        let model: Arc<dyn ModelAdapter> = Arc::new(SummaryMock {
            call_count: call_count.clone(),
        });
        let (tx, _rx) = mpsc::channel(16);
        let mut messages = vec![
            user_msg("a"),
            assistant_tool_use_msg("call_1"),
            user_tool_result_msg("call_1"),
            assistant_msg("b"),
            user_msg("c"),
        ];
        let mut last = None;
        let usage = TokenUsage {
            input_tokens: 800,
            output_tokens: 100,
            ..Default::default()
        };

        maybe_compact_context(
            &config,
            &model,
            &mut messages,
            &tx,
            &mut last,
            10,
            &usage,
            crate::run::RunId::new(),
            #[cfg(feature = "session-evidence")]
            None,
        )
        .await;

        assert_eq!(call_count.load(Ordering::SeqCst), 1);
        // 1 summary + the tool pair kept whole + the 3 most recent messages.
        assert_eq!(messages.len(), 5);
        assert!(
            matches!(&messages[1].content[0], ContentBlock::ToolUse { id, .. } if id == "call_1"),
            "recent window must start at the ToolUse, not its ToolResult: {messages:?}"
        );
        assert_no_orphan_tool_result(&messages);
    }

    #[tokio::test]
    async fn compaction_skipped_when_no_safe_cut_exists() {
        // The whole history is one tool pair: any cut would orphan the
        // ToolResult, so compaction must bail instead of summarizing nothing.
        let config = make_config(0.5, 1, Some(1000));
        let call_count = Arc::new(AtomicU32::new(0));
        let model: Arc<dyn ModelAdapter> = Arc::new(SummaryMock {
            call_count: call_count.clone(),
        });
        let (tx, _rx) = mpsc::channel(16);
        let mut messages = vec![
            assistant_tool_use_msg("call_1"),
            user_tool_result_msg("call_1"),
        ];
        let mut last = None;
        let usage = TokenUsage {
            input_tokens: 800,
            output_tokens: 100,
            ..Default::default()
        };

        maybe_compact_context(
            &config,
            &model,
            &mut messages,
            &tx,
            &mut last,
            10,
            &usage,
            crate::run::RunId::new(),
            #[cfg(feature = "session-evidence")]
            None,
        )
        .await;

        assert_eq!(messages.len(), 2, "messages should be unchanged");
        assert_eq!(call_count.load(Ordering::SeqCst), 0);
    }
}
