//! The evidence folder: every captured body stored once, under its SHA-256.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

static PART: AtomicU64 = AtomicU64::new(0);

pub struct Vault {
    root: PathBuf,
}

impl Vault {
    pub fn open(root: &Path) -> io::Result<Vault> {
        fs::create_dir_all(root)?;
        Ok(Vault { root: root.to_path_buf() })
    }

    /// Streams `src` to disk while hashing it, so a large body never sits in memory.
    /// Answers the SHA-256 in hex and the byte count. Storing the same bytes twice keeps one file.
    pub fn put_reader(&self, mut src: impl Read) -> io::Result<(String, u64)> {
        let part = self.root.join(format!(".part-{}-{}", std::process::id(), PART.fetch_add(1, Ordering::Relaxed)));
        let written = (|| {
            let mut file = File::create(&part)?;
            let mut hasher = Sha256::new();
            let mut buf = [0u8; 64 * 1024];
            let mut total = 0u64;
            loop {
                let n = src.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                file.write_all(&buf[..n])?;
                total += n as u64;
            }
            file.sync_all()?;
            Ok::<_, io::Error>((hex(&hasher.finalize()), total))
        })();
        let (hash, total) = match written {
            Ok(v) => v,
            Err(e) => {
                // The read or write error is what the caller needs; a leftover part file is only clutter.
                let _ = fs::remove_file(&part);
                return Err(e);
            }
        };
        let path = self.path_of(&hash);
        fs::create_dir_all(path.parent().expect("a vault path always has a parent folder"))?;
        if path.exists() {
            fs::remove_file(&part)?;
        } else if let Err(e) = fs::rename(&part, &path) {
            let _ = fs::remove_file(&part);
            // Another thread may have stored the same bytes between the check and the rename.
            if !path.exists() {
                return Err(e);
            }
        }
        Ok((hash, total))
    }

    pub fn path_of(&self, sha256: &str) -> PathBuf {
        self.root.join(&sha256[..2]).join(sha256)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
