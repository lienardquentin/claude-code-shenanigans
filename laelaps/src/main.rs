use std::env;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use serde_json::json;

use laelaps::capture::capture;
use laelaps::clock::iso;
use laelaps::fetch::Fetcher;
use laelaps::store::Store;
use laelaps::vault::Vault;
use laelaps::worker::{self, Pool};
use laelaps::{DataDir, MAX_CAPTURE_BYTES, server};

const HTTP_THREADS: usize = 2;

#[derive(Parser)]
#[command(name = "laelaps", version, about = "A local OSINT workbench")]
struct Cli {
    /// Folder for the database and the evidence. Defaults to %LOCALAPPDATA%\Laelaps.
    #[arg(long, env = "LAELAPS_DATA", global = true)]
    data: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Serve the app on 127.0.0.1 and run the workers.
    Serve {
        /// 0 picks a free port.
        #[arg(long, default_value_t = 7433)]
        port: u16,
    },
    /// Capture one URL now and print its SHA-256.
    Capture { url: String },
    /// Show or change the hosts the fetcher may reach.
    Allow {
        #[command(subcommand)]
        action: AllowCmd,
    },
    /// Show the latest audit entries.
    Audit {
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
}

#[derive(Subcommand)]
enum AllowCmd {
    List,
    /// A host also allows its subdomains.
    Add { host: String },
    Remove { host: String },
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("laelaps: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> laelaps::Result<()> {
    let data = DataDir::open(&cli.data.unwrap_or_else(default_data_dir))?;
    let store = Store::open(&data.db())?;
    match cli.cmd {
        Cmd::Serve { port } => {
            let requeued = store.requeue_running()?;
            let server = server::bind(port)?;
            let pool = Pool::start(data.db(), data.vault(), worker::default_threads())?;
            store.audit("cli", "serve.start", &json!({ "port": server.port, "requeued": requeued }))?;
            println!("Laelaps listening on http://127.0.0.1:{}", server.port);
            std::io::stdout().flush()?;
            server::run(server, data.db(), pool, HTTP_THREADS)
        }
        Cmd::Capture { url } => {
            let vault = Vault::open(&data.vault())?;
            let c = capture(&store, &vault, &Fetcher::new(MAX_CAPTURE_BYTES), &url, "cli")?;
            println!("{}", c.sha256);
            println!("  bytes    {}", c.bytes);
            println!("  fetched  {}", iso(c.fetched_at));
            println!("  from     {}", c.final_url);
            println!("  file     {}", vault.path_of(&c.sha256).display());
            Ok(())
        }
        Cmd::Allow { action: AllowCmd::List } => {
            for host in store.allowed_hosts()? {
                println!("{host}");
            }
            Ok(())
        }
        Cmd::Allow { action: AllowCmd::Add { host } } => {
            let host = store.allow(&host)?;
            store.audit("cli", "allow.add", &json!({ "host": host }))?;
            println!("allowed {host}");
            Ok(())
        }
        Cmd::Allow { action: AllowCmd::Remove { host } } => {
            if !store.disallow(&host)? {
                return Err(format!("{host} was not on the allow list").into());
            }
            store.audit("cli", "allow.remove", &json!({ "host": host }))?;
            println!("removed {host}");
            Ok(())
        }
        Cmd::Audit { limit } => {
            for e in store.audit_log(limit)?.iter().rev() {
                println!("{}  {:<6} {:<18} {}", iso(e.at), e.actor, e.action, e.detail);
            }
            Ok(())
        }
    }
}

fn default_data_dir() -> PathBuf {
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local).join("Laelaps");
    }
    match env::var_os("HOME") {
        Some(home) => PathBuf::from(home).join(".local/share/laelaps"),
        None => PathBuf::from("laelaps-data"),
    }
}
