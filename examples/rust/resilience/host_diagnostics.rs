//! A host-owned, metadata-only diagnostic. Run once per root and retain the
//! delivery-to-run mapping privately. See docs/guide/host-diagnostics.md.
use async_trait::async_trait;
use orchest::{
    events::{RunFailureKind, RuntimeEvent},
    model::{
        ContentBlock, Message, ModelAdapter, ModelCapabilities, ModelError, ModelResponse,
        RequestOptions, StopReason, StreamEvent, TokenUsage,
    },
    run::{AgentConfig, AgentRun, CancelReason, RetryPolicy, RunId, RunOutcome},
    session::{
        evidence::{
            AttemptMetadata, AttemptOutcome, AttemptPurpose, EvidenceSession, EvidenceStore,
        },
        inspection::{inspect_session, CallState, SessionInspection},
        SqliteSessionStore,
    },
    tool::{registry::ToolRegistry, ToolDef},
};
use serde::Serialize;
use std::{
    collections::HashMap,
    error::Error,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tokio::sync::{mpsc, Notify};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Serialize)]
struct Attempt {
    step: u32,
    ordinal: u32,
    purpose: AttemptPurpose,
    outcome: Option<AttemptOutcome>,
}

#[derive(Default, Serialize)]
struct Usage {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    no_cache_reading: usize,
    known_usd: Option<f64>,
    missing_prices: usize,
    calls: usize,
}

impl Usage {
    fn observe(&mut self, tokens: TokenUsage) {
        self.calls += 1;
        self.input += tokens.input_tokens;
        self.output += tokens.output_tokens;
        self.cache_read += tokens.cache_read_tokens;
        self.cache_write += tokens.cache_write_tokens;
        if tokens.cache_read_tokens == 0 && tokens.cache_write_tokens == 0 {
            self.no_cache_reading += 1;
        }
        match tokens.cost_usd {
            Some(price) if price.is_finite() && price >= 0.0 => {
                *self.known_usd.get_or_insert(0.0) += price
            }
            _ => self.missing_prices += 1,
        }
    }
}

#[derive(Default, Serialize)]
struct Report {
    run: Option<RunId>,
    terminal: &'static str,
    failure: Option<RunFailureKind>,
    cancellation: Option<CancelReason>,
    model_steps: usize,
    model_retries: usize,
    tool_retries: usize,
    usage: Usage,
    attempts: Vec<Attempt>,
    evidence_gap: bool,
    // None means no matching inspection. An empty list is a different fact.
    pending_dispatches: Option<Vec<u64>>,
    unsettled_usage: Option<bool>,
}

impl Report {
    fn event(&mut self, event: RuntimeEvent) {
        match event {
            RuntimeEvent::RunStarted { run_id } => {
                if self.run.replace(run_id).is_some() {
                    self.evidence_gap = true;
                }
            }
            RuntimeEvent::RunRestarted { .. } => self.evidence_gap = true,
            RuntimeEvent::ModelCallStarted { .. } => self.model_steps += 1,
            RuntimeEvent::ModelRetry { .. } => self.model_retries += 1,
            RuntimeEvent::ToolCallRetry { .. } => self.tool_retries += 1,
            RuntimeEvent::ModelCallCompleted { tokens, .. } => self.usage.observe(tokens),
            _ => {}
        }
    }

    fn inspect(&mut self, session: &str, snapshot: &SessionInspection) {
        self.pending_dispatches = None;
        self.unsettled_usage = None;
        if snapshot.session_id != session
            || self.run.map(|id| id.to_string()).as_ref() != Some(&snapshot.run_id)
        {
            self.evidence_gap = true;
            return;
        }
        self.unsettled_usage = Some(snapshot.usage.needs_reconciliation);
        self.pending_dispatches = Some(
            snapshot
                .calls
                .iter()
                .filter(|c| c.start_seq == snapshot.start_seq && c.state == CallState::Dispatched)
                .filter_map(|c| c.dispatch_seq)
                .collect(),
        );
    }

    fn check_coverage(&mut self) {
        let main = self
            .attempts
            .iter()
            .filter(|a| a.purpose == AttemptPurpose::AgentStep);
        let returned = main
            .clone()
            .filter(|a| a.outcome == Some(AttemptOutcome::Returned))
            .count();
        let expected = self.model_retries + self.model_steps;
        self.evidence_gap |= self.attempts.iter().any(|a| a.outcome.is_none())
            || returned != self.usage.calls
            || expected == 0
            || main.count() != expected;
    }

    async fn evidence(&mut self, binding: &EvidenceSession) -> Result<()> {
        let reader = binding.authorize_attempts().await?;
        let mut open = HashMap::new();
        let mut cursor = None;
        loop {
            // Tiny pages exercise pagination even when the page contains no attempts.
            let page = reader.read(cursor.as_deref(), 1).await?;
            self.evidence_gap |=
                page.observed_drops > 0 || page.invalid_records > 0 || page.expired_records > 0;
            for record in page.records {
                match record {
                    AttemptMetadata::AttemptStarted {
                        attempt_id,
                        run_id,
                        step,
                        ordinal,
                        purpose,
                        ..
                    } if Some(run_id) == self.run => {
                        self.evidence_gap |= open.insert(attempt_id, self.attempts.len()).is_some();
                        self.attempts.push(Attempt {
                            step,
                            ordinal,
                            purpose,
                            outcome: None,
                        });
                    }
                    AttemptMetadata::AttemptFinished {
                        attempt_id,
                        run_id,
                        step,
                        outcome,
                        ..
                    } if Some(run_id) == self.run => match open.remove(&attempt_id) {
                        Some(i) if self.attempts[i].step == step => {
                            self.attempts[i].outcome = Some(outcome)
                        }
                        _ => self.evidence_gap = true,
                    },
                    _ => {}
                }
            }
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        self.check_coverage();
        Ok(())
    }
}

// A subtotal per accepted delivery, never a claim about the provider invoice.
fn known_per_delivery(reports: &[Report], accepted: usize) -> Option<f64> {
    if accepted == 0 {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    let mut known = None;
    for report in reports {
        if !seen.insert(report.run?) {
            return None;
        }
        if let Some(price) = report.usage.known_usd {
            *known.get_or_insert(0.0) += price;
        }
    }
    known.map(|amount| amount / accepted as f64)
}

#[derive(Clone, Copy)]
enum Case {
    Retry,
    Unpriced,
    Fail,
    Cancel,
}
struct Fixture {
    case: Case,
    tried: AtomicBool,
    entered: Notify,
}

#[async_trait]
impl ModelAdapter for Fixture {
    fn provider_name(&self) -> &str {
        "private-provider"
    }
    fn model_name(&self) -> &str {
        "private-model"
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::default()
    }
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDef],
        _: &RequestOptions,
        _: Option<mpsc::Sender<StreamEvent>>,
    ) -> std::result::Result<ModelResponse, ModelError> {
        let priced = match self.case {
            Case::Cancel => {
                self.entered.notify_one();
                return std::future::pending().await;
            }
            Case::Fail => return Err(ModelError::internal("private-error", "invalid")),
            Case::Retry if !self.tried.swap(true, Ordering::Relaxed) => {
                let mut error = ModelError::internal("private-key", "rate_limit");
                error.status = Some(429);
                error.retry_after_secs = Some(0);
                return Err(error);
            }
            Case::Retry => true,
            Case::Unpriced => false,
        };
        Ok(ModelResponse {
            content: vec![ContentBlock::Text("private-output".into())],
            stop_reason: StopReason::EndTurn,
            usage: TokenUsage {
                input_tokens: 20,
                output_tokens: 4,
                cache_read_tokens: if priced { 8 } else { 0 },
                cache_write_tokens: if priced { 2 } else { 0 },
                cost_usd: priced.then_some(0.02),
                ..Default::default()
            },
            option_adjustments: vec![],
        })
    }
}

async fn run(case: Case) -> Result<Report> {
    let dir = tempfile::tempdir()?;
    let store = Arc::new(SqliteSessionStore::open(dir.path().join("session.db"))?);
    let db = EvidenceStore::open(dir.path().join("evidence.db"), Default::default()).await?;
    let id = "private-session";
    let binding = db.bind(store.clone(), id);
    let config = AgentConfig::builder("private-agent", "fixture")
        .retry_policy(RetryPolicy::recommended())
        .build()?
        .with_session_store(store.clone(), id)
        .with_session_evidence(binding.clone());
    let model = Arc::new(Fixture {
        case,
        tried: AtomicBool::new(false),
        entered: Notify::new(),
    });
    let (handle, mut stream) = AgentRun::start(
        config,
        "private-input".into(),
        model.clone(),
        ToolRegistry::new(),
    );
    let mut report = Report::default();
    loop {
        tokio::select! {
            () = model.entered.notified() => handle.abort(),
            event = stream.recv() => match event {
                Some(event) => report.event(event),
                None => break,
            }
        }
    }
    report.terminal = match handle.outcome()? {
        RunOutcome::Completed {
            stop_reason: StopReason::EndTurn,
            ..
        } => "end_turn",
        RunOutcome::Completed { .. } => "other_stop",
        RunOutcome::Failed { kind, .. } => {
            report.failure = Some(kind);
            "failed"
        }
        RunOutcome::Aborted { cancel_reason, .. } => {
            report.cancellation = cancel_reason;
            "aborted"
        }
        RunOutcome::WaitingForApproval { .. } => "waiting",
        _ => "unknown",
    };
    if report.evidence(&binding).await.is_err() {
        report.evidence_gap = true;
    }
    match inspect_session(store.as_ref(), id).await {
        Ok(snapshot) => report.inspect(id, &snapshot),
        Err(_) => report.evidence_gap = true,
    }
    Ok(report)
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut reports = Vec::new();
    for case in [Case::Retry, Case::Unpriced, Case::Fail, Case::Cancel] {
        reports.push(run(case).await?);
    }
    // Example host accepted one delivery across these runs.
    let output = serde_json::json!({"runs":reports,"accepted":1,"known_usd_per_delivery":known_per_delivery(&reports,1)});
    println!("{}", serde_json::to_string_pretty(&output)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use orchest::session::{SessionEventKind as K, SessionLog, SessionMeta};

    #[tokio::test]
    async fn capture_retry_cancel_and_failure_without_exposing_content() -> Result<()> {
        let mut priced = run(Case::Retry).await?;
        assert_eq!(priced.model_retries, 1);
        assert_eq!(priced.attempts.len(), 2);
        assert_eq!(
            priced.attempts[0].outcome,
            Some(AttemptOutcome::AdapterError)
        );
        assert_eq!(priced.attempts[1].outcome, Some(AttemptOutcome::Returned));
        assert_eq!((priced.usage.cache_read, priced.usage.cache_write), (8, 2));
        assert_eq!(priced.pending_dispatches, Some(vec![]));
        assert!(!priced.evidence_gap);
        priced.attempts.remove(0);
        priced.check_coverage();
        assert!(priced.evidence_gap);

        let unknown = run(Case::Unpriced).await?;
        assert_eq!(unknown.usage.missing_prices, 1);
        assert_eq!(unknown.usage.no_cache_reading, 1);
        assert_eq!(known_per_delivery(std::slice::from_ref(&unknown), 1), None);
        let failed = run(Case::Fail).await?;
        assert_eq!(failed.terminal, "failed");
        assert_eq!(failed.unsettled_usage, Some(true));
        let cancelled = run(Case::Cancel).await?;
        assert_eq!(cancelled.cancellation, Some(CancelReason::User));
        assert_eq!(
            cancelled.attempts[0].outcome,
            Some(AttemptOutcome::Cancelled)
        );
        let reports = [priced, unknown, failed, cancelled, run(Case::Retry).await?];
        assert_eq!(known_per_delivery(&reports, 0), None);
        assert_eq!(known_per_delivery(&reports, 1), Some(0.04));
        let mut reports = reports;
        reports[4].run = reports[0].run;
        assert_eq!(known_per_delivery(&reports, 1), None);
        assert!(!serde_json::to_string(&reports)?.contains("private-"));
        Ok(())
    }

    #[test]
    fn pending_dispatch_is_scoped_to_the_inspected_run() -> Result<()> {
        let mut log = SessionLog::new();
        let run_id = RunId::new();
        log.append(K::RunStarted {
            run_id,
            agent_name: "private-agent".into(),
        });
        log.append(K::StepStarted { step: 0 });
        log.append(K::AssistantMessage {
            content: vec![ContentBlock::ToolUse {
                id: "private-id".into(),
                name: "private-tool".into(),
                input: serde_json::json!("private-args"),
            }],
        });
        log.append(K::ToolDispatched {
            tool_use_id: "private-id".into(),
            tool_name: "private-tool".into(),
            args_summary: serde_json::json!("private-args"),
        });
        let id = "private-session";
        let snapshot = SessionInspection::from_events(
            id,
            &SessionMeta::new(id, "private-agent"),
            log.events().to_vec(),
        )?;
        let mut report = Report {
            run: Some(run_id),
            ..Default::default()
        };
        report.inspect(id, &snapshot);
        assert_eq!(report.pending_dispatches, Some(vec![snapshot.observed_seq]));
        assert_eq!(report.unsettled_usage, Some(true));
        assert!(!serde_json::to_string(&report)?.contains("private-"));
        report.run = Some(RunId::new());
        report.inspect(id, &snapshot);
        assert!(report.evidence_gap && report.pending_dispatches.is_none());
        Ok(())
    }
}
