//! The one SQLite file: jobs, captures, the audit log and the hosts the fetcher may reach.

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::Serialize;

use crate::clock::now_ms;

/// Hosts a fresh database allows: the phase 1 sources of the plan.
const SEED_HOSTS: &[&str] = &[
    "data.gdeltproject.org",
    "bsky.network",
    "t.me",
    "mastodon.social",
    "firms.modaps.eosdis.nasa.gov",
    "earthquake.usgs.gov",
    "gdacs.org",
    "reliefweb.int",
    "web.archive.org",
];

const SCHEMA_V1: &str = "
CREATE TABLE IF NOT EXISTS jobs (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    payload TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'running', 'done', 'failed')),
    attempts INTEGER NOT NULL DEFAULT 0,
    result TEXT,
    error TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS jobs_by_state ON jobs (state, id);

CREATE TABLE IF NOT EXISTS captures (
    id INTEGER PRIMARY KEY,
    url TEXT NOT NULL,
    final_url TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    content_type TEXT,
    http_status INTEGER NOT NULL,
    fetched_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS captures_by_hash ON captures (sha256);

CREATE TABLE IF NOT EXISTS audit (
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    actor TEXT NOT NULL,
    action TEXT NOT NULL,
    detail TEXT NOT NULL
);
CREATE TRIGGER IF NOT EXISTS audit_no_update BEFORE UPDATE ON audit
    BEGIN SELECT RAISE(ABORT, 'the audit log is append-only'); END;
CREATE TRIGGER IF NOT EXISTS audit_no_delete BEFORE DELETE ON audit
    BEGIN SELECT RAISE(ABORT, 'the audit log is append-only'); END;

CREATE TABLE IF NOT EXISTS allowed_hosts (
    host TEXT PRIMARY KEY,
    added_at INTEGER NOT NULL
);
";

#[derive(Debug, Clone, Serialize)]
pub struct Job {
    pub id: i64,
    pub kind: String,
    pub payload: String,
    pub state: String,
    pub attempts: i64,
    pub result: Option<String>,
    pub error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Capture {
    pub id: i64,
    pub url: String,
    pub final_url: String,
    pub sha256: String,
    pub bytes: i64,
    pub content_type: Option<String>,
    pub http_status: u16,
    pub fetched_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuditEntry {
    pub id: i64,
    pub at: i64,
    pub actor: String,
    pub action: String,
    pub detail: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Counts {
    pub queued: i64,
    pub running: i64,
    pub done: i64,
    pub failed: i64,
    pub captures: i64,
}

pub struct Store {
    conn: Connection,
}

const JOB_COLUMNS: &str = "id, kind, payload, state, attempts, result, error, created_at, updated_at";

impl Store {
    /// Opens the file, creating and migrating it if needed. Each thread opens its own `Store`.
    pub fn open(path: &Path) -> rusqlite::Result<Store> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0))?;
        // A 2 MB page cache per connection: the data stays on disk, not in RAM.
        conn.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA cache_size = -2000;")?;
        let store = Store { conn };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&self) -> rusqlite::Result<()> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < 1 {
            tx.execute_batch(SCHEMA_V1)?;
            let now = now_ms();
            for host in SEED_HOSTS {
                tx.execute("INSERT OR IGNORE INTO allowed_hosts (host, added_at) VALUES (?1, ?2)", params![host, now])?;
            }
            tx.execute_batch("PRAGMA user_version = 1")?;
        }
        tx.commit()
    }

    pub fn enqueue(&self, kind: &str, payload: &str) -> rusqlite::Result<i64> {
        let now = now_ms();
        self.conn.query_row(
            "INSERT INTO jobs (kind, payload, created_at, updated_at) VALUES (?1, ?2, ?3, ?3) RETURNING id",
            params![kind, payload, now],
            |r| r.get(0),
        )
    }

    /// Takes the oldest queued job and marks it running. One statement, so two workers never take the same job.
    pub fn claim(&self) -> rusqlite::Result<Option<Job>> {
        let sql = format!(
            "UPDATE jobs SET state = 'running', attempts = attempts + 1, updated_at = ?1
             WHERE id = (SELECT id FROM jobs WHERE state = 'queued' ORDER BY id LIMIT 1)
             RETURNING {JOB_COLUMNS}"
        );
        self.conn.query_row(&sql, params![now_ms()], job_from_row).optional()
    }

    pub fn finish(&self, id: i64, result: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE jobs SET state = 'done', result = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, result, now_ms()],
        )?;
        Ok(())
    }

    pub fn fail(&self, id: i64, error: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE jobs SET state = 'failed', error = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, error, now_ms()],
        )?;
        Ok(())
    }

    /// Puts back jobs left running by a process that stopped mid-job.
    pub fn requeue_running(&self) -> rusqlite::Result<usize> {
        self.conn.execute(
            "UPDATE jobs SET state = 'queued', updated_at = ?1 WHERE state = 'running'",
            params![now_ms()],
        )
    }

    pub fn job(&self, id: i64) -> rusqlite::Result<Option<Job>> {
        let sql = format!("SELECT {JOB_COLUMNS} FROM jobs WHERE id = ?1");
        self.conn.query_row(&sql, params![id], job_from_row).optional()
    }

    pub fn record_capture(&self, c: &Capture) -> rusqlite::Result<i64> {
        self.conn.query_row(
            "INSERT INTO captures (url, final_url, sha256, bytes, content_type, http_status, fetched_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) RETURNING id",
            params![c.url, c.final_url, c.sha256, c.bytes, c.content_type, c.http_status, c.fetched_at],
            |r| r.get(0),
        )
    }

    /// The most recent captures first.
    pub fn captures(&self, limit: usize) -> rusqlite::Result<Vec<Capture>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, url, final_url, sha256, bytes, content_type, http_status, fetched_at
             FROM captures ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(Capture {
                id: r.get(0)?,
                url: r.get(1)?,
                final_url: r.get(2)?,
                sha256: r.get(3)?,
                bytes: r.get(4)?,
                content_type: r.get(5)?,
                http_status: r.get(6)?,
                fetched_at: r.get(7)?,
            })
        })?;
        rows.collect()
    }

    pub fn audit(&self, actor: &str, action: &str, detail: &serde_json::Value) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO audit (at, actor, action, detail) VALUES (?1, ?2, ?3, ?4)",
            params![now_ms(), actor, action, detail.to_string()],
        )?;
        Ok(())
    }

    /// The most recent entries first.
    pub fn audit_log(&self, limit: usize) -> rusqlite::Result<Vec<AuditEntry>> {
        let mut stmt = self.conn.prepare("SELECT id, at, actor, action, detail FROM audit ORDER BY id DESC LIMIT ?1")?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(AuditEntry { id: r.get(0)?, at: r.get(1)?, actor: r.get(2)?, action: r.get(3)?, detail: r.get(4)? })
        })?;
        rows.collect()
    }

    pub fn allowed_hosts(&self) -> rusqlite::Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT host FROM allowed_hosts ORDER BY host")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect()
    }

    /// Adds a host, lowercased. A host also allows its subdomains. Answers the host as stored.
    pub fn allow(&self, host: &str) -> crate::Result<String> {
        let host = host.trim().to_ascii_lowercase();
        let valid = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
        if !valid {
            return Err(format!("{host:?} is not a host name: give one like example.org, without scheme or path").into());
        }
        self.conn.execute(
            "INSERT OR IGNORE INTO allowed_hosts (host, added_at) VALUES (?1, ?2)",
            params![host, now_ms()],
        )?;
        Ok(host)
    }

    /// Answers whether the host was on the list.
    pub fn disallow(&self, host: &str) -> rusqlite::Result<bool> {
        let host = host.trim().to_ascii_lowercase();
        Ok(self.conn.execute("DELETE FROM allowed_hosts WHERE host = ?1", params![host])? > 0)
    }

    pub fn counts(&self) -> rusqlite::Result<Counts> {
        let mut counts = Counts::default();
        let mut stmt = self.conn.prepare("SELECT state, count(*) FROM jobs GROUP BY state")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let n: i64 = row.get(1)?;
            match row.get_ref(0)?.as_str()? {
                "queued" => counts.queued = n,
                "running" => counts.running = n,
                "done" => counts.done = n,
                _ => counts.failed = n,
            }
        }
        counts.captures = self.conn.query_row("SELECT count(*) FROM captures", [], |r| r.get(0))?;
        Ok(counts)
    }
}

fn job_from_row(r: &Row) -> rusqlite::Result<Job> {
    Ok(Job {
        id: r.get(0)?,
        kind: r.get(1)?,
        payload: r.get(2)?,
        state: r.get(3)?,
        attempts: r.get(4)?,
        result: r.get(5)?,
        error: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
    })
}
