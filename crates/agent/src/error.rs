//! Error type shared by the agent, providers and configuration.

use std::fmt;

/// Everything that can go wrong in `graphcraft-agent`.
///
/// Provider error bodies are kept in [`AgentError::Http`] so a UI can show the
/// server's own diagnostic (for example an invalid model name). Keys are
/// stripped before an error is constructed.
#[derive(Debug)]
pub enum AgentError {
    /// Invalid configuration or a malformed `agent.json`/`secrets.json`.
    Config(String),
    /// Filesystem failure while loading or saving configuration.
    Io(String),
    /// JSON decoding/encoding failure.
    Json(String),
    /// No key was available for a provider that needs one.
    MissingKey { provider: String },
    /// HTTP failure. `status` is `0` for transport-level failures.
    Http { status: u16, message: String },
    /// The provider returned an error object in a streaming payload or another
    /// protocol-level failure.
    Provider(String),
}

impl AgentError {
    /// Build an error from a non-success HTTP response, extracting the
    /// provider's own message and removing the key if a server echoed it.
    pub(crate) fn http(status: u16, body: &str, key: Option<&str>) -> Self {
        let body = redact(body, key);
        let message = provider_message(&body).unwrap_or_else(|| truncate(&body, 2000));
        let message = if message.trim().is_empty() {
            format!("HTTP {status} with an empty response body")
        } else {
            message.trim().to_string()
        };
        AgentError::Http { status, message }
    }

    /// Error text safe for logs and the UI.
    pub fn message(&self) -> String {
        self.to_string()
    }

    /// Remove an API key from any diagnostic text inside this error.
    pub(crate) fn scrub(self, key: Option<&str>) -> Self {
        match self {
            AgentError::Config(message) => AgentError::Config(redact(&message, key)),
            AgentError::Io(message) => AgentError::Io(redact(&message, key)),
            AgentError::Json(message) => AgentError::Json(redact(&message, key)),
            AgentError::MissingKey { provider } => AgentError::MissingKey { provider },
            AgentError::Http { status, message } => AgentError::Http {
                status,
                message: redact(&message, key),
            },
            AgentError::Provider(message) => AgentError::Provider(redact(&message, key)),
        }
    }
}

/// Replace an API key anywhere it appears in a diagnostic.
pub(crate) fn redact(text: &str, key: Option<&str>) -> String {
    let Some(key) = key.filter(|k| !k.trim().is_empty()) else {
        return text.to_string();
    };
    if key.len() < 4 {
        return text.to_string();
    }
    text.replace(key, "[redacted]")
}

fn provider_message(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let candidates = [
        value.pointer("/error/message"),
        value.pointer("/error"),
        value.pointer("/message"),
        value.pointer("/detail"),
    ];
    for candidate in candidates {
        match candidate {
            Some(serde_json::Value::String(s)) if !s.trim().is_empty() => {
                // Anthropic nests `{error:{type,message}}`; OpenAI is the same.
                // Gemini returns `{error:{code,message,status}}`.
                return Some(s.trim().to_string());
            }
            Some(serde_json::Value::Object(_)) | Some(serde_json::Value::Array(_)) => {
                return Some(truncate(&candidate.unwrap().to_string(), 2000));
            }
            _ => {}
        }
    }
    None
}

/// Character-safe truncation that never splits a UTF-8 sequence.
pub(crate) fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push('…');
    out
}

impl fmt::Display for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AgentError::Config(m) => write!(f, "configuration error: {m}"),
            AgentError::Io(m) => write!(f, "I/O error: {m}"),
            AgentError::Json(m) => write!(f, "JSON error: {m}"),
            AgentError::MissingKey { provider } => {
                write!(f, "no API key for provider '{provider}'")
            }
            AgentError::Http { status: 0, message } => write!(f, "network error: {message}"),
            AgentError::Http { status, message } => write!(f, "provider HTTP {status}: {message}"),
            AgentError::Provider(m) => write!(f, "provider error: {m}"),
        }
    }
}

impl std::error::Error for AgentError {}

impl From<std::io::Error> for AgentError {
    fn from(value: std::io::Error) -> Self {
        AgentError::Io(value.to_string())
    }
}

impl From<serde_json::Error> for AgentError {
    fn from(value: serde_json::Error) -> Self {
        AgentError::Json(value.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_redacts_keys_and_extracts_provider_message() {
        let body = r#"{"error":{"message":"Incorrect API key sk-secret-123","type":"invalid_request_error"}}"#;
        let err = AgentError::http(401, body, Some("sk-secret-123"));
        let text = err.to_string();
        assert!(text.contains("Incorrect API key"), "{text}");
        assert!(!text.contains("sk-secret-123"), "{text}");
        assert!(text.contains("[redacted]"), "{text}");
        assert!(text.contains("401"), "{text}");
    }
}
