//! OIDC discovery documents, JWKS handling and ID-token validation.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::AuthError;
use crate::provider::{Provider, ProviderKind};

/// Leeway allowed for `exp` and `iat` comparisons, in seconds.
pub(crate) const CLOCK_LEEWAY_SECONDS: i64 = 60;

/// The subset of the OpenID Provider metadata that the auth engine uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DiscoveryDocument {
    /// Canonical issuer. ID tokens must carry exactly this `iss`.
    pub issuer: String,
    /// Browser-facing authorization endpoint.
    pub authorization_endpoint: String,
    /// Back-channel token endpoint.
    pub token_endpoint: String,
    /// JSON Web Key Set endpoint.
    pub jwks_uri: String,
    /// Optional UserInfo endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub userinfo_endpoint: Option<String>,
    /// Advertised scopes (informational).
    #[serde(default)]
    pub scopes_supported: Vec<String>,
    /// Advertised response types.
    #[serde(default)]
    pub response_types_supported: Vec<String>,
    /// Advertised PKCE challenge methods.
    #[serde(default)]
    pub code_challenge_methods_supported: Vec<String>,
    /// Advertised ID-token signing algorithms.
    #[serde(default)]
    pub id_token_signing_alg_values_supported: Vec<String>,
}

impl DiscoveryDocument {
    /// Reject documents that cannot support an RS256 authorization-code flow
    /// with S256 PKCE. Optional capability lists are only enforced when present.
    pub(crate) fn validate(self) -> Result<Self, AuthError> {
        if self.issuer.trim().is_empty() {
            return Err(AuthError::Discovery("document has no issuer".to_string()));
        }
        for (name, value) in [
            ("authorization_endpoint", self.authorization_endpoint.trim()),
            ("token_endpoint", self.token_endpoint.trim()),
            ("jwks_uri", self.jwks_uri.trim()),
        ] {
            if value.is_empty() {
                return Err(AuthError::Discovery(format!("document has no {name}")));
            }
            if !(value.starts_with("https://") || value.starts_with("http://")) {
                return Err(AuthError::Discovery(format!(
                    "{name} must be an http(s) URL"
                )));
            }
        }
        if let Some(userinfo) = &self.userinfo_endpoint
            && userinfo.trim().is_empty()
        {
            return Err(AuthError::Discovery(
                "document has an empty userinfo_endpoint".to_string(),
            ));
        }
        if !self.code_challenge_methods_supported.is_empty()
            && !self
                .code_challenge_methods_supported
                .iter()
                .any(|method| method.eq_ignore_ascii_case("S256"))
        {
            return Err(AuthError::Discovery(
                "provider does not advertise PKCE S256".to_string(),
            ));
        }
        if !self.response_types_supported.is_empty()
            && !self
                .response_types_supported
                .iter()
                .any(|kind| kind.eq_ignore_ascii_case("code"))
        {
            return Err(AuthError::Discovery(
                "provider does not advertise the authorization code response type".to_string(),
            ));
        }
        if !self.id_token_signing_alg_values_supported.is_empty()
            && !self
                .id_token_signing_alg_values_supported
                .iter()
                .any(|alg| alg.eq_ignore_ascii_case("RS256"))
        {
            return Err(AuthError::Discovery(
                "provider does not advertise RS256 ID tokens".to_string(),
            ));
        }
        Ok(self)
    }
}

/// A JSON Web Key Set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct JwkSet {
    /// Keys published by the provider.
    pub keys: Vec<Jwk>,
}

/// One JSON Web Key. Only RSA signing keys are used by this crate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Jwk {
    /// Key type, normally `RSA`.
    pub kty: String,
    /// Key id, matched against the ID-token header.
    #[serde(default)]
    pub kid: Option<String>,
    /// Public key use, normally `sig`.
    #[serde(default, rename = "use")]
    pub key_use: Option<String>,
    /// Intended algorithm, normally `RS256`.
    #[serde(default)]
    pub alg: Option<String>,
    /// Base64url-encoded RSA modulus.
    #[serde(default)]
    pub n: Option<String>,
    /// Base64url-encoded RSA exponent.
    #[serde(default)]
    pub e: Option<String>,
}

impl Jwk {
    fn is_rs256_signing_key(&self) -> bool {
        self.kty.eq_ignore_ascii_case("RSA")
            && self.n.is_some()
            && self.e.is_some()
            && self
                .key_use
                .as_deref()
                .is_none_or(|usage| usage.eq_ignore_ascii_case("sig"))
            && self
                .alg
                .as_deref()
                .is_none_or(|alg| alg.eq_ignore_ascii_case("RS256"))
    }
}

impl JwkSet {
    /// Select the RSA signing key identified by `kid`.
    ///
    /// A missing `kid` is accepted only when the set contains exactly one
    /// usable key, matching the behaviour of common OIDC clients.
    pub(crate) fn select(&self, kid: Option<&str>) -> Result<&Jwk, AuthError> {
        let usable: Vec<&Jwk> = self
            .keys
            .iter()
            .filter(|key| key.is_rs256_signing_key())
            .collect();
        if usable.is_empty() {
            return Err(AuthError::Jwks(
                "JWKS contains no RSA signing keys".to_string(),
            ));
        }
        match kid {
            Some(kid) => usable
                .into_iter()
                .find(|key| key.kid.as_deref() == Some(kid))
                .ok_or(AuthError::UnknownSigningKey),
            None if usable.len() == 1 => Ok(usable[0]),
            None => Err(AuthError::Jwks(
                "ID token has no kid and JWKS has multiple keys".to_string(),
            )),
        }
    }

    /// Build a jsonwebtoken verification key for `kid`.
    pub(crate) fn decoding_key(
        &self,
        kid: Option<&str>,
    ) -> Result<jsonwebtoken::DecodingKey, AuthError> {
        let jwk = self.select(kid)?;
        let n = jwk
            .n
            .as_deref()
            .ok_or_else(|| AuthError::Jwks("RSA key has no modulus".to_string()))?;
        let e = jwk
            .e
            .as_deref()
            .ok_or_else(|| AuthError::Jwks("RSA key has no exponent".to_string()))?;
        jsonwebtoken::DecodingKey::from_rsa_components(n, e)
            .map_err(|_| AuthError::Jwks("RSA key components are invalid".to_string()))
    }
}

/// Validate an ID token and return its verified claims.
///
/// Signature, algorithm, issuer and audience are validated by `jsonwebtoken`.
/// `exp`, `iat` and `nonce` are checked here against the caller's clock so the
/// engine can be driven deterministically in tests.
pub(crate) fn validate_id_token(
    token: &str,
    provider: &Provider,
    discovery: &DiscoveryDocument,
    jwks: &JwkSet,
    expected_nonce: &str,
    now: i64,
) -> Result<Value, AuthError> {
    let header = jsonwebtoken::decode_header(token).map_err(map_jwt_error)?;
    if header.alg != jsonwebtoken::Algorithm::RS256 {
        return Err(AuthError::InvalidAlgorithm);
    }
    let key = jwks.decoding_key(header.kid.as_deref())?;

    let issuer = if discovery.issuer.trim().is_empty() {
        provider.issuer.as_str()
    } else {
        discovery.issuer.as_str()
    };
    // Google has historically emitted `accounts.google.com` as well as the
    // discovery issuer `https://accounts.google.com`.
    let mut issuers = vec![issuer];
    if provider.kind == ProviderKind::Google && issuer == "https://accounts.google.com" {
        issuers.push("accounts.google.com");
    }

    let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::RS256);
    validation.leeway = CLOCK_LEEWAY_SECONDS as u64;
    validation.validate_exp = false;
    validation.validate_nbf = false;
    validation.set_required_spec_claims(&["iss", "aud", "sub"]);
    validation.set_issuer(&issuers);
    validation.set_audience(&[provider.client_id.as_str()]);

    let data = jsonwebtoken::decode::<Value>(token, &key, &validation).map_err(map_jwt_error)?;
    let claims = data.claims;

    let exp =
        numeric_claim(&claims, "exp").ok_or_else(|| AuthError::MissingClaim("exp".to_string()))?;
    let iat =
        numeric_claim(&claims, "iat").ok_or_else(|| AuthError::MissingClaim("iat".to_string()))?;
    if exp.saturating_add(CLOCK_LEEWAY_SECONDS) < now {
        return Err(AuthError::TokenExpired);
    }
    if iat > now.saturating_add(CLOCK_LEEWAY_SECONDS) {
        return Err(AuthError::InvalidIssuedAt);
    }
    if exp < iat {
        return Err(AuthError::InvalidToken(
            "exp claim is before iat claim".to_string(),
        ));
    }

    let nonce = claims
        .get("nonce")
        .and_then(Value::as_str)
        .ok_or_else(|| AuthError::MissingClaim("nonce".to_string()))?;
    if nonce != expected_nonce {
        return Err(AuthError::InvalidNonce);
    }

    if claims
        .get("sub")
        .and_then(Value::as_str)
        .filter(|subject| !subject.is_empty())
        .is_none()
    {
        return Err(AuthError::MissingClaim("sub".to_string()));
    }

    Ok(claims)
}

fn numeric_claim(claims: &Value, name: &str) -> Option<i64> {
    let value = claims.get(name)?;
    value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|n| i64::try_from(n).ok()))
}

/// Convert jsonwebtoken failures into sanitised public errors.
pub(crate) fn map_jwt_error(err: jsonwebtoken::errors::Error) -> AuthError {
    use jsonwebtoken::errors::ErrorKind;

    match err.kind() {
        ErrorKind::ExpiredSignature => AuthError::TokenExpired,
        ErrorKind::InvalidIssuer => AuthError::InvalidIssuer,
        ErrorKind::InvalidAudience => AuthError::InvalidAudience,
        ErrorKind::InvalidSignature => AuthError::InvalidSignature,
        ErrorKind::InvalidAlgorithm
        | ErrorKind::InvalidAlgorithmName
        | ErrorKind::MissingAlgorithm
        | ErrorKind::UnsupportedAlgorithm => AuthError::InvalidAlgorithm,
        ErrorKind::MissingRequiredClaim(claim) => AuthError::MissingClaim(claim.clone()),
        ErrorKind::InvalidClaimFormat(claim) => {
            AuthError::InvalidToken(format!("invalid {claim} claim"))
        }
        ErrorKind::InvalidSubject => AuthError::InvalidToken("invalid subject".to_string()),
        ErrorKind::InvalidToken => AuthError::InvalidToken("malformed token".to_string()),
        ErrorKind::ImmatureSignature => {
            AuthError::InvalidToken("token is not valid yet".to_string())
        }
        ErrorKind::Base64(_) | ErrorKind::Utf8(_) => {
            AuthError::InvalidToken("malformed token encoding".to_string())
        }
        ErrorKind::Json(_) => AuthError::InvalidToken("malformed token JSON".to_string()),
        ErrorKind::InvalidRsaKey(_) | ErrorKind::InvalidKeyFormat => {
            AuthError::Jwks("invalid RSA key".to_string())
        }
        _ => AuthError::InvalidToken("invalid token".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;

    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use getrandom::SysRng;
    use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
    use rsa::PrivateKey;
    use rsa::pkcs1::EncodeRsaPrivateKey;
    use rsa::traits::PublicKeyParts;
    use serde_json::json;

    use super::*;
    use crate::provider::ProviderKind;

    const ISSUER: &str = "https://idp.example/oauth2/default";
    const CLIENT_ID: &str = "graphcraft-client";
    const KID: &str = "test-key";
    const NONCE: &str = "nonce-123";
    const NOW: i64 = 1_700_000_000;

    struct TestKey {
        private_der: Vec<u8>,
        jwks: JwkSet,
    }

    fn test_key() -> &'static TestKey {
        static KEY: OnceLock<TestKey> = OnceLock::new();
        KEY.get_or_init(|| {
            let mut rng = SysRng;
            let private = PrivateKey::new(&mut rng, 2048).expect("generate RSA key");
            let public = private.to_public_key();
            let n = URL_SAFE_NO_PAD.encode(public.n_bytes().into_vec());
            let e = URL_SAFE_NO_PAD.encode(public.e_bytes().into_vec());
            let jwks = serde_json::from_value(json!({
                "keys": [
                    {"kty": "RSA", "kid": KID, "use": "sig", "alg": "RS256", "n": n, "e": e},
                    {"kty": "RSA", "kid": "second-key", "use": "sig", "alg": "RS256", "n": n, "e": e},
                    {"kty": "EC", "kid": "ec-key", "use": "sig", "alg": "ES256"}
                ]
            }))
            .expect("build JWKS");
            TestKey {
                private_der: private.to_pkcs1_der().expect("pkcs1 der").as_bytes().to_vec(),
                jwks,
            }
        })
    }

    fn provider() -> Provider {
        Provider {
            id: "idp".to_string(),
            label: "IDP".to_string(),
            kind: ProviderKind::Oidc,
            issuer: ISSUER.to_string(),
            client_id: CLIENT_ID.to_string(),
            client_secret_env: None,
            scopes: vec!["openid".to_string()],
            admin_group: None,
            editor_group: None,
        }
    }

    fn discovery() -> DiscoveryDocument {
        DiscoveryDocument {
            issuer: ISSUER.to_string(),
            authorization_endpoint: "https://idp.example/authorize".to_string(),
            token_endpoint: "https://idp.example/token".to_string(),
            jwks_uri: "https://idp.example/keys".to_string(),
            userinfo_endpoint: None,
            scopes_supported: vec!["openid".to_string()],
            response_types_supported: vec!["code".to_string()],
            code_challenge_methods_supported: vec!["S256".to_string()],
            id_token_signing_alg_values_supported: vec!["RS256".to_string()],
        }
    }

    fn claims(aud: Value, nonce: &str, exp: i64, iat: i64) -> Value {
        json!({
            "iss": ISSUER,
            "sub": "user-1",
            "aud": aud,
            "exp": exp,
            "iat": iat,
            "nonce": nonce,
            "email": "user@example.com",
            "name": "Test User"
        })
    }

    fn sign(claims: &Value) -> String {
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some(KID.to_string());
        encode(
            &header,
            claims,
            &EncodingKey::from_rsa_der(&test_key().private_der),
        )
        .expect("sign token")
    }

    fn validate(token: &str) -> Result<Value, AuthError> {
        validate_id_token(
            token,
            &provider(),
            &discovery(),
            &test_key().jwks,
            NONCE,
            NOW,
        )
    }

    #[test]
    fn valid_id_token_is_accepted() {
        let token = sign(&claims(json!(CLIENT_ID), NONCE, NOW + 300, NOW));
        let claims = validate(&token).expect("valid token");
        assert_eq!(claims["sub"], "user-1");
    }

    #[test]
    fn audience_array_containing_client_is_accepted() {
        let token = sign(&claims(
            json!(["another-client", CLIENT_ID]),
            NONCE,
            NOW + 300,
            NOW,
        ));
        let claims = validate(&token).expect("audience array");
        assert_eq!(claims["iss"], ISSUER);
    }

    #[test]
    fn expired_token_is_rejected() {
        let token = sign(&claims(json!(CLIENT_ID), NONCE, NOW - 3600, NOW - 7200));
        assert_eq!(validate(&token), Err(AuthError::TokenExpired));
    }

    #[test]
    fn wrong_audience_is_rejected() {
        let token = sign(&claims(
            json!(["another-client", "third-client"]),
            NONCE,
            NOW + 300,
            NOW,
        ));
        assert_eq!(validate(&token), Err(AuthError::InvalidAudience));
    }

    #[test]
    fn wrong_nonce_is_rejected() {
        let token = sign(&claims(json!(CLIENT_ID), "different-nonce", NOW + 300, NOW));
        assert_eq!(validate(&token), Err(AuthError::InvalidNonce));
    }

    #[test]
    fn wrong_signature_is_rejected() {
        let token = sign(&claims(json!(CLIENT_ID), NONCE, NOW + 300, NOW));
        let tampered = tamper_signature(&token);
        assert_eq!(validate(&tampered), Err(AuthError::InvalidSignature));
    }

    #[test]
    fn wrong_issuer_is_rejected() {
        let mut value = claims(json!(CLIENT_ID), NONCE, NOW + 300, NOW);
        value["iss"] = json!("https://evil.example");
        assert_eq!(validate(&sign(&value)), Err(AuthError::InvalidIssuer));
    }

    #[test]
    fn future_iat_is_rejected() {
        let token = sign(&claims(json!(CLIENT_ID), NONCE, NOW + 300, NOW + 3600));
        assert_eq!(validate(&token), Err(AuthError::InvalidIssuedAt));
    }

    #[test]
    fn google_alternate_issuer_is_accepted() {
        let mut provider = provider();
        provider.kind = ProviderKind::Google;
        let mut discovery = discovery();
        discovery.issuer = "https://accounts.google.com".to_string();
        let mut value = claims(json!(CLIENT_ID), NONCE, NOW + 300, NOW);
        value["iss"] = json!("accounts.google.com");
        validate_id_token(
            &sign(&value),
            &provider,
            &discovery,
            &test_key().jwks,
            NONCE,
            NOW,
        )
        .expect("Google legacy issuer");
    }

    #[test]
    fn jwks_selection_uses_kid_and_rejects_unknown_keys() {
        let jwks = &test_key().jwks;
        let selected = jwks.select(Some(KID)).expect("kid exists");
        assert_eq!(selected.kid.as_deref(), Some(KID));
        assert_eq!(
            jwks.select(Some("second-key")).unwrap().kid.as_deref(),
            Some("second-key")
        );
        assert_eq!(
            jwks.select(Some("missing")),
            Err(AuthError::UnknownSigningKey)
        );
        assert!(matches!(jwks.select(None), Err(AuthError::Jwks(_))));
        jwks.decoding_key(Some(KID)).expect("usable key");
    }

    #[test]
    fn jwks_single_key_without_kid_is_usable() {
        let value = serde_json::to_value(&test_key().jwks).unwrap();
        let single = json!({
            "keys": [value["keys"][0].clone()]
        });
        let jwks: JwkSet = serde_json::from_value(single).unwrap();
        assert_eq!(jwks.select(None).unwrap().kid.as_deref(), Some(KID));
    }

    #[test]
    fn discovery_document_parsing_and_capability_checks() {
        let doc: DiscoveryDocument = serde_json::from_value(json!({
            "issuer": ISSUER,
            "authorization_endpoint": "https://idp.example/authorize",
            "token_endpoint": "https://idp.example/token",
            "jwks_uri": "https://idp.example/keys",
            "code_challenge_methods_supported": ["S256"],
            "response_types_supported": ["code"],
            "id_token_signing_alg_values_supported": ["RS256"]
        }))
        .unwrap();
        assert!(doc.clone().validate().is_ok());

        let mut unsupported = doc;
        unsupported.code_challenge_methods_supported = vec!["plain".to_string()];
        assert!(matches!(
            unsupported.validate(),
            Err(AuthError::Discovery(_))
        ));
    }

    fn tamper_signature(token: &str) -> String {
        let mut chars: Vec<char> = token.chars().collect();
        let signature_start = chars
            .iter()
            .rposition(|c| *c == '.')
            .expect("signature segment")
            + 1;
        assert!(signature_start < chars.len());
        // Alter the first signature sextet so the bytes change while the
        // base64url text remains decodable.
        chars[signature_start] = if chars[signature_start] == 'A' {
            'B'
        } else {
            'A'
        };
        chars.into_iter().collect()
    }
}
