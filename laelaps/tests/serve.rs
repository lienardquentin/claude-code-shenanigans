//! Runs the real laelaps binary: start-up time, idle memory, and the web API end to end.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// The binary cargo built, or `LAELAPS_BIN` when the tests were cross-built in WSL and run on Windows.
fn bin() -> String {
    std::env::var("LAELAPS_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_laelaps").to_owned())
}
/// The phase 0 exit test: idle memory stays under 80 MB.
const IDLE_LIMIT: u64 = 80 * 1024 * 1024;

struct Running {
    child: Child,
    port: u16,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start(data: &Path) -> (Running, Duration) {
    let started = Instant::now();
    let mut child = Command::new(bin())
        .arg("--data")
        .arg(data)
        .args(["serve", "--port", "0"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("start laelaps");
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let elapsed = started.elapsed();
    let port = line.trim().rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or_else(|| panic!("no port in {line:?}"));
    (Running { child, port }, elapsed)
}

fn allow_local(data: &Path) {
    let out = Command::new(bin()).arg("--data").arg(data).args(["allow", "add", "127.0.0.1"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

/// Sends a raw request, so the test controls every header, and answers the status line and body.
fn raw(port: u16, request: &str) -> (String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    s.read_to_string(&mut answer).unwrap();
    let status = answer.lines().next().unwrap_or_default().to_owned();
    let body = answer.split("\r\n\r\n").nth(1).unwrap_or_default().to_owned();
    (status, body)
}

fn get(port: u16, path: &str) -> (String, String) {
    raw(port, &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"))
}

fn post(port: u16, content_type: &str, extra: &str, body: &str) -> (String, String) {
    raw(
        port,
        &format!(
            "POST /api/capture HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: {content_type}\r\n{extra}\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    )
}

#[test]
fn it_starts_in_under_a_second_and_idles_under_80_mb() {
    let dir = tempfile::tempdir().unwrap();
    let (app, startup) = start(dir.path());
    assert!(startup < Duration::from_secs(1), "start-up took {startup:?}");

    let (status, body) = get(app.port, "/api/status");
    assert!(status.contains("200"), "{status}");
    assert!(body.contains("\"version\""), "{body}");
    sleep(Duration::from_secs(2));

    let rss = laelaps::mem::rss_bytes(app.child.id()).unwrap();
    eprintln!("idle memory: {:.1} MB, start-up: {startup:?}", rss as f64 / 1_048_576.0);
    assert!(rss < IDLE_LIMIT, "idle memory is {rss} bytes");
}

#[test]
fn a_capture_asked_on_the_web_is_done_by_a_worker() {
    let site = common::site();
    let dir = tempfile::tempdir().unwrap();
    allow_local(dir.path());
    let (app, _) = start(dir.path());

    let url = format!("http://127.0.0.1:{site}/hello");
    let (status, body) = post(app.port, "application/json", "", &format!("{{\"url\":\"{url}\"}}"));
    assert!(status.contains("202"), "{status} {body}");
    let job: serde_json::Value = serde_json::from_str(&body).unwrap();
    let id = job["job"].as_i64().unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    let job = loop {
        let job: serde_json::Value = serde_json::from_str(&get(app.port, &format!("/api/jobs/{id}")).1).unwrap();
        if job["state"] == "done" || job["state"] == "failed" || Instant::now() > deadline {
            break job;
        }
        sleep(Duration::from_millis(100));
    };
    assert_eq!(job["state"], "done", "{job}");
    assert!(get(app.port, "/api/captures").1.contains(common::HELLO_SHA256));
}

#[test]
fn requests_not_addressed_to_localhost_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = start(dir.path());
    let (status, _) = raw(app.port, "GET /api/status HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n");
    assert!(status.contains("403"), "{status}");
}

#[test]
fn cross_site_and_form_posts_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    allow_local(dir.path());
    let (app, _) = start(dir.path());
    let body = "{\"url\":\"http://127.0.0.1:1/x\"}";

    assert!(post(app.port, "text/plain", "", body).0.contains("415"));
    assert!(post(app.port, "application/json", "Origin: http://evil.example\r\n", body).0.contains("403"));
    let (status, text) = post(app.port, "application/json", "", "{\"url\":\"http://10.0.0.1/x\"}");
    assert!(status.contains("403") && text.contains("not on the allow list"), "{status} {text}");
    assert!(get(app.port, "/api/status").1.contains("\"queued\":0"));
}
