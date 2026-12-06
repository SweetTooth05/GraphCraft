# REST Connector

Example GraphCraft **connector** plugin. It fetches a JSON REST endpoint with the
Python standard library and returns `{columns, rows}` so the platform can treat
the response like a table.

- **id:** `rest_connector`
- **kind:** `connector`
- **capabilities:** `network`
- **entrypoint:** `python plugin.py`
- **tools:** `ping`, `fetch_json`

## Try it

```powershell
cd crates\plugins\examples\rest_connector
python plugin.py
```

Paste this initialize request, then a tool call (one JSON object per line):

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocol":1,"context":{"workspace":"demo","lake_root":"C:\\GraphCraft\\lake","user":"you@example.com","config":{},"secrets":{}}}}
```

```json
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"fetch_json","args":{"url":"https://jsonplaceholder.typicode.com/users"},"context":{"workspace":"demo","lake_root":"C:\\GraphCraft\\lake","user":"you@example.com","config":{},"secrets":{}}}}
```

The second response contains `columns`, `rows`, `status`, `content_type` and the
final `url`. A JSON array of objects becomes one row per object and a union of
their keys as columns. A single object becomes one row. An array of scalars
becomes one `value` column.

No internet access is required for the repository tests; this README uses a
public demo endpoint only for a manual smoke test.

## Test with a local mock (no network)

Create `mock_server.py` in this directory:

```python
import json
from http.server import BaseHTTPRequestHandler, HTTPServer

ROWS = [{"id": 1, "name": "alpha"}, {"id": 2, "name": "beta"}]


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

Run it in a second terminal:

```powershell
python mock_server.py
```

Then call `fetch_json` with `{"url": "http://127.0.0.1:8765/rows"}`. Expected:

```json
{"columns":["id","name"],"rows":[[1,"alpha"],[2,"beta"]],"status":200,"content_type":"application/json","url":"http://127.0.0.1:8765/rows"}
```

## Install

From a GraphCraft platform root, install this directory with the registry (or
ask the agent to run `plugin_install` with its absolute path):

```rust
let registry = graphcraft_plugins::PluginRegistry::open("plugins")?;
let plugin = registry.install(std::path::Path::new(
    "crates/plugins/examples/rest_connector",
))?;
assert!(plugin.enabled);
```

Once enabled, the agent sees `plugin__rest_connector__ping` and
`plugin__rest_connector__fetch_json`. Set `context.config.base_url` if you want
to pass relative URLs; otherwise pass an absolute `url` on every call.

## Security notes

- `network` is declared because the plugin performs outbound HTTP(S).
- This example has no secrets. For an authenticated API, add a
  `secrets:<key>` capability plus `secret_env` mapping and read the value from
  the environment. Never place a token in the manifest or source.
- Only `http`/`https` URLs are accepted; responses are capped at 8 MiB.
- Error messages include the URL and status, not headers or credentials.
