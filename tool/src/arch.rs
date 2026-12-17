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
use kbl_core::architecture::{self, Architecture, Calls, Found, Problem};
use kbl_core::callgraph::{self, scip};

#[derive(Subcommand)]
pub(crate) enum ArchCommand {
    /// Check the files against the repo: paths that are gone, names no longer
    /// declared, and mistakes in the files themselves.
    Check(RootArgs),
    /// Print the files as one tree in JSON.
    Show(RootArgs),
    /// Hold the files against the repo's call graph: calls between parts
    /// with no `uses` for them, `uses` no call backs, and files with code no
    /// part describes.
    Calls(CallsArgs),
}

#[derive(Args)]
pub(crate) struct CallsArgs {
    /// The repo's root; `architecture/` is read from under it.
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// The call-graph file `code-index` writes, as on the `kbl-index` branch.
    #[arg(long, conflicts_with = "scip", required_unless_present = "scip")]
    index: Option<PathBuf>,
    /// A SCIP index of the checkout, such as `index.scip` from
    /// `rust-analyzer scip .`, read in place of a call-graph file.
    #[arg(long)]
    scip: Option<PathBuf>,
    /// Print the report as JSON.
    #[arg(long)]
    json: bool,
    /// Fail when a call has no link or a file with code has no part.
    #[arg(long)]
    strict: bool,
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
        ArchCommand::Calls(args) => run_calls(args),
    }
}

/// Most lines of each list `arch calls` prints; `--json` has them all.
const MAX_LINES: usize = 40;
/// The most suggested types `arch calls` prints, most reached first.
const MAX_TYPES: usize = 15;

fn run_calls(args: CallsArgs) -> Result<()> {
    let (arch, problems) = architecture::parse(&read_files(&args.root)?);
    for p in &problems {
        eprintln!("{}", line(p));
    }
    let graph = match (&args.index, &args.scip) {
        (Some(path), _) => {
            let bytes = crate::code::read_bounded(path, callgraph::MAX_INDEX_BYTES)?;
            callgraph::parse(&bytes, None)
                .map_err(|c| anyhow::anyhow!("{} is refused: {}", path.display(), c.as_str()))?
        }
        (None, Some(path)) => {
            let bytes = crate::code::read_bounded(path, scip::MAX_SCIP_BYTES)?;
            let docs = scip::read(&bytes).context("read the SCIP index")?;
            scip::to_callgraph(&docs, &"0".repeat(40))
                .context("build the call graph")?
                .0
        }
        (None, None) => bail!("give --index or --scip"),
    };
    let report = arch.calls(&graph);
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", calls_text(&report));
    }
    if args.strict && !report.agree() {
        bail!(
            "{} links and {} files to add to {}/",
            report.unlinked.len(),
            report.undescribed.len(),
            architecture::DIR
        );
    }
    Ok(())
}

/// The report as a person reads it: what to add first, then what may be
/// stale.
pub(crate) fn calls_text(r: &Calls) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let name = |id: &str| {
        if id.is_empty() {
            "the system".to_owned()
        } else {
            id.to_owned()
        }
    };
    let _ = writeln!(
        out,
        "{} calls, {} of them between parts.",
        r.calls, r.between
    );
    if !r.unlinked.is_empty() {
        let _ = writeln!(
            out,
            "\nCalls with no `uses` in {}/ (add one to the caller):",
            architecture::DIR
        );
        for u in r.unlinked.iter().take(MAX_LINES) {
            let (a, b) = &u.examples[0];
            let _ = writeln!(
                out,
                "  {} -> {}: {} call{}, such as {a} -> {b}",
                name(&u.from),
                name(&u.to),
                u.calls,
                if u.calls == 1 { "" } else { "s" }
            );
        }
        more(&mut out, r.unlinked.len());
    }
    if !r.undescribed.is_empty() {
        let _ = writeln!(out, "\nFiles with code no part describes:");
        for d in r.undescribed.iter().take(MAX_LINES) {
            let held = match &d.held_by {
                Some(id) => format!("only {} holds it", name(id)),
                None => "nothing holds it".to_owned(),
            };
            let _ = writeln!(out, "  {}: {} symbols; {held}", d.file, d.symbols);
        }
        more(&mut out, r.undescribed.len());
    }
    if !r.unbacked.is_empty() {
        let _ = writeln!(
            out,
            "\n`uses` no call backs (stale, or a call the index cannot see, such as HTTP):"
        );
        for u in r.unbacked.iter().take(MAX_LINES) {
            let _ = writeln!(out, "  {} -> {}", name(&u.from), name(&u.to));
        }
        more(&mut out, r.unbacked.len());
    }
    if !r.undeclared.is_empty() {
        let _ = writeln!(
            out,
            "\nTypes other parts call into that no file declares (worth an interface or model):"
        );
        for u in r.undeclared.iter().take(MAX_TYPES) {
            let _ = writeln!(
                out,
                "  {} in {} ({}): {} call{} from {} part{}",
                u.name,
                name(&u.part),
                u.file,
                u.calls,
                if u.calls == 1 { "" } else { "s" },
                u.callers,
                if u.callers == 1 { "" } else { "s" }
            );
        }
        if r.undeclared.len() > MAX_TYPES {
            let _ = writeln!(
                out,
                "  and {} more; --json lists them all",
                r.undeclared.len() - MAX_TYPES
            );
        }
    }
    if r.agree() {
        let _ = writeln!(
            out,
            "Every call between parts has a link, and every file with code a part."
        );
    }
    out
}

fn more(out: &mut String, n: usize) {
    use std::fmt::Write as _;
    if n > MAX_LINES {
        let _ = writeln!(out, "  and {} more; --json lists them all", n - MAX_LINES);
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
