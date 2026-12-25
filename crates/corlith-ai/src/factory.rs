//! The single place where `ai` settings become a [`ModelProvider`].

use std::sync::Arc;

use corlith_core::settings::{AiProvider, AiSettings, ModelSource};
use corlith_core::{Error, Result};

use crate::anthropic::AnthropicProvider;
use crate::openai::OpenAiCompatibleProvider;
use crate::provider::ModelProvider;

/// Whether the settings configure a provider, i.e. whether the assistant can be offered:
/// an API key for `anthropic`, a base URL for `openai_compatible` (whose key is optional).
pub fn is_configured(settings: &AiSettings) -> bool {
    match settings.provider {
        AiProvider::Anthropic => settings.api_key().is_some(),
        AiProvider::OpenaiCompatible => settings.base_url().is_some(),
    }
}

/// The provider the settings select. Fails with [`Error::Config`] naming the missing or
/// invalid setting; check [`is_configured`] first to treat "not configured" as "disabled".
pub fn provider_from_settings(settings: &AiSettings) -> Result<Arc<dyn ModelProvider>> {
    provider_at("ai", settings)
}

/// The provider of `source`, of `[ai]` itself or a named one.
pub(crate) fn provider_of(source: &ModelSource) -> Result<Arc<dyn ModelProvider>> {
    provider_at(&source.section(), source.connection())
}

fn provider_at(section: &str, settings: &AiSettings) -> Result<Arc<dyn ModelProvider>> {
    if !is_configured(settings) {
        return Err(Error::config(match settings.provider {
            AiProvider::Anthropic => format!(
                "the AI assistant is not configured: set {section}.api_key (provider \"anthropic\")"
            ),
            AiProvider::OpenaiCompatible => format!(
                "the AI assistant is not configured: set {section}.base_url and {section}.model \
                 (provider \"openai_compatible\")"
            ),
        }));
    }
    Ok(match settings.provider {
        AiProvider::Anthropic => Arc::new(AnthropicProvider::at(section, settings)?),
        AiProvider::OpenaiCompatible => Arc::new(OpenAiCompatibleProvider::at(section, settings)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_the_configured_provider() {
        let anthropic = AiSettings {
            api_key: Some("k".into()),
            ..AiSettings::default()
        };
        assert!(is_configured(&anthropic));
        assert!(provider_from_settings(&anthropic).is_ok());

        let local = AiSettings {
            provider: AiProvider::OpenaiCompatible,
            base_url: Some("http://127.0.0.1:8000/v1".into()),
            model: Some("m".into()),
            ..AiSettings::default()
        };
        assert!(is_configured(&local));
        assert!(provider_from_settings(&local).is_ok());

        let no_model = AiSettings {
            model: None,
            ..local.clone()
        };
        let error = provider_from_settings(&no_model)
            .err()
            .ok_or("needs a model")
            .unwrap_or_else(|problem| panic!("{problem}"));
        assert!(error.to_string().contains("ai.model"), "{error}");

        for (settings, needle) in [
            (AiSettings::default(), "ai.api_key"),
            (
                AiSettings {
                    provider: AiProvider::OpenaiCompatible,
                    api_key: Some("k".into()),
                    ..AiSettings::default()
                },
                "ai.base_url",
            ),
        ] {
            assert!(!is_configured(&settings));
            let error = provider_from_settings(&settings)
                .err()
                .ok_or("unconfigured")
                .unwrap_or_else(|problem| panic!("{problem}"));
            assert!(matches!(error, Error::Config(_)));
            assert!(error.to_string().contains(needle), "{error}");
        }
    }
}
