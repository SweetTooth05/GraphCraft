//! The authenticated identity and the server-side session record.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::AuthError;
use crate::provider::Provider;

/// Claims that describe one authenticated person.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    /// Stable subject identifier from the provider (`sub`).
    pub subject: String,
    /// Primary email address.
    pub email: String,
    /// Display name.
    pub name: String,
    /// Optional avatar URL.
    pub picture: Option<String>,
    /// Normalised group, role and directory-role identifiers.
    pub groups: Vec<String>,
    /// Provider id that authenticated this identity.
    pub provider: String,
    /// Verified ID-token claims.
    pub claims: Value,
}

/// An opaque, server-side login session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// Opaque session id. Only the holder of this value can use the session.
    pub id: String,
    /// Authenticated identity.
    pub identity: Identity,
    /// Creation time, Unix seconds.
    pub created_at: i64,
    /// Expiry time, Unix seconds.
    pub expires_at: i64,
}

const EMAIL_CLAIMS: &[&str] = &["email", "preferred_username", "upn"];
const NAME_CLAIMS: &[&str] = &["name", "display_name", "preferred_username"];
const PICTURE_CLAIMS: &[&str] = &["picture", "avatar_url"];
const GROUP_CLAIMS: &[&str] = &["groups", "roles", "wids"];

/// True when the ID token does not carry enough profile data to build an
/// identity without a UserInfo call.
pub(crate) fn needs_userinfo(claims: &Value) -> bool {
    first_claim_string(claims, EMAIL_CLAIMS).is_none()
        || first_claim_string(claims, NAME_CLAIMS).is_none()
        || !has_group_claim(claims)
}

/// True when any group-bearing claim is present with a usable shape. An empty
/// array still counts as present: the provider answered, the user simply has
/// no groups.
fn has_group_claim(claims: &Value) -> bool {
    GROUP_CLAIMS.iter().any(|key| {
        matches!(
            claims.get(*key),
            Some(Value::String(_)) | Some(Value::Array(_))
        )
    })
}

/// Build an identity from verified ID-token claims and optional UserInfo data.
///
/// UserInfo only fills gaps; values already present in the ID token win.
/// Microsoft `wids` and application `roles` are merged into `groups` alongside
/// the standard `groups` claim.
pub(crate) fn identity_from_claims(
    provider: &Provider,
    claims: &Value,
    userinfo: Option<&Value>,
) -> Result<Identity, AuthError> {
    let subject = claims
        .get("sub")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|subject| !subject.is_empty())
        .ok_or_else(|| AuthError::MissingClaim("sub".to_string()))?
        .to_string();

    if let Some(info) = userinfo
        && let Some(userinfo_subject) = info.get("sub").and_then(Value::as_str)
        && userinfo_subject != subject.as_str()
    {
        return Err(AuthError::InvalidToken(
            "UserInfo subject does not match the ID token".to_string(),
        ));
    }

    let email = first_claim_string(claims, EMAIL_CLAIMS)
        .or_else(|| userinfo.and_then(|info| first_claim_string(info, EMAIL_CLAIMS)))
        .unwrap_or_else(|| subject.clone());

    let name = first_claim_string(claims, NAME_CLAIMS)
        .or_else(|| userinfo.and_then(|info| first_claim_string(info, NAME_CLAIMS)))
        .unwrap_or_else(|| email.clone());

    let picture = first_claim_string(claims, PICTURE_CLAIMS)
        .or_else(|| userinfo.and_then(|info| first_claim_string(info, PICTURE_CLAIMS)));

    let mut groups = groups_from_claims(claims);
    if let Some(info) = userinfo {
        for group in groups_from_claims(info) {
            if !groups.contains(&group) {
                groups.push(group);
            }
        }
    }

    Ok(Identity {
        subject,
        email,
        name,
        picture,
        groups,
        provider: provider.id.clone(),
        claims: claims.clone(),
    })
}

/// Collect string values from `groups`, `roles` and `wids`.
///
/// Providers are inconsistent about whether these are arrays or a single
/// string, so both forms are accepted. Non-string values are ignored.
pub(crate) fn groups_from_claims(claims: &Value) -> Vec<String> {
    let mut groups = Vec::new();
    for key in GROUP_CLAIMS {
        let Some(value) = claims.get(*key) else {
            continue;
        };
        push_groups(value, &mut groups);
    }
    groups
}

fn push_groups(value: &Value, groups: &mut Vec<String>) {
    match value {
        Value::String(group) => push_group(group, groups),
        Value::Array(items) => {
            for item in items {
                if let Some(group) = item.as_str() {
                    push_group(group, groups);
                }
            }
        }
        _ => {}
    }
}

fn push_group(group: &str, groups: &mut Vec<String>) {
    let group = group.trim();
    if !group.is_empty() && !groups.iter().any(|seen| seen == group) {
        groups.push(group.to_string());
    }
}

fn first_claim_string(value: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(text) = value
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            return Some(text.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::ProviderKind;
    use serde_json::json;

    fn provider() -> Provider {
        Provider {
            id: "azure".to_string(),
            label: "Entra".to_string(),
            kind: ProviderKind::Azure,
            issuer: "https://login.microsoftonline.com/tenant/v2.0".to_string(),
            client_id: "client".to_string(),
            client_secret_env: None,
            scopes: vec!["openid".to_string()],
            admin_group: None,
            editor_group: None,
        }
    }

    #[test]
    fn groups_are_normalised_from_all_known_claims() {
        let claims = json!({
            "groups": ["engineering", "engineering"],
            "roles": ["App.Admin"],
            "wids": "directory-role-id"
        });
        assert_eq!(
            groups_from_claims(&claims),
            vec!["engineering", "App.Admin", "directory-role-id"]
        );
    }

    #[test]
    fn identity_fills_gaps_from_userinfo() {
        let claims = json!({
            "sub": "subject-1",
            "email": "user@example.com",
            "groups": ["group-a"]
        });
        let userinfo = json!({
            "name": "User One",
            "picture": "https://example.com/avatar.png",
            "groups": ["group-b"],
            "roles": ["Editor"]
        });
        let identity = identity_from_claims(&provider(), &claims, Some(&userinfo)).unwrap();
        assert_eq!(identity.subject, "subject-1");
        assert_eq!(identity.email, "user@example.com");
        assert_eq!(identity.name, "User One");
        assert_eq!(
            identity.picture.as_deref(),
            Some("https://example.com/avatar.png")
        );
        assert_eq!(identity.groups, vec!["group-a", "group-b", "Editor"]);
        assert_eq!(identity.provider, "azure");
        assert_eq!(identity.claims["sub"], "subject-1");
    }

    #[test]
    fn identity_falls_back_to_subject_for_missing_profile_fields() {
        let claims = json!({"sub": "subject-1"});
        assert!(needs_userinfo(&claims));
        let identity = identity_from_claims(&provider(), &claims, None).unwrap();
        assert_eq!(identity.email, "subject-1");
        assert_eq!(identity.name, "subject-1");
        assert!(identity.groups.is_empty());
    }

    #[test]
    fn empty_groups_claim_does_not_require_userinfo() {
        let claims = json!({
            "sub": "subject-1",
            "email": "user@example.com",
            "name": "User",
            "groups": []
        });
        assert!(!needs_userinfo(&claims));
    }

    #[test]
    fn userinfo_subject_must_match_the_id_token() {
        let claims = json!({"sub": "subject-1"});
        let userinfo = json!({"sub": "subject-2", "name": "Other"});
        assert_eq!(
            identity_from_claims(&provider(), &claims, Some(&userinfo)),
            Err(AuthError::InvalidToken(
                "UserInfo subject does not match the ID token".to_string()
            ))
        );
    }
}
