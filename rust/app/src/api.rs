//! Loopback HTTP control API plus the static UI.
//!
//! NOTE: Bound to 127.0.0.1 on an ephemeral port. Every API call needs the per-run token as a header, or as the HttpOnly cookie with a matching Origin for writes.
//! NOTE: The Host header must be this server's own loopback address, which defeats DNS rebinding. Only a fixed list of files is ever served.

use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;

use copyclip_core::proto::{ct_eq, new_token};
use regex::Regex;
use serde_json::{json, Map, Value};
use tiny_http::{Header, Method, Request, Response, Server};

use crate::service::{Reply, Service, ServiceError};

const LOG: &str = "copyclip.api";
const MAX_BODY: usize = 256 * 1024;
const COOKIE: &str = "cc_token";
// NOTE: api.github.com is reachable only for the update check the person starts in Settings.
const CSP: &str =
    "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self' https://api.github.com; frame-ancestors 'none'";

pub struct ControlServer {
    pub port: u16,
    pub token: String,
    server: Arc<Server>,
}

/// The folder holding index.html, app.js and app.css: the `ui` folder beside the exe or in any folder above it.
pub fn find_ui_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent()?.to_path_buf();
    loop {
        let candidate = dir.join("ui");
        if candidate.join("index.html").is_file() {
            return Some(candidate);
        }
        if !dir.pop() {
            return None;
        }
    }
}

struct Ctx {
    service: Arc<Service>,
    token: String,
    port: u16,
    ui_dir: Option<PathBuf>,
    device_action: Regex,
    device_item: Regex,
    activity_item: Regex,
}

enum Out {
    Json(u16, Value),
    Raw(Vec<u8>, &'static str),
}

impl ControlServer {
    pub fn start(service: Arc<Service>) -> std::io::Result<ControlServer> {
        let server = Arc::new(Server::http("127.0.0.1:0").map_err(|e| std::io::Error::other(e.to_string()))?);
        let port = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(0);
        let token = new_token();
        let ctx = Arc::new(Ctx {
            service,
            token: token.clone(),
            port,
            ui_dir: find_ui_dir(),
            device_action: Regex::new(r"^/api/devices/([\w\-]{1,32})/(pause|resume|reconnect|availability)$").unwrap(),
            device_item: Regex::new(r"^/api/devices/([\w\-]{1,32})$").unwrap(),
            activity_item: Regex::new(r"^/api/activity/(\d{1,12})/(image|text|copy)$").unwrap(),
        });
        let srv = server.clone();
        std::thread::Builder::new().name("copyclip-api".into()).spawn(move || {
            for req in srv.incoming_requests() {
                let ctx = ctx.clone();
                let _ = std::thread::Builder::new().name("copyclip-api-req".into()).spawn(move || handle(&ctx, req));
            }
        })?;
        log::info!(target: LOG, "control API on http://127.0.0.1:{port}");
        Ok(ControlServer { port, token, server })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn stop(&self) {
        self.server.unblock();
    }
}

fn header(req: &Request, name: &str) -> String {
    req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str().to_string()).unwrap_or_default()
}

fn hdr(k: &str, v: &str) -> Header {
    Header::from_bytes(k.as_bytes(), v.as_bytes()).expect("valid header")
}

fn respond(req: Request, status: u16, body: Vec<u8>, ctype: &str, extra: Vec<Header>) {
    let head = *req.method() == Method::Head;
    let len = body.len();
    let mut resp = Response::from_data(if head { Vec::new() } else { body }).with_status_code(status);
    for h in [hdr("Content-Type", ctype), hdr("Cache-Control", "no-store"), hdr("X-Content-Type-Options", "nosniff"), hdr("Content-Security-Policy", CSP)] {
        resp.add_header(h);
    }
    for h in extra {
        resp.add_header(h);
    }
    if head {
        resp.add_header(hdr("Content-Length", &len.to_string()));
    }
    let _ = req.respond(resp);
}

fn error(req: Request, status: u16, message: &str, problems: &[String]) {
    respond(req, status, json!({"error": message, "problems": problems}).to_string().into_bytes(), "application/json", Vec::new());
}

fn query_map(q: &str) -> Map<String, Value> {
    let mut m = Map::new();
    for part in q.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        let dec = |s: &str| percent_decode(&s.replace('+', " "));
        m.entry(dec(k)).or_insert_with(|| json!(dec(v)));
    }
    m
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Python's `_int`: clamp to a range, default on anything that is not an integer.
fn int_param(q: &Map<String, Value>, k: &str, default: i64, lo: i64, hi: i64) -> i64 {
    q.get(k).and_then(Value::as_str).and_then(copyclip_core::proto::py_int).unwrap_or(default).clamp(lo, hi)
}

fn handle(ctx: &Ctx, mut req: Request) {
    let host = header(&req, "Host").to_lowercase();
    if host != format!("127.0.0.1:{}", ctx.port) && host != format!("localhost:{}", ctx.port) {
        return error(req, 403, "bad host", &[]);
    }
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((url.as_str(), ""));
    let (path, query) = (path.to_string(), query_map(query));
    let method = req.method().clone();
    let is_get = matches!(method, Method::Get | Method::Head);

    if is_get {
        let file = match path.as_str() {
            "/" => Some(("index.html", "text/html; charset=utf-8")),
            "/app.css" => Some(("app.css", "text/css; charset=utf-8")),
            "/app.js" => Some(("app.js", "application/javascript; charset=utf-8")),
            "/favicon.ico" => Some(("../copyclip.ico", "image/x-icon")),
            "/icon.png" => Some(("icon.png", "image/png")),
            _ => None,
        };
        if let Some((name, ctype)) = file {
            let mut extra = Vec::new();
            if path == "/" {
                if let Some(t) = query.get("t").and_then(Value::as_str) {
                    if !ct_eq(t.as_bytes(), ctx.token.as_bytes()) {
                        return error(req, 403, "bad token", &[]);
                    }
                    extra.push(hdr("Set-Cookie", &format!("{COOKIE}={}; HttpOnly; SameSite=Strict; Path=/", ctx.token)));
                }
            }
            let data = ctx.ui_dir.as_ref().and_then(|d| std::fs::read(d.join(name)).ok());
            return match data {
                Some(d) => respond(req, 200, d, ctype, extra),
                None => error(req, 404, "ui file missing", &[]),
            };
        }
    }
    if !path.starts_with("/api/") {
        return error(req, 404, "not found", &[]);
    }
    if !authed(ctx, &req, !is_get) {
        return error(req, 401, "unauthorised", &[]);
    }
    let body = if is_get {
        Map::new()
    } else {
        let len = header(&req, "Content-Length").parse::<usize>().unwrap_or(0);
        if len > MAX_BODY {
            return error(req, 413, "request body too large", &[]);
        }
        let mut raw = Vec::with_capacity(len);
        let _ = req.as_reader().take(len as u64).read_to_end(&mut raw);
        if raw.is_empty() {
            Map::new()
        } else {
            match serde_json::from_slice::<Value>(&raw) {
                Ok(Value::Object(m)) => m,
                Ok(_) => return error(req, 400, "the request body must be a JSON object", &[]),
                Err(e) => return error(req, 400, &format!("body is not valid JSON: {e}"), &[]),
            }
        }
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| route(ctx, &method, &path, &query, &body)));
    match result {
        Ok(Some(Ok(Out::Json(code, v)))) => respond(req, code, v.to_string().into_bytes(), "application/json", Vec::new()),
        Ok(Some(Ok(Out::Raw(data, mime)))) => {
            let len = data.len();
            let head = method == Method::Head;
            let mut resp = Response::from_data(if head { Vec::new() } else { data });
            for h in
                [hdr("Content-Type", mime), hdr("Cache-Control", "no-store"), hdr("X-Content-Type-Options", "nosniff"), hdr("Content-Security-Policy", CSP)]
            {
                resp.add_header(h);
            }
            if head {
                resp.add_header(hdr("Content-Length", &len.to_string()));
            }
            let _ = req.respond(resp);
        }
        Ok(Some(Err(e))) => error(req, e.status, &e.message, &e.problems),
        Ok(None) => error(req, 404, "not found", &[]),
        Err(_) => {
            log::error!(target: LOG, "API error on {method} {path}");
            error(req, 500, "internal error; see the log", &[])
        }
    }
}

fn authed(ctx: &Ctx, req: &Request, mutating: bool) -> bool {
    let h = header(req, "X-CopyClip-Token");
    if !h.is_empty() && ct_eq(h.as_bytes(), ctx.token.as_bytes()) {
        return true;
    }
    let cookie =
        header(req, "Cookie").split(';').filter_map(|p| p.trim().split_once('=')).find(|(k, _)| *k == COOKIE).map(|(_, v)| v.to_string()).unwrap_or_default();
    if cookie.is_empty() || !ct_eq(cookie.as_bytes(), ctx.token.as_bytes()) {
        return false;
    }
    if mutating {
        let origin = header(req, "Origin");
        let ctype = header(req, "Content-Type");
        let ctype = ctype.split(';').next().unwrap_or("").trim();
        return (origin == format!("http://127.0.0.1:{}", ctx.port) || origin == format!("http://localhost:{}", ctx.port)) && ctype == "application/json";
    }
    true
}

fn ok(r: Reply) -> Option<Result<Out, ServiceError>> {
    Some(r.map(|v| Out::Json(200, v)))
}

fn route(ctx: &Ctx, method: &Method, path: &str, q: &Map<String, Value>, body: &Map<String, Value>) -> Option<Result<Out, ServiceError>> {
    let s = &ctx.service;
    let qs = |k: &str| q.get(k).and_then(Value::as_str).filter(|v| !v.is_empty());
    let bs = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match method {
        Method::Get | Method::Head => {
            if let Some(c) = ctx.activity_item.captures(path) {
                let id = c[1].parse().unwrap_or(0);
                return match &c[2] {
                    "image" => Some(s.activity_image(id).map(|(d, m)| Out::Raw(d, m))),
                    "text" => ok(s.activity_text(id).map(|text| json!({ "text": text }))),
                    _ => None,
                };
            }
            match path {
                "/api/status" => ok(Ok(s.status())),
                "/api/activity" => ok(s.activity(
                    int_param(q, "limit", 100, 1, 500) as usize,
                    int_param(q, "after", 0, 0, 1_000_000_000_000) as u64,
                    qs("before").and_then(|v| v.parse::<u64>().ok()).filter(|&v| v <= 1_000_000_000_000),
                    qs("kind"),
                    qs("status"),
                    qs("q"),
                )),
                "/api/activity/retention" => ok(s.activity_retention()),
                "/api/logs" => ok(s.logs(qs("level").unwrap_or("ALL"), qs("device"), qs("q"), int_param(q, "limit", 400, 1, 2000) as usize)),
                "/api/config" => ok(s.get_config()),
                "/api/hotkeys" => ok(s.hotkeys_get()),
                "/api/folders" => ok(s.folders()),
                "/api/key" => ok(s.key_info(qs("reveal") == Some("1"))),
                _ => None,
            }
        }
        Method::Put => {
            if path == "/api/config" {
                return ok(s.put_config(body));
            }
            if path == "/api/hotkeys" {
                return ok(s.hotkeys_put(body));
            }
            let c = ctx.device_item.captures(path)?;
            let dev = body.get("device").and_then(Value::as_object).cloned().unwrap_or_else(|| body.clone());
            ok(s.update_device(&c[1], &dev, body.get("group").and_then(Value::as_str)))
        }
        Method::Delete => {
            let c = ctx.device_item.captures(path)?;
            ok(s.delete_device(&c[1]))
        }
        Method::Post => {
            if let Some(c) = ctx.activity_item.captures(path) {
                if &c[2] == "copy" {
                    return ok(s.copy_activity(c[1].parse().unwrap_or(0)));
                }
                return None;
            }
            if let Some(c) = ctx.device_action.captures(path) {
                return ok(match &c[2] {
                    "reconnect" => s.reconnect(if &c[1] == "all" { None } else { Some(&c[1]) }),
                    "availability" => s.device_availability(&c[1], body.get("availability").and_then(Value::as_str).unwrap_or("")),
                    action => s.device_pause(&c[1], action == "pause"),
                });
            }
            match path {
                "/api/ping" => ok(s.ping()),
                "/api/pause" => {
                    let paused = body.get("paused").is_some_and(|v| match v {
                        Value::Bool(b) => *b,
                        Value::Null => false,
                        Value::Number(n) => n.as_f64() != Some(0.0),
                        Value::String(t) => !t.is_empty(),
                        _ => true,
                    });
                    ok(s.set_paused(paused, body.get("minutes").and_then(Value::as_f64)))
                }
                "/api/devices" => {
                    let dev = body.get("device").and_then(Value::as_object).cloned().unwrap_or_else(|| body.clone());
                    ok(s.add_device(&dev, body.get("group").and_then(Value::as_str)))
                }
                "/api/devices/test" => ok(s.test_device(&bs("address"), body.get("transport").and_then(Value::as_str).unwrap_or("adb"))),
                "/api/key/rotate" => ok(s.rotate_key()),
                "/api/folders/open" => ok(s.open_folder(&bs("which"))),
                "/api/send-clipboard" => ok(s.send_clipboard()),
                "/api/logs/clear" => ok(s.clear_logs()),
                "/api/activity/clear" => ok(s.clear_activity()),
                "/api/activity/retention" => ok(s.set_activity_retention(body)),
                "/api/restart" => ok(s.restart()),
                "/api/quit" => ok(s.quit()),
                "/api/pick-folder" => ok(s.pick_folder(&bs("initial"))),
                "/api/releases/open" => ok(s.open_releases()),
                "/api/releases/installer" => ok(s.open_installer(&bs("tag"))),
                "/api/pick-file" => ok(s.pick_file(body.get("save").and_then(Value::as_bool).unwrap_or(false), &bs("suggested"))),
                "/api/backup/export" => ok(s.backup_export(body)),
                "/api/backup/preview" => ok(s.backup_preview(body)),
                "/api/backup/restore" => ok(s.backup_restore(body)),
                "/api/ui/open" => ok(s.open_window(body.get("route").and_then(Value::as_str).unwrap_or("overview"))),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_and_int_params() {
        let q = query_map("limit=abc&after=5&q=a%20b+c&x");
        assert_eq!(int_param(&q, "limit", 100, 1, 500), 100);
        assert_eq!(int_param(&q, "after", 0, 0, 10), 5);
        assert_eq!(q["q"], "a b c");
        assert_eq!(int_param(&query_map("limit=-5"), "limit", 100, 1, 500), 1);
    }
}
