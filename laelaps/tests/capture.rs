mod common;

use std::io::Read;

use laelaps::capture::capture;
use laelaps::fetch::{FetchError, Fetcher, host_allowed};
use laelaps::store::Store;
use laelaps::vault::Vault;

fn local() -> Vec<String> {
    vec!["127.0.0.1".to_string()]
}

#[test]
fn an_allowed_page_is_fetched() {
    let port = common::site();
    let mut f = Fetcher::new(1024).get(&format!("http://127.0.0.1:{port}/hello"), &local()).unwrap();
    let mut body = String::new();
    f.body.read_to_string(&mut body).unwrap();
    assert_eq!((f.status, body.as_str()), (200, "hello world"));
}

#[test]
fn a_host_off_the_list_is_refused_before_any_request() {
    let port = common::site();
    let err = Fetcher::new(1024).get(&format!("http://127.0.0.1:{port}/hello"), &["example.org".into()]);
    assert!(matches!(err, Err(FetchError::NotAllowed(h)) if h == "127.0.0.1"));
}

#[test]
fn redirects_are_followed_only_onto_allowed_hosts() {
    let port = common::site();
    let fetcher = Fetcher::new(1024);
    let inside = fetcher.get(&format!("http://127.0.0.1:{port}/to-hello"), &local()).unwrap();
    assert_eq!(inside.final_url, format!("http://127.0.0.1:{port}/hello"));

    let outside = fetcher.get(&format!("http://127.0.0.1:{port}/to-localhost"), &local());
    assert!(matches!(outside, Err(FetchError::NotAllowed(h)) if h == "localhost"));
}

#[test]
fn only_plain_web_urls_are_fetched() {
    let fetcher = Fetcher::new(1024);
    for url in ["file:///etc/passwd", "ftp://127.0.0.1/x", "http://user:pw@127.0.0.1/", "not a url"] {
        assert!(matches!(fetcher.get(url, &local()), Err(FetchError::BadUrl(_))), "{url} was not refused");
    }
}

#[test]
fn subdomains_of_a_listed_host_are_allowed_and_lookalikes_are_not() {
    let list = vec!["example.org".to_string()];
    assert!(host_allowed("example.org", &list));
    assert!(host_allowed("news.example.org", &list));
    assert!(!host_allowed("badexample.org", &list));
    assert!(!host_allowed("example.org.evil.net", &list));
}

fn setup() -> (tempfile::TempDir, Store, Vault) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("t.db")).unwrap();
    store.allow("127.0.0.1").unwrap();
    let vault = Vault::open(&dir.path().join("evidence")).unwrap();
    (dir, store, vault)
}

#[test]
fn a_capture_keeps_the_body_its_hash_and_an_audit_entry() {
    let port = common::site();
    let (_dir, store, vault) = setup();
    let url = format!("http://127.0.0.1:{port}/to-hello");

    let c = capture(&store, &vault, &Fetcher::new(1024), &url, "test").unwrap();

    assert_eq!((c.sha256.as_str(), c.bytes, c.http_status), (common::HELLO_SHA256, 11, 200));
    assert_eq!(c.final_url, format!("http://127.0.0.1:{port}/hello"));
    assert_eq!(std::fs::read(vault.path_of(&c.sha256)).unwrap(), b"hello world");
    assert_eq!(store.captures(10).unwrap()[0].sha256, common::HELLO_SHA256);
    let log = store.audit_log(1).unwrap();
    assert_eq!((log[0].actor.as_str(), log[0].action.as_str()), ("test", "capture"));
}

#[test]
fn a_missing_page_is_not_captured_and_is_audited() {
    let port = common::site();
    let (_dir, store, vault) = setup();

    let err = capture(&store, &vault, &Fetcher::new(1024), &format!("http://127.0.0.1:{port}/missing"), "test");

    assert!(err.unwrap_err().to_string().contains("HTTP 404"));
    assert!(store.captures(10).unwrap().is_empty());
    assert_eq!(store.audit_log(1).unwrap()[0].action, "capture.failed");
}

#[test]
fn a_body_over_the_limit_fails_and_leaves_no_file() {
    let port = common::site();
    let (dir, store, vault) = setup();

    let err = capture(&store, &vault, &Fetcher::new(1024), &format!("http://127.0.0.1:{port}/big"), "test");

    assert!(err.is_err());
    assert!(store.captures(10).unwrap().is_empty());
    let left: Vec<_> = std::fs::read_dir(dir.path().join("evidence")).unwrap().collect();
    assert!(left.is_empty(), "files left in the evidence folder: {left:?}");
}
