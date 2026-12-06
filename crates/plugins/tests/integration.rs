use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;

use graphcraft_plugins::{
    Entrypoint, GUIDE, HostContext, InstalledPlugin, MAX_MANIFEST_BYTES, MAX_PLUGIN_FILE_BYTES,
    PluginError, PluginKind, PluginManifest, PluginRegistry, call_tool, plugin_environment,
    plugin_tool_name, validate_plugin_id,
};

fn base_manifest(id: &str) -> Value {
    json!({
        "id": id,
        "name": "Test Plugin",
        "version": "0.1.0",
        "description": "A plugin used by the integration tests.",
        "kind": "tool",
        "capabilities": [],
        "entrypoint": {
            "command": "python",
            "args": ["plugin.py"],
            "cwd": "."
        },
        "config_schema": { "type": "object" },
        "secret_env": {},
        "tools": [
            {
                "name": "ping",
                "description": "Health check.",
                "input_schema": { "type": "object" }
            }
        ]
    })
}

fn write_source(root: &Path, manifest: &Value, files: &[(&str, &str)]) -> PathBuf {
    fs::create_dir_all(root).unwrap();
    fs::write(
        root.join("manifest.json"),
        serde_json::to_string_pretty(manifest).unwrap(),
    )
    .unwrap();
    for (name, contents) in files {
        fs::write(root.join(name), contents).unwrap();
    }
    root.to_path_buf()
}

fn open_registry(temp: &TempDir, name: &str) -> PluginRegistry {
    PluginRegistry::open(temp.path().join(name)).unwrap()
}

fn echo_manifest(id: &str) -> Value {
    let mut manifest = base_manifest(id);
    manifest["name"] = json!("Echo Test Plugin");
    manifest["description"] = json!("Exercises the stdio host.");
    manifest["entrypoint"] = json!({
        "command": env!("CARGO_BIN_EXE_graphcraft-plugin-echo"),
        "args": ["--label", "hello world", "a b c"],
        "cwd": "."
    });
    manifest["tools"] = json!([
        { "name": "echo", "description": "Echo args.", "input_schema": { "type": "object" } },
        { "name": "fail", "description": "Fail.", "input_schema": { "type": "object" } },
        { "name": "inspect", "description": "Inspect.", "input_schema": { "type": "object" } },
        { "name": "sleep", "description": "Sleep.", "input_schema": { "type": "object" } }
    ]);
    manifest
}

fn install_echo(registry: &PluginRegistry, temp: &TempDir, id: &str) -> InstalledPlugin {
    let source = temp.path().join(format!("echo source with spaces {id}"));
    write_source(&source, &echo_manifest(id), &[("plugin.txt", "echo")]);
    registry.install(&source).unwrap()
}

fn context() -> HostContext {
    let mut context = HostContext::new(
        "demo",
        PathBuf::from("lake root with spaces").display().to_string(),
        "you@example.com",
    );
    context.config = json!({ "region": "eu" });
    context
}

// ---------------------------------------------------------------------------
// Manifest validation
// ---------------------------------------------------------------------------

#[test]
fn manifest_accepts_valid_document_and_all_capabilities() {
    let mut manifest = base_manifest("valid_plugin");
    manifest["capabilities"] = json!([
        "network",
        "lake.read",
        "lake.write",
        "workspace.read",
        "secrets:api_token"
    ]);
    manifest["secret_env"] = json!({ "GC_API_TOKEN": "api_token" });
    let parsed = PluginManifest::from_json(&manifest.to_string()).unwrap();
    assert_eq!(parsed.kind, PluginKind::Tool);
    assert!(parsed.has_capability("secrets:api_token"));
    assert_eq!(parsed.declared_secret_keys(), vec!["api_token"]);
    assert_eq!(parsed.tool("ping").unwrap().name, "ping");

    let round_trip = PluginManifest::from_json(&parsed.to_json_pretty().unwrap()).unwrap();
    assert_eq!(round_trip, parsed);
}

#[test]
fn manifest_rejects_empty_identity_fields() {
    for field in ["id", "name", "version", "description"] {
        let mut manifest = base_manifest("empty_fields");
        manifest[field] = json!("   ");
        assert!(
            PluginManifest::from_json(&manifest.to_string()).is_err(),
            "empty {field} should be rejected"
        );
    }

    let mut manifest = base_manifest("empty_command");
    manifest["entrypoint"]["command"] = json!("");
    assert!(PluginManifest::from_json(&manifest.to_string()).is_err());
}

#[test]
fn manifest_rejects_unknown_and_malformed_capabilities() {
    for capability in ["filesystem", "network.all", "secrets:", "secrets:bad key"] {
        let mut manifest = base_manifest("bad_caps");
        manifest["capabilities"] = json!([capability]);
        assert!(
            PluginManifest::from_json(&manifest.to_string()).is_err(),
            "capability {capability:?} should be rejected"
        );
    }
}

#[test]
fn manifest_rejects_invalid_and_duplicate_tools() {
    let mut manifest = base_manifest("bad_tools");
    manifest["tools"] = json!([
        { "name": "fetch-rows", "description": "bad", "input_schema": { "type": "object" } }
    ]);
    assert!(PluginManifest::from_json(&manifest.to_string()).is_err());

    let mut manifest = base_manifest("dup_tools");
    manifest["tools"] = json!([
        { "name": "ping", "description": "one", "input_schema": { "type": "object" } },
        { "name": "ping", "description": "two", "input_schema": { "type": "object" } }
    ]);
    assert!(PluginManifest::from_json(&manifest.to_string()).is_err());

    let mut manifest = base_manifest("upper_tools");
    manifest["tools"] = json!([
        { "name": "Ping", "description": "bad", "input_schema": { "type": "object" } }
    ]);
    assert!(PluginManifest::from_json(&manifest.to_string()).is_err());
}

#[test]
fn manifest_rejects_secret_env_without_matching_capability() {
    let mut manifest = base_manifest("missing_cap");
    manifest["secret_env"] = json!({ "GC_API_TOKEN": "api_token" });
    let error = PluginManifest::from_json(&manifest.to_string()).unwrap_err();
    assert!(matches!(error, PluginError::InvalidManifest(_)));

    let mut manifest = base_manifest("reserved_env");
    manifest["capabilities"] = json!(["secrets:api_token"]);
    manifest["secret_env"] = json!({ "PATH": "api_token" });
    assert!(PluginManifest::from_json(&manifest.to_string()).is_err());

    let mut manifest = base_manifest("bad_env_name");
    manifest["capabilities"] = json!(["secrets:api_token"]);
    manifest["secret_env"] = json!({ "1BAD": "api_token" });
    assert!(PluginManifest::from_json(&manifest.to_string()).is_err());
}

#[test]
fn manifest_rejects_unsafe_cwd_and_command() {
    let mut manifest = base_manifest("bad_cwd");
    manifest["entrypoint"]["cwd"] = json!("../outside");
    assert!(PluginManifest::from_json(&manifest.to_string()).is_err());

    let absolute = if cfg!(windows) {
        "C:\\outside"
    } else {
        "/outside"
    };
    let mut manifest = base_manifest("absolute_cwd");
    manifest["entrypoint"]["cwd"] = json!(absolute);
    assert!(PluginManifest::from_json(&manifest.to_string()).is_err());

    let mut manifest = base_manifest("bad_command");
    manifest["entrypoint"]["command"] = json!("../python");
    assert!(PluginManifest::from_json(&manifest.to_string()).is_err());

    let mut manifest = base_manifest("unknown_field");
    manifest["author"] = json!("someone");
    assert!(PluginManifest::from_json(&manifest.to_string()).is_err());
}

#[test]
fn plugin_id_and_kind_rules_are_enforced() {
    for valid in ["a", "a1", "a-b_c", "0plugin"] {
        validate_plugin_id(valid).unwrap();
    }
    for invalid in ["", "-a", "_a", "A", "a/b", "a.b", "a b", "../x"] {
        assert!(
            validate_plugin_id(invalid).is_err(),
            "{invalid:?} should be invalid"
        );
    }
    assert_eq!(
        "connector".parse::<PluginKind>().unwrap(),
        PluginKind::Connector
    );
    assert_eq!("VISUAL".parse::<PluginKind>().unwrap(), PluginKind::Visual);
    assert!("other".parse::<PluginKind>().is_err());
}

// ---------------------------------------------------------------------------
// Registry lifecycle
// ---------------------------------------------------------------------------

#[test]
fn install_list_get_enable_and_remove() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");
    let source = temp.path().join("source_demo");
    let mut manifest = base_manifest("demo");
    manifest["description"] = json!("Demo plugin.");
    write_source(&source, &manifest, &[("note.txt", "hello")]);

    let installed = registry.install(&source).unwrap();
    assert!(installed.enabled);
    assert_eq!(installed.manifest.id, "demo");
    assert!(installed.installed_at > 0);
    assert!(Path::new(&installed.path).is_dir());
    assert!(installed.path.ends_with("demo"));
    assert_eq!(
        fs::read_to_string(Path::new(&installed.path).join("note.txt")).unwrap(),
        "hello"
    );

    assert_eq!(registry.list().len(), 1);
    assert_eq!(registry.get("demo").unwrap().manifest.name, "Test Plugin");
    assert!(registry.get("Demo").is_none());

    let disabled = registry.set_enabled("demo", false).unwrap();
    assert!(!disabled.enabled);
    assert!(!registry.get("demo").unwrap().enabled);
    let enabled = registry.set_enabled("demo", true).unwrap();
    assert!(enabled.enabled);

    registry
        .set_last_error("demo", Some("last failure"))
        .unwrap();
    assert_eq!(
        registry.get("demo").unwrap().last_error.as_deref(),
        Some("last failure")
    );
    registry.set_last_error("demo", None).unwrap();
    assert!(registry.get("demo").unwrap().last_error.is_none());

    registry.remove("demo").unwrap();
    assert!(registry.get("demo").is_none());
    assert!(registry.list().is_empty());
    assert!(matches!(
        registry.remove("demo").unwrap_err(),
        PluginError::NotFound(_)
    ));
    assert!(matches!(
        registry
            .install(&temp.path().join("does-not-exist"))
            .unwrap_err(),
        PluginError::NotFound(_)
    ));
}

#[test]
fn install_requires_manifest_and_valid_directory() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");
    let source = temp.path().join("no_manifest");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("plugin.py"), "print('hi')").unwrap();
    assert!(matches!(
        registry.install(&source).unwrap_err(),
        PluginError::InvalidSource(_)
    ));

    let file = temp.path().join("a-file");
    fs::write(&file, "not a directory").unwrap();
    assert!(matches!(
        registry.install(&file).unwrap_err(),
        PluginError::InvalidSource(_)
    ));
}

#[test]
fn install_replaces_same_id_and_preserves_enabled() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");

    let first = temp.path().join("first");
    write_source(
        &first,
        &base_manifest("replace_me"),
        &[("README.md", "version one")],
    );
    let installed = registry.install(&first).unwrap();
    let path = installed.path.clone();
    registry.set_enabled("replace_me", false).unwrap();

    let second = temp.path().join("second");
    let mut manifest = base_manifest("replace_me");
    manifest["version"] = json!("0.2.0");
    write_source(&second, &manifest, &[("README.md", "version two")]);
    let replaced = registry.install(&second).unwrap();

    assert_eq!(replaced.manifest.version, "0.2.0");
    assert!(!replaced.enabled, "reinstall preserves the enabled flag");
    assert_eq!(replaced.path, path);
    assert_eq!(
        fs::read_to_string(Path::new(&path).join("README.md")).unwrap(),
        "version two"
    );
    assert_eq!(registry.list().len(), 1);
}

#[test]
fn install_rejects_path_traversal_ids_without_writing_outside() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");
    for bad_id in ["../evil", "a/b", "a\\b", "Upper", "-leading", "space id"] {
        let source = temp
            .path()
            .join(format!("source_{}", bad_id.replace(['/', '\\', ' '], "_")));
        let mut manifest = base_manifest("placeholder");
        manifest["id"] = json!(bad_id);
        write_source(&source, &manifest, &[]);
        assert!(
            registry.install(&source).is_err(),
            "install should reject id {bad_id:?}"
        );
    }
    assert!(!temp.path().join("evil").exists());
    assert!(!registry.root().join("evil").exists());
}

#[test]
fn install_rejects_symlinks_when_the_platform_allows_creating_them() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");
    let source = temp.path().join("symlinked");
    write_source(&source, &base_manifest("linked"), &[]);
    let outside = temp.path().join("outside-secret.txt");
    fs::write(&outside, "must not be copied").unwrap();

    let link = source.join("link.txt");
    if create_file_symlink(&outside, &link).is_err() {
        eprintln!("skipping symlink assertion: symlink creation is not permitted here");
        return;
    }
    let error = registry.install(&source).unwrap_err();
    assert!(matches!(error, PluginError::UnsafePath(_)), "got {error:?}");
    assert!(!registry.root().join("linked").exists());
}

#[cfg(windows)]
fn create_file_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}

#[cfg(unix)]
fn create_file_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[test]
fn install_rejects_oversized_files() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");
    let source = temp.path().join("too_big");
    write_source(&source, &base_manifest("too_big"), &[]);
    let large = source.join("large.bin");
    let file = fs::File::create(&large).unwrap();
    file.set_len(MAX_PLUGIN_FILE_BYTES + 1).unwrap();
    drop(file);

    let error = registry.install(&source).unwrap_err();
    assert!(
        matches!(error, PluginError::LimitExceeded(_)),
        "got {error:?}"
    );
    assert!(!registry.root().join("too_big").exists());

    let huge_manifest = temp.path().join("huge_manifest");
    fs::create_dir_all(&huge_manifest).unwrap();
    let manifest_file = fs::File::create(huge_manifest.join("manifest.json")).unwrap();
    manifest_file.set_len(MAX_MANIFEST_BYTES + 1).unwrap();
    drop(manifest_file);
    let error = registry.install(&huge_manifest).unwrap_err();
    assert!(
        matches!(error, PluginError::LimitExceeded(_)),
        "got {error:?}"
    );
}

#[test]
fn list_is_sorted_by_plugin_id() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");
    for id in ["zeta", "alpha", "beta"] {
        let source = temp.path().join(format!("source_{id}"));
        write_source(&source, &base_manifest(id), &[]);
        registry.install(&source).unwrap();
    }
    let ids: Vec<String> = registry
        .list()
        .into_iter()
        .map(|plugin| plugin.manifest.id)
        .collect();
    assert_eq!(ids, ["alpha", "beta", "zeta"]);
}

// ---------------------------------------------------------------------------
// Scaffold
// ---------------------------------------------------------------------------

#[test]
fn scaffold_writes_kind_specific_runnable_files() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");

    for (id, kind, marker) in [
        ("demo_connector", PluginKind::Connector, "fetch_json"),
        ("demo_tool", PluginKind::Tool, "def run("),
        ("demo_visual", PluginKind::Visual, "def describe("),
    ] {
        let directory = registry.scaffold(id, kind).unwrap();
        assert!(directory.is_dir());
        assert!(directory.join("manifest.json").is_file());
        assert!(directory.join("plugin.py").is_file());
        assert!(directory.join("README.md").is_file());

        let manifest = PluginManifest::load_dir(&directory).unwrap();
        assert_eq!(manifest.id, id);
        assert_eq!(manifest.kind, kind);
        assert!(manifest.has_capability("network") == (kind == PluginKind::Connector));

        let python = fs::read_to_string(directory.join("plugin.py")).unwrap();
        assert!(python.contains(marker), "{id} missing {marker}");
        assert!(python.contains("def main("));
        assert!(python.contains("\"protocol\": 1"));
        let readme = fs::read_to_string(directory.join("README.md")).unwrap();
        assert!(readme.contains("python plugin.py"));
        assert!(readme.contains(id));

        let installed = registry.get(id).unwrap();
        assert!(!installed.enabled, "scaffold is disabled until installed");
    }

    let connector_plugin = registry.get("demo_connector").unwrap();
    let connector = Path::new(&connector_plugin.path);
    let python = fs::read_to_string(connector.join("plugin.py")).unwrap();
    assert!(python.contains("urllib.request"));
    assert!(python.contains("columns"));
    assert!(python.contains("rows"));
}

#[test]
fn scaffold_rejects_invalid_or_existing_ids() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");

    assert!(matches!(
        registry
            .scaffold("../escape", PluginKind::Tool)
            .unwrap_err(),
        PluginError::InvalidPluginId(_)
    ));
    assert!(!temp.path().join("escape").exists());

    registry.scaffold("twice", PluginKind::Tool).unwrap();
    assert!(matches!(
        registry.scaffold("twice", PluginKind::Tool).unwrap_err(),
        PluginError::AlreadyExists(_)
    ));
}

#[test]
fn installing_a_scaffold_in_place_enables_it() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");
    let directory = registry.scaffold("in_place", PluginKind::Tool).unwrap();
    assert!(!registry.get("in_place").unwrap().enabled);

    let installed = registry.install(&directory).unwrap();
    assert!(installed.enabled);
    assert_eq!(
        Path::new(&installed.path),
        directory.as_path(),
        "in-place install keeps the scaffold directory"
    );
}

#[test]
fn scaffolded_python_plugin_answers_ping() {
    if !python_available() {
        eprintln!("skipping Python smoke test: `python --version` did not succeed");
        return;
    }
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");
    let directory = registry
        .scaffold("py_connector", PluginKind::Connector)
        .unwrap();
    let plugin = registry.install(&directory).unwrap();
    let result = call_tool(
        &plugin,
        "ping",
        &json!({ "message": "hello from python" }),
        &context(),
        Duration::from_secs(15),
    )
    .unwrap();
    assert_eq!(result["ok"], json!(true));
    assert_eq!(result["plugin"], json!("py_connector"));
    assert_eq!(result["echo"]["message"], json!("hello from python"));
}

#[test]
fn all_scaffolded_python_sources_compile() {
    if !python_available() {
        eprintln!("skipping Python syntax test: `python --version` did not succeed");
        return;
    }
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");
    for (id, kind) in [
        ("syntax_connector", PluginKind::Connector),
        ("syntax_tool", PluginKind::Tool),
        ("syntax_visual", PluginKind::Visual),
    ] {
        let directory = registry.scaffold(id, kind).unwrap();
        let output = std::process::Command::new("python")
            .arg("-m")
            .arg("py_compile")
            .arg(directory.join("plugin.py"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{kind} scaffold did not compile: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn python_available() -> bool {
    std::process::Command::new("python")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Tool naming and guide
// ---------------------------------------------------------------------------

#[test]
fn plugin_tool_name_preserves_valid_names_and_sanitises_the_rest() {
    assert_eq!(
        plugin_tool_name("sap-odata", "fetch_rows"),
        "plugin__sap-odata__fetch_rows"
    );
    assert_eq!(plugin_tool_name("a.b/c", "x y"), "plugin__a_b_c__x_y");
    assert!(plugin_tool_name("", "").starts_with("plugin__"));
}

#[test]
fn guide_is_substantial_and_usable() {
    assert!(GUIDE.len() > 8_000, "GUIDE is too short: {}", GUIDE.len());
    for needle in [
        "Manifest reference",
        "stdio protocol",
        "capabilities",
        "JSON-RPC",
        "echo",
        "fetch_json",
        "plugin__<plugin-id>__<tool-name>",
        "Checklist",
    ] {
        assert!(
            GUIDE
                .to_ascii_lowercase()
                .contains(&needle.to_ascii_lowercase()),
            "GUIDE is missing {needle:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Host
// ---------------------------------------------------------------------------

#[test]
fn host_initializes_and_echoes_with_spaces_and_arguments() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry with spaces");
    let plugin = install_echo(&registry, &temp, "echo_plugin");

    let arguments = json!({
        "message": "hello world",
        "nested": { "list": [1, 2, 3], "text": "a b c" }
    });
    let result = call_tool(
        &plugin,
        "echo",
        &arguments,
        &context(),
        Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(result, arguments, "echo must return args unchanged");

    let inspected = call_tool(
        &plugin,
        "inspect",
        &json!({ "ping": true }),
        &context(),
        Duration::from_secs(5),
    )
    .unwrap();
    let argv = inspected["argv"].as_array().unwrap();
    assert!(argv.iter().any(|value| value == "--label"));
    assert!(argv.iter().any(|value| value == "hello world"));
    assert!(argv.iter().any(|value| value == "a b c"));

    let cwd = inspected["cwd"].as_str().unwrap();
    assert_eq!(
        Path::new(cwd).file_name().unwrap().to_string_lossy(),
        "echo_plugin"
    );

    let environment = inspected["env"].as_object().unwrap();
    assert_eq!(
        environment
            .get("GRAPHCRAFT_WORKSPACE")
            .and_then(Value::as_str),
        Some("demo")
    );
    assert_eq!(
        environment.get("GRAPHCRAFT_USER").and_then(Value::as_str),
        Some("you@example.com")
    );
    assert_eq!(
        environment
            .get("GRAPHCRAFT_LAKE_ROOT")
            .and_then(Value::as_str),
        Some("lake root with spaces")
    );
    assert_eq!(
        environment
            .get("GRAPHCRAFT_PLUGIN_ID")
            .and_then(Value::as_str),
        Some("echo_plugin")
    );
    assert!(environment.get("GRAPHCRAFT_TEST_CONFIG").is_none());
    assert!(
        environment.contains_key("PATH"),
        "PATH must survive env_clear"
    );
}

#[test]
fn host_surfaces_json_rpc_errors() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");
    let plugin = install_echo(&registry, &temp, "failing_plugin");
    let error = call_tool(
        &plugin,
        "fail",
        &json!({ "message": "boom from plugin" }),
        &context(),
        Duration::from_secs(5),
    )
    .unwrap_err();
    match error {
        PluginError::Protocol(message) => {
            assert!(message.contains("boom from plugin"), "{message}");
        }
        other => panic!("expected Protocol, got {other:?}"),
    }

    let error = call_tool(
        &plugin,
        "not_declared",
        &json!({}),
        &context(),
        Duration::from_secs(5),
    )
    .unwrap_err();
    assert!(matches!(error, PluginError::NotFound(_)));
}

#[test]
fn host_timeout_kills_the_child() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");
    let plugin = install_echo(&registry, &temp, "slow_plugin");
    let started = Instant::now();
    let error = call_tool(
        &plugin,
        "sleep",
        &json!({ "ms": 5_000 }),
        &context(),
        Duration::from_millis(250),
    )
    .unwrap_err();
    let elapsed = started.elapsed();
    assert!(matches!(error, PluginError::Timeout(_)), "got {error:?}");
    assert!(
        elapsed < Duration::from_secs(3),
        "timeout should return promptly, took {elapsed:?}"
    );
}

#[test]
fn host_passes_only_declared_secrets_as_environment() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");

    let mut manifest = echo_manifest("secret_probe");
    manifest["capabilities"] = json!(["secrets:api_token"]);
    manifest["secret_env"] = json!({ "GC_API_TOKEN": "api_token" });
    let source = temp.path().join("secret source");
    write_source(&source, &manifest, &[]);
    let plugin = registry.install(&source).unwrap();

    let mut host_context = context();
    host_context
        .secrets
        .insert("api_token".to_string(), "top-secret-value".to_string());
    host_context
        .secrets
        .insert("unused_token".to_string(), "must-not-leak".to_string());

    let environment: Vec<(String, String)> = plugin_environment(&plugin, &host_context).unwrap();
    let map: std::collections::BTreeMap<_, _> = environment.into_iter().collect();
    assert_eq!(
        map.get("GC_API_TOKEN").map(String::as_str),
        Some("top-secret-value")
    );
    assert!(!map.contains_key("unused_token"));
    assert!(!map.values().any(|value| value == "must-not-leak"));

    let inspected = call_tool(
        &plugin,
        "inspect",
        &json!({}),
        &host_context,
        Duration::from_secs(5),
    )
    .unwrap();
    let environment = inspected["env"].as_object().unwrap();
    assert_eq!(
        environment.get("GC_API_TOKEN").and_then(Value::as_str),
        Some("top-secret-value")
    );
    assert!(
        !environment
            .values()
            .any(|value| value.as_str() == Some("must-not-leak"))
    );
    assert!(!environment.contains_key("UNUSED_TOKEN"));
    assert!(!environment.contains_key("unused_token"));

    let context_secrets = inspected["context"]["secrets"].as_object().unwrap();
    assert_eq!(
        context_secrets.get("api_token").and_then(Value::as_str),
        Some("top-secret-value")
    );
    assert!(!context_secrets.contains_key("unused_token"));
}

#[test]
fn host_fails_closed_when_a_declared_secret_is_missing() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");
    let mut manifest = echo_manifest("missing_secret");
    manifest["capabilities"] = json!(["secrets:api_token"]);
    manifest["secret_env"] = json!({ "GC_API_TOKEN": "api_token" });
    let source = temp.path().join("missing secret source");
    write_source(&source, &manifest, &[]);
    let plugin = registry.install(&source).unwrap();

    let error = call_tool(
        &plugin,
        "echo",
        &json!({}),
        &context(),
        Duration::from_secs(5),
    )
    .unwrap_err();
    assert!(matches!(error, PluginError::Secret(_)), "got {error:?}");
}

#[test]
fn disabled_plugins_cannot_be_called() {
    let temp = TempDir::new().unwrap();
    let registry = open_registry(&temp, "registry");
    install_echo(&registry, &temp, "disabled_plugin");
    let disabled = registry.set_enabled("disabled_plugin", false).unwrap();
    assert!(!disabled.enabled);
    let error = call_tool(
        &disabled,
        "echo",
        &json!({}),
        &context(),
        Duration::from_secs(5),
    )
    .unwrap_err();
    assert!(matches!(error, PluginError::Disabled(_)), "got {error:?}");
}

#[test]
fn host_context_and_entrypoint_types_are_constructible() {
    let entrypoint = Entrypoint {
        command: "python".to_string(),
        args: vec!["plugin.py".to_string()],
        cwd: None,
    };
    assert_eq!(entrypoint.relative_cwd(), ".");
    let context = HostContext::new("ws", "lake", "user");
    assert_eq!(context.workspace, "ws");
    assert!(context.config.is_object());
    assert!(context.secrets.is_empty());
}
