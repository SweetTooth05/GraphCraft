//! Role and capability model used by the platform middleware.

use serde::{Deserialize, Serialize};

use crate::provider::Provider;

/// A platform role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Full access, including platform administration.
    Admin,
    /// Can modify workspace data and run work, but cannot administer the platform.
    Editor,
    /// Can run work and use the agent, but cannot modify workspace data.
    Operator,
    /// Read-only access.
    Viewer,
}

impl Role {
    /// Parse a role name. Matching is case-insensitive and ignores surrounding
    /// whitespace.
    pub fn parse(s: &str) -> Option<Role> {
        match s.trim().to_ascii_lowercase().as_str() {
            "admin" => Some(Role::Admin),
            "editor" => Some(Role::Editor),
            "operator" => Some(Role::Operator),
            "viewer" => Some(Role::Viewer),
            _ => None,
        }
    }

    /// Stable lowercase name used in JSON and audit records.
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Editor => "editor",
            Role::Operator => "operator",
            Role::Viewer => "viewer",
        }
    }

    /// Whether this role may perform `capability`.
    ///
    /// | Role | Read | Write | Run | Agent | Admin |
    /// | --- | --- | --- | --- | --- | --- |
    /// | Admin | yes | yes | yes | yes | yes |
    /// | Editor | yes | yes | yes | yes | no |
    /// | Operator | yes | no | yes | yes | no |
    /// | Viewer | yes | no | no | no | no |
    pub fn allows(self, capability: Capability) -> bool {
        match self {
            Role::Admin => true,
            Role::Editor => !matches!(capability, Capability::Admin),
            Role::Operator => matches!(
                capability,
                Capability::Read | Capability::Run | Capability::Agent
            ),
            Role::Viewer => matches!(capability, Capability::Read),
        }
    }
}

/// An action a request may perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    /// Read workspace resources.
    Read,
    /// Create or modify workspace resources.
    Write,
    /// Run pipelines, flush streams and enqueue jobs.
    Run,
    /// Use the agent.
    Agent,
    /// Administer the platform.
    Admin,
}

/// Map identity-provider groups to a platform role.
///
/// The configured admin group wins over the editor group. Matching is
/// case-insensitive, and an absent or blank configured group never matches.
/// No match means the caller has no group-derived role.
pub fn role_from_groups(provider: &Provider, groups: &[String]) -> Option<Role> {
    if has_group(groups, provider.admin_group.as_deref()) {
        Some(Role::Admin)
    } else if has_group(groups, provider.editor_group.as_deref()) {
        Some(Role::Editor)
    } else {
        None
    }
}

fn has_group(groups: &[String], configured: Option<&str>) -> bool {
    let Some(configured) = configured else {
        return false;
    };
    let configured = configured.trim();
    if configured.is_empty() {
        return false;
    }
    groups
        .iter()
        .any(|group| group.trim().eq_ignore_ascii_case(configured))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::ProviderKind;

    fn provider() -> Provider {
        Provider {
            id: "okta".to_string(),
            label: "Okta".to_string(),
            kind: ProviderKind::Okta,
            issuer: "https://example.okta.com/oauth2/default".to_string(),
            client_id: "client".to_string(),
            client_secret_env: None,
            scopes: vec!["openid".to_string()],
            admin_group: Some("graphcraft-admins".to_string()),
            editor_group: Some("graphcraft-editors".to_string()),
        }
    }

    #[test]
    fn role_parse_and_as_str_round_trip() {
        for role in [Role::Admin, Role::Editor, Role::Operator, Role::Viewer] {
            assert_eq!(Role::parse(role.as_str()), Some(role));
            assert_eq!(
                Role::parse(&format!("  {}  ", role.as_str().to_uppercase())),
                Some(role)
            );
            let json = serde_json::to_value(role).unwrap();
            assert_eq!(json, role.as_str());
            assert_eq!(serde_json::from_value::<Role>(json).unwrap(), role);
        }
        assert_eq!(Role::parse("owner"), None);
        assert_eq!(Role::parse(""), None);
    }

    #[test]
    fn capability_matrix_is_exact() {
        let caps = [
            Capability::Read,
            Capability::Write,
            Capability::Run,
            Capability::Agent,
            Capability::Admin,
        ];
        for cap in caps {
            assert!(Role::Admin.allows(cap));
        }
        assert!(Role::Editor.allows(Capability::Read));
        assert!(Role::Editor.allows(Capability::Write));
        assert!(Role::Editor.allows(Capability::Run));
        assert!(Role::Editor.allows(Capability::Agent));
        assert!(!Role::Editor.allows(Capability::Admin));

        assert!(Role::Operator.allows(Capability::Read));
        assert!(!Role::Operator.allows(Capability::Write));
        assert!(Role::Operator.allows(Capability::Run));
        assert!(Role::Operator.allows(Capability::Agent));
        assert!(!Role::Operator.allows(Capability::Admin));

        assert!(Role::Viewer.allows(Capability::Read));
        assert!(!Role::Viewer.allows(Capability::Write));
        assert!(!Role::Viewer.allows(Capability::Run));
        assert!(!Role::Viewer.allows(Capability::Agent));
        assert!(!Role::Viewer.allows(Capability::Admin));
    }

    #[test]
    fn group_mapping_is_case_insensitive_and_admin_wins() {
        let provider = provider();
        assert_eq!(
            role_from_groups(&provider, &["GraphCraft-Admins".to_string()]),
            Some(Role::Admin)
        );
        assert_eq!(
            role_from_groups(&provider, &["graphcraft-editors".to_string()]),
            Some(Role::Editor)
        );
        assert_eq!(
            role_from_groups(
                &provider,
                &[
                    "GRAPH CRAFT EDITORS".to_string(),
                    "graphcraft-admins".to_string()
                ]
            ),
            Some(Role::Admin)
        );
        assert_eq!(
            role_from_groups(&provider, &["unrelated".to_string()]),
            None
        );
        assert_eq!(role_from_groups(&provider, &[]), None);
    }

    #[test]
    fn blank_or_absent_groups_do_not_match() {
        let mut provider = provider();
        provider.admin_group = Some("   ".to_string());
        provider.editor_group = None;
        assert_eq!(role_from_groups(&provider, &["   ".to_string()]), None);
    }
}
