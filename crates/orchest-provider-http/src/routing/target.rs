//! Authorization is attached to exactly one trusted endpoint. No redirects.
use super::{Api, Deployment};
use crate::ModelError;
use reqwest::{
    header::{HeaderMap, HeaderValue},
    Client, RequestBuilder, Url,
};

pub(super) fn trusted_root(s: &str) -> Result<Url, ModelError> {
    Url::parse(s.trim())
        .ok()
        .filter(|u| {
            matches!(u.scheme(), "http" | "https")
                && u.has_host()
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none()
        })
        .ok_or_else(|| ModelError::internal("Invalid deployment root", "invalid_api_url"))
}

pub(crate) struct Target {
    client: Option<Client>,
    headers: Vec<(&'static str, String)>,
    url: String,
}
impl Target {
    pub(crate) fn new(url: String, headers: &[(&'static str, String)]) -> Result<Self, ModelError> {
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            let mut v = HeaderValue::from_str(value)
                .ok()
                .filter(|_| !value.trim().is_empty())
                .ok_or_else(|| {
                    ModelError::internal("Invalid provider headers", "invalid_header")
                })?;
            v.set_sensitive(true);
            map.insert(*name, v);
        }
        let client = Client::builder()
            .default_headers(map)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(std::time::Duration::from_secs(300))
            .build()
            .map_err(|_| ModelError::internal("Cannot create deployment client", "client_error"))?;
        Ok(Self {
            client: Some(client),
            url,
            headers: vec![],
        })
    }
    pub(crate) fn shared(url: String, headers: Vec<(&'static str, String)>) -> Self {
        Self {
            client: None,
            url,
            headers,
        }
    }
    pub(crate) fn isolated(&self) -> bool {
        self.client.is_some()
    }
    pub(crate) fn post(&self) -> RequestBuilder {
        let mut req = self
            .client
            .as_ref()
            .unwrap_or_else(|| crate::http::shared_client())
            .post(&self.url);
        for (name, value) in &self.headers {
            let Ok(mut header) = HeaderValue::from_str(value) else {
                return req.header(*name, value);
            };
            header.set_sensitive(true);
            req = req.header(*name, header);
        }
        req
    }
}

impl Deployment {
    pub(super) fn target(
        &self,
        api: Api,
        session: Option<(&str, &str)>,
    ) -> Result<Target, ModelError> {
        let mut headers = vec![];
        if self.entry.name == "opencode-go" {
            let (ua, id) = session.ok_or_else(|| {
                ModelError::internal("Go requires a client and session", "missing_session")
            })?;
            headers.push(("user-agent", ua.to_string()));
            headers.push(("x-opencode-session", id.to_string()));
        } else if session.is_some() {
            return Err(ModelError::internal(
                "Session belongs to Go",
                "invalid_session",
            ));
        }
        self.add_auth(api, &mut headers);
        let path = self
            .entry
            .path_overrides
            .iter()
            .find(|(p, _)| *p == api.protocol())
            .map(|(_, path)| *path)
            .unwrap_or(match api {
                Api::Chat => "/v1/chat/completions",
                Api::Responses => "/v1/responses",
                Api::Messages => "/v1/messages",
            });
        Target::new(format!("{}{path}", self.base), &headers)
    }

    pub(super) fn add_auth(&self, api: Api, headers: &mut Vec<(&'static str, String)>) {
        if api == Api::Messages {
            headers.push((
                "anthropic-version",
                crate::defaults::anthropic::API_VERSION.into(),
            ));
            headers.push(("x-api-key", self.key.clone()));
        } else {
            headers.push(("authorization", format!("Bearer {}", self.key)));
        }
    }
}
