# Building GraphCraft plugins

You are building a **GraphCraft plugin**: a small out-of-process program that the
platform agent can install and call. A plugin is a directory containing
`manifest.json` plus a runnable entrypoint. The host starts one process per tool
call, speaks newline-delimited JSON-RPC 2.0 over stdin/stdout, passes a minimal
environment and only the secrets the manifest declares, and enforces a timeout.

Use this guide as the specification. Prefer copying the scaffold produced by
`plugin_scaffold` (or the example at `crates/plugins/examples/rest_connector/`)
over writing the protocol loop from memory.

---

## 1. Workflow

1. `plugin_guide {}` — read this document.
2. `plugin_scaffold {"id": "sap_odata", "kind": "connector"}` creates a
   staging directory `<platform>/plugin-sources/sap_odata/` with
   `manifest.json`, `plugin.py` and `README.md`. The plugin starts disabled;
   edit the staged files with `plugin_write_file`, then install that path.
3. Edit the files in that directory. Implement the tool handlers; adjust the
   manifest only when you need new tools, capabilities or secrets.
4. Test the program directly with JSON lines (section 5) before installing.
5. `plugin_install {"path": "<absolute path to the plugin directory>"}` —
   validates the whole tree and enables the plugin. Installing the scaffold
   directory validates and enables it in place.
6. `plugin_enable {"id": "sap_odata", "enabled": true}` if you disabled it.
7. `plugin_call {"id": "sap_odata", "tool": "ping", "args": {}}` — end-to-end
   check. Every enabled plugin also contributes an agent tool named
   `plugin__<plugin-id>__<tool-name>`.

Never install third-party code without telling the user. Plugins are trusted
local code today; capabilities are declared and audited, not sandboxed.

---

## 2. Manifest reference

`manifest.json` is strict: **unknown fields are rejected**, so copy the shape
below exactly. All paths in the manifest are relative to the plugin directory.

```json
{
  "id": "sap_odata",
  "name": "SAP OData",
  "version": "0.1.0",
  "description": "Reads purchase orders from an SAP OData service.",
  "kind": "connector",
  "capabilities": ["network", "secrets:sap_token"],
  "entrypoint": {
    "command": "python",
    "args": ["plugin.py"],
    "cwd": "."
  },
  "config_schema": {
    "type": "object",
    "properties": {
      "base_url": { "type": "string" }
    },
    "required": ["base_url"],
    "additionalProperties": true
  },
  "secret_env": {
    "SAP_TOKEN": "sap_token"
  },
  "tools": [
    {
      "name": "ping",
      "description": "Health check.",
      "input_schema": { "type": "object", "properties": {} }
    },
    {
      "name": "fetch_orders",
      "description": "Fetch purchase orders as {columns, rows}.",
      "input_schema": {
        "type": "object",
        "properties": {
          "top": { "type": "integer", "minimum": 1, "maximum": 5000 }
        },
        "additionalProperties": false
      }
    }
  ]
}
```

### Field rules

| Field | Rule |
| --- | --- |
| `id` | `[a-z0-9][a-z0-9-_]*`. This is also the registry directory name. Never use `/`, `\`, `.` or `..`. |
| `name` | Non-empty display name. |
| `version` | Non-empty string. Semver is conventional (`0.1.0`) but not enforced. |
| `description` | Non-empty, one or two sentences. |
| `kind` | `"connector"`, `"tool"` or `"visual"`. |
| `capabilities` | Only `network`, `lake.read`, `lake.write`, `workspace.read`, `secrets:<key>`. Unknown strings fail installation. |
| `entrypoint.command` | Non-empty. Bare names such as `python`/`node` resolve through `PATH`; absolute paths are allowed. A relative path may not contain `..`. |
| `entrypoint.args` | Array of strings. Spaces and arbitrary arguments are passed verbatim (no shell). |
| `entrypoint.cwd` | Optional; relative to the plugin directory, no `..`, not absolute. Omit it or use `"."` for the plugin directory. This is the default. |
| `config_schema` | JSON Schema for the operator config (context.config). |
| `secret_env` | Map of `ENV_NAME` -> secret key. Every value needs a matching `secrets:<key>` capability. |
| `tools` | List of tools; names are unique and match `[a-z0-9_]+`. An empty list is allowed but contributes nothing to the agent. |
| `tools[].input_schema` | JSON Schema object (or boolean) for `args`. Use `"type": "object"` for tool calls. |

The registry also rejects a plugin tree with symlinks/reparse points, more than
4096 files, more than 2048 directories, a single file over 32 MiB, a total over
64 MiB, or nesting deeper than 32. `manifest.json` itself is capped at 1 MiB and
must be a regular file at the plugin root.

### Capabilities and secrets

Declare only what you use:

| Capability | Meaning |
| --- | --- |
| `network` | The plugin makes outbound HTTP/network calls. |
| `lake.read` | Reads files under `GRAPHCRAFT_LAKE_ROOT`. |
| `lake.write` | Writes files under `GRAPHCRAFT_LAKE_ROOT`. |
| `workspace.read` | Reads workspace metadata/files the host exposes. |
| `secrets:<key>` | The plugin may receive secret `<key>`. |

Secrets are supplied by the platform in `context.secrets`. The host filters
that map to keys covered by a `secrets:<key>` capability before sending the
context, and `secret_env` is the **only** way a secret becomes an environment
variable:

```json
"capabilities": ["network", "secrets:api_token"],
"secret_env": { "GC_API_TOKEN": "api_token" }
```

At call time the child sees `GC_API_TOKEN=<value>` and
`GRAPHCRAFT_PLUGIN_ID`, `GRAPHCRAFT_WORKSPACE`, `GRAPHCRAFT_LAKE_ROOT`,
`GRAPHCRAFT_USER`. It does **not** inherit the platform's environment beyond a
small allow-list (`PATH`, `SystemRoot`, `TEMP`, `PYTHONPATH`, TLS trust-store
variables, locale, ...). If a declared secret is missing from the host context,
the call fails before a process starts. Never put a secret value in a manifest,
README, source file, log line or tool result.

---

## 3. The stdio protocol

The host and plugin exchange **one JSON object per line**. `stdout` is reserved
for JSON-RPC; diagnostics go to `stderr`. The host captures up to 16 KiB of
stderr and includes a snippet in protocol/timeout errors.

The host performs this sequence, then closes stdin:

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocol":1,"context":{"workspace":"demo","lake_root":"C:\\GraphCraft\\lake","user":"you@example.com","config":{},"secrets":{}}}}
```

The initialize response must be a `result` object with `protocol` (exactly `1`),
a non-empty `name`, and a `tools` array:

```json
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"name":"SAP OData","tools":[{"name":"ping","description":"Health check.","input_schema":{"type":"object"}}]}}
```

Then one tool call:

```json
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"ping","args":{"message":"hello"},"context":{"workspace":"demo","lake_root":"C:\\GraphCraft\\lake","user":"you@example.com","config":{},"secrets":{}}}}
```

A successful response:

```json
{"jsonrpc":"2.0","id":2,"result":{"ok":true}}
```

The response `id` must match the request. If `result` is an object containing a
`content` key, the host returns that value; otherwise it returns the whole
`result`. Returning a plain object is simplest and recommended.

An error response:

```json
{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"HTTP 401 from upstream"}}
```

Useful codes: `-32700` parse error, `-32600` invalid request, `-32601` unknown
method/tool, `-32602` invalid params, `-32000` tool failure. Any JSON-RPC error
becomes a `PluginError` in the caller.

The host enforces a wall-clock timeout for spawn + initialize + call. On expiry
it kills and reaps the child. A plugin that writes anything other than a
JSON-RPC object to stdout is a protocol error, even if the tool itself succeeded.

---

## 4. Minimal runnable loop

This is the shape generated by `plugin_scaffold` (without the example handlers).
Keep it small and boring.

```python
#!/usr/bin/env python3
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
with open(os.path.join(HERE, "manifest.json"), "r", encoding="utf-8") as fh:
    MANIFEST = json.load(fh)

NAME = MANIFEST.get("name", "plugin")
TOOLS = MANIFEST.get("tools", [])


def reply(msg_id, result):
    print(json.dumps({"jsonrpc": "2.0", "id": msg_id, "result": result}),
          flush=True)


def fail(msg_id, code, message):
    print(json.dumps({"jsonrpc": "2.0", "id": msg_id,
                      "error": {"code": code, "message": message}}),
          flush=True)


def ping(args, context):
    return {"ok": True, "plugin": MANIFEST["id"], "echo": args}


HANDLERS = {"ping": ping}


def handle(request):
    msg_id = request.get("id")
    method = request.get("method")
    params = request.get("params") or {}
    if method == "initialize":
        reply(msg_id, {"protocol": 1, "name": NAME, "tools": TOOLS})
    elif method == "tools/call":
        handler = HANDLERS.get(params.get("name"))
        if handler is None:
            fail(msg_id, -32601, "unknown tool")
            return
        try:
            reply(msg_id, handler(params.get("args") or {},
                                  params.get("context") or {}))
        except Exception as exc:
            print("tool failed: %s" % exc, file=sys.stderr, flush=True)
            fail(msg_id, -32000, str(exc))
    else:
        fail(msg_id, -32601, "unknown method")


def main():
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            handle(json.loads(line))
        except Exception as exc:
            fail(None, -32700, "parse error: %s" % exc)
    return 0


if __name__ == "__main__":
    sys.exit(main())
```

`print(..., flush=True)` is fine for stdout replies because it writes exactly one
line. Never print debug text to stdout.

---

## 5. Local testing with JSON lines

Run the plugin in one terminal:

```powershell
cd C:\GraphCraft\plugins\sap_odata
python plugin.py
```

Paste requests one per line (Enter after each). Windows PowerShell:

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocol":1,"context":{"workspace":"demo","lake_root":"C:\\GraphCraft\\lake","user":"you@example.com","config":{"base_url":"http://localhost:8765"},"secrets":{"api_token":"test"}}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"ping","args":{"message":"hello"},"context":{"workspace":"demo","lake_root":"C:\\GraphCraft\\lake","user":"you@example.com","config":{},"secrets":{}}}}
```

Expected: one `result` line with `"protocol": 1`, then a `result` line containing
`"ok": true`. Stop with Ctrl+C (or Ctrl+Z then Enter to close stdin).

For a connector, test against a local mock instead of the internet. Put this in
`mock_server.py` (stdlib only) and run `python mock_server.py` in another
terminal:

```python
import json
from http.server import BaseHTTPRequestHandler, HTTPServer

ROWS = [{"id": 1, "region": "EU", "revenue": 120},
        {"id": 2, "region": "US", "revenue": 240}]


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        body = json.dumps(ROWS).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


HTTPServer(("127.0.0.1", 8765), Handler).serve_forever()
```

Then call `fetch_json` with `{"url": "http://127.0.0.1:8765/orders"}`. A correct
result is `{"columns": ["id", "region", "revenue"], "rows": [[1, "EU", 120], [2, "US", 240]], ...}`.
Tests you add to a repository must not require real network access; use a mock
or the echo test plugin.

---

## 6. Connector example: REST rows

Manifest: `kind: "connector"`, capability `network`, tools `ping` and
`fetch_json`. Handler:

```python
import json
import urllib.error
import urllib.parse
import urllib.request


def tabulate(payload):
    """Normalise common JSON shapes into {columns, rows}."""
    if isinstance(payload, list):
        if not payload:
            return [], []
        if all(isinstance(item, dict) for item in payload):
            columns = []
            for item in payload:
                for key in item:
                    if key not in columns:
                        columns.append(key)
            return columns, [[item.get(c) for c in columns] for item in payload]
        return ["value"], [[item] for item in payload]
    if isinstance(payload, dict):
        if isinstance(payload.get("columns"), list) and isinstance(payload.get("rows"), list):
            return [str(c) for c in payload["columns"]], payload["rows"]
        columns = list(payload.keys())
        return columns, [[payload[c] for c in columns]]
    return ["value"], [[payload]]


def fetch_json(args, context):
    url = args["url"]                    # required by the input schema
    parsed = urllib.parse.urlparse(url)
    if parsed.scheme not in ("http", "https"):
        raise ValueError("only http and https URLs are allowed")
    query = args.get("query") or {}
    if query:
        separator = "&" if parsed.query else "?"
        url = url + separator + urllib.parse.urlencode(query, doseq=True)

    headers = {"Accept": "application/json", "User-Agent": "graphcraft-plugin/sap_odata"}
    headers.update(args.get("headers") or {})

    request = urllib.request.Request(url, headers=headers, method="GET")
    timeout = float(args.get("timeout") or 20)
    max_bytes = 8 * 1024 * 1024
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            raw = response.read(max_bytes + 1)
            status = response.status
    except urllib.error.HTTPError as exc:
        raise RuntimeError("HTTP %s from %s" % (exc.code, url)) from exc

    if len(raw) > max_bytes:
        raise RuntimeError("response from %s exceeds %s bytes" % (url, max_bytes))
    payload = json.loads(raw.decode("utf-8")) if raw else None
    columns, rows = tabulate(payload)
    return {"columns": columns, "rows": rows, "status": status, "url": url}
```

Guidelines:

- Validate and normalise before returning. `{columns, rows}` is the platform's
  tabular convention; every row must have `len(columns)` values.
- Pass user-supplied values through headers/query encoding, never string
  concatenation into an HTTP request line.
- Limit response size and page/`$top` parameters; do not pull an unbounded table.
- Raise an exception with a safe message on HTTP/parse failure. Do not include
  tokens or full response bodies that may contain secrets.
- Put base URLs in `config_schema`/`context.config`, not hard-coded in source.

A complete, installable version lives at
`crates/plugins/examples/rest_connector/`.

---

## 7. Operator example: a tool that reads the lake

Manifest: `kind: "tool"`, capability `lake.read`, one tool `read_csv`. Declare
`lake.read` only if you actually read lake files.

```python
import csv
import os


def read_csv(args, context):
    root = os.path.realpath(context["lake_root"])
    relative = args["path"]
    full = os.path.realpath(os.path.join(root, relative))
    if os.path.commonpath([root, full]) != root:
        raise ValueError("path escapes the lake root")

    with open(full, newline="", encoding="utf-8") as handle:
        reader = csv.DictReader(handle)
        columns = reader.fieldnames or []
        rows = [[row.get(column) for column in columns] for row in reader]
    return {"columns": columns, "rows": rows, "path": relative}
```

Operator tools should be deterministic and idempotent where possible: the agent
may retry a call. Write outputs to a new path or return a value; do not mutate
existing warehouse tables unless the manifest declares `lake.write` and the
user asked for a write. Put tunable parameters in `input_schema` and
`config_schema` so the agent can fill them correctly.

For a pure computation tool (no lake access), return the result directly:

```python
def summarize(args, context):
    values = [float(value) for value in args.get("values", [])]
    if not values:
        raise ValueError("values must not be empty")
    return {
        "count": len(values),
        "sum": sum(values),
        "mean": sum(values) / len(values),
        "min": min(values),
        "max": max(values),
    }
```

---

## 8. Visual metadata example

Visual plugins describe **how** to render data; they do not draw pixels. Manifest
`kind: "visual"`, no special capability, tool `describe`.

```json
{
  "name": "describe",
  "description": "Return visual metadata.",
  "input_schema": {
    "type": "object",
    "properties": {
      "id": { "type": "string" },
      "kind": { "type": "string" },
      "title": { "type": "string" },
      "encodings": { "type": "object" },
      "options": { "type": "object" }
    }
  }
}
```

Handler:

```python
def describe(args, context):
    return {
        "visual": {
            "id": args.get("id") or "revenue_by_region",
            "kind": args.get("kind") or "bar",
            "title": args.get("title") or "Revenue by region",
            "encodings": args.get("encodings") or {
                "x": {"field": "region", "type": "nominal"},
                "y": {"field": "revenue", "type": "quantitative"}
            },
            "options": args.get("options") or {"stacked": False}
        }
    }
```

Return `kind` values the renderer understands (`bar`, `line`, `area`, `point`,
`scatter`, `table`, ...). Keep encodings data-only (field names and types), not
row values. If you need to transform data, add a companion tool rather than
embedding rows in the visual metadata.

---

## 9. Install, replace, enable, remove

`PluginRegistry::install(source)`:

- reads and validates `manifest.json` before copying;
- walks the entire source tree, rejects symlinks/reparse points and escapes,
  and enforces the size limits;
- stages the copy in a hidden directory, then publishes `plugins/<id>`;
- replacing an existing id is atomic for readers (old complete tree or new
  complete tree) and preserves the previous `enabled` flag, refreshes
  `installed_at`, and clears `last_error`;
- if `source` is already `plugins/<id>` (the scaffold flow), validates and
  enables it in place instead of copying onto itself.

`set_enabled(id, bool)` toggles state. `remove(id)` deletes the directory and
state. `list()` is sorted by id and merges each valid manifest with
`state.json`. A hand-copied plugin without state is treated as disabled; a
directory with an invalid/mismatched manifest is skipped by `list`/`get`.

The host refuses to call a disabled plugin or a tool that is not declared in its
manifest. The platform records capabilities and calls in the audit trail; keep
the declared list honest.

---

## 10. Checklist before declaring success

- [ ] `id` matches `[a-z0-9][a-z0-9-_]*`; every tool name matches `[a-z0-9_]+`
      and is unique.
- [ ] `name`, `version`, `description` are non-empty; `kind` is one of the three.
- [ ] `manifest.json` has no unknown fields and parses with the host.
- [ ] Entrypoint runs from the plugin directory; `cwd` is relative with no `..`.
- [ ] No symlinks, no absolute paths to files outside the plugin, no huge trees.
- [ ] `plugin.py` reads and writes one JSON object per line; stdout has no logs.
- [ ] `initialize` returns `protocol: 1`, a name and a tools array; response ids
      match request ids.
- [ ] Every tool has a useful `description` and an `input_schema`; required
      parameters are marked.
- [ ] Tool failures return JSON-RPC errors with safe messages (no secrets, no
      huge bodies).
- [ ] `secret_env` uses valid env names; every secret key has a
      `secrets:<key>` capability; secrets are read from the environment and
      never logged or returned.
- [ ] Capabilities match behaviour: `network` only if HTTP is used, `lake.*`
      only if lake files are touched.
- [ ] Tested `initialize` and every tool locally with JSON lines; HTTP was tested
      against a mock, not the public internet.
- [ ] Scaffold directory installed (`plugin_install`) and `ping` called through
      `plugin_call`.
- [ ] README explains local test, install and security.
