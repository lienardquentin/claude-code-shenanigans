# Laelaps is one Rust process on SQLite

Laelaps, the OSINT workbench planned in `osint-plan/index.html`, must run natively on Windows with no GPU and as little
RAM as possible, and send nothing to hosted AI. The first plan was a Docker Compose stack in WSL2 (Postgres, Redis,
Ollama, Nominatim, Python workers); it would idle at gigabytes, so it was replaced before any code was written.

So Laelaps is a single `laelaps.exe`:

- **Rust**, with no async runtime: plain threads, a capped worker pool (cores minus one, at most four while jobs are
  network-bound), two HTTP threads on `tiny_http`, and `ureq` for outbound requests.
- **One SQLite file** holds jobs, captures, the audit log and the allow list. Each connection keeps a 2 MB page cache;
  the job table is the queue, so there is no broker.
- **Evidence on disk** under its SHA-256, streamed while hashed, so a large body never sits in memory.
- **One way out**: every fetch goes through the allow-listed fetcher, which checks each redirect hop too.
- **The UI is the browser** the person already runs, served on 127.0.0.1 only, answering only requests whose Host names
  it and taking writes only as JSON from its own origin.

A test runs the real binary and fails if it idles above 80 MB or takes more than a second to start.

## Considered

- **Python**: the richest OSINT libraries, but an interpreter and its imports cost tens of megabytes before any work.
- **Postgres, Redis, Nominatim**: each is a server that holds memory while idle; SQLite with FTS5, R*Tree and
  sqlite-vec covers text, places and vectors in one file.
- **An embedded webview**: the browser is already open, and a second engine would double the UI's memory.
