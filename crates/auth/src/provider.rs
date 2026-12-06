//! Provider configuration and the public provider metadata returned to clients.

use serde::{Deserialize, Serialize};

use crate::error::AuthError;

/// The identity provider family.
///
/// The kind is mostly descriptive: every provider uses the same standards-based
/// OIDC discovery, PKCE and token-validation path. It is kept because clients
/// display different labels and some callers want to apply provider-specific
/// policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    /// Okta (including a custom authorization server).
    Okta,
    /// Microsoft Entra ID (Azure AD).
    Azure,
    /// Google Identity.
    Google,
    /// Any standards-compliant OpenID Connect provider.
    Oidc,
}

impl ProviderKind {
    /// The stable lowercase name used in configuration and JSON.
    pub fn as_str(self) -> &'static str {
        match self {
            ProviderKind::Okta => "okta",
            ProviderKind::Azure => "azure",
            ProviderKind::Google => "google",
            ProviderKind::Oidc => "oidc",
        }
    }
}

/// One configured OIDC provider.
///
/// `issuer` is the exact OpenID Provider issuer; discovery is fetched from
/// `<issuer>/.well-known/openid-configuration`. `client_secret_env` names the
/// environment variable containing the client secret and never contains the
/// secret itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provider {
    /// Stable provider id used in URLs and sessions.
    pub id: String,
    /// Human-readable name shown on the login screen.
    pub label: String,
    /// Provider family.
    pub kind: ProviderKind,
    /// OIDC issuer URL.
    pub issuer: String,
    /// OAuth client id.
    pub client_id: String,
    /// Environment variable holding the OAuth client secret, if this is a
    /// confidential client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret_env: Option<String>,
    /// Requested scopes. `openid` is always requested even if it is omitted.
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Group whose members receive [`crate::Role::Admin`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_group: Option<String>,
    /// Group whose members receive [`crate::Role::Editor`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor_group: Option<String>,
}

impl Provider {
    /// Public metadata for login-screen and `/api/auth/providers` responses.
    pub fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: self.id.clone(),
            label: self.label.clone(),
            kind: self.kind,
            issuer: self.issuer.clone(),
        }
    }

    /// Scopes to put in the authorization request.
    ///
    /// Empty configuration falls back to `openid profile email`; `openid` is
    /// inserted when a configured list omits it. Duplicates and empty entries
    /// are removed without changing the configured order.
    pub fn effective_scopes(&self) -> Vec<String> {
        let configured: Vec<String> = if self.scopes.is_empty() {
            ["openid", "profile", "email"]
                .iter()
                .map(|scope| (*scope).to_string())
                .collect()
        } else {
            self.scopes.clone()
        };

        let mut scopes: Vec<String> = Vec::with_capacity(configured.len() + 1);
        for scope in configured {
            let scope = scope.trim().to_string();
            if scope.is_empty() {
                continue;
            }
            if !scopes.iter().any(|seen| seen.eq_ignore_ascii_case(&scope)) {
                scopes.push(scope);
            }
        }
        if !scopes
            .iter()
            .any(|scope| scope.eq_ignore_ascii_case("openid"))
        {
            scopes.insert(0, "openid".to_string());
        }
        scopes
    }

    /// Check the fields required to perform a login.
    pub(crate) fn validate(&self) -> Result<(), AuthError> {
        if self.id.trim().is_empty() {
            return Err(AuthError::InvalidProvider(
                "id must not be empty".to_string(),
            ));
        }
        if self.client_id.trim().is_empty() {
            return Err(AuthError::InvalidProvider(format!(
                "provider {} has an empty client_id",
                self.id
            )));
        }
        let issuer = self.issuer.trim();
        if issuer.is_empty() {
            return Err(AuthError::InvalidProvider(format!(
                "provider {} has an empty issuer",
                self.id
            )));
        }
        if !(issuer.starts_with("https://") || issuer.starts_with("http://")) {
            return Err(AuthError::InvalidProvider(format!(
                "provider {} issuer must be an http(s) URL",
                self.id
            )));
        }
        if let Some(name) = &self.client_secret_env
            && name.trim().is_empty()
        {
            return Err(AuthError::InvalidProvider(format!(
                "provider {} has an empty client_secret_env",
                self.id
            )));
        }
        Ok(())
    }
}

/// Provider information safe for unauthenticated clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderInfo {
    /// Stable provider id.
    pub id: String,
    /// Human-readable label.
    pub label: String,
    /// Provider family.
    pub kind: ProviderKind,
    /// OIDC issuer URL.
    pub issuer: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn provider(kind: ProviderKind, scopes: Vec<String>) -> Provider {
        Provider {
            id: "p".to_string(),
            label: "Provider".to_string(),
            kind,
            issuer: "https://issuer.example".to_string(),
            client_id: "client".to_string(),
            client_secret_env: None,
            scopes,
            admin_group: None,
            editor_group: None,
        }
    }

    #[test]
    fn provider_kinds_use_lowercase_json() {
        for (text, kind) in [
            ("okta", ProviderKind::Okta),
            ("azure", ProviderKind::Azure),
            ("google", ProviderKind::Google),
            ("oidc", ProviderKind::Oidc),
        ] {
            let parsed: ProviderKind = serde_json::from_value(json!(text)).unwrap();
            assert_eq!(parsed, kind);
            assert_eq!(kind.as_str(), text);
            assert_eq!(serde_json::to_value(kind).unwrap(), json!(text));
        }
    }

    #[test]
    fn provider_deserializes_platform_config() {
        let provider: Provider = serde_json::from_value(json!({
            "id": "okta",
            "label": "Okta",
            "kind": "okta",
            "issuer": "https://company.okta.com/oauth2/default",
            "client_id": "abc",
            "client_secret_env": "OKTA_CLIENT_SECRET",
            "scopes": ["openid", "profile", "email", "groups"],
            "admin_group": "graphcraft-admins",
            "editor_group": "graphcraft-editors"
        }))
        .unwrap();
        assert_eq!(provider.kind, ProviderKind::Okta);
        assert_eq!(
            provider.client_secret_env.as_deref(),
            Some("OKTA_CLIENT_SECRET")
        );
        assert_eq!(provider.admin_group.as_deref(), Some("graphcraft-admins"));
        provider.validate().unwrap();
    }

    #[test]
    fn effective_scopes_add_openid_and_deduplicate() {
        let p = provider(
            ProviderKind::Oidc,
            vec![
                "profile".to_string(),
                "Profile".to_string(),
                "email".to_string(),
            ],
        );
        assert_eq!(p.effective_scopes(), vec!["openid", "profile", "email"]);

        let empty = provider(ProviderKind::Google, Vec::new());
        assert_eq!(empty.effective_scopes(), vec!["openid", "profile", "email"]);
    }

    #[test]
    fn provider_info_round_trips() {
        let p = provider(ProviderKind::Azure, vec!["openid".to_string()]);
        let info = p.info();
        assert_eq!(info.id, "p");
        assert_eq!(info.kind, ProviderKind::Azure);
        let value = serde_json::to_value(&info).unwrap();
        assert_eq!(value["kind"], "azure");
        let back: ProviderInfo = serde_json::from_value(value).unwrap();
        assert_eq!(back, info);
    }
}
