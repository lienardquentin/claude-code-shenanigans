//! Capturing a URL: fetch it, keep its body as evidence, record when and where it came from.

use serde_json::json;

use crate::clock::now_ms;
use crate::fetch::Fetcher;
use crate::store::{Capture, Store};
use crate::vault::Vault;

/// Every attempt lands in the audit log, refused and failed ones included.
pub fn capture(store: &Store, vault: &Vault, fetcher: &Fetcher, url: &str, actor: &str) -> crate::Result<Capture> {
    match fetch_and_keep(store, vault, fetcher, url) {
        Ok(c) => {
            store.audit(actor, "capture", &json!({ "url": url, "sha256": c.sha256, "bytes": c.bytes }))?;
            Ok(c)
        }
        Err(why) => {
            store.audit(actor, "capture.failed", &json!({ "url": url, "error": why.to_string() }))?;
            Err(why)
        }
    }
}

fn fetch_and_keep(store: &Store, vault: &Vault, fetcher: &Fetcher, url: &str) -> crate::Result<Capture> {
    let fetched = fetcher.get(url, &store.allowed_hosts()?)?;
    if fetched.status / 100 != 2 {
        return Err(format!("{url} answered HTTP {}", fetched.status).into());
    }
    let (sha256, bytes) = vault.put_reader(fetched.body)?;
    let mut c = Capture {
        id: 0,
        url: url.to_owned(),
        final_url: fetched.final_url,
        sha256,
        bytes: bytes as i64,
        content_type: fetched.content_type,
        http_status: fetched.status,
        fetched_at: now_ms(),
    };
    c.id = store.record_capture(&c)?;
    Ok(c)
}
