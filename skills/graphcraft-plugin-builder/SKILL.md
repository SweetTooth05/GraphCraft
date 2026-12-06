---
name: graphcraft-plugin-builder
description: Build, test and install GraphCraft plugins (connectors, tools, visual metadata) as out-of-process JSON-RPC programs. Use when a user asks for an SAP/OData/REST/SQL connector, a custom transform, a plugin tool, or wants the Studio agent to generate a plugin.
---

# GraphCraft plugin builder

A GraphCraft plugin is a directory with a strict `manifest.json` and an
executable entrypoint. The host starts one process per tool call and speaks
newline-delimited JSON-RPC 2.0 over stdin/stdout. There is no server framework to
install and no language restriction.

The canonical, detailed specification is
[`crates/plugins/GUIDE.md`](../../crates/plugins/GUIDE.md). Inside Studio, call
the `plugin_guide` tool to read the same document, then use `plugin_scaffold`,
`plugin_write_file`, `plugin_install` and `plugin_enable`.

## Workflow

1. Ask the user which system, endpoint, auth method and entities they need.
2. In Studio: `plugin_guide {}` then
   `plugin_scaffold {"id":"sap_odata","kind":"connector"}`.
   Outside Studio: create a directory with `manifest.json`, `plugin.py` and
   `README.md` (copy `crates/plugins/examples/rest_connector/`).
3. Implement small tools with JSON-Schema inputs. A connector should expose
   discovery and fetch tools that return `{ "columns": [...], "rows": [[...]] }`.
4. Test the JSON-RPC loop directly (pipe two request lines into the program).
5. `plugin_install {"path":"<plugin dir>"}`, then
   `plugin_call {"id":"sap_odata","tool":"ping","args":{}}`.
6. Every enabled plugin appears in the agent tool list as
   `plugin__<plugin-id>__<tool-name>`; use it to land rows with `lake_append` or
   to hand data to a pipeline.

## Manifest shape

```json
{
  "id": "sap_odata",
  "name": "SAP OData",
  "version": "0.1.0",
  "description": "Reads purchase orders from an SAP OData service.",
  "kind": "connector",
  "capabilities": ["network", "secrets:sap_token"],
  "entrypoint": { "command": "python", "args": ["plugin.py"], "cwd": "." },
  "config_schema": { "type": "object", "properties": { "base_url": { "type": "string" } } },
  "secret_env": { "SAP_TOKEN": "sap_token" },
  "tools": [
    { "name": "ping", "description": "Health check.", "input_schema": { "type": "object" } },
    {
      "name": "fetch_orders",
      "description": "Fetch purchase orders as columns/rows.",
      "input_schema": {
        "type": "object",
        "properties": { "top": { "type": "integer", "minimum": 1 } }
      }
    }
  ]
}
```

Rules: id `[a-z0-9][a-z0-9-_]*`; kind `connector|tool|visual`; capabilities only
`network`, `lake.read`, `lake.write`, `workspace.read`, `secrets:<key>`;
unknown manifest fields are rejected; `secret_env` keys must have a matching
`secrets:<key>` capability.

## Protocol

```text
-> {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocol":1,"context":{"workspace":"contoso","lake_root":"...","user":"...","config":{},"secrets":{}}}}
<- {"jsonrpc":"2.0","id":1,"result":{"protocol":1,"name":"sap_odata","tools":["ping","fetch_orders"]}}
-> {"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"fetch_orders","args":{"top":100},"context":{...}}}
<- {"jsonrpc":"2.0","id":2,"result":{"content":{"columns":["id","amount"],"rows":[[1,42.5]]}}}
```

Write diagnostics to stderr, never stdout. The process is killed on timeout;
one call equals one process, so do not rely on in-memory state across calls.

## Connector guidance

- Prefer OData v4 for SAP S/4HANA (`/sap/opu/odata4/...`), then RFC/BAPI through
  a sidecar for older systems.
- Implement `discover` (entity sets/columns) separately from `fetch` so the
  agent can call `lake_create_table` before `lake_append`.
- Page explicitly (`$top`, `$skip` or `$skiptoken`), cap rows, and return a
  stable column order.
- Never embed credentials. Declare `secrets:<key>` and read the environment
  variable named in `secret_env`; configure the value in
  `<platform>/plugin-secrets.json`.
- Require `network` capability for outbound HTTP. Use timeouts and surface the
  provider's error body without secrets.
- Land data through the host tools: `lake_create_table`, then `lake_append`.
  A pipeline can then read the landed Delta table and transform it.

## Safety

Plugins are trusted local code and are not sandboxed yet. Do not install
third-party plugins without telling the user. State the capabilities a plugin
requests. Keep tools narrow and validate all inputs.
