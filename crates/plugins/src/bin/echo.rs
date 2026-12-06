//! Test plugin used by the host integration tests.
//!
//! It speaks the same newline-delimited JSON-RPC 2.0 protocol as generated
//! plugins and provides four tools:
//!
//! - `echo` returns its arguments unchanged (including nested values);
//! - `fail` returns a JSON-RPC error;
//! - `inspect` returns argv, cwd and the complete child environment, which lets
//!   tests prove the host's environment/secret filtering;
//! - `sleep` sleeps for `ms` milliseconds, which lets tests exercise timeouts.
//!
//! The binary is intentionally dependency-free apart from `serde_json`.

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::time::Duration;

use serde_json::{Value, json};

fn main() {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(line) => line,
            Err(_) => break,
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(error) => {
                write_error(
                    &mut stdout,
                    Value::Null,
                    -32700,
                    &format!("parse error: {error}"),
                );
                continue;
            }
        };
        handle(&mut stdout, &request);
    }
}

fn handle(stdout: &mut io::Stdout, request: &Value) {
    let Some(object) = request.as_object() else {
        write_error(stdout, Value::Null, -32600, "invalid request");
        return;
    };
    let id = object.get("id").cloned().unwrap_or(Value::Null);
    let method = object.get("method").and_then(Value::as_str).unwrap_or("");
    let params = object.get("params").cloned().unwrap_or(Value::Null);

    match method {
        "initialize" => {
            let protocol = params.get("protocol").and_then(Value::as_u64).unwrap_or(1);
            if protocol != 1 {
                write_error(stdout, id, -32602, "unsupported protocol; expected 1");
                return;
            }
            let result = json!({
                "protocol": 1,
                "name": "graphcraft-plugin-echo",
                "tools": [
                    {
                        "name": "echo",
                        "description": "Echo the supplied arguments.",
                        "input_schema": {"type": "object"}
                    },
                    {
                        "name": "fail",
                        "description": "Return a JSON-RPC error.",
                        "input_schema": {"type": "object"}
                    },
                    {
                        "name": "inspect",
                        "description": "Return argv, cwd and environment.",
                        "input_schema": {"type": "object"}
                    },
                    {
                        "name": "sleep",
                        "description": "Sleep for args.ms milliseconds.",
                        "input_schema": {"type": "object"}
                    }
                ]
            });
            write_result(stdout, id, result);
        }
        "tools/call" => {
            let tool = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("args").cloned().unwrap_or_else(|| json!({}));
            match tool {
                "echo" => write_result(stdout, id, args),
                "fail" => {
                    let message = args
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("requested failure");
                    write_error(stdout, id, -32042, message);
                }
                "inspect" => {
                    let environment: BTreeMap<String, String> = std::env::vars().collect();
                    let cwd = std::env::current_dir()
                        .map(|path| path.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let result = json!({
                        "args": args,
                        "argv": std::env::args().collect::<Vec<_>>(),
                        "cwd": cwd,
                        "env": environment,
                        "context": params.get("context").cloned().unwrap_or(Value::Null),
                    });
                    write_result(stdout, id, result);
                }
                "sleep" => {
                    let millis = args.get("ms").and_then(Value::as_u64).unwrap_or(0);
                    std::thread::sleep(Duration::from_millis(millis));
                    write_result(stdout, id, json!({ "slept_ms": millis }));
                }
                other => {
                    write_error(stdout, id, -32601, &format!("unknown tool: {other}"));
                }
            }
        }
        "shutdown" => write_result(stdout, id, json!({ "ok": true })),
        other => {
            write_error(stdout, id, -32601, &format!("unknown method: {other}"));
        }
    }
}

fn write_result(stdout: &mut io::Stdout, id: Value, result: Value) {
    write_message(
        stdout,
        json!({ "jsonrpc": "2.0", "id": id, "result": result }),
    );
}

fn write_error(stdout: &mut io::Stdout, id: Value, code: i64, message: &str) {
    write_message(
        stdout,
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message }
        }),
    );
}

fn write_message(stdout: &mut io::Stdout, message: Value) {
    let _ = writeln!(stdout, "{message}");
    let _ = stdout.flush();
}
