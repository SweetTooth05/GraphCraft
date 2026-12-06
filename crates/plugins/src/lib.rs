//! GraphCraft plugin SDK: manifests, an on-disk registry, a scaffold generator
//! and the out-of-process JSON-RPC host.
//!
//! A plugin is a directory with a `manifest.json` and a runnable entrypoint. The
//! host starts one process per tool call, speaks newline-delimited JSON-RPC 2.0
//! over stdin/stdout, passes a minimal environment plus only the secrets the
//! manifest declares, and enforces a wall-clock timeout.
//!
//! The main entry points are [`PluginRegistry`] for installation and lifecycle,
//! [`call_tool`] for invocation, [`PluginManifest`] for validation, and
//! [`GUIDE`] — the agent-facing skill document for authoring new plugins.
//!
//! ```no_run
//! use std::time::Duration;
//! use graphcraft_plugins::{call_tool, HostContext, PluginRegistry};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let registry = PluginRegistry::open("plugins")?;
//! let plugin = registry.install(std::path::Path::new("examples/rest_connector"))?;
//! let context = HostContext::new("demo", "lake", "you@example.com");
//! let rows = call_tool(
//!     &plugin,
//!     "fetch_json",
//!     &serde_json::json!({ "url": "https://example.com/api" }),
//!     &context,
//!     Duration::from_secs(20),
//! )?;
//! # let _ = rows;
//! # Ok(())
//! # }
//! ```

pub mod env;
pub mod error;
pub mod host;
pub mod manifest;
pub mod registry;
mod scaffold;

pub use error::{PluginError, PluginResult};
pub use host::{HostContext, call_tool, plugin_environment, plugin_working_directory};
pub use manifest::{
    Entrypoint, MAX_MANIFEST_BYTES, PluginKind, PluginManifest, PluginTool, is_allowed_capability,
    is_valid_plugin_id, is_valid_tool_name, secret_key_from_capability, validate_plugin_id,
};
pub use registry::{
    InstalledPlugin, MAX_PLUGIN_BYTES, MAX_PLUGIN_DEPTH, MAX_PLUGIN_DIRS, MAX_PLUGIN_FILE_BYTES,
    MAX_PLUGIN_FILES, PluginRegistry,
};

/// Agent-facing skill document for building GraphCraft plugins.
pub const GUIDE: &str = include_str!("../GUIDE.md");

/// Name of the tool a plugin contributes to the agent.
///
/// Valid plugin ids and tool names are preserved exactly:
/// `plugin_tool_name("sap-odata", "fetch_rows") == "plugin__sap-odata__fetch_rows"`.
/// Characters that are not safe in a tool name (`[A-Za-z0-9_-]`) are replaced
/// with `_` as a defensive measure for hand-written or legacy ids.
pub fn plugin_tool_name(plugin_id: &str, tool: &str) -> String {
    format!(
        "plugin__{}__{}",
        sanitize_tool_component(plugin_id),
        sanitize_tool_component(tool)
    )
}

fn sanitize_tool_component(value: &str) -> String {
    let mut sanitized: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' || character == '-' {
                character
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() {
        sanitized.push('_');
    }
    sanitized
}
