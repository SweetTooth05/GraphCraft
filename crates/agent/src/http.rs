//! Blocking HTTP plumbing shared by all providers.
//!
//! `ureq` 3 is built with `native-tls` in the workspace, so every request uses
//! an agent configured for the native TLS provider. HTTP status codes are not
//! turned into `ureq` errors: the response status is inspected here so the
//! provider's JSON error body can be surfaced and scrubbed of keys.

use crate::error::{AgentError, redact, truncate};
use std::io::{Cursor, Read};
use std::time::Duration;

/// The concrete response type returned by `ureq` 3.
pub(crate) type Response = ureq::http::Response<ureq::Body>;

/// A successful response body, either incremental SSE bytes or decoded JSON.
pub(crate) enum Payload {
    /// Streaming server-sent events.
    Sse(Box<dyn Read>),
    /// A complete non-streaming JSON document.
    Json(serde_json::Value),
}

const GLOBAL_TIMEOUT: Duration = Duration::from_secs(150);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const HEADER_TIMEOUT: Duration = Duration::from_secs(60);
const RETRY_DELAY: Duration = Duration::from_millis(350);
const ERROR_BODY_LIMIT: usize = 64 * 1024;
const JSON_BODY_LIMIT: usize = 8 * 1024 * 1024;

fn build_agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(GLOBAL_TIMEOUT))
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_recv_response(Some(HEADER_TIMEOUT))
        .max_redirects(5)
        .tls_config(tls)
        .user_agent("GraphCraft/0.1 graphcraft-agent")
        .build()
        .into()
}

/// POST a JSON body and return a 2xx response.
///
/// One retry is attempted for `429` and `5xx` responses after a short pause.
/// Non-success responses are converted to [`AgentError::Http`] with the
/// provider's own message; the key is redacted in case a server echoes it.
pub(crate) fn post_json(
    url: &str,
    headers: &[(String, String)],
    body: &serde_json::Value,
    key: Option<&str>,
) -> Result<Response, AgentError> {
    let agent = build_agent();
    let mut attempt = 0usize;
    loop {
        let mut request = agent.post(url).header("content-type", "application/json");
        for (name, value) in headers {
            request = request.header(name, value);
        }
        let response = request.send_json(body).map_err(map_ureq)?;
        let status = response.status().as_u16();
        if (200..300).contains(&status) {
            return Ok(response);
        }
        if attempt == 0 && should_retry(status) {
            attempt += 1;
            std::thread::sleep(RETRY_DELAY);
            continue;
        }
        let mut response = response;
        let text = response
            .body_mut()
            .with_config()
            .limit(ERROR_BODY_LIMIT as u64)
            .read_to_string()
            .unwrap_or_default();
        return Err(AgentError::http(status, &text, key));
    }
}

pub(crate) fn should_retry(status: u16) -> bool {
    status == 429 || (500..=599).contains(&status)
}

fn map_ureq(error: ureq::Error) -> AgentError {
    match error {
        ureq::Error::Timeout(timeout) => AgentError::Http {
            status: 0,
            message: format!("request timed out ({timeout})"),
        },
        other => AgentError::Http {
            status: 0,
            message: format!("{other}"),
        },
    }
}

/// Split a successful response into either an SSE reader or a JSON value.
///
/// Servers that ignore `stream: true` are handled here: a `text/event-stream`
/// content type is streamed; anything else is read as one body, and a body
/// that still starts with `data:` is replayed as SSE from memory.
pub(crate) fn payload(mut response: Response, key: Option<&str>) -> Result<Payload, AgentError> {
    let is_sse = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_ascii_lowercase().contains("text/event-stream"))
        .unwrap_or(false);
    if is_sse {
        let body = response.into_body();
        return Ok(Payload::Sse(Box::new(body.into_reader())));
    }

    let text = response
        .body_mut()
        .with_config()
        .limit(JSON_BODY_LIMIT as u64)
        .read_to_string()
        .map_err(map_ureq)?;
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with("data:") {
        return Ok(Payload::Sse(Box::new(Cursor::new(text.into_bytes()))));
    }
    if trimmed.is_empty() {
        return Err(AgentError::Provider("empty response body".into()));
    }
    serde_json::from_str::<serde_json::Value>(trimmed)
        .map(Payload::Json)
        .map_err(|e| {
            AgentError::Provider(format!(
                "invalid JSON response: {e}; body: {}",
                truncate(&redact(trimmed, key), 800)
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_policy_covers_rate_limits_and_server_errors() {
        assert!(should_retry(429));
        assert!(should_retry(500));
        assert!(should_retry(503));
        assert!(!should_retry(400));
        assert!(!should_retry(401));
        assert!(!should_retry(404));
    }

    #[test]
    fn native_tls_agent_configures_without_network() {
        // Building the agent validates the native-tls feature selection and
        // timeout configuration; no request is made.
        let _agent = build_agent();
    }
}
