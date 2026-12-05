//! The local web server: the status page and its JSON API, on 127.0.0.1 only.
//!
//! Any web page the user visits can send requests to 127.0.0.1, so the server answers only requests whose Host
//! names it (against DNS rebinding) and takes writes only as JSON from its own origin (against cross-site posts).

use std::io::{Cursor, Read};
use std::sync::Arc;
use std::thread;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tiny_http::{Header, Method, Request, Response};

use crate::fetch::{self, FetchError};
use crate::store::{Counts, Store};
use crate::worker::Pool;

const INDEX_HTML: &str = include_str!("web/index.html");
const APP_JS: &str = include_str!("web/app.js");
const MAX_BODY: u64 = 64 * 1024;
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self'; \
                   img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

pub struct Server {
    http: Arc<tiny_http::Server>,
    pub port: u16,
}

/// Binds 127.0.0.1 on `port`; port 0 picks a free one.
pub fn bind(port: u16) -> crate::Result<Server> {
    let http = tiny_http::Server::http(("127.0.0.1", port))?;
    let port = http.server_addr().to_ip().map(|a| a.port()).ok_or("the server is not bound to an IP port")?;
    Ok(Server { http: Arc::new(http), port })
}

/// Serves requests on `threads` threads until the process ends.
pub fn run(server: Server, db: std::path::PathBuf, pool: Pool, threads: usize) -> crate::Result<()> {
    let mut handles = Vec::new();
    for i in 0..threads {
        let (http, db, pool, port) = (server.http.clone(), db.clone(), pool.clone(), server.port);
        let store = Store::open(&db)?;
        handles.push(thread::Builder::new().name(format!("http-{i}")).spawn(move || {
            for req in http.incoming_requests() {
                handle(&store, &pool, port, req);
            }
        })?);
    }
    for h in handles {
        h.join().map_err(|_| "an http thread panicked")?;
    }
    Ok(())
}

type Answer = Response<Cursor<Vec<u8>>>;

fn handle(store: &Store, pool: &Pool, port: u16, mut req: Request) {
    let answer = route(store, pool, port, &mut req)
        .unwrap_or_else(|e| {
            eprintln!("http: {} {} failed: {e}", req.method(), req.url());
            text(500, &format!("Internal error: {e}"))
        })
        .with_header(header("X-Content-Type-Options", "nosniff"))
        .with_header(header("Referrer-Policy", "no-referrer"))
        .with_header(header("Content-Security-Policy", CSP));
    if let Err(e) = req.respond(answer) {
        eprintln!("http: could not send the answer: {e}");
    }
}

fn route(store: &Store, pool: &Pool, port: u16, req: &mut Request) -> crate::Result<Answer> {
    if !names_us(req, "Host", &[format!("127.0.0.1:{port}"), format!("localhost:{port}")]) {
        return Ok(text(403, "This server answers only requests addressed to 127.0.0.1 or localhost."));
    }
    let path = req.url().split('?').next().unwrap_or_default().to_owned();
    Ok(match (req.method(), path.as_str()) {
        (Method::Get, "/") => body(200, INDEX_HTML.as_bytes(), "text/html; charset=utf-8"),
        (Method::Get, "/app.js") => body(200, APP_JS.as_bytes(), "text/javascript; charset=utf-8"),
        (Method::Get, "/api/status") => json_answer(200, &status(store)?),
        (Method::Get, "/api/captures") => json_answer(200, &store.captures(50)?),
        (Method::Get, "/api/audit") => json_answer(200, &store.audit_log(50)?),
        (Method::Get, p) if p.starts_with("/api/jobs/") => match p["/api/jobs/".len()..].parse::<i64>() {
            Ok(id) => match store.job(id)? {
                Some(job) => json_answer(200, &job),
                None => text(404, "No such job"),
            },
            Err(_) => text(400, "A job id is a number"),
        },
        (Method::Post, "/api/capture") => post_capture(store, pool, port, req)?,
        _ => text(404, "Not found"),
    })
}

#[derive(Serialize)]
struct Status {
    version: &'static str,
    rss_bytes: Option<u64>,
    jobs: Counts,
    allowed_hosts: Vec<String>,
}

fn status(store: &Store) -> crate::Result<Status> {
    let rss_bytes = match crate::mem::rss_bytes(std::process::id()) {
        Ok(n) => Some(n),
        Err(e) => {
            eprintln!("http: could not read this process's memory: {e}");
            None
        }
    };
    Ok(Status { version: env!("CARGO_PKG_VERSION"), rss_bytes, jobs: store.counts()?, allowed_hosts: store.allowed_hosts()? })
}

fn post_capture(store: &Store, pool: &Pool, port: u16, req: &mut Request) -> crate::Result<Answer> {
    let origins = [format!("http://127.0.0.1:{port}"), format!("http://localhost:{port}")];
    if find_header(req, "Origin").is_some() && !names_us(req, "Origin", &origins) {
        return Ok(text(403, "Requests from other sites are refused."));
    }
    if !find_header(req, "Content-Type").is_some_and(|v| v.starts_with("application/json")) {
        return Ok(text(415, "Send JSON: Content-Type: application/json"));
    }
    let mut raw = Vec::new();
    req.as_reader().take(MAX_BODY + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_BODY {
        return Ok(text(413, "Request body too large"));
    }
    #[derive(Deserialize)]
    struct Ask {
        url: String,
    }
    let ask: Ask = match serde_json::from_slice(&raw) {
        Ok(a) => a,
        Err(e) => return Ok(text(400, &format!("Expected {{\"url\": \"...\"}}: {e}"))),
    };
    match fetch::check(&ask.url, &store.allowed_hosts()?) {
        Ok(_) => {}
        Err(e @ FetchError::NotAllowed(_)) => return Ok(text(403, &e.to_string())),
        Err(e) => return Ok(text(400, &e.to_string())),
    }
    let id = store.enqueue("capture", &json!({ "url": ask.url }).to_string())?;
    store.audit("web", "capture.requested", &json!({ "url": ask.url, "job": id }))?;
    pool.wake();
    Ok(json_answer(202, &json!({ "job": id })))
}

fn find_header<'a>(req: &'a Request, name: &str) -> Option<&'a str> {
    req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str())
}

fn names_us(req: &Request, name: &str, accepted: &[String]) -> bool {
    find_header(req, name).is_some_and(|v| accepted.iter().any(|a| v.eq_ignore_ascii_case(a)))
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("header names and values here are plain ASCII")
}

fn body(status: u16, bytes: &[u8], content_type: &str) -> Answer {
    Response::from_data(bytes.to_vec()).with_status_code(status).with_header(header("Content-Type", content_type))
}

fn text(status: u16, message: &str) -> Answer {
    body(status, message.as_bytes(), "text/plain; charset=utf-8")
}

fn json_answer(status: u16, value: &impl Serialize) -> Answer {
    let bytes = serde_json::to_vec(value).expect("these values always serialize");
    body(status, &bytes, "application/json")
}
