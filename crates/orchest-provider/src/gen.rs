//! Explicit generation by provider, output modality and opaque model ID.
//!
//! Keep the returned adapter with its handle for poll and fetch. Synchronous
//! results live only on that instance. To resume a remote video task, save
//! the handle and a reference to the original deployment, then rebuild with
//! that deployment's config and credentials.

#[cfg(feature = "gen")]
mod generate;
#[cfg(feature = "gen")]
pub use generate::generate;

use crate::ProviderConfig;
use orchest_protocol::{ErrorCode, GenTask, Modality, ProtocolError};
use orchest_provider_core::gen::GenService;

fn services(output: Modality) -> &'static [GenService] {
    match output {
        #[cfg(feature = "http")]
        Modality::Audio => {
            static MUSIC: std::sync::LazyLock<Vec<GenService>> =
                std::sync::LazyLock::new(orchest_provider_http::gen_services);
            &MUSIC
        }
        #[cfg(feature = "visual")]
        Modality::Image | Modality::Video => {
            static VISUAL: std::sync::LazyLock<Vec<GenService>> =
                std::sync::LazyLock::new(orchest_provider_visual::gen_services);
            &VISUAL
        }
        _ => &[],
    }
}

/// Build an image, video or music (`Modality::Audio`) adapter without discovery.
/// The optional service name must match exactly (`image`, `video` or `music`).
#[allow(clippy::result_large_err)] // justified: provider factories return the shared ProtocolError with diagnostics
pub fn build(
    cfg: &ProviderConfig,
    output: Modality,
    service: Option<&str>,
) -> Result<Box<dyn GenTask>, ProtocolError> {
    resolve(services(output), cfg, output, service)
}

#[allow(clippy::result_large_err)] // justified: provider factories return the shared ProtocolError with diagnostics
fn resolve(
    services: &[GenService],
    cfg: &ProviderConfig,
    output: Modality,
    service: Option<&str>,
) -> Result<Box<dyn GenTask>, ProtocolError> {
    for (field, value) in [
        ("provider", Some(cfg.provider.as_str())),
        ("model", Some(cfg.model.as_str())),
        ("service", service),
        ("api_url", cfg.api_url.as_deref()),
    ] {
        if value.is_some_and(|s| s.trim().is_empty()) {
            return Err(ProtocolError::new(
                ErrorCode::InvalidRequest,
                format!("generation requires a non-empty {field}"),
            ));
        }
    }
    let mut candidates = services.iter().filter(|s| {
        let desc = &s.entry.descriptor;
        desc.provider == cfg.provider
            && desc.output_modalities.contains(&output)
            && service.is_none_or(|name| name == s.name)
    });
    let first = candidates.next().ok_or_else(|| {
        ProtocolError::new(
            ErrorCode::NoMatchingProvider,
            format!(
                "No {output:?} generation service for {} ({service:?})",
                cfg.provider
            ),
        )
        .with_provider(&cfg.provider)
    })?;
    if let Some(second) = candidates.next() {
        let mut names = vec![first.name, second.name];
        names.extend(candidates.map(|s| s.name));
        let operation = match output {
            Modality::Audio => "music",
            Modality::Image => "image",
            Modality::Video => "video",
            _ => "generation",
        };
        return Err(crate::registry::ambiguous_service(cfg, operation, names));
    }
    if cfg.api_key.as_deref().is_some_and(|s| s.trim().is_empty()) {
        return Err(ProtocolError::new(
            ErrorCode::MissingApiKey,
            "empty api_key",
        ));
    }
    first.entry.instantiate(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Entry;
    use orchest_protocol::{Capability, CapabilityDescriptor};

    #[test]
    #[allow(clippy::result_large_err)] // justified: provider factories return the shared ProtocolError with diagnostics
    fn same_output_requires_a_service_even_with_a_registry_default() {
        let services = ["studio", "basic"].map(|name| GenService {
            name,
            entry: Entry::new(
                CapabilityDescriptor::new("fake", "known", Capability::GenTask)
                    .with_output_modalities([Modality::Image])
                    .default_for_provider(name == "studio"),
                move |_| Err(ProtocolError::new(ErrorCode::MissingApiKey, name)),
            ),
        });
        let cfg = ProviderConfig::new("fake", "private/model");
        let error = |service| {
            resolve(&services, &cfg, Modality::Image, service)
                .err()
                .unwrap()
        };
        assert_eq!(error(None).code, ErrorCode::NoMatchingProvider);
        assert_eq!(
            error(None).diagnostic_metadata,
            serde_json::json!({
                "reason": "ambiguous_service", "operation": "image", "services": ["basic", "studio"]
            })
        );
        assert_eq!(error(Some("basic")).message, "basic");
        assert_eq!(error(Some("other")).code, ErrorCode::NoMatchingProvider);
    }
}
