//! The worker's own X25519 key, which opens the secrets an org admin pastes
//! on the Sources page, and the private files the opened secrets go in.
//! See docs/design/sources.md "Sealed secrets".

use std::collections::VecDeque;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use kbl_core::sealed::SecretKey;

/// `kbl-ingest key`: makes the key if the file is missing, then prints the
/// line an org admin registers for the worker group.
#[derive(clap::Args)]
pub(crate) struct Args {
    /// The key file, the one the config's `key_file` names.
    #[arg(long, env = "KBL_INGEST_KEY_FILE")]
    file: PathBuf,
}

pub(crate) fn run(args: &Args) -> Result<()> {
    let key = if args.file.exists() {
        load(&args.file)?
    } else {
        let key = create(&args.file)?;
        eprintln!(
            "kbl-ingest: made a new worker key in {}",
            args.file.display()
        );
        key
    };
    let public = key.public();
    println!("{}", public.line());
    eprintln!("kbl-ingest: fingerprint {}", public.fingerprint());
    Ok(())
}

/// Reads a key file: one line of base64, readable by its owner alone.
pub(crate) fn load(path: &Path) -> Result<SecretKey> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)
            .with_context(|| format!("reading the worker key {}", path.display()))?
            .permissions()
            .mode();
        ensure!(
            mode & 0o077 == 0,
            "the worker key {} is readable by others (mode {:o}); chmod 600 it",
            path.display(),
            mode & 0o777
        );
    }
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading the worker key {}", path.display()))?;
    SecretKey::from_base64(text.trim())
        .map_err(|e| anyhow::anyhow!("the worker key {} does not parse: {e}", path.display()))
}

/// Makes a new key in a file that must not exist yet, mode 0600.
pub(crate) fn create(path: &Path) -> Result<SecretKey> {
    use ring::rand::SecureRandom as _;
    let mut bytes = [0u8; 32];
    ring::rand::SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow::anyhow!("drawing a worker key"))?;
    let key = SecretKey::from_bytes(bytes);
    bytes.fill(0);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options
        .open(path)
        .with_context(|| format!("making the worker key {}", path.display()))?;
    writeln!(f, "{}", key.to_base64())?;
    f.sync_all()?;
    Ok(key)
}

/// A directory only this process's user reads, holding opened secrets as
/// files, since each vendor reads its credential from a file. The newest
/// two are kept: the source being replaced may still read the last one.
pub(crate) struct Opened {
    dir: Option<PathBuf>,
    written: VecDeque<PathBuf>,
}

/// Opened secrets kept on disk: the current one and the one before.
const KEPT: usize = 2;

impl Opened {
    pub(crate) fn new() -> Self {
        Self {
            dir: None,
            written: VecDeque::new(),
        }
    }

    /// Writes `secret` as the file for `connection` at `version`.
    pub(crate) fn write(
        &mut self,
        connection: &str,
        version: u64,
        secret: &[u8],
    ) -> Result<PathBuf> {
        let dir = match &self.dir {
            Some(d) => d.clone(),
            None => {
                let d = private_dir()?;
                self.dir = Some(d.clone());
                d
            }
        };
        let path = dir.join(format!("{connection}.{version}"));
        if self.written.contains(&path) {
            return Ok(path);
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut f = options
            .open(&path)
            .with_context(|| format!("writing the opened secret {}", path.display()))?;
        f.write_all(secret)?;
        f.sync_all()?;
        self.written.push_back(path.clone());
        while self.written.len() > KEPT {
            if let Some(old) = self.written.pop_front() {
                let _ = std::fs::remove_file(old);
            }
        }
        Ok(path)
    }

    /// Removes every opened secret and the directory.
    pub(crate) fn clear(&mut self) {
        self.written.clear();
        if let Some(d) = self.dir.take() {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        self.clear();
    }
}

/// A new directory under the temp dir, mode 0700.
fn private_dir() -> Result<PathBuf> {
    let base = std::env::var_os("KBL_INGEST_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let name = format!("kbl-ingest-{}", crate::lease::instance()?);
    let dir = base.join(name);
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if let Err(e) = builder.create(&dir) {
        bail!("making the private secret directory {}: {e}", dir.display());
    }
    Ok(dir)
}

#[cfg(test)]
mod tests;
