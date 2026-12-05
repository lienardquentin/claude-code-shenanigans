use laelaps::clock::iso;
use laelaps::store::Store;
use laelaps::vault::Vault;
use serde_json::json;

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("t.db")).unwrap();
    (dir, store)
}

#[test]
fn jobs_are_claimed_oldest_first_and_once() {
    let (_dir, s) = store();
    let first = s.enqueue("capture", "{\"url\":\"a\"}").unwrap();
    let second = s.enqueue("capture", "{\"url\":\"b\"}").unwrap();

    let a = s.claim().unwrap().unwrap();
    let b = s.claim().unwrap().unwrap();
    assert_eq!((a.id, a.state.as_str(), a.attempts), (first, "running", 1));
    assert_eq!(b.id, second);
    assert!(s.claim().unwrap().is_none());

    s.finish(a.id, "ok").unwrap();
    s.fail(b.id, "boom").unwrap();
    let a = s.job(first).unwrap().unwrap();
    let b = s.job(second).unwrap().unwrap();
    assert_eq!((a.state.as_str(), a.result.as_deref()), ("done", Some("ok")));
    assert_eq!((b.state.as_str(), b.error.as_deref()), ("failed", Some("boom")));
    let c = s.counts().unwrap();
    assert_eq!((c.queued, c.running, c.done, c.failed), (0, 0, 1, 1));
}

#[test]
fn jobs_left_running_are_queued_again() {
    let (_dir, s) = store();
    let id = s.enqueue("capture", "{}").unwrap();
    s.claim().unwrap();
    assert_eq!(s.requeue_running().unwrap(), 1);
    let again = s.claim().unwrap().unwrap();
    assert_eq!((again.id, again.attempts), (id, 2));
}

#[test]
fn the_audit_log_cannot_be_changed_or_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    let s = Store::open(&path).unwrap();
    s.audit("cli", "test", &json!({ "n": 1 })).unwrap();

    let raw = rusqlite::Connection::open(&path).unwrap();
    assert!(raw.execute("UPDATE audit SET action = 'x'", []).is_err());
    assert!(raw.execute("DELETE FROM audit", []).is_err());
    let log = s.audit_log(10).unwrap();
    assert_eq!((log.len(), log[0].action.as_str(), log[0].detail.as_str()), (1, "test", "{\"n\":1}"));
}

#[test]
fn a_fresh_database_allows_the_phase_one_sources() {
    let (_dir, s) = store();
    let hosts = s.allowed_hosts().unwrap();
    for h in ["data.gdeltproject.org", "bsky.network", "t.me", "earthquake.usgs.gov"] {
        assert!(hosts.iter().any(|x| x == h), "{h} missing from {hosts:?}");
    }
}

#[test]
fn hosts_are_stored_lowercase_and_must_be_bare() {
    let (_dir, s) = store();
    assert_eq!(s.allow("  News.Example.ORG ").unwrap(), "news.example.org");
    assert!(s.allowed_hosts().unwrap().contains(&"news.example.org".to_string()));
    assert!(s.allow("https://example.org/path").is_err());
    assert!(s.allow("").is_err());
    assert!(s.disallow("NEWS.example.org").unwrap());
    assert!(!s.disallow("news.example.org").unwrap());
}

#[test]
fn the_vault_keeps_bytes_under_their_sha256() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (hash, bytes) = vault.put_reader(&b"abc"[..]).unwrap();
    assert_eq!(hash, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(bytes, 3);
    assert_eq!(std::fs::read(vault.path_of(&hash)).unwrap(), b"abc");

    let (again, _) = vault.put_reader(&b"abc"[..]).unwrap();
    assert_eq!(again, hash);
}

#[test]
fn times_print_as_utc_iso() {
    assert_eq!(iso(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso(1_700_000_000_000), "2023-11-14T22:13:20Z");
    assert_eq!(iso(951_782_400_000), "2000-02-29T00:00:00Z");
}
