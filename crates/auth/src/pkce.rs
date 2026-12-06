//! PKCE generation, authorization URL construction and form encoding.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::jwt::DiscoveryDocument;
use crate::provider::Provider;

/// A fresh state value. A UUIDv4 carries 122 bits of randomness.
pub(crate) fn new_state() -> String {
    uuid_token()
}

/// A fresh OIDC nonce.
pub(crate) fn new_nonce() -> String {
    uuid_token()
}

/// A fresh PKCE code verifier.
///
/// Two UUIDv4 values are concatenated to make a 64-character verifier, which
/// satisfies the RFC 7636 minimum of 43 characters while keeping the alphabet
/// to unreserved ASCII.
pub(crate) fn new_code_verifier() -> String {
    format!("{}{}", uuid_token(), uuid_token())
}

/// A fresh opaque session id: two UUIDv4 values concatenated, 64 hex chars.
pub(crate) fn new_session_id() -> String {
    format!("{}{}", uuid_token(), uuid_token())
}

fn uuid_token() -> String {
    Uuid::new_v4().simple().to_string()
}

/// Compute the S256 PKCE challenge for a verifier.
pub(crate) fn code_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Build the provider authorization URL with every OIDC/PKCE parameter.
pub(crate) fn build_authorization_url(
    provider: &Provider,
    discovery: &DiscoveryDocument,
    redirect_uri: &str,
    state: &str,
    nonce: &str,
    challenge: &str,
) -> String {
    let scopes = provider.effective_scopes().join(" ");
    let params = [
        ("response_type", "code"),
        ("client_id", provider.client_id.as_str()),
        ("redirect_uri", redirect_uri),
        ("scope", scopes.as_str()),
        ("state", state),
        ("nonce", nonce),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
    ];
    append_query(&discovery.authorization_endpoint, &params)
}

/// Append an encoded query string to an endpoint that may already have one.
fn append_query(endpoint: &str, params: &[(&str, &str)]) -> String {
    let query = form_encode(params);
    let separator = if endpoint.contains('?') {
        if endpoint.ends_with('?') || endpoint.ends_with('&') {
            ""
        } else {
            "&"
        }
    } else {
        "?"
    };
    format!("{endpoint}{separator}{query}")
}

/// Encode `application/x-www-form-urlencoded` pairs.
///
/// Values containing spaces, `&`, `=` and non-ASCII text are percent-encoded
/// before the body is sent to the token endpoint.
pub(crate) fn form_encode(params: &[(&str, &str)]) -> String {
    params
        .iter()
        .map(|(key, value)| {
            format!(
                "{}={}",
                urlencoding::encode(key),
                urlencoding::encode(value)
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::ProviderKind;

    #[test]
    fn pkce_s256_matches_rfc7636_vector() {
        // RFC 7636, appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            code_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn generated_verifier_is_rfc7636_compatible() {
        let verifier = new_code_verifier();
        assert!((43..=128).contains(&verifier.len()));
        assert!(
            verifier
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~'))
        );
        assert_ne!(verifier, new_code_verifier());
    }

    #[test]
    fn authorization_url_contains_oidc_and_pkce_parameters() {
        let provider = Provider {
            id: "google".to_string(),
            label: "Google".to_string(),
            kind: ProviderKind::Google,
            issuer: "https://accounts.google.com".to_string(),
            client_id: "client-id".to_string(),
            client_secret_env: None,
            scopes: vec![
                "openid".to_string(),
                "profile".to_string(),
                "email".to_string(),
                "groups".to_string(),
            ],
            admin_group: None,
            editor_group: None,
        };
        let discovery = DiscoveryDocument {
            issuer: "https://accounts.google.com".to_string(),
            authorization_endpoint: "https://accounts.google.com/o/oauth2/v2/auth".to_string(),
            token_endpoint: "https://oauth2.googleapis.com/token".to_string(),
            jwks_uri: "https://www.googleapis.com/oauth2/v3/certs".to_string(),
            userinfo_endpoint: None,
            scopes_supported: Vec::new(),
            response_types_supported: vec!["code".to_string()],
            code_challenge_methods_supported: vec!["S256".to_string()],
            id_token_signing_alg_values_supported: vec!["RS256".to_string()],
        };
        let redirect = "https://app.example/auth/callback?x=1";
        let url = build_authorization_url(
            &provider,
            &discovery,
            redirect,
            "state-value",
            "nonce-value",
            "challenge-value",
        );

        assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        let query = url.split_once('?').unwrap().1;
        let params = parse_query(query);
        assert_eq!(param(&params, "response_type"), "code");
        assert_eq!(param(&params, "client_id"), "client-id");
        assert_eq!(param(&params, "redirect_uri"), redirect);
        assert_eq!(param(&params, "scope"), "openid profile email groups");
        assert_eq!(param(&params, "state"), "state-value");
        assert_eq!(param(&params, "nonce"), "nonce-value");
        assert_eq!(param(&params, "code_challenge"), "challenge-value");
        assert_eq!(param(&params, "code_challenge_method"), "S256");
    }

    #[test]
    fn append_query_handles_existing_query_and_form_encoding() {
        let url = append_query(
            "https://idp.example/authorize?tenant=a",
            &[("scope", "openid profile"), ("state", "a&b=c")],
        );
        assert_eq!(
            url,
            "https://idp.example/authorize?tenant=a&scope=openid%20profile&state=a%26b%3Dc"
        );

        assert_eq!(
            form_encode(&[("a", "b c"), ("x", "1&2=3"), ("u", "é")]),
            "a=b%20c&x=1%262%3D3&u=%C3%A9"
        );
    }

    fn parse_query(query: &str) -> Vec<(String, String)> {
        query
            .split('&')
            .map(|pair| {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                (
                    urlencoding::decode(key).unwrap().into_owned(),
                    urlencoding::decode(value).unwrap().into_owned(),
                )
            })
            .collect()
    }

    fn param<'a>(params: &'a [(String, String)], name: &str) -> &'a str {
        params
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
            .unwrap_or_else(|| panic!("missing parameter {name}"))
    }
}
