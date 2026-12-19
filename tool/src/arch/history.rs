//! `arch history`: sends a repo's architecture files as they were at each
//! commit of its default branch to the tracker, oldest first, so its
//! architecture history starts from the repo's own git history rather than
//! from the first read after the format raise
//! (docs/work-tracker.md#backfill-from-git).
//!
//! It reads the checkout's git history with `git`, never the working tree,
//! and asks the tracker where the repo's history ends, so a run sent again
//! picks up after the last commit already sent.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use clap::Args;
use kbl_core::architecture;
use serde_json::{Value, json};

/// The most commits one call sends; the tracker takes 50.
pub(crate) const COMMITS_PER_CALL: usize = 50;
/// The most text one call sends; the tracker takes 8 MiB.
pub(crate) const BYTES_PER_CALL: usize = 8 << 20;

#[derive(Args)]
pub(crate) struct HistoryArgs {
    /// The repo's checkout; its git history is read, not its files.
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// The source the tracker knows the repo by, such as `github`.
    #[arg(long)]
    source: String,
    /// The repo as the tracker names it, such as `GetFelix/kbl`.
    #[arg(long)]
    repo: String,
    /// Start after this commit; the default is the first commit that touched
    /// `architecture/`.
    #[arg(long)]
    since: Option<String>,
    /// The branch or commit to end at.
    #[arg(long, default_value = "HEAD")]
    until: String,
    /// Print the commits and what each holds; send nothing.
    #[arg(long)]
    dry_run: bool,
    /// The team to write in, when the token has more than one.
    #[arg(long)]
    team: Option<String>,
    #[arg(long, env = "KBL_TRACKER_URL", default_value = "http://127.0.0.1:8790")]
    tracker_url: String,
    /// A person's tracker token.
    #[arg(long, env = "KBL_TRACKER_TOKEN", hide_env_values = true)]
    tracker_token: Option<String>,
}

/// One commit of the default branch's history that touched `architecture/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Commit {
    pub(crate) id: String,
    pub(crate) committed_ms: u64,
    pub(crate) files: Vec<(String, String)>,
}

impl Commit {
    fn bytes(&self) -> usize {
        self.files.iter().map(|(_, t)| t.len()).sum()
    }

    fn body(&self) -> Value {
        let files: Vec<Value> = self
            .files
            .iter()
            .map(|(p, t)| json!({ "path": p, "text": t }))
            .collect();
        json!({ "commit": self.id, "committed_ms": self.committed_ms, "files": files })
    }
}

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .context("could not run git")?;
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

/// The commits on the first-parent line to `until` (after `since`) whose
/// `architecture/` differs from their parent's, oldest first, each with
/// its time in milliseconds.
pub(crate) fn log(root: &Path, since: Option<&str>, until: &str) -> Result<Vec<(String, u64)>> {
    let range = match since {
        Some(s) => format!("{s}..{until}"),
        None => until.to_owned(),
    };
    let out = git(
        root,
        &[
            "log",
            "--first-parent",
            "--reverse",
            "--format=%H %ct",
            &range,
            "--",
            architecture::DIR,
        ],
    )?;
    parse_log(&String::from_utf8_lossy(&out))
}

/// `git log --format='%H %ct'` lines as commits and milliseconds.
pub(crate) fn parse_log(text: &str) -> Result<Vec<(String, u64)>> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let (id, at) = l
                .split_once(' ')
                .with_context(|| format!("unexpected git log line: {l}"))?;
            let secs: u64 = at
                .trim()
                .parse()
                .with_context(|| format!("unexpected commit time: {l}"))?;
            Ok((id.to_owned(), secs.saturating_mul(1000)))
        })
        .collect()
}

/// The `.yaml` and `.yml` files under `architecture/` at `commit`, as their
/// paths under it and their text, as ingest reads them at a head.
pub(crate) fn files_at(root: &Path, commit: &str) -> Result<Vec<(String, String)>> {
    let prefix = format!("{}/", architecture::DIR);
    let listed = git(
        root,
        &["ls-tree", "-r", "-z", "--name-only", commit, "--", &prefix],
    )?;
    let mut out = Vec::new();
    for path in listed.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        let path = String::from_utf8_lossy(path).into_owned();
        let Some(name) = path.strip_prefix(&prefix) else {
            continue;
        };
        if !(name.ends_with(".yaml") || name.ends_with(".yml")) {
            continue;
        }
        if !architecture::file_path_ok(name) {
            eprintln!("{commit}: skipping {path}, which ingest would not read");
            continue;
        }
        let bytes = git(root, &["cat-file", "blob", &format!("{commit}:{path}")])?;
        if bytes.len() > architecture::MAX_FILE_BYTES {
            bail!(
                "{commit}: {path} is over {} bytes",
                architecture::MAX_FILE_BYTES
            );
        }
        let text = String::from_utf8(bytes).with_context(|| format!("{commit}: {path}"))?;
        out.push((name.to_owned(), text));
    }
    out.sort();
    Ok(out)
}

/// Splits `commits` into calls of at most `per_call` commits and `bytes`
/// of text, in order. A commit over `bytes` alone goes in a call of its own,
/// for the tracker to refuse.
pub(crate) fn calls(commits: &[Commit], per_call: usize, bytes: usize) -> Vec<&[Commit]> {
    let mut out = Vec::new();
    let (mut start, mut size) = (0, 0);
    for (i, c) in commits.iter().enumerate() {
        let n = c.bytes();
        if i > start && (i - start == per_call || size + n > bytes) {
            out.push(&commits[start..i]);
            start = i;
            size = 0;
        }
        size += n;
    }
    if start < commits.len() {
        out.push(&commits[start..]);
    }
    out
}

/// Drops the commits up to and including `last`, the newest commit the
/// tracker's history holds. None when `last` is not among them: the history
/// ends somewhere this range does not reach.
pub(crate) fn after(commits: Vec<(String, u64)>, last: Option<&str>) -> Option<Vec<(String, u64)>> {
    let Some(last) = last else {
        return Some(commits);
    };
    let at = commits.iter().position(|(c, _)| c == last)?;
    Some(commits.into_iter().skip(at + 1).collect())
}

fn url(args: &HistoryArgs, tail: &str) -> String {
    let base = args.tracker_url.trim_end_matches('/');
    match &args.team {
        Some(team) => format!("{base}/v1/teams/{team}/work/{tail}"),
        None => format!("{base}/v1/work/{tail}"),
    }
}

async fn post(http: &reqwest::Client, url: String, token: &str, body: &Value) -> Result<Value> {
    let response = http
        .post(url)
        .bearer_auth(token)
        .timeout(std::time::Duration::from_secs(120))
        .json(body)
        .send()
        .await
        .context("could not reach the tracker")?;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        let error = body["error"].as_str().unwrap_or("no reason given");
        match body["why"].as_str() {
            Some(why) => bail!("the tracker refused: {status}: {error} ({why})"),
            None => bail!("the tracker refused: {status}: {error}"),
        }
    }
    Ok(body)
}

pub(crate) async fn run(args: HistoryArgs) -> Result<()> {
    let listed = log(&args.root, args.since.as_deref(), &args.until)?;
    let http = reqwest::Client::new();
    let token = match (&args.tracker_token, args.dry_run) {
        (Some(t), _) => Some(t.clone()),
        (None, true) => None,
        (None, false) => {
            bail!("a person's tracker token is needed: --tracker-token or KBL_TRACKER_TOKEN")
        }
    };
    let listed = match &token {
        None => listed,
        Some(token) => {
            let h = post(
                &http,
                url(&args, "code/architecture/history"),
                token,
                &json!({ "repo": args.repo, "limit": 1 }),
            )
            .await?;
            let last = h["changes"][0]["commit"].as_str();
            if last.is_some() && h["changes"][0]["backfill"] != true {
                bail!(
                    "{}'s architecture history already has changes from ingest's reads; a backfill goes before them",
                    args.repo
                );
            }
            match after(listed, last) {
                Some(rest) => {
                    if let Some(last) = last {
                        eprintln!("the history ends at {last}; sending the commits after it");
                    }
                    rest
                }
                None => bail!(
                    "{}'s architecture history ends at {}, which is not in this range; pass --since that commit",
                    args.repo,
                    last.unwrap_or_default()
                ),
            }
        }
    };
    if listed.is_empty() {
        println!("no commits to send");
        return Ok(());
    }
    let mut commits = Vec::with_capacity(listed.len());
    for (id, committed_ms) in listed {
        let files = files_at(&args.root, &id)?;
        commits.push(Commit {
            id,
            committed_ms,
            files,
        });
    }
    let Some(token) = token else {
        for c in &commits {
            let (tree, problems) = architecture::parse(&c.files);
            println!(
                "{} {} files, {} elements, {} problems",
                c.id,
                c.files.len(),
                tree.elements.len(),
                problems.len()
            );
        }
        println!("would send {} commits", commits.len());
        return Ok(());
    };
    let (mut written, mut unchanged) = (0, 0);
    for call in calls(&commits, COMMITS_PER_CALL, BYTES_PER_CALL) {
        let body = json!({
            "source": args.source,
            "repo": args.repo,
            "commits": call.iter().map(Commit::body).collect::<Vec<_>>(),
        });
        let got = post(&http, url(&args, "architecture/backfill"), &token, &body).await?;
        written += got["written"].as_u64().unwrap_or(0);
        unchanged += got["unchanged"].as_u64().unwrap_or(0);
        if let Some(stop) = got.get("stopped_at") {
            bail!(
                "the tracker refused commit {} ({}); {written} changes were written before it",
                stop["commit"].as_str().unwrap_or("?"),
                stop["why"].as_str().unwrap_or("no reason given"),
            );
        }
    }
    println!("wrote {written} changes; {unchanged} commits changed nothing the tracker reads");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(id: &str, bytes: usize) -> Commit {
        Commit {
            id: id.to_owned(),
            committed_ms: 0,
            files: vec![("a.yaml".to_owned(), "x".repeat(bytes))],
        }
    }

    #[test]
    fn calls_keep_order_and_stay_under_both_limits() {
        let commits: Vec<Commit> = (0..7).map(|i| commit(&i.to_string(), 10)).collect();
        let ids = |calls: Vec<&[Commit]>| -> Vec<Vec<String>> {
            calls
                .iter()
                .map(|c| c.iter().map(|c| c.id.clone()).collect())
                .collect()
        };
        assert_eq!(
            ids(calls(&commits, 3, 1000)),
            [vec!["0", "1", "2"], vec!["3", "4", "5"], vec!["6"]]
        );
        assert_eq!(ids(calls(&commits, 50, 25)).len(), 4);
        // One commit over the limit alone still goes, in a call of its own.
        let big = [commit("a", 5), commit("b", 100), commit("c", 5)];
        assert_eq!(ids(calls(&big, 50, 20)), [vec!["a"], vec!["b"], vec!["c"]]);
        assert!(calls(&[], 50, 20).is_empty());
    }

    #[test]
    fn a_run_goes_on_after_the_last_commit_the_history_holds() {
        let listed = parse_log("aaa 1\nbbb 2\n\nccc 3\n").unwrap();
        assert_eq!(listed[1], ("bbb".to_owned(), 2000));
        assert_eq!(
            after(listed.clone(), Some("bbb")).unwrap(),
            [("ccc".to_owned(), 3000)]
        );
        assert_eq!(after(listed.clone(), None).unwrap().len(), 3);
        assert!(after(listed, Some("zzz")).is_none());
        assert!(parse_log("nonsense").is_err());
    }

    #[test]
    fn the_files_come_from_each_commit_not_the_working_tree() {
        let has_git = Command::new("git").arg("--version").output().is_ok();
        if !has_git {
            return;
        }
        let root = std::env::temp_dir().join(format!("kbl-arch-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("architecture/lib")).unwrap();
        let run = |args: &[&str]| {
            let ok = Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .output()
                .unwrap();
            assert!(
                ok.status.success(),
                "{}",
                String::from_utf8_lossy(&ok.stderr)
            );
        };
        run(&["init", "-q", "-b", "main"]);
        std::fs::write(root.join("README.md"), "hi").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "start"]);
        std::fs::write(root.join("architecture/kbl.yaml"), "one").unwrap();
        std::fs::write(root.join("architecture/notes.md"), "not read").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "files"]);
        std::fs::write(root.join("architecture/lib/parts.yml"), "two").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "more"]);
        // A change left uncommitted is not read.
        std::fs::write(root.join("architecture/kbl.yaml"), "edited").unwrap();

        let listed = log(&root, None, "HEAD").unwrap();
        assert_eq!(listed.len(), 2, "only commits that touched architecture/");
        assert_eq!(
            files_at(&root, &listed[0].0).unwrap(),
            [("kbl.yaml".to_owned(), "one".to_owned())]
        );
        assert_eq!(
            files_at(&root, &listed[1].0).unwrap(),
            [
                ("kbl.yaml".to_owned(), "one".to_owned()),
                ("lib/parts.yml".to_owned(), "two".to_owned())
            ]
        );
        let since = log(&root, Some(&listed[0].0), "HEAD").unwrap();
        assert_eq!(since, listed[1..]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
