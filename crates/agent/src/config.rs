//! Persistent agent configuration and secret storage.
//!
//! `agent.json` holds everything except keys. `secrets.json` holds a flat
//! provider-id to key map, is written atomically and is chmod `0600` on Unix.

use crate::error::AgentError;
use crate::presets;
use crate::{ProviderConfig, nonempty};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const CONFIG_FILE: &str = "agent.json";
const SECRETS_FILE: &str = "secrets.json";
const DEFAULT_MAX_STEPS: usize = 8;
const DEFAULT_TEMPERATURE: f32 = 0.2;

/// Agent settings persisted in `<root>/agent.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentConfig {
    /// Id of the provider used by [`AgentConfig::resolve_key`] and the studio.
    #[serde(default)]
    pub active_provider: Option<String>,
    /// Configured providers, normally the presets plus user edits.
    #[serde(default = "default_providers")]
    pub providers: Vec<ProviderConfig>,
    /// Maximum model/tool rounds for one `run` call.
    #[serde(default = "default_max_steps")]
    pub max_steps: usize,
    /// Default sampling temperature for `run`.
    #[serde(default = "default_temperature")]
    pub temperature: f32,
}

fn default_max_steps() -> usize {
    DEFAULT_MAX_STEPS
}

fn default_temperature() -> f32 {
    DEFAULT_TEMPERATURE
}

fn default_providers() -> Vec<ProviderConfig> {
    presets().iter().map(ProviderConfig::from_preset).collect()
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            active_provider: None,
            providers: default_providers(),
            max_steps: DEFAULT_MAX_STEPS,
            temperature: DEFAULT_TEMPERATURE,
        }
    }
}

impl AgentConfig {
    /// Load `<root>/agent.json`, merging keys from `<root>/secrets.json`.
    ///
    /// A missing configuration yields the default preset list, so a fresh
    /// workspace can open settings immediately. Keys that appear in
    /// `agent.json` are deliberately ignored and removed from the in-memory
    /// config; only the secrets file populates [`ProviderConfig::api_key`].
    pub fn load(root: &Path) -> Result<AgentConfig, AgentError> {
        let path = root.join(CONFIG_FILE);
        let mut config = if path.exists() {
            let text = fs::read_to_string(&path)
                .map_err(|e| AgentError::Config(format!("cannot read {}: {e}", path.display())))?;
            serde_json::from_str::<AgentConfig>(&text)
                .map_err(|e| AgentError::Config(format!("invalid {}: {e}", path.display())))?
        } else {
            AgentConfig::default()
        };

        for provider in &mut config.providers {
            provider.api_key = None;
        }
        let secrets = read_secrets(root)?;
        for provider in &mut config.providers {
            if let Some(key) = secrets.get(&provider.id).filter(|k| nonempty(k)) {
                provider.api_key = Some(key.clone());
            }
        }
        Ok(config)
    }

    /// Write `<root>/agent.json` without keys and persist keys in
    /// `<root>/secrets.json`.
    ///
    /// `Some(non-empty)` stores a key, `Some("")` removes a stored key, and
    /// `None` leaves an existing stored key untouched. The agent file never
    /// contains an `api_key` field.
    pub fn save(&self, root: &Path) -> Result<(), AgentError> {
        fs::create_dir_all(root)
            .map_err(|e| AgentError::Io(format!("cannot create {}: {e}", root.display())))?;

        let mut plain = self.clone();
        let mut secrets = read_secrets(root)?;
        for provider in &mut plain.providers {
            match provider.api_key.take() {
                Some(key) if key.trim().is_empty() => {
                    secrets.remove(&provider.id);
                }
                Some(key) => {
                    secrets.insert(provider.id.clone(), key);
                }
                None => {}
            }
        }

        let config_path = root.join(CONFIG_FILE);
        let bytes = serde_json::to_vec_pretty(&plain).map_err(AgentError::from)?;
        atomic_write(&config_path, &bytes, false)?;

        let secrets_path = root.join(SECRETS_FILE);
        if !secrets.is_empty() || secrets_path.exists() {
            let bytes = serde_json::to_vec_pretty(&secrets).map_err(AgentError::from)?;
            atomic_write(&secrets_path, &bytes, true)?;
        }
        Ok(())
    }

    /// A JSON view safe to send to the studio: no keys, plus `has_key` and
    /// `key_env` flags for each provider.
    ///
    /// `has_key` is true when a key is held in memory or the configured
    /// environment variable is currently set, so the UI can show readiness
    /// without ever receiving the secret.
    pub fn masked(&self) -> Value {
        let providers: Vec<Value> = self
            .providers
            .iter()
            .map(|p| {
                let stored = p.api_key.as_deref().is_some_and(nonempty);
                let from_env = p
                    .api_key_env
                    .as_deref()
                    .map(|name| std::env::var(name).is_ok_and(|v| nonempty(&v)))
                    .unwrap_or(false);
                json!({
                    "id": p.id,
                    "label": p.label,
                    "kind": p.kind.as_str(),
                    "base_url": p.base_url,
                    "model": p.model,
                    "api_key_env": p.api_key_env,
                    "key_env": p.api_key_env,
                    "has_key": stored || from_env,
                    "headers": masked_headers(&p.headers),
                })
            })
            .collect();
        json!({
            "active_provider": self.active_provider,
            "providers": providers,
            "max_steps": self.max_steps,
            "temperature": self.temperature,
        })
    }

    /// Resolve the active provider's key.
    ///
    /// Precedence: the explicitly stored key (loaded from `secrets.json` or
    /// present in this value) wins, then the current value of
    /// `api_key_env`. If no active provider is set the first provider is used.
    pub fn resolve_key(&self, root: &Path) -> Option<String> {
        let provider = self.active()?;
        if let Some(key) = provider.api_key.as_deref().filter(|k| nonempty(k)) {
            return Some(key.to_string());
        }
        if let Ok(secrets) = read_secrets(root)
            && let Some(key) = secrets.get(&provider.id).filter(|k| nonempty(k))
        {
            return Some(key.clone());
        }
        provider
            .api_key_env
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .and_then(|name| std::env::var(name).ok())
            .filter(|value| nonempty(value))
    }

    fn active(&self) -> Option<&ProviderConfig> {
        match self.active_provider.as_deref() {
            Some(id) => self.providers.iter().find(|p| p.id == id),
            None => self.providers.first(),
        }
    }
}

fn masked_headers(headers: &[(String, String)]) -> Vec<Value> {
    headers
        .iter()
        .map(|(name, value)| {
            let sensitive = {
                let lower = name.to_ascii_lowercase();
                lower.contains("authorization")
                    || lower.contains("api-key")
                    || lower.contains("apikey")
                    || lower.contains("token")
                    || lower.contains("secret")
            };
            json!({
                "name": name,
                "value": if sensitive { "[redacted]" } else { value.as_str() },
            })
        })
        .collect()
}

fn read_secrets(root: &Path) -> Result<BTreeMap<String, String>, AgentError> {
    let path = root.join(SECRETS_FILE);
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let text = fs::read_to_string(&path)
        .map_err(|e| AgentError::Config(format!("cannot read {}: {e}", path.display())))?;
    let map: BTreeMap<String, String> = serde_json::from_str(&text)
        .map_err(|e| AgentError::Config(format!("invalid {}: {e}", path.display())))?;
    Ok(map
        .into_iter()
        .filter(|(_, value)| nonempty(value))
        .collect())
}

fn atomic_write(path: &Path, bytes: &[u8], private: bool) -> Result<(), AgentError> {
    #[cfg(not(unix))]
    let _ = private;
    let parent: PathBuf = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    fs::create_dir_all(&parent).map_err(AgentError::from)?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("graphcraft-agent");
    let tmp = parent.join(format!(".{name}.tmp-{}-{stamp}", std::process::id()));

    {
        let mut file = fs::File::create(&tmp).map_err(AgentError::from)?;
        file.write_all(bytes).map_err(AgentError::from)?;
        file.sync_all().map_err(AgentError::from)?;
    }

    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)).map_err(AgentError::from)?;
    }

    if fs::rename(&tmp, path).is_err() {
        // Windows cannot replace an existing file with rename; retry after
        // removing the destination. The content is still fully written first.
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).map_err(AgentError::from)?;
    }

    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(AgentError::from)?;
    }
    Ok(())
}

/// A minimal provider entry used by the crate's tests.
#[cfg(test)]
pub(crate) fn provider_for_test(
    id: &str,
    kind: crate::ProviderKind,
    base_url: &str,
    model: &str,
    env_var: Option<&str>,
) -> ProviderConfig {
    ProviderConfig {
        id: id.to_string(),
        label: id.to_string(),
        kind,
        base_url: base_url.to_string(),
        model: model.to_string(),
        api_key_env: env_var.map(str::to_string),
        api_key: None,
        headers: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProviderKind;

    fn test_config() -> AgentConfig {
        let mut config = AgentConfig {
            active_provider: Some("openai".into()),
            providers: vec![provider_for_test(
                "openai",
                ProviderKind::OpenAi,
                "https://api.openai.com/v1",
                "gpt-4o-mini",
                Some("GRAPHCRAFT_AGENT_TEST_OPENAI_KEY"),
            )],
            max_steps: 6,
            temperature: 0.1,
        };
        config.providers[0].api_key = Some("sk-unit-test-secret".into());
        config
    }

    #[test]
    fn save_load_masks_keys_and_persists_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let config = test_config();
        config.save(dir.path()).unwrap();

        let agent_json = fs::read_to_string(dir.path().join(CONFIG_FILE)).unwrap();
        assert!(!agent_json.contains("sk-unit-test-secret"), "{agent_json}");
        assert!(!agent_json.contains("\"api_key\""), "{agent_json}");

        let secrets_json = fs::read_to_string(dir.path().join(SECRETS_FILE)).unwrap();
        assert!(
            secrets_json.contains("sk-unit-test-secret"),
            "{secrets_json}"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.path().join(SECRETS_FILE))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        let loaded = AgentConfig::load(dir.path()).unwrap();
        assert_eq!(
            loaded.providers[0].api_key.as_deref(),
            Some("sk-unit-test-secret")
        );
        let masked = loaded.masked();
        assert!(masked.pointer("/providers/0/has_key") == Some(&json!(true)));
        assert_eq!(
            masked.pointer("/providers/0/key_env"),
            Some(&json!("GRAPHCRAFT_AGENT_TEST_OPENAI_KEY"))
        );
        let text = masked.to_string();
        assert!(!text.contains("sk-unit-test-secret"), "{text}");
        assert!(!text.contains("\"api_key\""), "{text}");
    }

    #[test]
    fn load_missing_config_returns_presets() {
        let dir = tempfile::tempdir().unwrap();
        let loaded = AgentConfig::load(dir.path()).unwrap();
        assert_eq!(loaded.providers.len(), presets().len());
        assert!(loaded.providers.iter().all(|p| p.api_key.is_none()));
        assert_eq!(loaded.max_steps, DEFAULT_MAX_STEPS);
    }

    #[test]
    fn resolve_key_prefers_stored_then_environment() {
        let dir = tempfile::tempdir().unwrap();
        let env_name = "GRAPHCRAFT_AGENT_TEST_RESOLVE_KEY";
        // SAFETY: the variable name is unique to this test process.
        unsafe { std::env::set_var(env_name, "env-key-value") };

        let mut config = AgentConfig {
            active_provider: Some("fake".into()),
            providers: vec![provider_for_test(
                "fake",
                ProviderKind::OpenAi,
                "http://localhost:1/v1",
                "m",
                Some(env_name),
            )],
            ..AgentConfig::default()
        };
        assert_eq!(
            config.resolve_key(dir.path()).as_deref(),
            Some("env-key-value")
        );

        config.providers[0].api_key = Some("stored-key-value".into());
        assert_eq!(
            config.resolve_key(dir.path()).as_deref(),
            Some("stored-key-value"),
            "an explicit stored key must win over the environment"
        );

        // SAFETY: same unique variable as above.
        unsafe { std::env::remove_var(env_name) };
        assert_eq!(
            config.resolve_key(dir.path()).as_deref(),
            Some("stored-key-value")
        );
        config.providers[0].api_key = None;
        assert_eq!(config.resolve_key(dir.path()), None);
    }

    #[test]
    fn save_does_not_leak_header_secrets_in_masked_output() {
        let mut config = test_config();
        config.providers[0]
            .headers
            .push(("Authorization".into(), "Bearer super-secret".into()));
        let masked = config.masked();
        let text = masked.to_string();
        assert!(!text.contains("super-secret"), "{text}");
        assert!(text.contains("[redacted]"), "{text}");
    }
}
