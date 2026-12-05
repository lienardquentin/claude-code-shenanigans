# Laelaps

A local OSINT workbench that geolocates events and traces rumors to their first appearance. One `laelaps.exe`, one
SQLite file, CPU only, nothing sent to hosted AI. The plan is `../osint-plan/index.html`; why it is built this way is
`../docs/adr/0008-laelaps-is-one-process-on-sqlite.md`.

Phase 0 is the skeleton: a job table, an evidence folder, an allow-listed fetcher, an audit log and a status page.

## Run

```
laelaps serve                 # http://127.0.0.1:7433
laelaps capture <url>         # fetch now, print the SHA-256 and where the file is
laelaps allow list            # hosts the fetcher may reach; add <host> / remove <host>
laelaps audit                 # the latest audit entries
```

Data lives in `%LOCALAPPDATA%\Laelaps` (`--data <dir>` or `LAELAPS_DATA` to change it): `laelaps.db` and `evidence\`,
where each captured body is a file named by its SHA-256.

## Build and test

Rust lives in WSL on this machine, so `build-windows.sh` cross-builds for Windows there (its header lists the one-time
setup) and copies `laelaps.exe` to `target\release\` and the test executables to `target\win-tests\`. Run the tests on
Windows, pointing them at the Windows binary:

```powershell
$env:LAELAPS_BIN = "target\win-tests\laelaps.exe"; foreach ($t in 'store','capture','serve') { & "target\win-tests\$t.exe" }
```

`cargo test` in WSL runs the same tests on Linux. `tests/serve.rs` runs the built binary and fails if it takes more
than a second to start or idles above 80 MB.
