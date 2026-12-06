//! Bring-your-own-provider tool-calling agent runtime for GraphCraft.
//!
//! The crate talks to four wire styles while exposing one small API:
//!
//! * OpenAI-compatible `/chat/completions` (OpenAI, DeepSeek, OpenRouter,
//!   Groq, Mistral, Together, xAI, Ollama and LM Studio),
//! * Anthropic `/v1/messages`,
//! * Google Gemini `:streamGenerateContent?alt=sse`,
//! * any other OpenAI-compatible endpoint through the "custom" preset.
//!
//! Everything is blocking (`ureq` 3) and incremental: server-sent events are
//! parsed as they arrive, tool calls are reassembled across deltas and usage
//! is reported when the provider supplies it. Non-streaming JSON responses
//! are accepted too, because several compatible servers ignore `stream: true`.
//!
//! Configuration lives in `<root>/agent.json`. API keys never do: they are
//! stored in `<root>/secrets.json` as a provider-id to key map, written
//! atomically and with `0600` permissions on Unix. [`AgentConfig::resolve_key`]
//! prefers an explicitly stored key and then falls back to the variable named
//! by [`ProviderConfig::api_key_env`]. Errors and events never contain a key.

mod anthropic;
mod config;
mod error;
mod gemini;
mod http;
mod openai;
mod provider;
mod run;
mod sse;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use config::AgentConfig;
pub use error::AgentError;
pub use provider::{chat, test};
pub use run::{AgentEvent, AgentTurn, ToolExecutor, run};

/// Wire style used for a provider.
///
/// [`ProviderKind::OpenAi`] and [`ProviderKind::OpenAiCompatible`] share the
/// same OpenAI-compatible `/chat/completions` implementation. The distinction
/// is only descriptive: `OpenAi` is used by the built-in hosted/local presets,
/// `OpenAiCompatible` by the "custom" preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProviderKind {
    /// OpenAI and every server that speaks `/chat/completions`.
    #[serde(rename = "openai")]
    OpenAi,
    /// Anthropic `/v1/messages`.
    #[serde(rename = "anthropic")]
    Anthropic,
    /// Google Gemini `streamGenerateContent` / `generateContent`.
    #[serde(rename = "gemini")]
    Gemini,
    /// A user-supplied OpenAI-compatible endpoint.
    #[serde(rename = "openai_compatible")]
    OpenAiCompatible,
}

impl ProviderKind {
    /// Stable identifier used in JSON and the studio UI.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::OpenAiCompatible => "openai_compatible",
        }
    }
}

impl std::fmt::Display for ProviderKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A built-in provider preset shown in the settings UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Preset {
    /// Stable provider id, also the key in `secrets.json`.
    pub id: &'static str,
    /// Human readable label.
    pub label: &'static str,
    /// Wire style.
    pub kind: ProviderKind,
    /// Base URL without the endpoint suffix.
    pub base_url: &'static str,
    /// Recommended default model.
    pub default_model: &'static str,
    /// Environment variable consulted when no key is stored.
    pub env_var: &'static str,
    /// Whether this provider normally requires an API key.
    pub needs_key: bool,
    /// Short setup note.
    pub notes: &'static str,
}

const PRESETS: &[Preset] = &[
    Preset {
        id: "openai",
        label: "OpenAI",
        kind: ProviderKind::OpenAi,
        base_url: "https://api.openai.com/v1",
        default_model: "gpt-4o-mini",
        env_var: "OPENAI_API_KEY",
        needs_key: true,
        notes: "Official OpenAI API. Use a project key with chat completions access.",
    },
    Preset {
        id: "anthropic",
        label: "Anthropic",
        kind: ProviderKind::Anthropic,
        base_url: "https://api.anthropic.com",
        default_model: "claude-sonnet-4-20250514",
        env_var: "ANTHROPIC_API_KEY",
        needs_key: true,
        notes: "Claude models over the native Messages API, including tool use.",
    },
    Preset {
        id: "google",
        label: "Google Gemini",
        kind: ProviderKind::Gemini,
        base_url: "https://generativelanguage.googleapis.com/v1beta",
        default_model: "gemini-2.0-flash",
        env_var: "GEMINI_API_KEY",
        needs_key: true,
        notes: "Gemini through AI Studio. Enable the Generative Language API for your key.",
    },
    Preset {
        id: "deepseek",
        label: "DeepSeek",
        kind: ProviderKind::OpenAi,
        base_url: "https://api.deepseek.com/v1",
        default_model: "deepseek-chat",
        env_var: "DEEPSEEK_API_KEY",
        needs_key: true,
        notes: "OpenAI-compatible DeepSeek chat models; reasoning models expose reasoning_content.",
    },
    Preset {
        id: "openrouter",
        label: "OpenRouter",
        kind: ProviderKind::OpenAi,
        base_url: "https://openrouter.ai/api/v1",
        default_model: "openai/gpt-4o-mini",
        env_var: "OPENROUTER_API_KEY",
        needs_key: true,
        notes: "One key for many models. Inspect OpenRouter's model list for valid ids.",
    },
    Preset {
        id: "groq",
        label: "Groq",
        kind: ProviderKind::OpenAi,
        base_url: "https://api.groq.com/openai/v1",
        default_model: "llama-3.3-70b-versatile",
        env_var: "GROQ_API_KEY",
        needs_key: true,
        notes: "Low-latency OpenAI-compatible inference. Tool support varies by model.",
    },
    Preset {
        id: "mistral",
        label: "Mistral",
        kind: ProviderKind::OpenAi,
        base_url: "https://api.mistral.ai/v1",
        default_model: "mistral-large-latest",
        env_var: "MISTRAL_API_KEY",
        needs_key: true,
        notes: "Mistral's OpenAI-compatible chat completions endpoint.",
    },
    Preset {
        id: "together",
        label: "Together AI",
        kind: ProviderKind::OpenAi,
        base_url: "https://api.together.xyz/v1",
        default_model: "meta-llama/Llama-3.3-70B-Instruct-Turbo",
        env_var: "TOGETHER_API_KEY",
        needs_key: true,
        notes: "Hosted open models through an OpenAI-compatible API.",
    },
    Preset {
        id: "xai",
        label: "xAI",
        kind: ProviderKind::OpenAi,
        base_url: "https://api.x.ai/v1",
        default_model: "grok-3-mini",
        env_var: "XAI_API_KEY",
        needs_key: true,
        notes: "Grok models over xAI's OpenAI-compatible endpoint.",
    },
    Preset {
        id: "ollama",
        label: "Ollama",
        kind: ProviderKind::OpenAi,
        base_url: "http://localhost:11434/v1",
        default_model: "llama3.2",
        env_var: "OLLAMA_API_KEY",
        needs_key: false,
        notes: "Local server, no key required. The model must already be pulled.",
    },
    Preset {
        id: "lmstudio",
        label: "LM Studio",
        kind: ProviderKind::OpenAi,
        base_url: "http://localhost:1234/v1",
        default_model: "local-model",
        env_var: "LMSTUDIO_API_KEY",
        needs_key: false,
        notes: "Local OpenAI-compatible server. Start LM Studio's server and load a model.",
    },
    Preset {
        id: "custom",
        label: "Custom OpenAI-compatible",
        kind: ProviderKind::OpenAiCompatible,
        base_url: "https://api.openai.com/v1",
        default_model: "gpt-4o-mini",
        env_var: "CUSTOM_API_KEY",
        needs_key: false,
        notes: "Point base_url at any /chat/completions server; the key is optional for local endpoints.",
    },
];

/// All built-in provider presets, in display order.
pub fn presets() -> &'static [Preset] {
    PRESETS
}

/// One configured provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderConfig {
    /// Stable id, normally the preset id. Also the secrets-file key.
    pub id: String,
    /// Display label.
    pub label: String,
    /// Wire style.
    pub kind: ProviderKind,
    /// Base URL without the endpoint suffix (for example `https://api.openai.com/v1`).
    pub base_url: String,
    /// Model name sent to the provider.
    pub model: String,
    /// Environment variable used when no key is stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
    /// Stored key. Only held in memory or in `secrets.json`, never in `agent.json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Extra request headers, for example OpenRouter attribution headers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<(String, String)>,
}

impl ProviderConfig {
    /// Build a configuration from a preset, using its default URL and model.
    pub fn from_preset(preset: &Preset) -> Self {
        Self {
            id: preset.id.to_string(),
            label: preset.label.to_string(),
            kind: preset.kind,
            base_url: preset.base_url.to_string(),
            model: preset.default_model.to_string(),
            api_key_env: Some(preset.env_var.to_string()),
            api_key: None,
            headers: Vec::new(),
        }
    }
}

/// A tool exposed to the model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolDef {
    /// Function name the model must call.
    pub name: String,
    /// Description shown to the model.
    pub description: String,
    /// JSON Schema for the arguments object.
    #[serde(default = "empty_object")]
    pub parameters: Value,
}

/// One message in the conversation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    /// `system`, `user`, `assistant` or `tool`.
    pub role: String,
    /// Text content, or the serialized tool result for `tool` messages.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub content: String,
    /// Calls requested by an assistant message.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    /// Which assistant tool call a `tool` message answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Tool name for `tool` messages (required by Gemini's functionResponse).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl ChatMessage {
    /// A system message.
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".into(),
            content: content.into(),
            ..Self::default()
        }
    }

    /// A user message.
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".into(),
            content: content.into(),
            ..Self::default()
        }
    }

    /// An assistant message, optionally carrying tool calls.
    pub fn assistant(content: impl Into<String>, tool_calls: Vec<ToolCall>) -> Self {
        Self {
            role: "assistant".into(),
            content: content.into(),
            tool_calls,
            ..Self::default()
        }
    }
}

/// A tool call requested by the model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    /// Provider call id. Gemini has no ids, so a synthetic one is assigned.
    pub id: String,
    /// Tool/function name.
    pub name: String,
    /// Parsed arguments. Invalid JSON is preserved under `__raw`.
    pub arguments: Value,
}

/// Token accounting for one or more provider calls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Input/prompt tokens.
    pub prompt_tokens: u64,
    /// Output/completion tokens.
    pub completion_tokens: u64,
}

impl Usage {
    /// Add two usage reports.
    pub fn added(self, other: Usage) -> Usage {
        Usage {
            prompt_tokens: self.prompt_tokens.saturating_add(other.prompt_tokens),
            completion_tokens: self
                .completion_tokens
                .saturating_add(other.completion_tokens),
        }
    }
}

/// A provider-agnostic chat request.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChatRequest {
    /// System prompt, sent separately from the conversation.
    pub system: String,
    /// Conversation history for this request.
    pub messages: Vec<ChatMessage>,
    /// Tools the model may call.
    pub tools: Vec<ToolDef>,
    /// Sampling temperature.
    pub temperature: f32,
    /// Maximum output tokens.
    pub max_tokens: u32,
}

/// A completed model response.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChatResponse {
    /// Reassembled assistant text.
    pub text: String,
    /// Reassembled tool calls.
    pub tool_calls: Vec<ToolCall>,
    /// Usage if the provider reported it, otherwise zero.
    pub usage: Usage,
    /// Provider finish reason, for example `stop` or `tool_calls`.
    pub finish: String,
}

/// Incremental output from a provider call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Delta {
    /// Assistant text.
    Text(String),
    /// Reasoning/thinking text.
    Thinking(String),
    /// A fully reassembled tool call.
    ToolCall(ToolCall),
    /// Token usage reported by the provider.
    Usage(Usage),
}

pub(crate) fn empty_object() -> Value {
    json!({ "type": "object", "properties": {} })
}

pub(crate) fn nonempty(value: &str) -> bool {
    !value.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_complete_and_unique() {
        let all = presets();
        assert_eq!(all.len(), 12);
        let mut ids = std::collections::HashSet::new();
        for preset in all {
            assert!(!preset.id.is_empty(), "preset id");
            assert!(ids.insert(preset.id), "duplicate preset id {}", preset.id);
            assert!(!preset.label.is_empty(), "{} label", preset.id);
            assert!(
                preset.base_url.starts_with("http"),
                "{} base_url",
                preset.id
            );
            assert!(!preset.default_model.is_empty(), "{} model", preset.id);
            assert!(!preset.env_var.is_empty(), "{} env_var", preset.id);
            assert!(!preset.notes.is_empty(), "{} notes", preset.id);
        }
        for expected in [
            "openai",
            "anthropic",
            "google",
            "deepseek",
            "openrouter",
            "groq",
            "mistral",
            "together",
            "xai",
            "ollama",
            "lmstudio",
            "custom",
        ] {
            assert!(ids.contains(expected), "missing preset {expected}");
        }
        assert_eq!(
            all.iter().find(|p| p.id == "google").unwrap().kind,
            ProviderKind::Gemini
        );
        assert_eq!(
            all.iter().find(|p| p.id == "anthropic").unwrap().kind,
            ProviderKind::Anthropic
        );
        assert!(
            !all.iter().find(|p| p.id == "ollama").unwrap().needs_key,
            "Ollama needs no key"
        );
    }

    #[test]
    fn provider_config_from_preset_is_keyless() {
        let preset = presets().iter().find(|p| p.id == "openai").unwrap();
        let config = ProviderConfig::from_preset(preset);
        assert_eq!(config.base_url, preset.base_url);
        assert_eq!(config.model, preset.default_model);
        assert_eq!(config.api_key_env.as_deref(), Some(preset.env_var));
        assert!(config.api_key.is_none());
    }
}
