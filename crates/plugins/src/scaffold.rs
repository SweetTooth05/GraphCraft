//! Starter-plugin generator used by the `plugin_scaffold` tool.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::error::{PluginError, PluginResult};
use crate::manifest::{Entrypoint, PluginKind, PluginManifest, PluginTool};

/// Write `manifest.json`, `plugin.py` and `README.md` into `<root>/<id>`.
///
/// The directory must not exist. On any error the partially written directory
/// is removed, so a failed scaffold never leaves a half-plugin behind.
pub(crate) fn write_scaffold(root: &Path, id: &str, kind: PluginKind) -> PluginResult<PathBuf> {
    let directory = root.join(id);
    if fs::symlink_metadata(&directory).is_ok() {
        return Err(PluginError::AlreadyExists(format!(
            "plugin directory {} already exists; choose another id or remove it first",
            directory.display()
        )));
    }
    fs::create_dir(&directory).map_err(|error| {
        PluginError::Io(format!(
            "create plugin directory {}: {error}",
            directory.display()
        ))
    })?;

    let result = (|| -> PluginResult<()> {
        let manifest = build_manifest(id, kind);
        manifest.validate()?;
        write_file(
            &directory.join("manifest.json"),
            &manifest.to_json_pretty()?,
        )?;
        write_file(&directory.join("plugin.py"), &python_source(&manifest))?;
        write_file(&directory.join("README.md"), &readme_source(&manifest))?;
        Ok(())
    })();

    if let Err(error) = result {
        let _ = fs::remove_dir_all(&directory);
        return Err(error);
    }
    Ok(directory)
}

fn write_file(path: &Path, contents: &str) -> PluginResult<()> {
    fs::write(path, contents)
        .map_err(|error| PluginError::Io(format!("write {}: {error}", path.display())))
}

fn display_name(id: &str) -> String {
    id.split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn object_schema(properties: Value, required: &[&str]) -> Value {
    let mut schema = json!({
        "type": "object",
        "properties": properties,
        "additionalProperties": true
    });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    schema
}

fn ping_tool() -> PluginTool {
    PluginTool {
        name: "ping".to_string(),
        description:
            "Health check. Returns the plugin id, the workspace and the supplied arguments."
                .to_string(),
        input_schema: object_schema(json!({}), &[]),
    }
}

fn build_manifest(id: &str, kind: PluginKind) -> PluginManifest {
    let description = match kind {
        PluginKind::Connector => {
            "Fetches data from an external HTTP API and returns tabular columns and rows."
        }
        PluginKind::Tool => "Runs a GraphCraft operator task and returns a JSON result.",
        PluginKind::Visual => "Describes visual metadata and encodings for a GraphCraft visual.",
    };
    let (capabilities, tools) = match kind {
        PluginKind::Connector => (
            vec!["network".to_string()],
            vec![
                ping_tool(),
                PluginTool {
                    name: "fetch_json".to_string(),
                    description: "Fetch a JSON document over HTTP(S) and return {columns, rows}."
                        .to_string(),
                    input_schema: object_schema(
                        json!({
                            "url": { "type": "string", "description": "HTTP(S) URL to fetch." },
                            "method": { "type": "string", "enum": ["GET", "POST"] },
                            "query": {
                                "type": "object",
                                "description": "Query-string parameters.",
                                "additionalProperties": true
                            },
                            "headers": {
                                "type": "object",
                                "description": "Extra request headers.",
                                "additionalProperties": { "type": "string" }
                            },
                            "json": { "description": "JSON request body; forces POST." },
                            "timeout": { "type": "number", "description": "Seconds, default 20." }
                        }),
                        &["url"],
                    ),
                },
            ],
        ),
        PluginKind::Tool => (
            Vec::new(),
            vec![
                ping_tool(),
                PluginTool {
                    name: "run".to_string(),
                    description: "Run the plugin operation. Replace the example handler."
                        .to_string(),
                    input_schema: object_schema(json!({}), &[]),
                },
            ],
        ),
        PluginKind::Visual => (
            Vec::new(),
            vec![
                ping_tool(),
                PluginTool {
                    name: "describe".to_string(),
                    description: "Return GraphCraft visual metadata: kind, title and encodings."
                        .to_string(),
                    input_schema: object_schema(
                        json!({
                            "id": { "type": "string" },
                            "kind": {
                                "type": "string",
                                "description": "Visual type, for example bar, line or scatter."
                            },
                            "title": { "type": "string" },
                            "encodings": {
                                "type": "object",
                                "description": "Field-to-channel mapping.",
                                "additionalProperties": true
                            },
                            "options": {
                                "type": "object",
                                "additionalProperties": true
                            }
                        }),
                        &[],
                    ),
                },
            ],
        ),
    };

    PluginManifest {
        id: id.to_string(),
        name: display_name(id),
        version: "0.1.0".to_string(),
        description: description.to_string(),
        kind,
        capabilities,
        entrypoint: Entrypoint {
            command: "python".to_string(),
            args: vec!["plugin.py".to_string()],
            cwd: Some(".".to_string()),
        },
        config_schema: json!({
            "type": "object",
            "properties": {},
            "additionalProperties": true
        }),
        secret_env: BTreeMap::new(),
        tools,
    }
}

fn python_source(manifest: &PluginManifest) -> String {
    let id_json = serde_json::to_string(&manifest.id).expect("string serialization");
    let extra = match manifest.kind {
        PluginKind::Connector => CONNECTOR_HANDLERS,
        PluginKind::Tool => TOOL_HANDLERS,
        PluginKind::Visual => VISUAL_HANDLERS,
    };
    let handler_map = manifest
        .tools
        .iter()
        .filter(|tool| tool.name != "ping")
        .map(|tool| format!("    \"{}\": {},", tool.name, tool.name))
        .collect::<Vec<_>>()
        .join("\n");
    let imports = match manifest.kind {
        PluginKind::Connector => "import urllib.error\nimport urllib.parse\nimport urllib.request",
        _ => "",
    };

    PYTHON_TEMPLATE
        .replace("@@ID_PY@@", &manifest.id)
        .replace("@@ID_JSON@@", &id_json)
        .replace("@@IMPORTS@@", imports)
        .replace("@@EXTRA@@", extra)
        .replace("@@HANDLER_MAP@@", &handler_map)
}

fn readme_source(manifest: &PluginManifest) -> String {
    let capabilities = if manifest.capabilities.is_empty() {
        "(none)".to_string()
    } else {
        manifest
            .capabilities
            .iter()
            .map(|capability| format!("`{capability}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let tool_list = manifest
        .tools
        .iter()
        .map(|tool| format!("- `{}` — {}", tool.name, tool.description))
        .collect::<Vec<_>>()
        .join("\n");
    let example_call = match manifest.kind {
        PluginKind::Connector => {
            r#"```json
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"fetch_json","args":{"url":"https://example.com/api/items?limit=3"},"context":{"workspace":"demo","lake_root":"C:\\GraphCraft\\lake","user":"you@example.com","config":{},"secrets":{}}}}
```

The result is `{"columns":["id","name"],"rows":[[1,"one"],[2,"two"]]}` for a JSON
array of objects. For a single object you get one row; for an array of scalars you
get one column named `value`.
"#
        }
        PluginKind::Tool => {
            r#"```json
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"run","args":{"example":true},"context":{"workspace":"demo","lake_root":"C:\\GraphCraft\\lake","user":"you@example.com","config":{},"secrets":{}}}}
```
"#
        }
        PluginKind::Visual => {
            r#"```json
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"describe","args":{"id":"sales","kind":"bar","title":"Sales by region","encodings":{"x":"region","y":"revenue"}},"context":{"workspace":"demo","lake_root":"C:\\GraphCraft\\lake","user":"you@example.com","config":{},"secrets":{}}}}
```
"#
        }
    };

    README_TEMPLATE
        .replace("@@NAME@@", &manifest.name)
        .replace("@@ID@@", &manifest.id)
        .replace("@@KIND@@", manifest.kind.as_str())
        .replace("@@DESCRIPTION@@", &manifest.description)
        .replace("@@CAPABILITIES@@", &capabilities)
        .replace("@@TOOLS@@", &tool_list)
        .replace("@@EXAMPLE_CALL@@", example_call)
}

const PYTHON_TEMPLATE: &str = r#"#!/usr/bin/env python3
"""@@ID_PY@@ -- GraphCraft plugin.

Newline-delimited JSON-RPC 2.0 over stdin/stdout. The host starts one process
per call, sends `initialize`, then `tools/call`, and closes stdin. Run this file
directly to test it by hand; see README.md.
"""

import json
import os
import sys
@@IMPORTS@@

HERE = os.path.dirname(os.path.abspath(__file__))
with open(os.path.join(HERE, "manifest.json"), "r", encoding="utf-8") as handle:
    MANIFEST = json.load(handle)

PLUGIN_ID = MANIFEST.get("id", @@ID_JSON@@)
PLUGIN_NAME = MANIFEST.get("name", @@ID_JSON@@)
TOOLS = MANIFEST.get("tools", [])


def log(*parts):
    """Diagnostics go to stderr; stdout is reserved for JSON-RPC."""
    print(*parts, file=sys.stderr, flush=True)


def reply(msg_id, result):
    payload = {"jsonrpc": "2.0", "id": msg_id, "result": result}
    sys.stdout.write(json.dumps(payload, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def fail(msg_id, code, message, data=None):
    error = {"code": code, "message": message}
    if data is not None:
        error["data"] = data
    payload = {"jsonrpc": "2.0", "id": msg_id, "error": error}
    sys.stdout.write(json.dumps(payload, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def ping(args, context):
    return {
        "ok": True,
        "plugin": PLUGIN_ID,
        "tool": "ping",
        "echo": args,
        "workspace": context.get("workspace"),
    }

@@EXTRA@@

HANDLERS = {
    "ping": ping,
@@HANDLER_MAP@@
}


def handle(request):
    if not isinstance(request, dict):
        fail(None, -32600, "invalid request")
        return
    msg_id = request.get("id")
    method = request.get("method")
    params = request.get("params") or {}

    if method == "initialize":
        if params.get("protocol", 1) != 1:
            fail(msg_id, -32602, "unsupported protocol; expected 1")
            return
        reply(msg_id, {"protocol": 1, "name": PLUGIN_NAME, "tools": TOOLS})
        return

    if method == "tools/call":
        name = params.get("name")
        handler = HANDLERS.get(name)
        if handler is None:
            fail(msg_id, -32601, "unknown tool: %s" % name)
            return
        try:
            result = handler(params.get("args") or {}, params.get("context") or {})
        except Exception as exc:  # noqa: BLE001 - report tool failures as JSON-RPC
            log("tool %s failed: %s" % (name, exc))
            fail(msg_id, -32000, "%s failed: %s" % (name, exc))
            return
        reply(msg_id, result)
        return

    if method == "shutdown":
        reply(msg_id, {"ok": True})
        return

    fail(msg_id, -32601, "unknown method: %s" % method)


def main():
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            request = json.loads(line)
        except Exception as exc:  # noqa: BLE001 - JSON-RPC parse error
            fail(None, -32700, "parse error: %s" % exc)
            continue
        handle(request)
    return 0


if __name__ == "__main__":
    sys.exit(main())
"#;

const CONNECTOR_HANDLERS: &str = r#"def fetch_json(args, context):
    """Fetch a URL and normalise the JSON body into {columns, rows}."""
    url = args.get("url")
    if not isinstance(url, str) or not url:
        raise ValueError("fetch_json requires a non-empty url")
    parsed = urllib.parse.urlparse(url)
    if parsed.scheme not in ("http", "https"):
        raise ValueError("fetch_json only accepts http and https URLs")
    query = args.get("query") or {}
    if query:
        separator = "&" if urllib.parse.urlparse(url).query else "?"
        url = url + separator + urllib.parse.urlencode(query, doseq=True)
    headers = {
        "Accept": "application/json",
        "User-Agent": "graphcraft-plugin/" + PLUGIN_ID,
    }
    headers.update(args.get("headers") or {})
    data = None
    method = str(args.get("method") or "GET").upper()
    if "json" in args:
        data = json.dumps(args["json"]).encode("utf-8")
        headers.setdefault("Content-Type", "application/json")
        method = "POST"
    request = urllib.request.Request(url, data=data, headers=headers, method=method)
    timeout = float(args.get("timeout") or 20)
    max_bytes = 8 * 1024 * 1024
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            raw = response.read(max_bytes + 1)
            status = response.status
            content_type = response.headers.get("Content-Type", "")
    except urllib.error.HTTPError as exc:
        body = exc.read(400).decode("utf-8", "replace")
        raise RuntimeError("HTTP %s from %s: %s" % (exc.code, url, body)) from exc
    if len(raw) > max_bytes:
        raise RuntimeError("response from %s exceeds %s bytes" % (url, max_bytes))
    payload = json.loads(raw.decode("utf-8")) if raw else None
    columns, rows = tabulate(payload)
    return {
        "columns": columns,
        "rows": rows,
        "status": status,
        "content_type": content_type,
        "url": url,
    }


def tabulate(payload):
    """Turn common JSON shapes into a rectangular table."""
    if isinstance(payload, list):
        if not payload:
            return [], []
        if all(isinstance(item, dict) for item in payload):
            columns = []
            for item in payload:
                for key in item:
                    if key not in columns:
                        columns.append(key)
            return columns, [[item.get(column) for column in columns] for item in payload]
        return ["value"], [[item] for item in payload]
    if isinstance(payload, dict):
        if isinstance(payload.get("columns"), list) and isinstance(payload.get("rows"), list):
            return [str(column) for column in payload["columns"]], payload["rows"]
        columns = list(payload.keys())
        return columns, [[payload[column] for column in columns]]
    return ["value"], [[payload]]"#;

const TOOL_HANDLERS: &str = r#"def run(args, context):
    """Replace this with the plugin's real operation.

    `context` contains workspace, lake_root, user, config and the declared
    secrets. Read files under the workspace or lake only if the manifest
    declares lake.read / lake.write / workspace.read.
    """
    return {
        "ok": True,
        "plugin": PLUGIN_ID,
        "tool": "run",
        "args": args,
        "workspace": context.get("workspace"),
        "user": context.get("user"),
    }"#;

const VISUAL_HANDLERS: &str = r#"def describe(args, context):
    """Return metadata the GraphCraft renderer/agent can turn into a visual."""
    return {
        "visual": {
            "id": args.get("id") or "visual",
            "kind": args.get("kind") or "bar",
            "title": args.get("title") or PLUGIN_NAME,
            "encodings": args.get("encodings") or {"x": "category", "y": "value"},
            "options": args.get("options") or {},
        }
    }"#;

const README_TEMPLATE: &str = r#"# @@NAME@@

@@DESCRIPTION@@

- **id:** `@@ID@@`
- **kind:** `@@KIND@@`
- **capabilities:** @@CAPABILITIES@@
- **entrypoint:** `python plugin.py` (working directory: the plugin directory)

## Tools

@@TOOLS@@

## Files

- `manifest.json` — the contract the host validates and installs.
- `plugin.py` — a runnable newline-delimited JSON-RPC 2.0 server.
- `README.md` — this file.

## Test locally

Run the plugin directly from this directory:

```powershell
python plugin.py
```

It waits for one JSON object per line. Paste the initialize request, press
Enter, then paste a tool call:

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocol":1,"context":{"workspace":"demo","lake_root":"C:\\GraphCraft\\lake","user":"you@example.com","config":{},"secrets":{}}}}
```

```json
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"ping","args":{"message":"hello"},"context":{"workspace":"demo","lake_root":"C:\\GraphCraft\\lake","user":"you@example.com","config":{},"secrets":{}}}}
```

Expected shape: `{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"name":"@@NAME@@","tools":[...]}}`
followed by a result containing `"ok": true`. Stop the loop with Ctrl+C or close
stdin (Ctrl+Z then Enter on Windows).

@@EXAMPLE_CALL@@

## Install in GraphCraft

Scaffolding already wrote this directory under the platform's `plugins/`
directory. From here:

1. Edit `plugin.py` and, if needed, `manifest.json`.
2. Ask the platform agent to run `plugin_install` with this directory's path
   (or call `PluginRegistry::install`), which validates the tree and enables it.
3. The tools become available as `plugin__@@ID@@__<tool>` once enabled.

You can also copy the directory into `plugins/@@ID@@` yourself and call
`set_enabled` on the registry. Never install code you have not reviewed.

## Security

The host starts this process with a minimal environment and only passes the
secrets declared in `manifest.json` (`secret_env` plus a matching
`secrets:<key>` capability). Tool results and stderr are untrusted data. Do not
log secrets, do not print anything except JSON-RPC to stdout, and keep network
access limited to what the `network` capability promises.
"#;
