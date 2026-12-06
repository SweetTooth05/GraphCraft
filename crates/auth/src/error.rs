//! Errors returned by the OIDC and session APIs.
//!
//! Error values deliberately never contain authorization codes, access tokens,
//! ID tokens or client secrets. Provider-supplied text is limited to the
//! OAuth `error` / `error_description` fields and is truncated before display.

use std::fmt;

/// Failure while starting, completing or using an authenticated session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    /// No provider with the requested id is configured.
    UnknownProvider(String),
    /// A provider entry is incomplete or malformed.
    InvalidProvider(String),
    /// A request from the caller is malformed.
    InvalidRequest(String),
    /// Discovery failed or returned an unusable document.
    Discovery(String),
    /// An HTTP endpoint returned a non-success status.
    ///
    /// `description` is the provider's `error_description` (or `error`) value
    /// only; the raw response body is never exposed.
    Http {
        /// HTTP status code returned by the provider.
        status: u16,
        /// Sanitised OAuth error description, when the provider sent one.
        description: Option<String>,
    },
    /// A network request could not be performed or a response could not be read.
    Network(String),
    /// A provider returned JSON that did not match the expected protocol shape.
    Protocol(String),
    /// The authorization state is unknown or has already been used.
    StateNotFound,
    /// The pending authorization attempt has passed its ten-minute lifetime.
    StateExpired,
    /// The pending authorization attempt was started for another provider.
    StateProviderMismatch,
    /// The pending authorization attempt was started for another redirect URI.
    RedirectUriMismatch,
    /// The environment variable holding a client secret is not set.
    MissingClientSecret(String),
    /// A required token claim is missing or has the wrong type.
    MissingClaim(String),
    /// The ID token has expired.
    TokenExpired,
    /// The ID token issuer is not the discovered issuer.
    InvalidIssuer,
    /// The ID token audience does not contain this client id.
    InvalidAudience,
    /// The ID token signature does not verify against the discovered JWKS.
    InvalidSignature,
    /// The ID token was not signed with RS256.
    InvalidAlgorithm,
    /// The ID token nonce does not match the pending login.
    InvalidNonce,
    /// The ID token `iat` claim is in the future.
    InvalidIssuedAt,
    /// The ID token `kid` is not present in the cached JWKS.
    UnknownSigningKey,
    /// The JWKS document or the selected key is invalid.
    Jwks(String),
    /// The token endpoint response was missing required material.
    TokenExchange(String),
    /// The ID token is malformed or failed non-standard validation.
    InvalidToken(String),
}

impl AuthError {
    /// The OAuth description, if this is an HTTP status error.
    pub fn provider_description(&self) -> Option<&str> {
        match self {
            AuthError::Http { description, .. } => description.as_deref(),
            _ => None,
        }
    }

    /// The HTTP status code, if this is an HTTP status error.
    pub fn status(&self) -> Option<u16> {
        match self {
            AuthError::Http { status, .. } => Some(*status),
            _ => None,
        }
    }
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AuthError::UnknownProvider(id) => write!(f, "unknown authentication provider: {id}"),
            AuthError::InvalidProvider(reason) => {
                write!(f, "invalid authentication provider: {reason}")
            }
            AuthError::InvalidRequest(reason) => {
                write!(f, "invalid authentication request: {reason}")
            }
            AuthError::Discovery(reason) => write!(f, "OIDC discovery failed: {reason}"),
            AuthError::Http {
                status,
                description,
            } => match description {
                Some(description) => write!(f, "provider returned HTTP {status}: {description}"),
                None => write!(f, "provider returned HTTP {status}"),
            },
            AuthError::Network(reason) => write!(f, "network error: {reason}"),
            AuthError::Protocol(reason) => write!(f, "invalid provider response: {reason}"),
            AuthError::StateNotFound => write!(f, "authorization state is unknown or already used"),
            AuthError::StateExpired => write!(f, "authorization state has expired"),
            AuthError::StateProviderMismatch => {
                write!(f, "authorization state belongs to a different provider")
            }
            AuthError::RedirectUriMismatch => {
                write!(
                    f,
                    "authorization state was issued for a different redirect URI"
                )
            }
            AuthError::MissingClientSecret(name) => {
                write!(f, "client secret environment variable {name} is not set")
            }
            AuthError::MissingClaim(claim) => write!(f, "ID token is missing the {claim} claim"),
            AuthError::TokenExpired => write!(f, "ID token has expired"),
            AuthError::InvalidIssuer => write!(f, "ID token issuer does not match discovery"),
            AuthError::InvalidAudience => write!(f, "ID token audience does not match the client"),
            AuthError::InvalidSignature => write!(f, "ID token signature is invalid"),
            AuthError::InvalidAlgorithm => write!(f, "ID token must be signed with RS256"),
            AuthError::InvalidNonce => write!(f, "ID token nonce does not match the login attempt"),
            AuthError::InvalidIssuedAt => write!(f, "ID token was issued in the future"),
            AuthError::UnknownSigningKey => write!(f, "ID token signing key is not in the JWKS"),
            AuthError::Jwks(reason) => write!(f, "invalid JWKS: {reason}"),
            AuthError::TokenExchange(reason) => write!(f, "token exchange failed: {reason}"),
            AuthError::InvalidToken(reason) => write!(f, "invalid ID token: {reason}"),
        }
    }
}

impl std::error::Error for AuthError {}

/// Turn a JSON decode failure into a safe protocol error.
///
/// Only the line and column are retained; the response body is never copied
/// into the error value.
pub(crate) fn json_error(err: &serde_json::Error) -> AuthError {
    AuthError::Protocol(format!(
        "invalid JSON at line {} column {}",
        err.line(),
        err.column()
    ))
}

/// Keep provider-controlled text short and free of control characters.
pub(crate) fn sanitise_text(text: &str) -> String {
    const MAX: usize = 300;
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.chars().count() <= MAX {
        cleaned.to_string()
    } else {
        let mut out: String = cleaned.chars().take(MAX).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_error_exposes_only_status_and_description() {
        let err = AuthError::Http {
            status: 401,
            description: Some("invalid_grant: code expired".to_string()),
        };
        assert_eq!(err.status(), Some(401));
        assert_eq!(
            err.provider_description(),
            Some("invalid_grant: code expired")
        );
        assert_eq!(
            err.to_string(),
            "provider returned HTTP 401: invalid_grant: code expired"
        );
    }

    #[test]
    fn sanitise_text_strips_controls_and_bounds_length() {
        let text = format!("line one\nline two {}", "x".repeat(400));
        let cleaned = sanitise_text(&text);
        assert!(!cleaned.contains('\n'));
        assert!(cleaned.chars().count() <= 301);
    }
}
