//! OpenCode Go Chat uses a caller-supplied client and conversation identity.
use crate::protocol::ResolvedModel;
use orchest_protocol::{ChatModel, ErrorCode, ProtocolError};
use orchest_provider_core::registry::ProviderConfig;

#[allow(clippy::result_large_err)] // justified: ProtocolError carries diagnostic context
pub fn build_chat_adapter(
    config: &ProviderConfig,
    resolved: &ResolvedModel<'_>,
) -> Result<Box<dyn ChatModel>, ProtocolError> {
    if resolved.protocol != crate::protocol::Protocol::Chat {
        return Err(ProtocolError::new(
            ErrorCode::InvalidRequest,
            "Use routing::Deployment with Go discovery for this API",
        ));
    }
    let mut headers = Vec::new();
    for name in ["user-agent", "x-opencode-session"] {
        let value = config.options[name]
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty() && reqwest::header::HeaderValue::from_str(v).is_ok())
            .ok_or_else(|| {
                ProtocolError::new(
                    ErrorCode::InvalidRequest,
                    "use create_opencode_go_adapter with a valid client and session",
                )
            })?;
        headers.push((name, value.to_owned()));
    }
    let key = config
        .api_key
        .clone()
        .ok_or_else(|| ProtocolError::new(ErrorCode::MissingApiKey, "missing Go key"))?;
    let base = config
        .api_url
        .as_deref()
        .unwrap_or(resolved.provider.default_base_url)
        .trim_end_matches('/');
    let base = base.strip_suffix("/v1").unwrap_or(base);
    let url = reqwest::Url::parse(&format!("{base}/v1/chat/completions"))
        .ok()
        .filter(|u| {
            matches!(u.scheme(), "http" | "https")
                && u.has_host()
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none()
        })
        .ok_or_else(|| ProtocolError::new(ErrorCode::InvalidRequest, "invalid Go endpoint"))?;
    headers.push(("authorization", format!("Bearer {key}")));
    let target =
        crate::routing::Target::new(url.to_string(), &headers).map_err(ProtocolError::from)?;
    Ok(Box::new(crate::chat::ChatAdapter::configured(
        config,
        resolved,
        target,
        url.as_str(),
    )?))
}
