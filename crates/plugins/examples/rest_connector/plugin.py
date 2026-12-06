#!/usr/bin/env python3
"""REST connector example for GraphCraft.

Newline-delimited JSON-RPC 2.0 on stdin/stdout, Python standard library only.
The `fetch_json` tool turns a JSON array of objects (or a JSON object) into
GraphCraft's `{columns, rows}` shape.

Try it locally:

    python plugin.py
    {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocol":1,"context":{"workspace":"demo","lake_root":"lake","user":"you@example.com","config":{},"secrets":{}}}}
    {"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"fetch_json","args":{"url":"https://jsonplaceholder.typicode.com/users"},"context":{"workspace":"demo","lake_root":"lake","user":"you@example.com","config":{},"secrets":{}}}}
"""

import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
with open(os.path.join(HERE, "manifest.json"), "r", encoding="utf-8") as handle:
    MANIFEST = json.load(handle)

PLUGIN_ID = MANIFEST.get("id", "rest_connector")
PLUGIN_NAME = MANIFEST.get("name", "REST Connector")
TOOLS = MANIFEST.get("tools", [])
MAX_RESPONSE_BYTES = 8 * 1024 * 1024
DEFAULT_TIMEOUT = 20.0


def log(*parts):
    print(*parts, file=sys.stderr, flush=True)


def reply(msg_id, result):
    payload = {"jsonrpc": "2.0", "id": msg_id, "result": result}
    sys.stdout.write(json.dumps(payload, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def fail(msg_id, code, message):
    payload = {
        "jsonrpc": "2.0",
        "id": msg_id,
        "error": {"code": code, "message": message},
    }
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
            return columns, [[item.get(column) for column in columns] for item in payload]
        return ["value"], [[item] for item in payload]
    if isinstance(payload, dict):
        if isinstance(payload.get("columns"), list) and isinstance(payload.get("rows"), list):
            return [str(column) for column in payload["columns"]], payload["rows"]
        columns = list(payload.keys())
        return columns, [[payload[column] for column in columns]]
    return ["value"], [[payload]]


def _absolute_url(url, context):
    parsed = urllib.parse.urlparse(url)
    if not parsed.scheme:
        base_url = (context.get("config") or {}).get("base_url")
        if not base_url:
            raise ValueError("url must be absolute or context.config.base_url must be set")
        url = base_url.rstrip("/") + "/" + url.lstrip("/")
        parsed = urllib.parse.urlparse(url)
    if parsed.scheme not in ("http", "https"):
        raise ValueError("only http and https URLs are allowed")
    return url


def fetch_json(args, context):
    url = args.get("url")
    if not isinstance(url, str) or not url:
        raise ValueError("fetch_json requires a non-empty url")
    url = _absolute_url(url, context)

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
    if method not in ("GET", "POST"):
        raise ValueError("method must be GET or POST")
    if "json" in args:
        data = json.dumps(args["json"]).encode("utf-8")
        headers.setdefault("Content-Type", "application/json")
        method = "POST"

    configured_timeout = (context.get("config") or {}).get("timeout_seconds")
    timeout = float(args.get("timeout") or configured_timeout or DEFAULT_TIMEOUT)
    request = urllib.request.Request(url, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            status = response.status
            content_type = response.headers.get("Content-Type", "")
            raw = response.read(MAX_RESPONSE_BYTES + 1)
    except urllib.error.HTTPError as exc:
        raise RuntimeError("HTTP %s from %s" % (exc.code, url)) from exc
    except urllib.error.URLError as exc:
        raise RuntimeError("request to %s failed: %s" % (url, exc.reason)) from exc

    if len(raw) > MAX_RESPONSE_BYTES:
        raise RuntimeError("response from %s exceeds %s bytes" % (url, MAX_RESPONSE_BYTES))
    payload = json.loads(raw.decode("utf-8")) if raw else None
    columns, rows = tabulate(payload)
    return {
        "columns": columns,
        "rows": rows,
        "status": status,
        "content_type": content_type,
        "url": url,
    }


HANDLERS = {
    "ping": ping,
    "fetch_json": fetch_json,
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
