pub fn build(
    cfg: &crate::ProviderConfig,
) -> Result<Box<dyn orchest_protocol::RealtimeSession>, orchest_protocol::ProtocolError> {
    use orchest_protocol::{ErrorCode, ProtocolError};
    if cfg.model.trim().is_empty() {
        return Err(ProtocolError::new(
            ErrorCode::InvalidRequest,
            "model must not be empty",
        ));
    }
    match cfg.provider.as_str() {
        #[cfg(feature = "stream")]
        "volcengine" => Ok(Box::new(
            orchest_provider_stream::omni::from_provider_config(cfg)?,
        )),
        _ => Err(ProtocolError::new(
            ErrorCode::NoMatchingProvider,
            "No enabled realtime endpoint for provider",
        )
        .with_provider(&cfg.provider)),
    }
}
