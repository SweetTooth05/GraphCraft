//! Provider trait, dispatch and the public `chat`/`test` entry points.

use crate::anthropic::AnthropicProvider;
use crate::gemini::GeminiProvider;
use crate::openai::OpenAiProvider;
use crate::{
    AgentError, ChatMessage, ChatRequest, ChatResponse, Delta, ProviderConfig, ProviderKind,
};

/// Internal abstraction that lets tests script model responses without a
/// network. The public [`chat`] entry point dispatches to an implementation
/// based on [`ProviderConfig::kind`].
pub(crate) trait Provider {
    /// Send one chat request, emitting incremental deltas.
    fn chat(
        &mut self,
        cfg: &ProviderConfig,
        key: Option<&str>,
        req: ChatRequest,
        on: &mut dyn FnMut(Delta),
    ) -> Result<ChatResponse, AgentError>;

    /// Make a minimal request to verify the provider and model.
    ///
    /// The default implementation sends a single-token chat request, which
    /// works for every wire format here and avoids a second code path.
    fn test(&mut self, cfg: &ProviderConfig, key: Option<&str>) -> Result<String, AgentError> {
        let request = ChatRequest {
            system: String::new(),
            messages: vec![ChatMessage::user("ping")],
            tools: Vec::new(),
            temperature: 0.0,
            max_tokens: 1,
        };
        self.chat(cfg, key, request, &mut |_| {})?;
        Ok(cfg.model.clone())
    }
}

/// Choose the wire implementation for a provider kind.
pub(crate) fn provider_for(kind: ProviderKind) -> Box<dyn Provider> {
    match kind {
        ProviderKind::OpenAi | ProviderKind::OpenAiCompatible => Box::new(OpenAiProvider),
        ProviderKind::Anthropic => Box::new(AnthropicProvider),
        ProviderKind::Gemini => Box::new(GeminiProvider),
    }
}

pub(crate) fn effective_key(cfg: &ProviderConfig, key: Option<&str>) -> Option<String> {
    key.filter(|value| crate::nonempty(value))
        .map(str::to_string)
        .or_else(|| {
            cfg.api_key
                .as_deref()
                .filter(|value| crate::nonempty(value))
                .map(str::to_string)
        })
        .or_else(|| {
            cfg.api_key_env
                .as_deref()
                .filter(|name| !name.trim().is_empty())
                .and_then(|name| std::env::var(name).ok())
                .filter(|value| crate::nonempty(value))
        })
}

/// Send one chat request to the configured provider.
///
/// The key is optional for local servers; when `key` is `None` the stored
/// provider key is used, then the configured environment variable. Deltas are
/// emitted as they arrive and the final response (text, reassembled tool calls,
/// usage and finish reason) is returned.
pub fn chat(
    cfg: &ProviderConfig,
    key: Option<&str>,
    req: ChatRequest,
    on: &mut dyn FnMut(Delta),
) -> Result<ChatResponse, AgentError> {
    let key = effective_key(cfg, key);
    provider_for(cfg.kind)
        .chat(cfg, key.as_deref(), req, on)
        .map_err(|error| error.scrub(key.as_deref()))
}

/// Verify a provider with a one-token request and return the configured model.
pub fn test(cfg: &ProviderConfig, key: Option<&str>) -> Result<String, AgentError> {
    let key = effective_key(cfg, key);
    provider_for(cfg.kind)
        .test(cfg, key.as_deref())
        .map_err(|error| error.scrub(key.as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Preset;

    struct Fake;

    impl Provider for Fake {
        fn chat(
            &mut self,
            _cfg: &ProviderConfig,
            _key: Option<&str>,
            _req: ChatRequest,
            on: &mut dyn FnMut(Delta),
        ) -> Result<ChatResponse, AgentError> {
            on(Delta::Text("ok".into()));
            Ok(ChatResponse {
                text: "ok".into(),
                finish: "stop".into(),
                ..ChatResponse::default()
            })
        }
    }

    #[test]
    fn test_uses_one_token_request_and_returns_model() {
        let cfg = ProviderConfig::from_preset(&Preset {
            id: "fake",
            label: "Fake",
            kind: ProviderKind::OpenAi,
            base_url: "http://localhost:1/v1",
            default_model: "fake-model",
            env_var: "GRAPHCRAFT_AGENT_TEST_FAKE_KEY",
            needs_key: false,
            notes: "",
        });
        let model = Fake.test(&cfg, None).unwrap();
        assert_eq!(model, "fake-model");
    }
}
