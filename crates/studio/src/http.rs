//! Tiny HTTP plumbing: request parsing and response helpers.

use crate::platform::Platform;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::Arc;
use tiny_http::{Header, Method, Response, StatusCode};

pub struct Reply {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}

/// A routed error that still carries the HTTP status. `From<String>` makes
/// `?` on plain domain errors produce a 400 without boilerplate.
#[derive(Debug)]
pub struct HttpError {
    pub status: u16,
    pub message: String,
}

impl HttpError {
    pub fn new(status: u16, message: impl Into<String>) -> HttpError {
        HttpError {
            status,
            message: message.into(),
        }
    }
}

impl From<String> for HttpError {
    fn from(value: String) -> Self {
        HttpError::new(400, value)
    }
}

impl From<&str> for HttpError {
    fn from(value: &str) -> Self {
        HttpError::new(400, value)
    }
}

impl From<(u16, String)> for HttpError {
    fn from((status, message): (u16, String)) -> Self {
        HttpError::new(status, message)
    }
}

impl From<std::io::Error> for HttpError {
    fn from(value: std::io::Error) -> Self {
        HttpError::new(500, value.to_string())
    }
}

pub type HttpResult<T> = Result<T, HttpError>;

impl Reply {
    pub fn json(v: Value) -> Reply {
        Reply {
            status: 200,
            content_type: "application/json; charset=utf-8".into(),
            body: serde_json::to_vec_pretty(&v).unwrap_or_default(),
            headers: vec![],
        }
    }

    pub fn error(status: u16, msg: impl Into<String>) -> Reply {
        let body = serde_json::json!({ "error": msg.into() });
        Reply {
            status,
            content_type: "application/json; charset=utf-8".into(),
            body: serde_json::to_vec(&body).unwrap_or_default(),
            headers: vec![],
        }
    }

    pub fn text(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Reply {
        Reply {
            status,
            content_type: content_type.into(),
            body: body.into(),
            headers: vec![],
        }
    }

    pub fn html(body: impl Into<String>) -> Reply {
        Reply::text(200, "text/html; charset=utf-8", body.into().into_bytes())
    }

    pub fn svg(body: impl Into<String>) -> Reply {
        Reply::text(
            200,
            "image/svg+xml; charset=utf-8",
            body.into().into_bytes(),
        )
    }

    pub fn redirect(url: impl Into<String>) -> Reply {
        Reply {
            status: 302,
            content_type: "text/plain; charset=utf-8".into(),
            body: Vec::new(),
            headers: vec![("Location".into(), url.into())],
        }
    }

    pub fn with_header(mut self, name: &str, value: impl Into<String>) -> Reply {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn cookie(
        self,
        name: &str,
        value: &str,
        max_age: i64,
        http_only: bool,
        secure: bool,
    ) -> Reply {
        let mut cookie = format!("{name}={value}; Path=/; SameSite=Lax; Max-Age={max_age}");
        if http_only {
            cookie.push_str("; HttpOnly");
        }
        if secure {
            cookie.push_str("; Secure");
        }
        self.with_header("Set-Cookie", cookie)
    }

    pub fn clear_cookie(self, name: &str) -> Reply {
        self.with_header(
            "Set-Cookie",
            format!("{name}=; Path=/; SameSite=Lax; Max-Age=0; HttpOnly"),
        )
    }
}

pub struct Request {
    pub method: String,
    pub path: String,
    pub query: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub cookies: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn json(&self) -> Result<Value, String> {
        if self.body.is_empty() {
            return Ok(Value::Object(Default::default()));
        }
        serde_json::from_slice(&self.body).map_err(|e| format!("invalid JSON body: {e}"))
    }

    pub fn query_usize(&self, key: &str, default: usize) -> usize {
        self.query
            .get(key)
            .and_then(|s| s.parse().ok())
            .unwrap_or(default)
    }
}

pub fn serve(platform: Arc<Platform>, host: &str, port: u16) -> Result<(), String> {
    let address = format!("{host}:{port}");
    let server = tiny_http::Server::http(&address)
        .map_err(|e| format!("cannot bind http://{address}: {e}"))?;
    let base = format!("http://{host}:{port}");
    eprintln!("GraphCraft Studio: {base}");
    eprintln!("  platform root: {}", platform.root.display());
    eprintln!(
        "  auth: {} · workspaces: {}",
        platform.config().auth.mode,
        platform.config().workspaces.len()
    );
    for request in server.incoming_requests() {
        let platform = platform.clone();
        std::thread::spawn(move || {
            handle_request(&platform, request);
        });
    }
    Ok(())
}

fn respond(request: tiny_http::Request, reply: Reply) {
    let mut response = Response::from_data(reply.body).with_status_code(StatusCode(reply.status));
    for (name, value) in &reply.headers {
        if let Ok(header) = Header::from_bytes(name.as_bytes(), value.as_bytes()) {
            response = response.with_header(header);
        }
    }
    if let Ok(header) =
        Header::from_bytes(b"Content-Type".as_slice(), reply.content_type.as_bytes())
    {
        response = response.with_header(header);
    }
    if let Ok(header) = Header::from_bytes(b"Cache-Control".as_slice(), b"no-store".as_slice()) {
        response = response.with_header(header);
    }
    let _ = request.respond(response);
}

fn handle_request(platform: &Arc<Platform>, mut request: tiny_http::Request) {
    let (path, query) = split_url(request.url());
    let method = match request.method() {
        Method::Get => "GET",
        Method::Post => "POST",
        Method::Put => "PUT",
        Method::Patch => "PATCH",
        Method::Delete => "DELETE",
        Method::Head => "HEAD",
        Method::Options => "OPTIONS",
        _ => "GET",
    }
    .to_string();
    let mut headers = BTreeMap::new();
    for header in request.headers() {
        headers.insert(
            header.field.as_str().to_ascii_lowercase().to_string(),
            header.value.as_str().trim().to_string(),
        );
    }
    let cookies = parse_cookies(headers.get("cookie").map(String::as_str).unwrap_or(""));
    let mut body = Vec::new();
    if let Err(e) = request
        .as_reader()
        .take(32 * 1024 * 1024)
        .read_to_end(&mut body)
    {
        respond(
            request,
            Reply::error(400, format!("could not read body: {e}")),
        );
        return;
    }
    let req = Request {
        method,
        path,
        query,
        headers,
        cookies,
        body,
    };
    let reply = route(platform, &req);
    platform.metrics.record(reply.status);
    respond(request, reply);
}

fn route(platform: &Arc<Platform>, req: &Request) -> Reply {
    if req.method == "OPTIONS" {
        return Reply::text(204, "text/plain", Vec::new());
    }
    if req.path == "/" || req.path == "/index.html" {
        return crate::web::index();
    }
    if req.path == "/assets/app.css" {
        return Reply::text(
            200,
            "text/css; charset=utf-8",
            crate::web::css().into_bytes(),
        );
    }
    if req.path == "/assets/app.js" {
        return Reply::text(
            200,
            "application/javascript; charset=utf-8",
            crate::web::js().into_bytes(),
        );
    }
    if req.path == "/assets/icons.js" {
        return Reply::text(
            200,
            "application/javascript; charset=utf-8",
            crate::web::icons().into_bytes(),
        );
    }
    if req.path == "/favicon.ico" || req.path == "/robots.txt" {
        return Reply::text(204, "text/plain", Vec::new());
    }
    if let Some(result) = crate::platform::api::public(platform, req) {
        return result.unwrap_or_else(|e| Reply::error(e.status, e.message));
    }

    let Some(session) = platform.authenticate(req) else {
        return Reply::error(401, "authentication required");
    };
    let access = match platform.access(session, req) {
        Ok(access) => access,
        Err(e) => return Reply::error(403, e),
    };
    if let Some(origin) = req.headers.get("origin") {
        if req.method != "GET" && req.method != "HEAD" {
            let base = platform.base_url(req);
            if origin != &base && !base.is_empty() {
                return Reply::error(403, "cross-origin request rejected");
            }
        }
    }

    if let Some(result) = crate::platform::api::authed(platform, &access, req) {
        let reply = result.unwrap_or_else(|e| Reply::error(e.status, e.message));
        if req.method != "GET" && !req.path.starts_with("/auth") {
            audit_request(platform, &access, req, reply.status);
        }
        return reply;
    }

    let capability = crate::platform::api::capability_for(&req.method, &req.path);
    if !access.allows(capability) {
        return Reply::error(403, "your role does not allow this action");
    }
    let studio = match platform.studio(&access.workspace) {
        Ok(studio) => studio,
        Err(e) => return Reply::error(500, e),
    };
    let reply = match crate::router::dispatch(&studio, req) {
        Ok(reply) => reply,
        Err(e) => Reply::error(e.status, e.message),
    };
    if req.method != "GET" && !req.path.starts_with("/auth") {
        audit_request(platform, &access, req, reply.status);
    }
    reply
}

fn audit_request(
    platform: &Arc<Platform>,
    access: &crate::platform::Access,
    req: &Request,
    status: u16,
) {
    crate::platform::audit::log(
        &platform.audit,
        &access.workspace,
        &access.session.identity.name,
        &access.email(),
        &req.method,
        &req.path,
        status,
        &format!("{} {}", req.method, req.path),
    );
}

fn parse_cookies(header: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for pair in header.split(';') {
        let pair = pair.trim();
        if pair.is_empty() {
            continue;
        }
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        out.insert(name.trim().to_string(), value.trim().to_string());
    }
    out
}

pub fn split_url(url: &str) -> (String, BTreeMap<String, String>) {
    let (path, raw_query) = url.split_once('?').unwrap_or((url, ""));
    let path = percent_decode(path);
    let mut query = BTreeMap::new();
    for pair in raw_query.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        query.insert(percent_decode(k), percent_decode(v));
    }
    (path, query)
}

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_query_and_path() {
        let (path, query) = split_url("/api/lake/tables?db=sales&q=total%20sales");
        assert_eq!(path, "/api/lake/tables");
        assert_eq!(query.get("db").map(String::as_str), Some("sales"));
        assert_eq!(query.get("q").map(String::as_str), Some("total sales"));
    }

    #[test]
    fn decodes_plus() {
        assert_eq!(percent_decode("a+b%2Fc"), "a b/c");
    }
}
