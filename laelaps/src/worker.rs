//! A small pool of threads that take jobs from the job table.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use serde::Deserialize;

use crate::capture::capture;
use crate::fetch::Fetcher;
use crate::store::{Job, Store};
use crate::vault::Vault;
use crate::MAX_CAPTURE_BYTES;

/// How long an idle worker sleeps before looking at the table again, if nothing wakes it.
const IDLE_WAIT: Duration = Duration::from_secs(2);

/// Cores minus one, kept to four while jobs are network-bound captures.
pub fn default_threads() -> usize {
    // If the core count cannot be read, one worker still does the job.
    thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1)).clamp(1, 4)
}

#[derive(Clone)]
pub struct Pool {
    signal: Arc<Signal>,
}

struct Signal {
    pending: Mutex<bool>,
    cv: Condvar,
}

impl Pool {
    pub fn start(db: PathBuf, vault: PathBuf, threads: usize) -> std::io::Result<Pool> {
        let signal = Arc::new(Signal { pending: Mutex::new(false), cv: Condvar::new() });
        for i in 0..threads {
            let (db, vault, signal) = (db.clone(), vault.clone(), signal.clone());
            thread::Builder::new().name(format!("worker-{i}")).spawn(move || run(db, vault, &signal))?;
        }
        Ok(Pool { signal })
    }

    /// Tells the idle workers a job was queued.
    pub fn wake(&self) {
        *self.signal.pending.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.signal.cv.notify_all();
    }
}

impl Signal {
    fn wait(&self) {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        if !*pending {
            pending = self.cv.wait_timeout(pending, IDLE_WAIT).unwrap_or_else(PoisonError::into_inner).0;
        }
        *pending = false;
    }
}

fn run(db: PathBuf, vault: PathBuf, signal: &Signal) {
    let name = thread::current().name().unwrap_or("worker").to_owned();
    let (store, vault) = match (Store::open(&db), Vault::open(&vault)) {
        (Ok(s), Ok(v)) => (s, v),
        (Err(e), _) => return eprintln!("{name}: could not open the database, this worker stops: {e}"),
        (_, Err(e)) => return eprintln!("{name}: could not open the evidence folder, this worker stops: {e}"),
    };
    let fetcher = Fetcher::new(MAX_CAPTURE_BYTES);
    loop {
        match store.claim() {
            Ok(Some(job)) => execute(&store, &vault, &fetcher, &job, &name),
            Ok(None) => signal.wait(),
            Err(e) => {
                eprintln!("{name}: could not take a job: {e}");
                signal.wait();
            }
        }
    }
}

fn execute(store: &Store, vault: &Vault, fetcher: &Fetcher, job: &Job, name: &str) {
    let outcome = match job.kind.as_str() {
        "capture" => capture_job(store, vault, fetcher, &job.payload),
        other => Err(format!("unknown job kind {other:?}").into()),
    };
    let saved = match outcome {
        Ok(result) => store.finish(job.id, &result),
        Err(e) => store.fail(job.id, &e.to_string()),
    };
    if let Err(e) = saved {
        eprintln!("{name}: could not record the end of job {}: {e}", job.id);
    }
}

fn capture_job(store: &Store, vault: &Vault, fetcher: &Fetcher, payload: &str) -> crate::Result<String> {
    #[derive(Deserialize)]
    struct Payload {
        url: String,
    }
    let p: Payload = serde_json::from_str(payload)?;
    let c = capture(store, vault, fetcher, &p.url, "worker")?;
    Ok(serde_json::to_string(&c)?)
}
