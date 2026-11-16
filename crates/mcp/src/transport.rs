//! Transports: stdio, newline delimited TCP and JSON-RPC over HTTP.

use crate::{Server, handle_json_line};
use serde_json::{Value as J, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

/// Blocking stdio loop, the transport every MCP client supports.
pub fn serve_stdio(server: Server) -> std::io::Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let reader = BufReader::new(stdin.lock());
    for line in reader.lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(resp) = handle_json_line(&server, &line) {
            writeln!(stdout, "{resp}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

/// Newline delimited JSON-RPC over TCP. Returns the bound address.
pub fn serve_tcp(server: Server, addr: &str) -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind(addr)?;
    let local = listener.local_addr()?;
    thread::spawn(move || {
        for stream in listener.incoming() {
            match stream {
                Ok(s) => {
                    let server = server.clone();
                    thread::spawn(move || handle_tcp_client(server, s));
                }
                Err(_) => continue,
            }
        }
    });
    Ok(local)
}

fn handle_tcp_client(server: Server, stream: TcpStream) {
    let _ = stream.set_nodelay(true);
    let mut writer = match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    };
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(resp) = handle_json_line(&server, &line) {
            if writeln!(writer, "{resp}").is_err() {
                break;
            }
            let _ = writer.flush();
        }
    }
}

/// Minimal HTTP endpoint. `POST /mcp` with a JSON-RPC body returns JSON.
/// This is intentionally small: it is for agents and scripts, not browsers.
pub fn serve_http(server: Server, addr: &str) -> std::io::Result<SocketAddr> {
    let http = tiny_http::Server::http(addr)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::AddrInUse, e.to_string()))?;
    let local = http
        .server_addr()
        .to_ip()
        .unwrap_or_else(|| "127.0.0.1:0".parse().unwrap());
    let inner = Arc::new(http);
    thread::spawn(move || {
        for mut request in inner.incoming_requests() {
            let url = request.url().to_string();
            let method = request.method().clone();
            let cors = |r: tiny_http::Response<std::io::Cursor<Vec<u8>>>| {
                r.with_header(
                    tiny_http::Header::from_bytes(&b"Access-Control-Allow-Origin"[..], &b"*"[..])
                        .unwrap(),
                )
                .with_header(
                    tiny_http::Header::from_bytes(
                        &b"Access-Control-Allow-Headers"[..],
                        &b"content-type"[..],
                    )
                    .unwrap(),
                )
            };
            if method == tiny_http::Method::Options {
                let _ = request.respond(cors(
                    tiny_http::Response::from_string(String::new()).with_status_code(204),
                ));
                continue;
            }
            if method == tiny_http::Method::Get && (url == "/health" || url == "/") {
                let body = json!({
                    "ok": true,
                    "server": "graphcraft",
                    "transport": "http",
                    "mcp": "POST /mcp"
                })
                .to_string();
                let _ = request.respond(cors(
                    tiny_http::Response::from_string(body).with_header(
                        tiny_http::Header::from_bytes(
                            &b"Content-Type"[..],
                            &b"application/json"[..],
                        )
                        .unwrap(),
                    ),
                ));
                continue;
            }
            if method == tiny_http::Method::Post && (url == "/mcp" || url == "/") {
                let mut body = String::new();
                if request.as_reader().read_to_string(&mut body).is_err() {
                    let _ = request.respond(cors(tiny_http::Response::from_string(
                        "could not read body",
                    )));
                    continue;
                }
                let resp = match handle_json_line(&server, &body) {
                    Some(r) => r,
                    None => json!({"jsonrpc":"2.0","result":{}}).to_string(),
                };
                let _ = request.respond(cors(
                    tiny_http::Response::from_string(resp)
                        .with_status_code(200)
                        .with_header(
                            tiny_http::Header::from_bytes(
                                &b"Content-Type"[..],
                                &b"application/json"[..],
                            )
                            .unwrap(),
                        ),
                ));
                continue;
            }
            let _ = request.respond(cors(tiny_http::Response::from_string(
                json!({"error":"not found"}).to_string(),
            )));
        }
    });
    Ok(local)
}

/// One request/response round trip against an HTTP endpoint, used by tests and
/// the `graphcraft ping` CLI subcommand.
pub fn http_roundtrip(addr: &str, body: &J) -> Result<J, String> {
    use std::net::TcpStream as Tcp;
    let mut stream = Tcp::connect(addr).map_err(|e| e.to_string())?;
    let body = body.to_string();
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut buf = String::new();
    stream.read_to_string(&mut buf).map_err(|e| e.to_string())?;
    let body = buf
        .split("\r\n\r\n")
        .nth(1)
        .ok_or("malformed http response")?;
    serde_json::from_str(body).map_err(|e| format!("{e}: {body}"))
}
