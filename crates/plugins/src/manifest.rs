//! Plugin manifest types and validation.
//!
//! The manifest is the only contract the host trusts. Everything the registry
//! and host does with a plugin — install, expose tools, pass secrets, choose an
//! entrypoint — starts with a valid [`PluginManifest`].

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::env::is_reserved_env_name;
use crate::error::{PluginError, PluginResult};

/// Maximum size of a `manifest.json` document (1 MiB). The full plugin tree
/// limit is enforced separately by the registry.
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

/// The three plugin shapes recognized by GraphCraft.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginKind {
    /// Pulls data from an external system (REST, OData, SQL, files, ...).
    Connector,
    /// Performs an operation or transformation.
    Tool,
    /// Describes how a visual should be rendered.
    Visual,
}

impl PluginKind {
    pub fn as_str(self) -> &'static str {
        match self {
            PluginKind::Connector => "connector",
            PluginKind::Tool => "tool",
            PluginKind::Visual => "visual",
        }
    }
}

impl fmt::Display for PluginKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for PluginKind {
    type Err = PluginError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "connector" => Ok(PluginKind::Connector),
            "tool" => Ok(PluginKind::Tool),
            "visual" => Ok(PluginKind::Visual),
            other => Err(PluginError::InvalidManifest(format!(
                "kind must be connector, tool or visual (got {other:?})"
            ))),
        }
    }
}

/// How to start a plugin process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entrypoint {
    /// Interpreter or executable. Bare names such as `python`/`node` are
    /// resolved through `PATH`; absolute paths are allowed.
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Optional working directory, relative to the installed plugin directory.
    /// Defaults to the plugin directory when absent. Must not be absolute or
    /// contain `..`.
    #[serde(default)]
    pub cwd: Option<String>,
}

impl Entrypoint {
    /// Directory to run in, relative to the installed plugin directory.
    pub fn relative_cwd(&self) -> &str {
        self.cwd.as_deref().unwrap_or(".")
    }
}

/// One tool contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginTool {
    /// Lowercase ASCII identifier: `[a-z0-9_]+`.
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// JSON Schema for the `args` object accepted by `tools/call`.
    #[serde(default = "default_schema")]
    pub input_schema: Value,
}

/// The contents of `manifest.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginManifest {
    /// `[a-z0-9][a-z0-9-_]*`, also the registry directory name.
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub kind: PluginKind,
    /// Declared permissions: `network`, `lake.read`, `lake.write`,
    /// `workspace.read`, `secrets:<key>`.
    #[serde(default)]
    pub capabilities: Vec<String>,
    pub entrypoint: Entrypoint,
    /// JSON Schema for the `context.config` object supplied by the operator.
    #[serde(default = "default_config_schema")]
    pub config_schema: Value,
    /// Environment name -> secret key. A matching `secrets:<key>` capability is
    /// mandatory.
    #[serde(default)]
    pub secret_env: BTreeMap<String, String>,
    #[serde(default)]
    pub tools: Vec<PluginTool>,
}

fn default_schema() -> Value {
    json!({ "type": "object" })
}

fn default_config_schema() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": true })
}

impl PluginManifest {
    /// Parse and validate a manifest document.
    pub fn from_json(text: &str) -> PluginResult<Self> {
        let manifest: Self = serde_json::from_str(text)
            .map_err(|error| PluginError::InvalidManifest(format!("manifest.json: {error}")))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Read `<dir>/manifest.json` and validate it.
    pub fn load_dir(dir: impl AsRef<Path>) -> PluginResult<Self> {
        let dir = dir.as_ref();
        let path = dir.join("manifest.json");
        let metadata = fs::metadata(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                PluginError::NotFound(format!("manifest.json in {}", dir.display()))
            } else {
                PluginError::Io(format!("inspect {}: {error}", path.display()))
            }
        })?;
        if !metadata.is_file() {
            return Err(PluginError::InvalidManifest(format!(
                "{} must be a regular file",
                path.display()
            )));
        }
        if metadata.len() > MAX_MANIFEST_BYTES {
            return Err(PluginError::LimitExceeded(format!(
                "{} is larger than {MAX_MANIFEST_BYTES} bytes",
                path.display()
            )));
        }
        let text = fs::read_to_string(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                PluginError::NotFound(format!("manifest.json in {}", dir.display()))
            } else {
                PluginError::Io(format!("read {}: {error}", path.display()))
            }
        })?;
        Self::from_json(&text)
    }

    pub fn to_json_pretty(&self) -> PluginResult<String> {
        serde_json::to_string_pretty(self)
            .map(|mut text| {
                text.push('\n');
                text
            })
            .map_err(PluginError::from)
    }

    pub fn tool(&self, name: &str) -> Option<&PluginTool> {
        self.tools.iter().find(|tool| tool.name == name)
    }

    pub fn has_capability(&self, capability: &str) -> bool {
        self.capabilities
            .iter()
            .any(|candidate| candidate == capability)
    }

    /// Secret keys mentioned by `secrets:<key>` capabilities.
    pub fn declared_secret_keys(&self) -> Vec<&str> {
        self.capabilities
            .iter()
            .filter_map(|capability| secret_key_from_capability(capability))
            .collect()
    }

    /// Validate every rule the platform relies on.
    pub fn validate(&self) -> PluginResult<()> {
        validate_plugin_id(&self.id)?;
        require_non_empty("name", &self.name)?;
        require_non_empty("version", &self.version)?;
        require_non_empty("description", &self.description)?;

        for (index, capability) in self.capabilities.iter().enumerate() {
            if !is_allowed_capability(capability) {
                return Err(PluginError::InvalidManifest(format!(
                    "capabilities[{index}]: unknown capability {capability:?}; allowed: \
                     network, lake.read, lake.write, workspace.read, secrets:<key>"
                )));
            }
        }

        if self.entrypoint.command.trim().is_empty() {
            return Err(PluginError::InvalidManifest(
                "entrypoint.command must not be empty".to_string(),
            ));
        }
        validate_command(&self.entrypoint.command)?;
        if let Some(cwd) = &self.entrypoint.cwd {
            validate_cwd(cwd)?;
        }

        let mut tool_names = HashSet::new();
        for (index, tool) in self.tools.iter().enumerate() {
            if !is_valid_tool_name(&tool.name) {
                return Err(PluginError::InvalidManifest(format!(
                    "tools[{index}].name must match [a-z0-9_]+ (got {:?})",
                    tool.name
                )));
            }
            if !tool_names.insert(tool.name.as_str()) {
                return Err(PluginError::InvalidManifest(format!(
                    "duplicate tool name {:?}",
                    tool.name
                )));
            }
            if !tool.input_schema.is_object() && !tool.input_schema.is_boolean() {
                return Err(PluginError::InvalidManifest(format!(
                    "tools[{index}].input_schema must be a JSON Schema object"
                )));
            }
        }

        let mut env_names = HashSet::new();
        for (env_name, secret_key) in &self.secret_env {
            if !is_valid_env_name(env_name) {
                return Err(PluginError::InvalidManifest(format!(
                    "secret_env key {env_name:?} is not a valid environment variable name"
                )));
            }
            let folded = env_name.to_ascii_uppercase();
            if !env_names.insert(folded) {
                return Err(PluginError::InvalidManifest(format!(
                    "secret_env contains {env_name:?} more than once (environment names are \
                     case-insensitive on Windows)"
                )));
            }
            if is_reserved_env_name(env_name) {
                return Err(PluginError::InvalidManifest(format!(
                    "secret_env key {env_name:?} is reserved by the host"
                )));
            }
            if secret_key.trim().is_empty() {
                return Err(PluginError::InvalidManifest(format!(
                    "secret_env[{env_name:?}] must name a non-empty secret key"
                )));
            }
            if !is_valid_secret_key(secret_key) {
                return Err(PluginError::InvalidManifest(format!(
                    "secret_env[{env_name:?}] secret key {secret_key:?} must match \
                     [A-Za-z0-9_.-]+"
                )));
            }
            let capability = format!("secrets:{secret_key}");
            if !self.has_capability(&capability) {
                return Err(PluginError::InvalidManifest(format!(
                    "secret_env[{env_name:?}] uses secret {secret_key:?} but capability \
                     {capability:?} is not declared"
                )));
            }
        }

        Ok(())
    }
}

fn require_non_empty(field: &str, value: &str) -> PluginResult<()> {
    if value.trim().is_empty() {
        return Err(PluginError::InvalidManifest(format!(
            "{field} must not be empty"
        )));
    }
    Ok(())
}

/// `[a-z0-9][a-z0-9-_]*`. The id doubles as the registry directory name, so it
/// must never contain path separators or `.`/`..` path components.
pub fn validate_plugin_id(id: &str) -> PluginResult<()> {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return Err(PluginError::InvalidPluginId(
            "must not be empty; expected [a-z0-9][a-z0-9-_]*".to_string(),
        ));
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return Err(PluginError::InvalidPluginId(format!(
            "{id:?} must start with a lowercase ASCII letter or digit"
        )));
    }
    if let Some(bad) = chars
        .find(|ch| !(ch.is_ascii_lowercase() || ch.is_ascii_digit() || *ch == '-' || *ch == '_'))
    {
        return Err(PluginError::InvalidPluginId(format!(
            "{id:?} contains {bad:?}; expected [a-z0-9][a-z0-9-_]*"
        )));
    }
    Ok(())
}

pub fn is_valid_plugin_id(id: &str) -> bool {
    validate_plugin_id(id).is_ok()
}

/// `[a-z0-9_]+`.
pub fn is_valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
}

fn is_valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// Secret key grammar used by `secrets:<key>`. Keeping it narrow makes secret
/// names safe to put in environment variables and manifests.
pub fn is_valid_secret_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
}

pub fn secret_key_from_capability(capability: &str) -> Option<&str> {
    let key = capability.strip_prefix("secrets:")?;
    is_valid_secret_key(key).then_some(key)
}

/// Capability strings the platform understands. Anything else is rejected at
/// install time so a typo cannot silently grant a plugin nothing.
pub fn is_allowed_capability(capability: &str) -> bool {
    matches!(
        capability,
        "network" | "lake.read" | "lake.write" | "workspace.read"
    ) || secret_key_from_capability(capability).is_some()
}

fn validate_command(command: &str) -> PluginResult<()> {
    let path = Path::new(command);
    if path.is_absolute() {
        return Ok(());
    }
    for component in path.components() {
        match component {
            Component::ParentDir => {
                return Err(PluginError::InvalidManifest(format!(
                    "entrypoint.command {command:?} must not contain '..'"
                )));
            }
            Component::Prefix(_) | Component::RootDir => {
                return Err(PluginError::InvalidManifest(format!(
                    "entrypoint.command {command:?} must be absolute or a bare executable name"
                )));
            }
            _ => {}
        }
    }
    Ok(())
}

fn validate_cwd(cwd: &str) -> PluginResult<()> {
    if cwd.trim().is_empty() {
        return Err(PluginError::InvalidManifest(
            "entrypoint.cwd must not be empty when present; omit it to use the plugin directory"
                .to_string(),
        ));
    }
    let path = Path::new(cwd);
    if path.is_absolute() {
        return Err(PluginError::InvalidManifest(format!(
            "entrypoint.cwd {cwd:?} must be relative to the plugin directory"
        )));
    }
    for component in path.components() {
        match component {
            Component::ParentDir => {
                return Err(PluginError::InvalidManifest(format!(
                    "entrypoint.cwd {cwd:?} must not contain '..'"
                )));
            }
            Component::Prefix(_) | Component::RootDir => {
                return Err(PluginError::InvalidManifest(format!(
                    "entrypoint.cwd {cwd:?} must be relative to the plugin directory"
                )));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Resolve and check a manifest cwd against an installed plugin directory.
///
/// Used by the host immediately before spawn as defence in depth: even if a
/// directory was edited by hand after install, a symlink or traversal cannot
/// move execution outside the plugin directory.
pub(crate) fn resolve_plugin_cwd(plugin_dir: &Path, cwd: Option<&str>) -> PluginResult<PathBuf> {
    validate_cwd(cwd.unwrap_or("."))?;
    let candidate = plugin_dir.join(cwd.unwrap_or("."));
    let canonical_plugin = fs::canonicalize(plugin_dir).map_err(|error| {
        PluginError::Process(format!(
            "plugin directory {} is unavailable: {error}",
            plugin_dir.display()
        ))
    })?;
    let canonical_cwd = fs::canonicalize(&candidate).map_err(|error| {
        PluginError::Process(format!(
            "entrypoint.cwd {} is unavailable: {error}",
            candidate.display()
        ))
    })?;
    if !canonical_cwd.starts_with(&canonical_plugin) {
        return Err(PluginError::UnsafePath(format!(
            "entrypoint.cwd {} escapes the plugin directory",
            candidate.display()
        )));
    }
    if !canonical_cwd.is_dir() {
        return Err(PluginError::Process(format!(
            "entrypoint.cwd {} is not a directory",
            canonical_cwd.display()
        )));
    }
    Ok(canonical_cwd)
}
