//! JSON-RPC stdio host.
//!
//! One `call_tool` = one process. The host sends:
//!
//! ```text
//! {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocol":1,"context":{...}}}
//! {"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"...","args":{...},"context":{...}}}
//! ```
//!
//! and reads one newline-delimited response after each request. Anything the
//! plugin writes to stdout that is not a JSON-RPC response is a protocol error;
//! diagnostics belong on stderr, which is captured for error messages. A
//! wall-clock deadline covers spawn, initialize and the call; on expiry the
//! child is killed and reaped.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::env::{is_preserved_env_name, is_reserved_env_name};
use crate::error::{PluginError, PluginResult};
use crate::manifest::resolve_plugin_cwd;
use crate::registry::InstalledPlugin;

const MAX_STDERR_BYTES: usize = 16 * 1024;
const STDERR_IN_ERROR_BYTES: usize = 2_000;
const EXIT_GRACE: Duration = Duration::from_millis(500);

/// Per-call context handed to the plugin. Secrets are only those the caller
/// chose to provide; [`call_tool`] narrows them again to the keys declared by
/// `secrets:<key>` capabilities before anything reaches the child process.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostContext {
    pub workspace: String,
    pub lake_root: String,
    pub user: String,
    #[serde(default)]
    pub config: Value,
    #[serde(default)]
    pub secrets: BTreeMap<String, String>,
}

impl HostContext {
    /// Convenience constructor for tests and embedding.
    pub fn new(
        workspace: impl Into<String>,
        lake_root: impl Into<String>,
        user: impl Into<String>,
    ) -> Self {
        Self {
            workspace: workspace.into(),
            lake_root: lake_root.into(),
            user: user.into(),
            config: Value::Object(Map::new()),
            secrets: BTreeMap::new(),
        }
    }
}

/// Compute the child environment for a plugin call.
///
/// The platform environment is not inherited wholesale: only
/// [`crate::env::PRESERVED_ENV_NAMES`] pass through, then the `GRAPHCRAFT_*`
/// context and the secrets declared by the manifest. A manifest secret without
/// a matching `secrets:<key>` capability, or a declared secret that is absent
/// from `context.secrets`, is an error rather than an empty value.
///
/// This function is public so operators and tests can inspect exactly what a
/// plugin will see without starting a process.
pub fn plugin_environment(
    plugin: &InstalledPlugin,
    context: &HostContext,
) -> PluginResult<Vec<(String, String)>> {
    let manifest = &plugin.manifest;
    let mut environment: BTreeMap<String, (String, String)> = BTreeMap::new();

    for (name, value) in std::env::vars_os() {
        let name = name.to_string_lossy().into_owned();
        if is_preserved_env_name(&name) {
            let canonical = name.to_ascii_uppercase();
            environment.insert(
                canonical.clone(),
                (canonical, value.to_string_lossy().into_owned()),
            );
        }
    }

    for (env_name, secret_key) in &manifest.secret_env {
        if is_reserved_env_name(env_name) {
            return Err(PluginError::InvalidManifest(format!(
                "secret_env key {env_name:?} is reserved by the host"
            )));
        }
        if !crate::manifest::is_valid_secret_key(secret_key) {
            return Err(PluginError::InvalidManifest(format!(
                "secret_env[{env_name:?}] has invalid secret key {secret_key:?}"
            )));
        }
        let capability = format!("secrets:{secret_key}");
        if !manifest.has_capability(&capability) {
            return Err(PluginError::InvalidManifest(format!(
                "secret_env[{env_name:?}] requires capability {capability:?}, which is not declared"
            )));
        }
        let Some(secret) = context.secrets.get(secret_key) else {
            return Err(PluginError::Secret(format!(
                "plugin {} requires secret {secret_key:?} (environment {env_name}), but it is \
                 not available in the host context",
                manifest.id
            )));
        };
        environment.insert(
            env_name.to_ascii_uppercase(),
            (env_name.clone(), secret.clone()),
        );
    }

    environment.insert(
        "GRAPHCRAFT_WORKSPACE".to_string(),
        (
            "GRAPHCRAFT_WORKSPACE".to_string(),
            context.workspace.clone(),
        ),
    );
    environment.insert(
        "GRAPHCRAFT_LAKE_ROOT".to_string(),
        (
            "GRAPHCRAFT_LAKE_ROOT".to_string(),
            context.lake_root.clone(),
        ),
    );
    environment.insert(
        "GRAPHCRAFT_USER".to_string(),
        ("GRAPHCRAFT_USER".to_string(), context.user.clone()),
    );
    environment.insert(
        "GRAPHCRAFT_PLUGIN_ID".to_string(),
        ("GRAPHCRAFT_PLUGIN_ID".to_string(), manifest.id.clone()),
    );

    Ok(environment.into_values().collect())
}

/// Invoke one tool on one plugin.
///
/// The plugin must be enabled and the tool must be declared in the manifest.
/// `timeout` is a wall-clock budget for the whole exchange. On timeout or any
/// protocol failure the child process is killed and reaped before this function
/// returns.
pub fn call_tool(
    plugin: &InstalledPlugin,
    tool: &str,
    args: &Value,
    context: &HostContext,
    timeout: Duration,
) -> PluginResult<Value> {
    if !plugin.enabled {
        return Err(PluginError::Disabled(plugin.manifest.id.clone()));
    }
    if timeout.is_zero() {
        return Err(PluginError::Timeout(
            "timeout must be greater than zero".to_string(),
        ));
    }
    if plugin.manifest.tool(tool).is_none() {
        return Err(PluginError::NotFound(format!(
            "plugin {} has no tool {tool:?}",
            plugin.manifest.id
        )));
    }

    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| PluginError::Timeout(format!("timeout {timeout:?} is too large")))?;

    let plugin_dir = fs::canonicalize(&plugin.path).map_err(|error| {
        PluginError::Process(format!(
            "plugin directory {} is unavailable: {error}",
            plugin.path
        ))
    })?;
    if !plugin_dir.is_dir() {
        return Err(PluginError::Process(format!(
            "plugin path {} is not a directory",
            plugin.path
        )));
    }
    let cwd = resolve_plugin_cwd(&plugin_dir, plugin.manifest.entrypoint.cwd.as_deref())?;
    let program = resolve_program(&plugin_dir, &plugin.manifest.entrypoint.command)?;
    let program_label = program.to_string_lossy().into_owned();
    let environment = plugin_environment(plugin, context)?;
    // Only secrets covered by a `secrets:<key>` capability are forwarded at all,
    // including inside the JSON context. The platform may hand the host a wider
    // secret map; the plugin never sees undeclared keys.
    let declared_secrets: std::collections::BTreeSet<&str> =
        plugin.manifest.declared_secret_keys().into_iter().collect();
    let mut payload = context.clone();
    payload
        .secrets
        .retain(|key, _| declared_secrets.contains(key.as_str()));
    let context_value = serde_json::to_value(&payload)
        .map_err(|error| PluginError::Json(format!("serialize host context: {error}")))?;

    let mut command = Command::new(&program);
    command
        .args(&plugin.manifest.entrypoint.args)
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_clear();
    for (name, value) in environment {
        command.env(name, value);
    }

    let child = command.spawn().map_err(|error| {
        PluginError::Process(format!(
            "failed to start {program_label:?} in {}: {error}",
            cwd.display()
        ))
    })?;
    let mut child = KillGuard::new(child);

    if Instant::now() >= deadline {
        return Err(PluginError::Timeout(format!(
            "plugin {} did not start within {timeout:?}",
            plugin.manifest.id
        )));
    }

    let mut stdin = child
        .child_mut()
        .stdin
        .take()
        .ok_or_else(|| PluginError::Process("plugin stdin was not piped".to_string()))?;
    let stdout = child
        .child_mut()
        .stdout
        .take()
        .ok_or_else(|| PluginError::Process("plugin stdout was not piped".to_string()))?;
    let stderr = child
        .child_mut()
        .stderr
        .take()
        .ok_or_else(|| PluginError::Process("plugin stderr was not piped".to_string()))?;

    let stderr_text = Arc::new(Mutex::new(String::new()));
    spawn_stderr_reader(stderr, Arc::clone(&stderr_text));
    let responses = spawn_stdout_reader(stdout);

    stdin = write_request(
        stdin,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocol": 1,
                "context": context_value.clone(),
            }
        }),
        deadline,
        &stderr_text,
    )?;
    let initialized = read_response(&responses, deadline, &json!(1), &stderr_text)?;
    validate_initialize(&initialized, &plugin.manifest.id)?;

    stdin = write_request(
        stdin,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": tool,
                "args": args,
                "context": context_value,
            }
        }),
        deadline,
        &stderr_text,
    )?;
    let result = read_response(&responses, deadline, &json!(2), &stderr_text)?;

    // Close stdin first: a well-behaved plugin sees EOF and exits. Give it a
    // short grace period, then kill so a lingering process cannot leak.
    drop(stdin);
    let grace = deadline
        .saturating_duration_since(Instant::now())
        .min(EXIT_GRACE);
    child.shutdown(grace);

    Ok(unwrap_content(result))
}

fn unwrap_content(result: Value) -> Value {
    if let Value::Object(object) = &result
        && let Some(content) = object.get("content")
    {
        return content.clone();
    }
    result
}

fn validate_initialize(result: &Value, plugin_id: &str) -> PluginResult<()> {
    let object = result.as_object().ok_or_else(|| {
        PluginError::Protocol(format!(
            "initialize result from plugin {plugin_id} must be a JSON object"
        ))
    })?;
    let protocol = object.get("protocol").and_then(Value::as_u64);
    if protocol != Some(1) {
        return Err(PluginError::Protocol(format!(
            "plugin {plugin_id} initialize result has protocol {:?}; expected 1",
            object.get("protocol")
        )));
    }
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty());
    if name.is_none() {
        return Err(PluginError::Protocol(format!(
            "plugin {plugin_id} initialize result is missing a non-empty name"
        )));
    }
    if object.get("tools").and_then(Value::as_array).is_none() {
        return Err(PluginError::Protocol(format!(
            "plugin {plugin_id} initialize result is missing the tools array"
        )));
    }
    Ok(())
}

fn resolve_program(plugin_dir: &Path, command: &str) -> PluginResult<OsString> {
    if Path::new(command).is_absolute() {
        return Ok(OsString::from(command));
    }
    let has_separator =
        command.contains(std::path::MAIN_SEPARATOR) || (cfg!(windows) && command.contains('/'));
    if !has_separator {
        // Bare executable name: let the OS resolve it through the sanitized
        // PATH we pass to the child.
        return Ok(OsString::from(command));
    }
    let candidate = plugin_dir.join(command);
    let canonical = fs::canonicalize(&candidate).map_err(|error| {
        PluginError::Process(format!(
            "plugin entrypoint {} is unavailable: {error}",
            candidate.display()
        ))
    })?;
    let plugin_root = fs::canonicalize(plugin_dir).map_err(|error| {
        PluginError::Process(format!(
            "plugin directory {} is unavailable: {error}",
            plugin_dir.display()
        ))
    })?;
    if !canonical.starts_with(&plugin_root) {
        return Err(PluginError::UnsafePath(format!(
            "entrypoint {} escapes the plugin directory",
            candidate.display()
        )));
    }
    Ok(canonical.into_os_string())
}

/// Write one request without letting a plugin that stops reading pin the host
/// past its deadline. The pipe write happens on a short-lived thread; on timeout
/// the guard kills the child, which closes the pipe and releases the writer.
fn write_request(
    stdin: ChildStdin,
    request: Value,
    deadline: Instant,
    stderr: &Arc<Mutex<String>>,
) -> PluginResult<ChildStdin> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut stdin = stdin;
        let result = (|| -> PluginResult<()> {
            let mut bytes = serde_json::to_vec(&request)?;
            bytes.push(b'\n');
            stdin
                .write_all(&bytes)
                .and_then(|_| stdin.flush())
                .map_err(|error| PluginError::Process(format!("write to plugin stdin: {error}")))
        })();
        let _ = sender.send((result, stdin));
    });

    let now = Instant::now();
    if now >= deadline {
        return Err(PluginError::Timeout(format!(
            "plugin did not accept the request in time{}",
            stderr_hint(stderr)
        )));
    }
    match receiver.recv_timeout(deadline.saturating_duration_since(now)) {
        Ok((Ok(()), stdin)) => Ok(stdin),
        Ok((Err(error), _stdin)) => Err(error),
        Err(RecvTimeoutError::Timeout) => Err(PluginError::Timeout(format!(
            "plugin did not accept the request in time{}",
            stderr_hint(stderr)
        ))),
        Err(RecvTimeoutError::Disconnected) => Err(PluginError::Process(
            "plugin request writer stopped unexpectedly".to_string(),
        )),
    }
}

fn spawn_stdout_reader(stdout: std::process::ChildStdout) -> Receiver<Result<String, String>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => {
                    let _ = sender.send(Err("stdout closed before a response".to_string()));
                    break;
                }
                Ok(_) => {
                    if sender.send(Ok(line)).is_err() {
                        break;
                    }
                }
                Err(error) => {
                    let _ = sender.send(Err(format!("read plugin stdout: {error}")));
                    break;
                }
            }
        }
    });
    receiver
}

fn spawn_stderr_reader(stderr: std::process::ChildStderr, buffer: Arc<Mutex<String>>) {
    thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    let mut text = buffer
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if text.len() < MAX_STDERR_BYTES {
                        text.push_str(&line);
                        if text.len() > MAX_STDERR_BYTES {
                            truncate_string(&mut text, MAX_STDERR_BYTES);
                        }
                    }
                }
                Err(_) => break,
            }
        }
    });
}

fn read_response(
    responses: &Receiver<Result<String, String>>,
    deadline: Instant,
    expected_id: &Value,
    stderr: &Arc<Mutex<String>>,
) -> PluginResult<Value> {
    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err(PluginError::Timeout(format!(
                "plugin did not respond in time{}",
                stderr_hint(stderr)
            )));
        }
        let remaining = deadline.saturating_duration_since(now);
        match responses.recv_timeout(remaining) {
            Ok(Ok(line)) => {
                let text = line.trim();
                if text.is_empty() {
                    continue;
                }
                let value: Value = serde_json::from_str(text).map_err(|error| {
                    PluginError::Protocol(format!(
                        "invalid JSON from plugin: {error}; line: {}",
                        clip(text, 300)
                    ))
                })?;
                let object = value.as_object().ok_or_else(|| {
                    PluginError::Protocol("plugin response must be a JSON-RPC object".to_string())
                })?;
                if let Some(error) = object.get("error") {
                    return Err(json_rpc_error(error));
                }
                let Some(id) = object.get("id") else {
                    return Err(PluginError::Protocol(
                        "plugin response is missing the JSON-RPC id".to_string(),
                    ));
                };
                if id != expected_id {
                    return Err(PluginError::Protocol(format!(
                        "plugin response id {id} does not match request id {expected_id}"
                    )));
                }
                let result = object.get("result").ok_or_else(|| {
                    PluginError::Protocol(
                        "plugin response is missing both result and error".to_string(),
                    )
                })?;
                return Ok(result.clone());
            }
            Ok(Err(error)) => {
                return Err(PluginError::Protocol(format!(
                    "{error}{}",
                    stderr_hint(stderr)
                )));
            }
            Err(RecvTimeoutError::Timeout) => {
                return Err(PluginError::Timeout(format!(
                    "plugin did not respond in time{}",
                    stderr_hint(stderr)
                )));
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(PluginError::Protocol(format!(
                    "plugin stdout reader stopped unexpectedly{}",
                    stderr_hint(stderr)
                )));
            }
        }
    }
}

fn json_rpc_error(error: &Value) -> PluginError {
    let object = error.as_object();
    let code = object
        .and_then(|value| value.get("code"))
        .map(|value| value.to_string())
        .unwrap_or_else(|| "<missing>".to_string());
    let message = object
        .and_then(|value| value.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("<missing message>");
    let mut text = format!("plugin returned JSON-RPC error {code}: {message}");
    if let Some(data) = object.and_then(|value| value.get("data")) {
        let data = data.to_string();
        if !data.is_empty() {
            text.push_str(&format!(" (data: {})", clip(&data, 500)));
        }
    }
    PluginError::Protocol(text)
}

fn stderr_hint(stderr: &Arc<Mutex<String>>) -> String {
    let text = stderr.lock().map(|guard| guard.clone()).unwrap_or_default();
    let text = text.trim();
    if text.is_empty() {
        String::new()
    } else {
        format!("; stderr: {}", clip(text, STDERR_IN_ERROR_BYTES))
    }
}

fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut clipped = text[..end].to_string();
    clipped.push_str("...");
    clipped
}

fn truncate_string(text: &mut String, max: usize) {
    if text.len() <= max {
        return;
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

struct KillGuard {
    child: Option<Child>,
}

impl KillGuard {
    fn new(child: Child) -> Self {
        Self { child: Some(child) }
    }

    fn child_mut(&mut self) -> &mut Child {
        self.child
            .as_mut()
            .expect("KillGuard child is present until shutdown")
    }

    /// Wait up to `grace` for the child to exit after stdin is closed, then
    /// kill and reap it.
    fn shutdown(&mut self, grace: Duration) {
        let deadline = Instant::now()
            .checked_add(grace)
            .unwrap_or_else(Instant::now);
        let Some(child) = self.child.as_mut() else {
            return;
        };
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
            }
        }
        self.child = None;
    }
}

impl Drop for KillGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Resolve the entrypoint cwd at call time. Exposed for diagnostics alongside
/// [`plugin_environment`].
pub fn plugin_working_directory(plugin: &InstalledPlugin) -> PluginResult<PathBuf> {
    let plugin_dir = fs::canonicalize(&plugin.path).map_err(|error| {
        PluginError::Process(format!(
            "plugin directory {} is unavailable: {error}",
            plugin.path
        ))
    })?;
    resolve_plugin_cwd(&plugin_dir, plugin.manifest.entrypoint.cwd.as_deref())
}
