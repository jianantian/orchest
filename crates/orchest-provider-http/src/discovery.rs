//! Caller-initiated model listings, independent of the catalog and chat routing.

use std::collections::HashSet;
use std::time::Duration;

use orchest_protocol::{ErrorCode, ProtocolError};
use reqwest::header::{HeaderMap, HeaderValue};
use reqwest::{Client, Url};
use serde::Deserialize;
use serde_json::Value;

use crate::{defaults, protocol};

/// Facts reported by the provider for one model, without local defaults.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[non_exhaustive]
pub struct DiscoveredModel {
    pub id: String,
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub model_type: Option<String>,
    pub modalities: Option<Value>,
    pub limit: Option<Value>,
    pub owned_by: Option<String>,
    pub display_name: Option<String>,
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub input_modalities: Option<Vec<String>>,
    pub output_modalities: Option<Vec<String>>,
    pub effort: Option<Value>,
    /// Upstream protocol map. Addresses here are informational only.
    pub api: Option<Value>,
    pub recommended_api: Option<String>,
    pub api_capabilities: Option<Value>,
    pub max_input_tokens: Option<u64>,
    pub max_tokens: Option<u64>,
    /// Provider-specific fields preserved as reported, including unknown keys.
    pub capabilities: Option<Value>,
}

/// One page in provider order. The endpoint excludes pagination parameters.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ModelPage {
    pub provider: String,
    pub endpoint: String,
    pub models: Vec<DiscoveredModel>,
    pub(crate) scope: Option<u64>,
}

enum Position {
    Unstarted,
    First,
    After(String),
    Done,
}

/// One enumeration with its own credentials, connection pool and cursor history.
pub struct ModelDiscovery {
    provider: &'static str,
    client: Client,
    endpoint: Url,
    timeout: Duration,
    position: Position,
    seen: HashSet<String>,
    pub(crate) scope: Option<u64>,
}

impl std::fmt::Debug for ModelDiscovery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelDiscovery")
            .field("provider", &self.provider)
            .finish_non_exhaustive()
    }
}

impl ModelDiscovery {
    /// Prepare an OpenAI, OpenCode Go, DeepSeek or Anthropic listing without sending a request.
    pub fn new(provider: &str, api_key: &str) -> Result<Self, ProtocolError> {
        let error = |code, message: &str| ProtocolError::new(code, message).with_provider(provider);
        let entry = protocol::provider_entry(provider)
            .filter(|entry| {
                matches!(
                    entry.name,
                    "openai" | "anthropic" | "deepseek" | "opencode-go"
                )
            })
            .ok_or_else(|| {
                error(
                    ErrorCode::UnsupportedOperation,
                    "model discovery unavailable",
                )
            })?;
        let api_key = api_key.trim();
        if api_key.is_empty() {
            return Err(error(
                ErrorCode::MissingApiKey,
                "model discovery requires an API key",
            ));
        }

        let mut headers = HeaderMap::new();
        let (name, value) = if entry.name == "anthropic" {
            headers.insert(
                "anthropic-version",
                HeaderValue::from_static(defaults::anthropic::API_VERSION),
            );
            ("x-api-key", HeaderValue::from_str(api_key))
        } else {
            (
                "authorization",
                HeaderValue::from_str(&format!("Bearer {api_key}")),
            )
        };
        let mut value = value.map_err(|_| error(ErrorCode::InvalidApiKey, "invalid API key"))?;
        value.set_sensitive(true);
        headers.insert(name, value);

        let client = Client::builder()
            .default_headers(headers)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(|_| error(ErrorCode::Internal, "cannot create discovery client"))?;
        let path = if entry.name == "deepseek" {
            "/models"
        } else {
            "/v1/models"
        };
        let endpoint = Url::parse(&format!("{}{path}", entry.default_base_url))
            .map_err(|_| error(ErrorCode::Internal, "invalid default discovery endpoint"))?;
        Ok(Self {
            provider: entry.name,
            client,
            endpoint,
            timeout: Duration::from_secs(30),
            position: Position::Unstarted,
            seen: HashSet::new(),
            scope: None,
        })
    }

    /// Set a trusted full list URL before the first request. The API key is sent
    /// to this address. User info, query strings and fragments are rejected.
    pub fn with_endpoint(mut self, url: &str) -> Result<Self, ProtocolError> {
        if !matches!(self.position, Position::Unstarted) {
            return Err(
                ProtocolError::new(ErrorCode::InvalidRequest, "discovery already started")
                    .with_provider(self.provider),
            );
        }
        self.scope = None;
        self.endpoint = Url::parse(url)
            .ok()
            .filter(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.has_host()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none()
            })
            .ok_or_else(|| {
                ProtocolError::new(ErrorCode::InvalidRequest, "invalid discovery endpoint")
                    .with_provider(self.provider)
            })?;
        Ok(self)
    }

    /// Set the timeout for each request, including the response body. Defaults to 30 seconds.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Fetch at most one page. Errors leave the same page available for retry.
    /// Only exhaustion returns `None`, even when a page has no models.
    pub async fn next_page(&mut self) -> Result<Option<ModelPage>, ProtocolError> {
        let mut url = self.endpoint.clone();
        match &self.position {
            Position::Done => return Ok(None),
            Position::Unstarted => self.position = Position::First,
            Position::First => {}
            Position::After(cursor) => {
                url.query_pairs_mut().append_pair("after_id", cursor);
            }
        }

        let transport_error = |err: reqwest::Error| {
            let code = if err.is_timeout() {
                ErrorCode::Timeout
            } else {
                ErrorCode::ProviderHttpError
            };
            ProtocolError::new(code, "model discovery request failed").with_provider(self.provider)
        };
        let response = self
            .client
            .get(url)
            .timeout(self.timeout)
            .send()
            .await
            .map_err(transport_error)?;
        let status = response.status();
        if !status.is_success() {
            let code = match status.as_u16() {
                401 | 403 => ErrorCode::InvalidApiKey,
                _ => ErrorCode::ProviderHttpError,
            };
            return Err(ProtocolError::new(
                code,
                format!("model discovery returned HTTP {}", status.as_u16()),
            )
            .with_provider(self.provider)
            .with_status(status.as_u16()));
        }

        let body = response.bytes().await.map_err(transport_error)?;
        let invalid = |message: &str| {
            ProtocolError::new(ErrorCode::InvalidResponse, message)
                .with_provider(self.provider)
                .with_status(status.as_u16())
        };
        let malformed = |_| invalid("invalid model list");
        let mut page: serde_json::Map<String, Value> =
            serde_json::from_slice(&body).map_err(malformed)?;
        let Some(Value::Array(rows)) = page.remove("data") else {
            return Err(invalid("missing model list data"));
        };
        let mut models = Vec::with_capacity(rows.len());
        for row in rows {
            if !row.is_object() {
                return Err(invalid("expected a model object"));
            }
            let model: DiscoveredModel = serde_json::from_value(row).map_err(malformed)?;
            if model.id.trim().is_empty() {
                return Err(invalid("blank model ID"));
            }
            models.push(model);
        }
        let next = if self.provider == "anthropic" {
            match page.get("has_more").and_then(Value::as_bool) {
                Some(true) => {
                    let cursor = page
                        .get("last_id")
                        .and_then(Value::as_str)
                        .filter(|id| !id.trim().is_empty())
                        .ok_or_else(|| invalid("missing model list cursor"))?;
                    Position::After(cursor.to_owned())
                }
                Some(false) => Position::Done,
                None => return Err(invalid("missing model list has_more")),
            }
        } else {
            Position::Done
        };
        if let Position::After(cursor) = &next {
            if !self.seen.insert(cursor.clone()) {
                return Err(invalid("repeated model list cursor"));
            }
        }
        self.position = next;
        Ok(Some(ModelPage {
            provider: self.provider.to_owned(),
            endpoint: self.endpoint.to_string(),
            models,
            scope: self.scope,
        }))
    }
}
