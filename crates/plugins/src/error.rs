//! Error type shared by the manifest, registry, scaffolder and host.

use std::fmt;

/// Everything that can go wrong while validating, installing or running a
/// GraphCraft plugin.
///
/// The variants are deliberately string-carrying: this crate is on the edge of
/// a process boundary, so the useful information is usually the human-readable
/// context (which file, which tool, what the plugin printed) rather than a
/// structured OS error. Callers can pattern match on the variant when they need
/// to distinguish "not installed" from "the plugin misbehaved".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginError {
    /// A filesystem operation failed.
    Io(String),
    /// JSON could not be parsed or serialised.
    Json(String),
    /// The manifest is syntactically valid JSON but violates the contract.
    InvalidManifest(String),
    /// A plugin id does not match `[a-z0-9][a-z0-9-_]*`.
    InvalidPluginId(String),
    /// The requested plugin or tool does not exist.
    NotFound(String),
    /// The install source is not a directory, or is otherwise unusable.
    InvalidSource(String),
    /// Scaffolding would overwrite an existing directory.
    AlreadyExists(String),
    /// A path escaped the plugin/source directory, or was a symlink/reparse
    /// point. The registry never follows links while installing.
    UnsafePath(String),
    /// A plugin tree (or a file in it) exceeded the registry limits.
    LimitExceeded(String),
    /// The plugin violated the stdio JSON-RPC protocol.
    Protocol(String),
    /// The wall-clock call timeout expired; the child was killed.
    Timeout(String),
    /// The entrypoint could not be spawned, or its pipes failed.
    Process(String),
    /// A declared secret is not available in the host context.
    Secret(String),
    /// The plugin is installed but disabled.
    Disabled(String),
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PluginError::Io(msg) => write!(f, "plugin I/O error: {msg}"),
            PluginError::Json(msg) => write!(f, "plugin JSON error: {msg}"),
            PluginError::InvalidManifest(msg) => write!(f, "invalid plugin manifest: {msg}"),
            PluginError::InvalidPluginId(msg) => write!(f, "invalid plugin id: {msg}"),
            PluginError::NotFound(msg) => write!(f, "not found: {msg}"),
            PluginError::InvalidSource(msg) => write!(f, "invalid plugin source: {msg}"),
            PluginError::AlreadyExists(msg) => write!(f, "already exists: {msg}"),
            PluginError::UnsafePath(msg) => write!(f, "unsafe plugin path: {msg}"),
            PluginError::LimitExceeded(msg) => write!(f, "plugin limit exceeded: {msg}"),
            PluginError::Protocol(msg) => write!(f, "plugin protocol error: {msg}"),
            PluginError::Timeout(msg) => write!(f, "plugin timeout: {msg}"),
            PluginError::Process(msg) => write!(f, "plugin process error: {msg}"),
            PluginError::Secret(msg) => write!(f, "plugin secret error: {msg}"),
            PluginError::Disabled(msg) => write!(f, "plugin is disabled: {msg}"),
        }
    }
}

impl std::error::Error for PluginError {}

impl From<std::io::Error> for PluginError {
    fn from(value: std::io::Error) -> Self {
        PluginError::Io(value.to_string())
    }
}

impl From<serde_json::Error> for PluginError {
    fn from(value: serde_json::Error) -> Self {
        PluginError::Json(value.to_string())
    }
}

/// Convenience alias used throughout the crate.
pub type PluginResult<T> = Result<T, PluginError>;
