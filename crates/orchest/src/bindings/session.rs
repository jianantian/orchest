//! Explicit local Session v2 preparation shared by both SDKs.

use std::path::PathBuf;
use std::sync::Arc;

use crate::model::Message;
use crate::run::actor::{ensure_fresh_session, SessionBinding};
use crate::run::{AgentConfig, AgentRun, RunInput};
use crate::session::{sqlite::SqliteSessionWriter, SessionError, SqliteSessionStore};

#[cfg(feature = "session-evidence")]
use crate::session::evidence::{AttemptReader, EvidenceError, EvidenceStore};

use super::run::{BindingAgent, BindingRunError, BindingRunReservation, BindingRunStream};

use crate::session::inspection::{inspect_session_with, ExecutionDescription, Observation};
use serde_json::Value;

use crate::session::approval::{self, system_clock, ApprovalError, Key, Reply};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DurableOptions {
    directory: PathBuf,
    ttl_ms: u64,
    key: Option<Key>,
}

fn parse_key<T: serde::de::DeserializeOwned>(mut v: Value) -> Result<T, ApprovalError> {
    if let Some(n) = v.pointer_mut("/key/revision") {
        if let Some(s) = n.as_str() {
            *n = Value::from(s.parse::<u64>().map_err(|_| ApprovalError::Invalid)?);
        }
    }
    serde_json::from_value(v).map_err(|_| ApprovalError::Invalid)
}

pub struct BindingSessionOptions {
    approval: Option<DurableOptions>,
    context: Option<crate::run::context::ContextConfig>,
    description: Option<ExecutionDescription>,
    condition: Option<Observation>,
    path: PathBuf,
    session_id: String,
    #[cfg(feature = "session-evidence")]
    evidence: Option<EvidenceStore>,
}

impl BindingSessionOptions {
    pub fn new(path: Option<String>, session_id: Option<String>) -> Result<Self, BindingRunError> {
        let (Some(path), Some(session_id)) = (
            path.filter(|value| !value.is_empty() && value != ":memory:"),
            session_id.filter(|value| !value.is_empty()),
        ) else {
            return Err(SessionError::NotConfigured.into());
        };
        Ok(Self {
            approval: None,
            context: None,
            description: None,
            condition: None,
            path: path.into(),
            session_id,
            #[cfg(feature = "session-evidence")]
            evidence: None,
        })
    }

    #[cfg(feature = "session-evidence")]
    pub fn with_evidence(mut self, evidence: Option<EvidenceStore>) -> Self {
        self.evidence = evidence;
        self
    }

    #[cfg(feature = "session-evidence")]
    pub async fn authorize_evidence(
        self,
        evidence: EvidenceStore,
    ) -> Result<AttemptReader, BindingRunError> {
        let store = SqliteSessionStore::open_reader(self.path)
            .await
            .map_err(|_| EvidenceError::Storage)?;
        Ok(evidence
            .bind(Arc::new(store), self.session_id)
            .authorize_attempts()
            .await?)
    }

    pub fn with_context(mut self, options: Option<Value>) -> Result<Self, BindingRunError> {
        self.context = options
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| BindingRunError::InvalidContext)?;
        Ok(self)
    }

    pub fn with_approval(mut self, options: Option<Value>) -> Result<Self, BindingRunError> {
        self.approval = options
            .map(parse_key)
            .transpose()
            .map_err(SessionError::Approval)?;
        Ok(self)
    }

    pub async fn approval_session(self, reply: Option<Value>) -> Value {
        let result: Result<Value, ApprovalError> = async {
            let id = self.session_id;
            if let Some(value) = reply {
                let reply: Reply = parse_key(value)?;
                if reply.key.address.session_id != id {
                    return Err(ApprovalError::Stale);
                }
                let (store, _lease) =
                    SqliteSessionStore::open_existing_writer(self.path, id).await?;
                let decision = approval::under_lease(&store, &reply, system_clock).await?;
                Ok(serde_json::json!({"decision":decision}))
            } else {
                let reader = SqliteSessionStore::open_reader(self.path)
                    .await
                    .map_err(|_| ApprovalError::Storage)?;
                let report = approval::inspect(&reader, &id, system_clock).await?;
                Ok(serde_json::json!({"report":report}))
            }
        }
        .await;
        result.unwrap_or_else(|error| serde_json::json!({"error":error}))
    }

    pub fn with_inspection(
        mut self,
        description: Option<Value>,
        condition: Option<Value>,
    ) -> Result<Self, BindingRunError> {
        self.description = description
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| BindingRunError::InvalidInspection)?;
        self.condition = condition
            .map(|mut c| {
                if let Some(n) = c.get("seq").and_then(Value::as_str) {
                    c["seq"] = Value::from(
                        n.parse::<u64>()
                            .map_err(|_| BindingRunError::InvalidInspection)?,
                    );
                }
                serde_json::from_value(c).map_err(|_| BindingRunError::InvalidInspection)
            })
            .transpose()?;
        Ok(self)
    }

    pub async fn inspect(self) -> Result<Value, BindingRunError> {
        let reader = SqliteSessionStore::open_reader(self.path).await?;
        let report =
            inspect_session_with(&reader, &self.session_id, self.description.as_ref()).await?;
        serde_json::to_value(report).map_err(|_| BindingRunError::InvalidInspection)
    }

    async fn bind(
        self,
        config: AgentConfig,
    ) -> Result<(AgentConfig, Arc<SqliteSessionWriter>), SessionError> {
        let (store, writer) = if self.condition.is_some() {
            SqliteSessionStore::open_existing_writer(self.path, self.session_id.clone()).await?
        } else {
            SqliteSessionStore::open_for_sdk(self.path, self.session_id.clone()).await?
        };
        let store: Arc<dyn crate::session::SessionStore> = Arc::new(store);
        let config = config.with_session_store(Arc::clone(&store), &self.session_id);
        #[cfg(feature = "session-evidence")]
        let config = match self.evidence {
            Some(evidence) => config.with_session_evidence(evidence.bind(store, self.session_id)),
            None => config,
        };
        let writer = Arc::new(writer);
        let mut config = config;
        config.durable_approval = self
            .approval
            .map(|o| approval::Options::new(o.directory, o.ttl_ms));
        config.resume_condition = self.condition;
        config.execution_description = self.description.unwrap_or_default();
        if let Some(context) = self.context {
            if context.allow_summary {
                config
                    .runtime
                    .compaction
                    .get_or_insert_with(Default::default);
            }
            config.context = Some(context);
        }
        config.session_writer = Arc::new(std::sync::OnceLock::from(
            writer.clone() as Arc<dyn Send + Sync>
        ));
        Ok((config, writer))
    }
}

impl BindingRunReservation {
    pub async fn start(
        self,
        agent: BindingAgent,
        input: RunInput,
        messages: Vec<Message>,
        session: Option<BindingSessionOptions>,
    ) -> Result<BindingRunStream, BindingRunError> {
        let BindingAgent {
            config,
            model,
            registry,
        } = agent;
        let (config, writer) = if let Some(session) = session {
            if session.condition.is_some()
                || session.approval.as_ref().is_some_and(|o| o.key.is_some())
            {
                return Err(BindingRunError::InvalidInspection);
            }
            let (config, writer) = session.bind(config).await?;
            let binding =
                SessionBinding::from_config(&config).ok_or(SessionError::NotConfigured)?;
            ensure_fresh_session(&binding).await?;
            (config, Some(writer))
        } else {
            (config, None)
        };
        let (handle, events) =
            AgentRun::start_with_messages(config, messages, input, model, registry);
        Ok(BindingRunStream::new(
            self.attach_with_writer(handle, writer),
            events,
        ))
    }

    pub async fn resume(
        self,
        agent: BindingAgent,
        session: BindingSessionOptions,
        input: Option<RunInput>,
    ) -> Result<BindingRunStream, BindingRunError> {
        let BindingAgent {
            config,
            model,
            registry,
        } = agent;
        let key = session.approval.as_ref().and_then(|o| o.key.clone());
        if key.is_some() && (session.condition.is_none() || input.is_some()) {
            return Err(BindingRunError::InvalidInspection);
        }
        let (config, writer) = session.bind(config).await?;
        let (handle, events) = if let Some(key) = key {
            let condition = config
                .resume_condition
                .clone()
                .ok_or(BindingRunError::InvalidInspection)?;
            AgentRun::continue_approval(config, key, condition, model, registry).await?
        } else {
            match input {
                Some(input) => AgentRun::resume_with_input(config, input, model, registry).await?,
                None => AgentRun::resume(config, model, registry).await?,
            }
        };
        Ok(BindingRunStream::new(
            self.attach_with_writer(handle, writer),
            events,
        ))
    }
}

use crate::session::input::{Address, Command, InputError, Receipt};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct InputRequest {
    address: Option<Address>,
    command: Command,
}

impl BindingSessionOptions {
    pub async fn reliable_input(self, value: Value) -> Value {
        input_wire(None, Some(self), value).await
    }
}
pub(super) async fn input_wire(
    handle: Option<&crate::run::RunHandle>,
    options: Option<BindingSessionOptions>,
    mut value: Value,
) -> Value {
    let result: Result<Receipt, InputError> = async {
        if let Some(work) = value.pointer_mut("/command/submit/mode/correction/work") {
            if let Some(s) = work.as_str() {
                *work = Value::from(s.parse::<u64>().map_err(|_| InputError::Invalid)?);
            }
        }
        let InputRequest { address, command } =
            serde_json::from_value(value).map_err(|_| InputError::Invalid)?;
        if let Some(h) = handle {
            return h.reliable_input(address.as_ref(), command).await;
        }
        let options = options.ok_or(InputError::Unsupported)?;
        let id = options.session_id;
        if matches!(command, Command::Inspect | Command::Query(_)) {
            let reader = SqliteSessionStore::open_reader(options.path)
                .await
                .map_err(|_| InputError::Storage)?;
            crate::session::input::request(&reader, &id, address.as_ref(), command).await
        } else {
            let (store, _lease) =
                SqliteSessionStore::open_existing_writer(options.path, id.clone()).await?;
            crate::session::input::persistence::execute(
                &store,
                &id,
                address.as_ref(),
                &command,
                false,
            )
            .await
        }
    }
    .await;
    match result {
        Ok(r) => serde_json::json!({"receipt":r}),
        Err(e) => serde_json::json!({"error":e}),
    }
}

impl BindingSessionOptions {
    /// Explicit body read. Never widen a metadata inspection or input receipt.
    pub async fn read_results(self, mut value: Value) -> Value {
        use crate::session::results::{read_results, ResultQuery, ResultReadError as E};
        let result = async {
            for field in ["after", "through"] {
                if let Some(v) = value.get_mut(field) {
                    if let Some(s) = v.as_str() {
                        *v = Value::from(s.parse::<u64>().map_err(|_| E::Invalid)?);
                    }
                }
            }
            let query: ResultQuery = serde_json::from_value(value).map_err(|_| E::Invalid)?;
            if query.address.session_id != self.session_id {
                return Err(E::Stale);
            }
            let reader = SqliteSessionStore::open_reader(self.path).await?;
            read_results(&reader, &query).await
        }
        .await;
        match result {
            Ok(page) => {
                let mut value = serde_json::json!(page);
                value["kind"] = "page".into();
                value
            }
            Err(error) => serde_json::json!({"kind":"error","error":error}),
        }
    }
}
