//! Laelaps: a local OSINT workbench. One process, one SQLite file, one evidence folder.

pub mod capture;
pub mod clock;
pub mod fetch;
pub mod mem;
pub mod server;
pub mod store;
pub mod vault;
pub mod worker;

use std::io;
use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// The largest body a capture keeps. Bodies are streamed to disk, so this bounds disk use, not RAM.
pub const MAX_CAPTURE_BYTES: u64 = 50 * 1024 * 1024;

/// Where one Laelaps installation keeps its database and its evidence.
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    pub fn open(root: &Path) -> io::Result<DataDir> {
        std::fs::create_dir_all(root)?;
        Ok(DataDir { root: root.to_path_buf() })
    }

    pub fn db(&self) -> PathBuf {
        self.root.join("laelaps.db")
    }

    pub fn vault(&self) -> PathBuf {
        self.root.join("evidence")
    }
}
