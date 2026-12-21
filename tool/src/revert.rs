//! `kbl-tool revert-check`: whether a test fails with the change it guards
//! reverted and passes with it. It runs in CI, which reports the exit status as
//! the check `kbl-revert: <test>` that the tracker reads
//! (docs/work-tracker.md#verified-tests). It runs the request's own code, so
//! give its job no secrets.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use clap::Args;
use kbl_core::work::{MAX_CHECK_NAME, REVERT_CHECK_PREFIX};
use kbl_core::work_fold::glob_matches;
use serde::Deserialize;
use serde_json::json;

/// Where a repo keeps its settings, read from the merge base so a request
/// cannot choose how its own tests are checked.
const CONFIG: &str = ".kbl/revert-check.toml";
/// The child pipeline's job template on GitLab.
const GITLAB_TEMPLATE: &str = ".kbl/revert-check.gitlab-ci.yml";
const TRAILER: &str = "Kbl-Revert-Test";
const MAX_TESTS: usize = 8;
const DEFAULT_GLOBS: [&str; 5] = [
    "tests/**",
    "**/*_test.*",
    "**/test_*.*",
    "**/*.test.*",
    "**/tests.rs",
];

#[derive(Args)]
pub(crate) struct RevertArgs {
    /// The commit or branch the request is based on; its merge base with
    /// `--head` is what changed files are restored to.
    #[arg(long)]
    base: String,
    #[arg(long, default_value = "HEAD")]
    head: String,
    /// Files that stay at `--head`. Repeat it. Replaces the config's `tests`.
    #[arg(long = "tests-glob")]
    tests_glob: Vec<String>,
    /// The command that runs one test, with `{test}` where its name goes. It
    /// is split on spaces and run without a shell. Replaces the config's.
    #[arg(long)]
    command: Option<String>,
    /// The test to check. Left out, every test the commits name.
    #[arg(long)]
    test: Option<String>,
    /// Print the tests the commits name as a JSON array, and run nothing.
    #[arg(long, conflicts_with = "test")]
    list: bool,
    /// Print a GitLab child pipeline with one job per named test.
    #[arg(long, conflicts_with_all = ["test", "list"])]
    gitlab_child: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    command: Option<String>,
    #[serde(default)]
    tests: Vec<String>,
    /// Text the passing run must print, with `{test}` for the name. Some
    /// runners exit 0 when no test matches the name.
    passed_output: Option<String>,
}

pub(crate) fn run(args: RevertArgs) -> Result<()> {
    let repo = std::env::current_dir()?;
    let head = commit(&repo, &args.head)?;
    let base = git(&repo, &["merge-base", &args.base, &head])
        .context("no merge base: fetch the whole history")?;
    let base = base.trim();

    if args.list {
        println!(
            "{}",
            serde_json::to_string(&named_tests(&repo, base, &head)?)?
        );
        return Ok(());
    }
    if args.gitlab_child {
        let tests = named_tests(&repo, base, &head)?;
        println!("{}", gitlab_child(&tests, base, &head));
        return Ok(());
    }

    let mut config = read_config(&repo, base)?;
    if !args.tests_glob.is_empty() {
        config.tests = args.tests_glob;
    }
    if config.tests.is_empty() {
        config.tests = DEFAULT_GLOBS.map(str::to_owned).to_vec();
    }
    config.command = args.command.or(config.command);
    let tests = match args.test {
        Some(t) => {
            if !usable(&t) {
                bail!("`{t}` cannot be a test name");
            }
            vec![t]
        }
        None => named_tests(&repo, base, &head)?,
    };

    let mut failed = Vec::new();
    for test in &tests {
        let outcome = check(&repo, base, &head, &config, test)?;
        summary(&outcome.line(test))?;
        if !outcome.passed() {
            failed.push(test.as_str());
        }
    }
    if !failed.is_empty() {
        bail!("not verified: {}", failed.join(", "));
    }
    Ok(())
}

struct Outcome {
    /// The reverted run's exit status, when it failed.
    reverted: Option<String>,
    head_passed: bool,
    head_ran: bool,
}

impl Outcome {
    fn passed(&self) -> bool {
        self.reverted.is_some() && self.head_passed && self.head_ran
    }

    fn line(&self, test: &str) -> String {
        let reverted = match &self.reverted {
            Some(status) => format!(
                "failed with the change reverted ({status}; a build error counts as failing)"
            ),
            None => "passed with the change reverted".to_owned(),
        };
        let head = match (self.head_passed, self.head_ran) {
            (false, _) => "failed at head",
            (true, false) => "exited 0 at head without showing that it ran",
            (true, true) => "passed at head",
        };
        let verdict = if self.passed() { "passed" } else { "failed" };
        format!("{REVERT_CHECK_PREFIX}{test}: {verdict}. It {reverted} and {head}.")
    }
}

/// A temporary checkout, so the caller's tree is never touched.
struct Worktree<'a> {
    repo: &'a Path,
    dir: PathBuf,
}

impl<'a> Worktree<'a> {
    fn add(repo: &'a Path, commit: &str) -> Result<Self> {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let dir = std::env::temp_dir().join(format!("kbl-revert-{}-{nanos}", std::process::id()));
        let path = dir.to_str().context("the temporary path is not UTF-8")?;
        git(
            repo,
            &["worktree", "add", "--quiet", "--detach", path, commit],
        )?;
        Ok(Worktree { repo, dir })
    }
}

impl Drop for Worktree<'_> {
    fn drop(&mut self) {
        if let Some(path) = self.dir.to_str() {
            // Left behind, it is only a stale directory under the temp dir.
            let _ = git(self.repo, &["worktree", "remove", "--force", path]);
        }
    }
}

fn check(repo: &Path, base: &str, head: &str, config: &Config, test: &str) -> Result<Outcome> {
    let command = config
        .command
        .as_deref()
        .with_context(|| format!("no test command: set `command` in {CONFIG} or pass --command"))?;
    let argv = argv(command, test)?;
    let tree = Worktree::add(repo, head)?;
    revert(&tree.dir, base, head, &config.tests)?;
    println!("Running `{}` with the change reverted", argv.join(" "));
    let (status, ok, _) = execute(&tree.dir, &argv)?;
    let reverted = (!ok).then_some(status);
    git(&tree.dir, &["reset", "--quiet", "--hard", head])?;
    git(&tree.dir, &["clean", "--quiet", "-fd"])?;
    println!("Running `{}` at head", argv.join(" "));
    let (_, head_passed, output) = execute(&tree.dir, &argv)?;
    let head_ran = config
        .passed_output
        .as_deref()
        .is_none_or(|p| shows(&output, &p.replace("{test}", test)));
    Ok(Outcome {
        reverted,
        head_passed,
        head_ran,
    })
}

/// Whether `output` holds `text` where no longer word runs into it, so a name
/// is not found at the end of another test's.
fn shows(output: &str, text: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    output
        .match_indices(text)
        .any(|(i, _)| !output[..i].chars().next_back().is_some_and(word))
}

/// Restores every changed file no test glob matches to its content at `base`.
fn revert(tree: &Path, base: &str, head: &str, tests: &[String]) -> Result<()> {
    let diff = git(
        tree,
        &["diff", "--name-status", "--no-renames", "-z", base, head],
    )?;
    let mut fields = diff.split('\0');
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        if tests.iter().any(|g| glob_matches(g, path)) {
            continue;
        }
        if status == "A" {
            std::fs::remove_file(tree.join(path)).with_context(|| format!("removing {path}"))?;
        } else {
            git(
                tree,
                &[
                    "--literal-pathspecs",
                    "checkout",
                    "--quiet",
                    base,
                    "--",
                    path,
                ],
            )?;
        }
    }
    Ok(())
}

fn argv(command: &str, test: &str) -> Result<Vec<String>> {
    if !command.contains("{test}") {
        bail!("the test command needs `{{test}}` where the name goes");
    }
    Ok(command
        .split_whitespace()
        .map(|a| a.replace("{test}", test))
        .collect())
}

/// Runs `argv` in `dir`: its exit status, whether it succeeded, and what it
/// printed. A command that cannot start is an error, never a failing test.
fn execute(dir: &Path, argv: &[String]) -> Result<(String, bool, String)> {
    let (program, rest) = argv.split_first().context("the test command is empty")?;
    let out = Command::new(program)
        .args(rest)
        .current_dir(dir)
        .output()
        .with_context(|| format!("running {program}"))?;
    std::io::stdout().write_all(&out.stdout)?;
    std::io::stderr().write_all(&out.stderr)?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok((out.status.to_string(), out.status.success(), text))
}

/// Whether `name` can be a test: it fits in a check's name, is no option to the
/// runner, and holds nothing GitLab would expand.
fn usable(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_CHECK_NAME - REVERT_CHECK_PREFIX.len()
        && !name.starts_with('-')
        && !name.contains(|c: char| c.is_control() || c == '$')
}

/// The tests the commits in `base..head` name in their trailers, newest
/// commit first, at most [`MAX_TESTS`].
fn named_tests(repo: &Path, base: &str, head: &str) -> Result<Vec<String>> {
    let format = format!("--format=%(trailers:key={TRAILER},valueonly)");
    let log = git(repo, &["log", &format, &format!("{base}..{head}")])?;
    let mut tests: Vec<String> = Vec::new();
    for name in log.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if tests.iter().any(|t| t == name) {
            continue;
        }
        if !usable(name) || tests.len() == MAX_TESTS {
            eprintln!("skipping {name:?}: not a usable name, or past {MAX_TESTS} tests");
            continue;
        }
        tests.push(name.to_owned());
    }
    Ok(tests)
}

/// A child pipeline as JSON, which GitLab reads as YAML, so no test name can
/// add to it.
fn gitlab_child(tests: &[String], base: &str, head: &str) -> String {
    let mut pipeline = json!({
        "include": [{ "local": GITLAB_TEMPLATE }],
        "variables": { "KBL_REVERT_BASE": base, "KBL_REVERT_HEAD": head },
    });
    for test in tests {
        pipeline[format!("{REVERT_CHECK_PREFIX}{test}")] = json!({
            "extends": ".kbl-revert-test",
            "variables": { "KBL_REVERT_TEST": test },
        });
    }
    if tests.is_empty() {
        // A pipeline needs a job.
        pipeline["kbl-revert-none"] = json!({
            "extends": ".kbl-revert-test",
            "script": ["echo no commit names a test"],
        });
    }
    pipeline.to_string()
}

fn read_config(repo: &Path, base: &str) -> Result<Config> {
    let at = format!("{base}:{CONFIG}");
    if git(repo, &["cat-file", "-e", &at]).is_err() {
        return Ok(Config::default());
    }
    let text = git(repo, &["show", &at])?;
    toml::from_str(&text).with_context(|| format!("reading {CONFIG} at the merge base"))
}

fn commit(repo: &Path, rev: &str) -> Result<String> {
    let id = git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{rev}^{{commit}}"),
        ],
    )?;
    Ok(id.trim().to_owned())
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .context("running git")?;
    if !out.status.success() {
        bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    String::from_utf8(out.stdout).context("git printed something that is not UTF-8")
}

/// Prints `line`, and adds it to the job's summary on GitHub.
fn summary(line: &str) -> Result<()> {
    println!("{line}");
    if let Some(path) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)?;
        writeln!(file, "{line}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
