//! `arch check` and `arch show`: the architecture files a repo keeps under
//! `architecture/` (see `kbl_core::architecture` and docs/architecture.md).
//!
//! `check` reads them against the checkout they are in and fails when one
//! names a path that is gone or a name its file no longer declares, so CI
//! catches a description that has drifted from the code. `show` prints the
//! tree as JSON, as the app draws it. Neither talks to Felix or the tracker.

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand};
use kbl_core::architecture::{self, Architecture, Found, Problem};

#[derive(Subcommand)]
pub(crate) enum ArchCommand {
    /// Check the files against the repo: paths that are gone, names no longer
    /// declared, and mistakes in the files themselves.
    Check(RootArgs),
    /// Print the files as one tree in JSON.
    Show(RootArgs),
}

#[derive(Args)]
pub(crate) struct RootArgs {
    /// The repo's root; `architecture/` is read from under it.
    #[arg(long, default_value = ".")]
    root: PathBuf,
}

pub(crate) fn run(command: ArchCommand) -> Result<()> {
    match command {
        ArchCommand::Check(args) => {
            let (arch, problems) = check_repo(&args.root)?;
            for p in &problems {
                eprintln!("{}", line(p));
            }
            if !problems.is_empty() {
                bail!(
                    "{} problem{} in {}/",
                    problems.len(),
                    if problems.len() == 1 { "" } else { "s" },
                    architecture::DIR
                );
            }
            let relations = arch.relations.len();
            eprintln!(
                "{} elements and {relations} relations agree with the repo.",
                arch.elements.len()
            );
            Ok(())
        }
        ArchCommand::Show(args) => {
            let (arch, problems) = architecture::parse(&read_files(&args.root)?);
            for p in &problems {
                eprintln!("{}", line(p));
            }
            println!("{}", serde_json::to_string_pretty(&arch)?);
            Ok(())
        }
    }
}

fn line(p: &Problem) -> String {
    match &p.element {
        Some(e) => format!("{}/{}: `{e}` {}", architecture::DIR, p.file, p.message),
        None => format!("{}/{}: {}", architecture::DIR, p.file, p.message),
    }
}

/// The `.yaml` and `.yml` files under `root/architecture`, as their paths
/// under it and their text.
pub(crate) fn read_files(root: &Path) -> Result<Vec<(String, String)>> {
    let dir = root.join(architecture::DIR);
    let mut out = Vec::new();
    let mut stack = vec![dir.clone()];
    while let Some(at) = stack.pop() {
        let entries = std::fs::read_dir(&at).with_context(|| format!("read {}", at.display()))?;
        for entry in entries {
            let path = entry?.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if !path.extension().is_some_and(|e| e == "yaml" || e == "yml") {
                continue;
            }
            let name = path
                .strip_prefix(&dir)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if !architecture::file_path_ok(&name) {
                bail!(
                    "{}/{name}: a file here is named with letters, digits, `.`, `_` and `-`, at most {} directories deep, so ingest reads it",
                    architecture::DIR,
                    architecture::MAX_PATH_SEGMENTS - 1
                );
            }
            let text = read_text(&path, architecture::MAX_FILE_BYTES)?.with_context(|| {
                format!(
                    "{} is over {} bytes or not UTF-8",
                    path.display(),
                    architecture::MAX_FILE_BYTES
                )
            })?;
            out.push((name, text));
        }
    }
    out.sort();
    Ok(out)
}

/// The text of `path`, or `None` when it is longer than `max` bytes or not
/// UTF-8.
fn read_text(path: &Path, max: usize) -> Result<Option<String>> {
    let file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("read {}", path.display()))?;
    if bytes.len() > max {
        return Ok(None);
    }
    Ok(String::from_utf8(bytes).ok())
}

/// Source files read for declarations are capped well above any one file
/// in a repo we know of.
const MAX_SOURCE_BYTES: usize = 4 << 20;

/// Reads the files under `root` and checks them against the files beside
/// them: the problems in the files first, then the ones against the repo.
pub(crate) fn check_repo(root: &Path) -> Result<(Architecture, Vec<Problem>)> {
    let files = read_files(root)?;
    if files.is_empty() {
        bail!(
            "no .yaml files in {}",
            root.join(architecture::DIR).display()
        );
    }
    let (arch, mut problems) = architecture::parse(&files);
    let mut look = |p: &str| {
        let path = root.join(p);
        // A path that leaves the root through a link is not the repo's.
        let inside = match (path.canonicalize(), root.canonicalize()) {
            (Ok(p), Ok(r)) => p.starts_with(r),
            _ => false,
        };
        if !inside {
            Found::Missing
        } else if path.is_dir() {
            Found::Dir
        } else {
            Found::File(read_text(&path, MAX_SOURCE_BYTES).ok().flatten())
        }
    };
    problems.extend(architecture::check(&arch, &mut look));
    Ok((arch, problems))
}

#[cfg(test)]
mod tests;
