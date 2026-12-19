//! `arch check`, `arch show`, `arch calls` and `arch draft`: the architecture
//! files a repo keeps under `architecture/` (see `kbl_core::architecture` and
//! docs/architecture.md).
//!
//! `check` reads them against the checkout they are in and fails when one
//! names a path that is gone or a name its file no longer declares, so CI
//! catches a description that has drifted from the code. `show` prints the
//! tree as JSON, as the app draws it. `calls` holds them against a call
//! graph, and `draft` writes a first file from one for a repo that has none.
//! None of them talks to Felix or the tracker; `history` sends the files at
//! each commit of the repo's git history to the tracker.

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand};
use kbl_core::architecture::{self, Architecture, Calls, Found, Problem};
use kbl_core::callgraph::{self, scip};

pub(crate) mod history;

#[derive(Subcommand)]
pub(crate) enum ArchCommand {
    /// Check the files against the repo: paths that are gone, names no longer
    /// declared, mistakes in the files themselves, and `uses` their `rules`
    /// forbid.
    Check(CheckArgs),
    /// Print the files as one tree in JSON.
    Show(RootArgs),
    /// Hold the files against the repo's call graph: calls between parts
    /// with no `uses` for them, `uses` no call backs, and files with code no
    /// part describes.
    Calls(CallsArgs),
    /// Print a first `architecture/` file for a repo that has none: one
    /// container per top-level code directory, linked by the calls between
    /// them. A person or agent then names what each is for and splits it.
    Draft(DraftArgs),
    /// Send the repo's architecture files as they were at each commit of its
    /// default branch to the tracker, so its architecture history starts from
    /// git rather than from ingest's first read.
    History(history::HistoryArgs),
}

#[derive(Args)]
pub(crate) struct DraftArgs {
    /// The repo's root; its directory name is the system's name unless
    /// `--name` gives one.
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// The system's name.
    #[arg(long)]
    name: Option<String>,
    /// The call-graph file `code-index` writes, as on the `kbl-index` branch.
    #[arg(long, conflicts_with = "scip", required_unless_present = "scip")]
    index: Option<PathBuf>,
    /// A SCIP index of the checkout, such as `index.scip` from
    /// `rust-analyzer scip .`, read in place of a call-graph file.
    #[arg(long)]
    scip: Option<PathBuf>,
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
pub(crate) struct CheckArgs {
    /// The repo's root; `architecture/` is read from under it.
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// Hold the `uses` against the `rules` in the files at this git ref,
    /// such as the pull request's base, rather than the checkout's own, so a
    /// change cannot drop the rule its new link breaks.
    #[arg(long, value_name = "REF")]
    rules_from: Option<String>,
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
            let (arch, problems) = check_repo(&args.root, args.rules_from.as_deref())?;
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
        // It talks to the tracker, so `main` runs it on the runtime.
        ArchCommand::History(_) => bail!("arch history runs from main"),
        ArchCommand::Draft(args) => {
            if has_files(&args.root) {
                bail!(
                    "{} already holds architecture files; `arch calls` says what it is missing",
                    args.root.join(architecture::DIR).display()
                );
            }
            let graph = read_graph(args.index.as_deref(), args.scip.as_deref())?;
            let name = match args.name {
                Some(n) => n,
                None => args
                    .root
                    .canonicalize()
                    .ok()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .unwrap_or_else(|| "system".to_owned()),
            };
            print!("{}", draft(&name, &graph));
            Ok(())
        }
    }
}

/// Whether `root/architecture` holds a `.yaml` or `.yml` file, the way
/// ingest counts them: a directory with only a README or a `.gitkeep` is
/// still a repo with no files, and a draft may go into it. A file that
/// cannot be read counts as one, so a draft never sits beside it.
fn has_files(root: &Path) -> bool {
    root.join(architecture::DIR).is_dir() && read_files(root).map_or(true, |f| !f.is_empty())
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
    let graph = read_graph(args.index.as_deref(), args.scip.as_deref())?;
    let report = arch.calls(&graph);
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", calls_text(&report));
    }
    if args.strict && !report.forbidden.is_empty() {
        for v in &report.forbidden {
            eprintln!("{}", forbidden_line(&arch, v, "calls"));
        }
        bail!(
            "{} call{} between parts that the rules forbid",
            report.forbidden.len(),
            if report.forbidden.len() == 1 { "" } else { "s" }
        );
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

/// The call graph from a `code-index` file or a SCIP index.
fn read_graph(index: Option<&Path>, scip_path: Option<&Path>) -> Result<callgraph::CallGraph> {
    Ok(match (index, scip_path) {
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
    })
}

/// The deepest directory level `draft` groups code by.
const MAX_DRAFT_DEPTH: usize = 3;

/// The directory a file is grouped under at `depth`: its first `depth`
/// segments with a trailing `/`, or none when it sits higher than that.
fn group_of(file: &str, depth: usize) -> Option<String> {
    let segs: Vec<&str> = file.split('/').collect();
    (segs.len() > depth).then(|| format!("{}/", segs[..depth].join("/")))
}

/// An element id from a directory name: letters, digits, `_`, `-` and `.`.
fn draft_id(dir: &str) -> String {
    let last = dir.trim_end_matches('/').rsplit('/').next().unwrap_or(dir);
    let id: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if id.is_empty() || id.starts_with('.') {
        format!("part{id}")
    } else {
        id
    }
}

/// A symbol as a person reads it: its last path segment.
fn short_symbol(symbol: &str) -> &str {
    let s = symbol.trim_end_matches(['.', '#', '(', ')', '/']);
    s.rsplit(['/', '#', '.', ':', ' '])
        .find(|p| !p.is_empty())
        .unwrap_or(symbol)
}

fn yaml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A first architecture file from a call graph. Files are grouped by the
/// shallowest directory level that splits the code in two or more; each
/// group is a container, and the calls from one group into another are its
/// `uses`, the most made first. The `about`s are left for a person.
pub(crate) fn draft(name: &str, graph: &callgraph::CallGraph) -> String {
    use std::collections::BTreeMap;
    use std::fmt::Write as _;
    let mut depth = 1;
    let groups = |depth: usize| -> BTreeMap<String, usize> {
        let mut g = BTreeMap::new();
        for n in &graph.nodes {
            if let Some(dir) = group_of(&n.file, depth) {
                *g.entry(dir).or_insert(0) += 1;
            }
        }
        g
    };
    let mut by = groups(depth);
    while by.len() < 2 && depth < MAX_DRAFT_DEPTH {
        let deeper = groups(depth + 1);
        if deeper.len() < 2 {
            break;
        }
        depth += 1;
        by = deeper;
    }
    // Two names can come out the same once cleaned; the later gets a number.
    let mut ids: BTreeMap<String, String> = BTreeMap::new();
    let mut taken = std::collections::BTreeSet::new();
    for dir in by.keys() {
        let base = draft_id(dir);
        let mut id = base.clone();
        let mut n = 2;
        while !taken.insert(id.clone()) {
            id = format!("{base}-{n}");
            n += 1;
        }
        ids.insert(dir.clone(), id);
    }
    // Calls from one group into another: how many, and one to show, from
    // code other than tests where there is one.
    let test = |file: &str| {
        file.split('/')
            .any(|s| s == "tests" || s == "test" || s == "tests.rs" || s.ends_with("_test.rs"))
    };
    let mut uses: BTreeMap<(String, String), (usize, String, String, bool)> = BTreeMap::new();
    for &(a, b) in &graph.edges {
        let (Some(na), Some(nb)) = (graph.nodes.get(a as usize), graph.nodes.get(b as usize))
        else {
            continue;
        };
        let (Some(ga), Some(gb)) = (group_of(&na.file, depth), group_of(&nb.file, depth)) else {
            continue;
        };
        if ga == gb {
            continue;
        }
        let from_test = test(&na.file);
        let example = || {
            (
                short_symbol(&na.symbol).to_owned(),
                short_symbol(&nb.symbol).to_owned(),
            )
        };
        let e = uses.entry((ga, gb)).or_insert_with(|| {
            let (a, b) = example();
            (0, a, b, from_test)
        });
        e.0 += 1;
        if e.3 && !from_test {
            (e.1, e.2) = example();
            e.3 = false;
        }
    }
    let mut out = String::new();
    let _ = writeln!(out, "format: {}", architecture::FORMAT);
    let _ = writeln!(out, "name: {}", yaml_str(name));
    let _ = writeln!(
        out,
        "# Drafted from a call graph by `kbl-tool arch draft`. Say what the system\n\
         # and each part is for in `about`, split large parts into components, and\n\
         # run `kbl-tool arch check` and `kbl-tool arch calls`."
    );
    let _ = writeln!(out, "elements:");
    for (dir, symbols) in &by {
        let id = &ids[dir];
        let _ = writeln!(out, "  - kind: container");
        let _ = writeln!(out, "    id: {id}");
        let _ = writeln!(out, "    name: {}", yaml_str(id));
        let _ = writeln!(out, "    path: {}", yaml_str(dir));
        let _ = writeln!(out, "    # {symbols} symbols in the call graph");
        let mut mine: Vec<_> = uses.iter().filter(|((a, _), _)| a == dir).collect();
        mine.sort_by(|x, y| y.1.0.cmp(&x.1.0).then_with(|| x.0.cmp(y.0)));
        if !mine.is_empty() {
            let _ = writeln!(out, "    uses:");
            for ((_, to), (calls, a, b, _)) in mine {
                let _ = writeln!(out, "      - to: {}", ids[to]);
                let _ = writeln!(
                    out,
                    "        about: {}",
                    yaml_str(&format!(
                        "{calls} call{}, such as {a} -> {b}",
                        if *calls == 1 { "" } else { "s" }
                    ))
                );
            }
        }
    }
    out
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
    if !r.forbidden.is_empty() {
        let _ = writeln!(out, "\nCalls a rule in the files forbids:");
        for v in r.forbidden.iter().take(MAX_LINES) {
            let _ = writeln!(out, "  {} -> {}", name(&v.from), name(&v.to));
        }
    }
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
/// A link a rule forbids, for a person: "`app/ui` uses `tracker/http`, which
/// a rule forbids: the app talks to the tracker through clients/."
fn forbidden_line(arch: &Architecture, v: &architecture::Violation, verb: &str) -> String {
    let why = arch.rules[v.rule]
        .about
        .clone()
        .unwrap_or_else(|| arch.rule_text(v.rule));
    format!(
        "`{}` {verb} `{}`, which a rule forbids: {why}",
        v.from, v.to
    )
}

/// The architecture files at git ref `at` of the repo at `root`, read with
/// git so the checkout stays as it is.
fn files_at(root: &Path, at: &str) -> Result<Vec<(String, String)>> {
    if at.is_empty() || at.starts_with('-') || at.contains("..") || at.contains(':') {
        bail!("`{at}` is not a ref to read rules from");
    }
    let git = |args: &[&str]| -> Result<Vec<u8>> {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .context("run git")?;
        if !out.status.success() {
            bail!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(out.stdout)
    };
    let listed = git(&[
        "ls-tree",
        "-r",
        "-z",
        "--name-only",
        at,
        "--",
        &format!("{}/", architecture::DIR),
    ])?;
    let mut out = Vec::new();
    for path in listed.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        let path = String::from_utf8_lossy(path).into_owned();
        let Some(name) = path.strip_prefix(&format!("{}/", architecture::DIR)) else {
            continue;
        };
        if !(name.ends_with(".yaml") || name.ends_with(".yml")) || !architecture::file_path_ok(name)
        {
            continue;
        }
        let text = git(&["show", &format!("{at}:{path}")])?;
        if text.len() > architecture::MAX_FILE_BYTES {
            bail!(
                "{path} at {at} is over {} bytes",
                architecture::MAX_FILE_BYTES
            );
        }
        out.push((
            name.to_owned(),
            String::from_utf8(text).with_context(|| format!("{path} at {at} is not UTF-8"))?,
        ));
    }
    out.sort();
    Ok(out)
}

pub(crate) fn check_repo(
    root: &Path,
    rules_from: Option<&str>,
) -> Result<(Architecture, Vec<Problem>)> {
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
    // The rules a change is held to come from the base when one is named:
    // the change's own files may have dropped the rule it breaks.
    let mut arch = arch;
    if let Some(at) = rules_from {
        let (base, _) = architecture::parse(&files_at(root, at)?);
        arch.rules = base.rules;
    }
    for v in arch.declared_violations() {
        let file = arch
            .get(&v.from)
            .map(|e| e.file.clone())
            .unwrap_or_default();
        problems.push(Problem {
            file,
            element: None,
            message: forbidden_line(&arch, &v, "uses"),
        });
    }
    problems.sort();
    Ok((arch, problems))
}

#[cfg(test)]
mod tests;
