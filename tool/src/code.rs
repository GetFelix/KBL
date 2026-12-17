//! `code-index` and `code-edges` (docs/design/spec-editor.md#call-graph).
//!
//! `code-index` turns a SCIP index into the `kbl-callgraph/1` file CI writes
//! to the `kbl-index` branch as `index/<commit>.json`. `code-edges` runs the
//! same pure function ingest runs on that file and a feature's code links,
//! and prints the `code_analysis_read` it would write, so anyone can check
//! the record on the log. Neither talks to Felix or the tracker.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Args;
use kbl_core::callgraph::{self, CodeLinks, scip};

#[derive(Args)]
pub(crate) struct IndexArgs {
    /// The SCIP index an indexer wrote, such as `index.scip` from
    /// `rust-analyzer scip .`.
    #[arg(long)]
    scip: PathBuf,
    /// The commit the index is of: 40 lowercase hex digits.
    #[arg(long)]
    commit: String,
    /// Where to write the file. Standard output when not given.
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Args)]
pub(crate) struct EdgesArgs {
    /// The call-graph file, as on the `kbl-index` branch.
    #[arg(long)]
    index: PathBuf,
    /// The feature's code links in one repo, as ingest's listing gives them:
    /// `{"feature", "repo", "links_version", "links": [{"item", "symbol"}]}`.
    #[arg(long)]
    links: PathBuf,
    /// Also write the slice the record names, whose digest it carries.
    #[arg(long)]
    slice: Option<PathBuf>,
}

/// Reads at most `max` bytes of `path`, refusing a longer file before
/// reading it whole.
pub(crate) fn read_bounded(path: &Path, max: usize) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("read {}", path.display()))?;
    if bytes.len() > max {
        bail!("{} is over {max} bytes", path.display());
    }
    Ok(bytes)
}

/// The call-graph file of SCIP index `scip` at `commit`, and what the rule
/// skipped.
pub(crate) fn index_bytes(scip_bytes: &[u8], commit: &str) -> Result<(Vec<u8>, scip::Skipped)> {
    if !callgraph::commit_id(commit) {
        bail!("--commit is a commit id: 40 lowercase hex digits");
    }
    let docs = scip::read(scip_bytes).context("read the SCIP index")?;
    let (graph, skipped) = scip::to_callgraph(&docs, commit).context("build the call graph")?;
    let bytes = graph.to_json();
    if bytes.len() > callgraph::MAX_INDEX_BYTES {
        bail!(
            "the call graph is {} bytes, over the {} ingest reads; index less of the repo",
            bytes.len(),
            callgraph::MAX_INDEX_BYTES
        );
    }
    Ok((bytes, skipped))
}

/// The record and slice `code-edges` prints and writes for a call-graph file
/// and a link list: what ingest writes for the same two.
pub(crate) fn edges(index: &[u8], links: &[u8]) -> Result<callgraph::Analysis> {
    let links: CodeLinks = serde_json::from_slice(links).context("read the links")?;
    callgraph::code_edges(index, &links)
        .map_err(|code| anyhow::anyhow!("the call-graph file is refused: {}", code.as_str()))
}

pub(crate) fn run_index(args: IndexArgs) -> Result<()> {
    let input = read_bounded(&args.scip, scip::MAX_SCIP_BYTES)?;
    let (bytes, skipped) = index_bytes(&input, &args.commit)?;
    match &args.out {
        Some(path) => {
            std::fs::write(path, &bytes).with_context(|| format!("write {}", path.display()))?
        }
        None => std::io::stdout().write_all(&bytes)?,
    }
    let graph = callgraph::parse(&bytes, Some(&args.commit))
        .map_err(|c| anyhow::anyhow!("the file written does not check: {}", c.as_str()))?;
    eprintln!(
        "{} symbols, {} calls; skipped {} symbols and {} repeated definitions. Write it to the {} branch as {}.",
        graph.nodes.len(),
        graph.edges.len(),
        skipped.symbols,
        skipped.repeated,
        callgraph::INDEX_BRANCH,
        callgraph::index_path(&args.commit),
    );
    Ok(())
}

pub(crate) fn run_edges(args: EdgesArgs) -> Result<()> {
    let index = read_bounded(&args.index, callgraph::MAX_INDEX_BYTES)?;
    let links = read_bounded(&args.links, 1024 * 1024)?;
    let out = edges(&index, &links)?;
    if let Some(path) = &args.slice {
        std::fs::write(path, &out.slice_bytes)
            .with_context(|| format!("write {}", path.display()))?;
    }
    println!("{}", serde_json::to_string(&out.record)?);
    Ok(())
}

#[cfg(test)]
mod tests;
