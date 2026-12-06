//! The OIDC authentication engine: discovery, pending logins, token exchange,
//! JWKS caching and opaque sessions.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::error::{AuthError, json_error, sanitise_text};
use crate::identity::{Identity, Session, identity_from_claims, needs_userinfo};
use crate::jwt::{DiscoveryDocument, JwkSet, validate_id_token};
use crate::pkce::{
    build_authorization_url, code_challenge, form_encode, new_code_verifier, new_nonce,
    new_session_id, new_state,
};
use crate::provider::{Provider, ProviderInfo};

/// Lifetime of a pending authorization attempt.
const PENDING_LOGIN_TTL_SECONDS: i64 = 10 * 60;
/// Discovery metadata cache lifetime.
const DISCOVERY_TTL_SECONDS: i64 = 60 * 60;
/// JWKS cache lifetime.
const JWKS_TTL_SECONDS: i64 = 60 * 60;
/// Global HTTP timeout for discovery, token and UserInfo calls.
const HTTP_TIMEOUT_SECONDS: u64 = 15;

/// The result of a successfully started login.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LoginStart {
    /// Fully built provider authorization URL.
    pub url: String,
}

type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

#[derive(Debug, Clone)]
struct CacheEntry<T> {
    value: T,
    expires_at: i64,
}

impl<T> CacheEntry<T> {
    fn is_fresh(&self, now: i64) -> bool {
        now < self.expires_at
    }
}

#[derive(Clone)]
struct PendingLogin {
    provider_id: String,
    redirect_uri: String,
    nonce: String,
    code_verifier: String,
    next: String,
    expires_at: i64,
}

/// The token endpoint response. Only the fields needed by the engine are kept,
/// and values are never included in errors or logs.
#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    id_token: Option<String>,
}

/// OIDC authentication and session state.
///
/// The engine is safe to share between threads. Discovery documents, JWKS
/// documents, pending logins and sessions all live behind mutexes; network I/O
/// never happens while a lock is held.
pub struct AuthEngine {
    providers: Vec<Provider>,
    provider_index: HashMap<String, usize>,
    http: ureq::Agent,
    clock: Clock,
    discovery_cache: Mutex<HashMap<String, CacheEntry<DiscoveryDocument>>>,
    jwks_cache: Mutex<HashMap<String, CacheEntry<JwkSet>>>,
    pending: Mutex<HashMap<String, PendingLogin>>,
    sessions: Mutex<HashMap<String, Session>>,
}

impl AuthEngine {
    /// Create an engine with the configured providers and the system clock.
    pub fn new(providers: Vec<Provider>) -> AuthEngine {
        Self::with_clock(providers, || chrono::Utc::now().timestamp())
    }

    /// Create an engine with a caller-supplied clock.
    ///
    /// This is primarily useful for deterministic tests of expiry behaviour;
    /// production callers should use [`AuthEngine::new`].
    pub fn with_clock<F>(providers: Vec<Provider>, clock: F) -> AuthEngine
    where
        F: Fn() -> i64 + Send + Sync + 'static,
    {
        let mut provider_index = HashMap::with_capacity(providers.len());
        for (index, provider) in providers.iter().enumerate() {
            provider_index.entry(provider.id.clone()).or_insert(index);
        }
        AuthEngine {
            providers,
            provider_index,
            http: default_http_agent(),
            clock: Arc::new(clock),
            discovery_cache: Mutex::new(HashMap::new()),
            jwks_cache: Mutex::new(HashMap::new()),
            pending: Mutex::new(HashMap::new()),
            sessions: Mutex::new(HashMap::new()),
        }
    }

    /// Public provider metadata, in configuration order.
    pub fn providers(&self) -> Vec<ProviderInfo> {
        self.providers.iter().map(Provider::info).collect()
    }

    /// Start an authorization-code + PKCE login.
    ///
    /// Discovery is loaded (and cached) from the provider issuer. A random
    /// state, nonce and verifier are generated, the attempt is remembered for
    /// ten minutes, and the returned URL contains every OIDC/PKCE parameter.
    pub fn begin(
        &self,
        provider_id: &str,
        redirect_uri: &str,
        next: &str,
    ) -> Result<LoginStart, AuthError> {
        let provider = self.require_provider(provider_id)?;
        if redirect_uri.trim().is_empty() {
            return Err(AuthError::InvalidRequest(
                "redirect_uri must not be empty".to_string(),
            ));
        }

        let discovery = self.discovery(&provider)?;
        let state = new_state();
        let nonce = new_nonce();
        let verifier = new_code_verifier();
        let challenge = code_challenge(&verifier);
        let url = build_authorization_url(
            &provider,
            &discovery,
            redirect_uri,
            &state,
            &nonce,
            &challenge,
        );

        let now = self.now();
        let pending = PendingLogin {
            provider_id: provider.id.clone(),
            redirect_uri: redirect_uri.to_string(),
            nonce,
            code_verifier: verifier,
            next: next.to_string(),
            expires_at: now.saturating_add(PENDING_LOGIN_TTL_SECONDS),
        };
        {
            let mut attempts = lock(&self.pending);
            attempts.retain(|_, attempt| attempt.expires_at > now);
            attempts.insert(state, pending);
        }
        Ok(LoginStart { url })
    }

    /// Complete a login by exchanging the code and validating the ID token.
    ///
    /// The state is consumed exactly once, even when the provider or redirect
    /// URI does not match the attempt, so a callback cannot be replayed.
    pub fn complete(
        &self,
        provider_id: &str,
        code: &str,
        state: &str,
        redirect_uri: &str,
    ) -> Result<Identity, AuthError> {
        let provider = self.require_provider(provider_id)?;
        if code.trim().is_empty() {
            return Err(AuthError::InvalidRequest(
                "authorization code must not be empty".to_string(),
            ));
        }

        let pending = self.take_pending(state)?;
        if pending.provider_id != provider.id {
            return Err(AuthError::StateProviderMismatch);
        }
        if pending.redirect_uri != redirect_uri {
            return Err(AuthError::RedirectUriMismatch);
        }

        let discovery = self.discovery(&provider)?;
        let tokens = self.exchange_code(
            &provider,
            &discovery,
            code,
            redirect_uri,
            &pending.code_verifier,
        )?;
        let id_token = tokens.id_token.as_deref().ok_or_else(|| {
            AuthError::TokenExchange("token response did not include an id_token".to_string())
        })?;

        let now = self.now();
        let jwks = self.jwks(&discovery, false)?;
        let claims =
            match validate_id_token(id_token, &provider, &discovery, &jwks, &pending.nonce, now) {
                Ok(claims) => claims,
                Err(AuthError::UnknownSigningKey) => {
                    // Key rotation: fetch JWKS once more ignoring the cache.
                    let refreshed = self.jwks(&discovery, true)?;
                    validate_id_token(
                        id_token,
                        &provider,
                        &discovery,
                        &refreshed,
                        &pending.nonce,
                        now,
                    )?
                }
                Err(err) => return Err(err),
            };

        let mut userinfo = None;
        if needs_userinfo(&claims)
            && let Some(endpoint) = discovery.userinfo_endpoint.as_deref()
        {
            let access_token = tokens.access_token.as_deref().ok_or_else(|| {
                AuthError::TokenExchange(
                    "UserInfo is required but the token response had no access_token".to_string(),
                )
            })?;
            userinfo = Some(self.userinfo(endpoint, access_token)?);
        }

        identity_from_claims(&provider, &claims, userinfo.as_ref())
    }

    /// Return the `next` path remembered for an unexpired pending login.
    ///
    /// This does not consume the state; [`AuthEngine::complete`] still does.
    pub fn pending_next(&self, state: &str) -> Option<String> {
        let now = self.now();
        let mut attempts = lock(&self.pending);
        attempts.retain(|_, attempt| attempt.expires_at > now);
        attempts.get(state).map(|attempt| attempt.next.clone())
    }

    /// Create an opaque session with the requested lifetime in seconds.
    pub fn create_session(&self, identity: Identity, ttl_seconds: u64) -> Session {
        let now = self.now();
        let ttl = i64::try_from(ttl_seconds).unwrap_or(i64::MAX);
        let session = Session {
            id: new_session_id(),
            identity,
            created_at: now,
            expires_at: now.saturating_add(ttl),
        };
        let mut sessions = lock(&self.sessions);
        sessions.retain(|_, current| current.expires_at > now);
        sessions.insert(session.id.clone(), session.clone());
        session
    }

    /// Look up an unexpired session.
    pub fn session(&self, id: &str) -> Option<Session> {
        let now = self.now();
        let mut sessions = lock(&self.sessions);
        sessions.retain(|_, session| session.expires_at > now);
        sessions.get(id).cloned()
    }

    /// Remove a session. Removing a missing session is a no-op.
    pub fn remove_session(&self, id: &str) {
        lock(&self.sessions).remove(id);
    }

    /// Drop expired sessions, pending logins and cache entries.
    pub fn purge_expired(&self) {
        let now = self.now();
        lock(&self.sessions).retain(|_, session| session.expires_at > now);
        lock(&self.pending).retain(|_, attempt| attempt.expires_at > now);
        lock(&self.discovery_cache).retain(|_, entry| entry.is_fresh(now));
        lock(&self.jwks_cache).retain(|_, entry| entry.is_fresh(now));
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    fn provider(&self, provider_id: &str) -> Option<&Provider> {
        self.provider_index
            .get(provider_id)
            .and_then(|index| self.providers.get(*index))
    }

    fn require_provider(&self, provider_id: &str) -> Result<Provider, AuthError> {
        let provider = self
            .provider(provider_id)
            .ok_or_else(|| AuthError::UnknownProvider(provider_id.to_string()))?;
        provider.validate()?;
        Ok(provider.clone())
    }

    fn take_pending(&self, state: &str) -> Result<PendingLogin, AuthError> {
        if state.trim().is_empty() {
            return Err(AuthError::StateNotFound);
        }
        let now = self.now();
        let removed = {
            let mut attempts = lock(&self.pending);
            let removed = attempts.remove(state);
            attempts.retain(|_, attempt| attempt.expires_at > now);
            removed
        };
        match removed {
            Some(attempt) if attempt.expires_at <= now => Err(AuthError::StateExpired),
            Some(attempt) => Ok(attempt),
            None => Err(AuthError::StateNotFound),
        }
    }

    fn discovery(&self, provider: &Provider) -> Result<DiscoveryDocument, AuthError> {
        let key = provider.issuer.trim_end_matches('/').to_string();
        if key.is_empty() {
            return Err(AuthError::InvalidProvider(format!(
                "provider {} has an empty issuer",
                provider.id
            )));
        }
        let now = self.now();
        {
            let cache = lock(&self.discovery_cache);
            if let Some(entry) = cache.get(&key)
                && entry.is_fresh(now)
            {
                return Ok(entry.value.clone());
            }
        }

        let document = self.fetch_discovery(&key)?;
        let stored_at = self.now();
        {
            let mut cache = lock(&self.discovery_cache);
            cache.retain(|_, entry| entry.is_fresh(stored_at));
            cache.insert(
                key,
                CacheEntry {
                    value: document.clone(),
                    expires_at: stored_at.saturating_add(DISCOVERY_TTL_SECONDS),
                },
            );
        }
        Ok(document)
    }

    fn fetch_discovery(&self, issuer: &str) -> Result<DiscoveryDocument, AuthError> {
        let url = format!("{issuer}/.well-known/openid-configuration");
        let document = self
            .get_json::<DiscoveryDocument>(&url, None)
            .map_err(|err| match err {
                AuthError::Http { .. } => err,
                AuthError::Protocol(message) => AuthError::Discovery(message),
                AuthError::Network(message) => {
                    AuthError::Discovery(format!("request failed: {message}"))
                }
                other => other,
            })?;
        document.validate()
    }

    fn jwks(
        &self,
        discovery: &DiscoveryDocument,
        force_refresh: bool,
    ) -> Result<JwkSet, AuthError> {
        let key = discovery.jwks_uri.clone();
        let now = self.now();
        if !force_refresh {
            let cache = lock(&self.jwks_cache);
            if let Some(entry) = cache.get(&key)
                && entry.is_fresh(now)
            {
                return Ok(entry.value.clone());
            }
        }

        let set = self.fetch_jwks(&key)?;
        let stored_at = self.now();
        {
            let mut cache = lock(&self.jwks_cache);
            cache.retain(|_, entry| entry.is_fresh(stored_at));
            cache.insert(
                key,
                CacheEntry {
                    value: set.clone(),
                    expires_at: stored_at.saturating_add(JWKS_TTL_SECONDS),
                },
            );
        }
        Ok(set)
    }

    fn fetch_jwks(&self, uri: &str) -> Result<JwkSet, AuthError> {
        let set = self.get_json::<JwkSet>(uri, None)?;
        if set.keys.is_empty() {
            return Err(AuthError::Jwks("JWKS contains no keys".to_string()));
        }
        Ok(set)
    }

    fn exchange_code(
        &self,
        provider: &Provider,
        discovery: &DiscoveryDocument,
        code: &str,
        redirect_uri: &str,
        code_verifier: &str,
    ) -> Result<TokenResponse, AuthError> {
        let secret = match provider.client_secret_env.as_deref() {
            Some(name) => {
                let secret = std::env::var(name)
                    .map_err(|_| AuthError::MissingClientSecret(name.to_string()))?;
                if secret.trim().is_empty() {
                    return Err(AuthError::MissingClientSecret(name.to_string()));
                }
                Some(secret)
            }
            None => None,
        };

        let mut params = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("client_id", provider.client_id.as_str()),
            ("code_verifier", code_verifier),
        ];
        if let Some(secret) = secret.as_deref() {
            params.push(("client_secret", secret));
        }
        let body = form_encode(&params);

        let mut response = self
            .http
            .post(&discovery.token_endpoint)
            .header("Accept", "application/json")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .send(body)
            .map_err(|_| AuthError::Network("token exchange request failed".to_string()))?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let description = provider_error(response.body_mut());
            return Err(AuthError::Http {
                status,
                description,
            });
        }
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|_| AuthError::Network("token response could not be read".to_string()))?;
        let token: TokenResponse = serde_json::from_str(&text).map_err(|err| json_error(&err))?;
        if token.id_token.is_none() {
            return Err(AuthError::TokenExchange(
                "token response did not include an id_token".to_string(),
            ));
        }
        Ok(token)
    }

    fn userinfo(&self, endpoint: &str, access_token: &str) -> Result<Value, AuthError> {
        let info = self.get_json::<Value>(endpoint, Some(access_token))?;
        if !info.is_object() {
            return Err(AuthError::Protocol(
                "UserInfo response is not a JSON object".to_string(),
            ));
        }
        Ok(info)
    }

    fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        bearer: Option<&str>,
    ) -> Result<T, AuthError> {
        let mut request = self.http.get(url).header("Accept", "application/json");
        if let Some(token) = bearer {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let mut response = request
            .call()
            .map_err(|err| transport_error(err, bearer.is_some()))?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let description = provider_error(response.body_mut());
            return Err(AuthError::Http {
                status,
                description,
            });
        }

        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|err| transport_error(err, bearer.is_some()))?;
        serde_json::from_str(&text).map_err(|err| json_error(&err))
    }
}

fn default_http_agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(HTTP_TIMEOUT_SECONDS)))
        .build();
    config.into()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn transport_error(error: ureq::Error, sensitive_request: bool) -> AuthError {
    if sensitive_request {
        // A UserInfo request carries an access token in a header. Do not risk
        // echoing any part of that request through an error string.
        AuthError::Network("authenticated provider request failed".to_string())
    } else {
        AuthError::Network(sanitise_text(&error.to_string()))
    }
}

fn provider_error(body: &mut ureq::Body) -> Option<String> {
    let text = body.read_to_string().ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let description = value
        .get("error_description")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .or_else(|| {
            value
                .get("error")
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty())
        })?;
    Some(sanitise_text(description))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};

    use serde_json::json;

    use super::*;
    use crate::provider::ProviderKind;
    use crate::rbac::{Capability, Role};

    fn provider(id: &str) -> Provider {
        Provider {
            id: id.to_string(),
            label: id.to_uppercase(),
            kind: ProviderKind::Oidc,
            issuer: format!("https://{id}.example"),
            client_id: format!("{id}-client"),
            client_secret_env: None,
            scopes: vec!["openid".to_string(), "profile".to_string()],
            admin_group: None,
            editor_group: None,
        }
    }

    fn identity() -> Identity {
        Identity {
            subject: "subject-1".to_string(),
            email: "user@example.com".to_string(),
            name: "User".to_string(),
            picture: None,
            groups: vec!["group".to_string()],
            provider: "a".to_string(),
            claims: json!({"sub": "subject-1"}),
        }
    }

    fn engine_at(seconds: i64) -> (AuthEngine, Arc<AtomicI64>) {
        let clock = Arc::new(AtomicI64::new(seconds));
        let captured = Arc::clone(&clock);
        let engine = AuthEngine::with_clock(vec![provider("a"), provider("b")], move || {
            captured.load(Ordering::SeqCst)
        });
        (engine, clock)
    }

    fn pending(provider_id: &str, redirect_uri: &str, now: i64) -> PendingLogin {
        PendingLogin {
            provider_id: provider_id.to_string(),
            redirect_uri: redirect_uri.to_string(),
            nonce: "nonce".to_string(),
            code_verifier: "verifier".to_string(),
            next: "/workspace".to_string(),
            expires_at: now + PENDING_LOGIN_TTL_SECONDS,
        }
    }

    #[test]
    fn engine_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<AuthEngine>();
    }

    #[test]
    fn providers_are_reported_in_configuration_order() {
        let (engine, _) = engine_at(1_000);
        let info = engine.providers();
        assert_eq!(info.len(), 2);
        assert_eq!(info[0].id, "a");
        assert_eq!(info[0].label, "A");
        assert_eq!(info[0].kind, ProviderKind::Oidc);
        assert_eq!(info[1].id, "b");
    }

    #[test]
    fn pending_state_expires_after_ten_minutes() {
        let (engine, clock) = engine_at(1_000);
        engine.pending.lock().unwrap().insert(
            "expired-state".to_string(),
            pending("a", "https://app/cb", 1_000),
        );
        clock.store(1_000 + PENDING_LOGIN_TTL_SECONDS + 1, Ordering::SeqCst);
        assert_eq!(
            engine.complete("a", "code", "expired-state", "https://app/cb"),
            Err(AuthError::StateExpired)
        );
    }

    #[test]
    fn pending_state_is_single_use_and_bound_to_provider() {
        let (engine, _) = engine_at(1_000);
        engine
            .pending
            .lock()
            .unwrap()
            .insert("state-1".to_string(), pending("a", "https://app/cb", 1_000));
        assert_eq!(
            engine.complete("b", "code", "state-1", "https://app/cb"),
            Err(AuthError::StateProviderMismatch)
        );
        // The first completion consumed the state even though it failed.
        assert_eq!(
            engine.complete("a", "code", "state-1", "https://app/cb"),
            Err(AuthError::StateNotFound)
        );
    }

    #[test]
    fn pending_state_is_bound_to_redirect_uri() {
        let (engine, _) = engine_at(1_000);
        engine
            .pending
            .lock()
            .unwrap()
            .insert("state-1".to_string(), pending("a", "https://app/cb", 1_000));
        assert_eq!(
            engine.complete("a", "code", "state-1", "https://evil/cb"),
            Err(AuthError::RedirectUriMismatch)
        );
    }

    #[test]
    fn pending_next_is_readable_without_consuming_state() {
        let (engine, _) = engine_at(1_000);
        engine
            .pending
            .lock()
            .unwrap()
            .insert("state-1".to_string(), pending("a", "https://app/cb", 1_000));
        assert_eq!(
            engine.pending_next("state-1").as_deref(),
            Some("/workspace")
        );
        assert!(engine.pending_next("state-1").is_some());
        assert!(engine.pending_next("missing").is_none());
    }

    #[test]
    fn sessions_respect_ttl_and_removal() {
        let (engine, clock) = engine_at(1_000);
        let session = engine.create_session(identity(), 10);
        assert_eq!(session.created_at, 1_000);
        assert_eq!(session.expires_at, 1_010);
        assert_eq!(session.id.len(), 64);
        assert!(session.id.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(engine.session(&session.id), Some(session.clone()));

        clock.store(1_011, Ordering::SeqCst);
        assert_eq!(engine.session(&session.id), None);

        let second = engine.create_session(identity(), 60);
        engine.remove_session(&second.id);
        assert_eq!(engine.session(&second.id), None);
    }

    #[test]
    fn purge_expired_clears_sessions_and_pending_logins() {
        let (engine, clock) = engine_at(1_000);
        let session = engine.create_session(identity(), 5);
        engine
            .pending
            .lock()
            .unwrap()
            .insert("state-1".to_string(), pending("a", "https://app/cb", 1_000));
        clock.store(2_000, Ordering::SeqCst);
        engine.purge_expired();
        assert_eq!(engine.session(&session.id), None);
        assert!(engine.pending.lock().unwrap().is_empty());
    }

    #[test]
    fn zero_ttl_session_is_never_returned() {
        let (engine, _) = engine_at(1_000);
        let session = engine.create_session(identity(), 0);
        assert_eq!(engine.session(&session.id), None);
    }

    #[test]
    fn unknown_provider_is_rejected_before_network() {
        let (engine, _) = engine_at(1_000);
        assert_eq!(
            engine.begin("missing", "https://app/cb", "/"),
            Err(AuthError::UnknownProvider("missing".to_string()))
        );
        assert_eq!(
            engine.complete("missing", "code", "state", "https://app/cb"),
            Err(AuthError::UnknownProvider("missing".to_string()))
        );
    }

    #[test]
    fn role_mapping_is_available_from_the_engine_module() {
        let provider = provider("a");
        assert!(Role::parse("viewer").unwrap().allows(Capability::Read));
        assert!(!Role::parse("viewer").unwrap().allows(Capability::Write));
        assert_eq!(crate::role_from_groups(&provider, &[]), None);
    }
}
