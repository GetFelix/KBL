//! Each repo's architecture files as ingest last read them, and what a person
//! reads of them (docs/architecture.md#where-the-map-reads-them).
//!
//! Ingest reads the `.yaml` files under a repo's `architecture/` at the
//! default branch's head and sends their text here. The tracker parses them
//! with the same [`architecture::parse`] `kbl-tool arch` uses, stores the tree
//! in the team cache under its digest, and keeps one small list naming, per
//! repo, the commit read, the tree's digest and the problems the parse found.
//! A newer read replaces an older one. From format 58 a read whose tree
//! differs from the last also goes on `work.events` as `architecture_changed`,
//! with what changed, so the history of the map can be read back
//! (docs/work-tracker.md#architecture-history).

use kbl_core::architecture::{self, Architecture, file_path_ok};
use kbl_core::content::Content;
use kbl_core::names::ItemId;
use kbl_core::work::Target;

use super::*;

/// The cache name of the list of repos and their trees.
const LIST: &str = "architecture-repos";
/// The most repos the list keeps. A repo past it is refused, not dropped.
const MAX_REPOS: usize = 64;
/// The most problems kept for a repo; the count says how many there were.
const MAX_PROBLEMS: usize = 100;
/// The most bytes a stored tree may be. Files of at most
/// [`architecture::MAX_TOTAL_BYTES`] parse to well under this.
const MAX_TREE_BYTES: usize = 16 << 20;
/// How many parsed trees the tracker keeps in memory for agents' slices.
const TREES_KEPT: usize = 8;
/// The most changes one history read returns.
const MAX_HISTORY_PAGE: usize = 100;
/// The cache name of a stored tree, or of a part of one.
fn tree_name(id: &str) -> String {
    format!("architecture:{id}")
}

fn refused(why: &str) -> Error {
    Error::Refused { why: why.into() }
}

/// An item's slice of its repo's architecture, as an agent reads it.
pub(crate) struct Slice {
    pub(crate) repo: String,
    pub(crate) source: String,
    pub(crate) commit: String,
    pub(crate) slice: architecture::Slice,
}

impl Slice {
    /// The slice as `work_context` answers it, marked as the repo's own text.
    pub(crate) fn to_json(&self) -> Value {
        let mut v = serde_json::to_value(&self.slice).expect("plain data serializes");
        v["source"] = json!("repo");
        v["repo"] = json!(self.repo);
        v["commit"] = json!(self.commit);
        v["forge"] = json!(self.source);
        v
    }

    /// The parts the work is in, for the claim: ids and names only.
    pub(crate) fn parts(&self) -> Value {
        let parts: Vec<Value> = self
            .slice
            .spot_names()
            .into_iter()
            .map(|(id, name)| json!({ "id": id, "name": name }))
            .collect();
        json!(parts)
    }

    /// One sentence naming the parts, for the end of the claim's purpose.
    pub(crate) fn purpose_line(&self) -> Option<String> {
        let names: Vec<String> = self
            .slice
            .spot_names()
            .into_iter()
            .map(|(id, name)| {
                if id.is_empty() {
                    format!("the whole system ({name})")
                } else {
                    format!("{id} ({name})")
                }
            })
            .collect();
        let list = match names.as_slice() {
            [] => return None,
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        };
        Some(format!(
            " You are working in {list} on the repo's architecture map; work_context has the slice."
        ))
    }
}

/// One problem the parse found, as the app shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Found {
    file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    element: Option<String>,
    message: String,
}

/// One repo's last read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct RepoTree {
    source: String,
    repo: String,
    commit: String,
    /// The stored tree, or none when the files declared nothing.
    digest: Option<String>,
    problems: Vec<Found>,
    /// How many problems there were, kept or not.
    problem_count: usize,
    /// How many declared `uses` break one of the files' rules.
    #[serde(default)]
    violations: usize,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct List {
    repos: Vec<RepoTree>,
}

/// The checks on one commit's files, as ingest or a backfill sends them.
fn files_ok(commit: &str, files: &[(String, String)]) -> Result<(), Error> {
    if !commit_ok(commit) {
        return Err(refused("bad_commit"));
    }
    if files.len() > architecture::MAX_FILES {
        return Err(refused("too_many_files"));
    }
    if files.iter().map(|(_, t)| t.len()).sum::<usize>() > architecture::MAX_TOTAL_BYTES {
        return Err(refused("too_large"));
    }
    if files.iter().any(|(p, _)| !file_path_ok(p)) {
        return Err(refused("bad_path"));
    }
    Ok(())
}

/// One commit of a backfill: its files as they were at that commit.
pub(crate) struct BackfillCommit {
    pub(crate) commit: String,
    pub(crate) committed_ms: u64,
    pub(crate) files: Vec<(String, String)>,
}

/// The most commits one backfill call takes.
pub(crate) const MAX_BACKFILL_COMMITS: usize = 50;
/// The most text one backfill call takes across its commits.
pub(crate) const MAX_BACKFILL_BYTES: usize = 8 << 20;

fn commit_ok(commit: &str) -> bool {
    commit.len() == 40
        && commit
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl<B: Broker> Tracker<B> {
    /// Whether some item of `source` (when the worker is tied to one) is
    /// in `repo`, and its source is not closed to this team.
    pub(super) fn architecture_repo_wanted(
        state: &State,
        repo: &str,
        source: Option<&str>,
        closed: Option<&Shut>,
    ) -> Option<String> {
        state.items.values().find_map(|i| {
            let t = i.target.as_ref()?;
            (t.repo == repo
                && source.is_none_or(|s| s == t.source)
                && !closed.is_some_and(|c| c.contains(&format!("{}:{repo}", t.source))))
            .then(|| t.source.clone())
        })
    }

    /// The list and its version, for a conditional write.
    async fn architecture_list(&self) -> Result<(List, Option<u64>), Error> {
        let got = self
            .io(None, self.0.broker.cursor_get(LIST))
            .await
            .map_err(Error::Felix)?;
        Ok(match got {
            None => (List::default(), None),
            Some((b, v)) => (serde_json::from_slice(&b).unwrap_or_default(), Some(v)),
        })
    }

    /// `POST /v1/ingest/architecture`: parses the architecture files ingest
    /// read from `repo` at `commit` and stores the tree in place of the last
    /// one. No files means the repo has none now, and its entry goes.
    pub(crate) async fn ingest_architecture_put(
        &self,
        source: Option<&str>,
        closed: Option<&Shut>,
        repo: &str,
        commit: &str,
        files: Vec<(String, String)>,
    ) -> Result<Value, Error> {
        files_ok(commit, &files)?;
        self.begin().await?;
        let found_source = {
            let core = self.0.core.lock().await;
            Self::architecture_repo_wanted(&core.state, repo, source, closed)
        };
        let Some(found_source) = found_source else {
            return Err(refused("not_wanted"));
        };
        let (tree, problems) = if files.is_empty() {
            (Architecture::default(), Vec::new())
        } else {
            architecture::parse(&files)
        };
        let elements = tree.elements.len();
        let digest = if elements == 0 {
            None
        } else {
            let bytes = serde_json::to_vec(&tree).expect("plain data serializes");
            if bytes.len() > MAX_TREE_BYTES {
                return Err(refused("too_large"));
            }
            Some(self.put_blob(tree_name, bytes).await?.as_str().to_owned())
        };
        let entry = RepoTree {
            source: found_source,
            repo: repo.to_owned(),
            commit: commit.to_owned(),
            digest: digest.clone(),
            problem_count: problems.len(),
            violations: tree.declared_violations().len(),
            problems: problems
                .into_iter()
                .take(MAX_PROBLEMS)
                .map(|p| Found {
                    file: p.file,
                    element: p.element,
                    message: p.message,
                })
                .collect(),
        };
        let kept = entry.problem_count;
        let _one = self.0.architecture.lock().await;
        // The lock keeps this tracker's writes in turn; the version keeps a
        // tracker that lost the lease from writing over a newer list.
        let mut written = false;
        for _ in 0..3 {
            let (mut list, version) = self.architecture_list().await?;
            let at = list.repos.iter().position(|r| r.repo == repo);
            match (at, files.is_empty()) {
                (Some(i), true) => {
                    list.repos.remove(i);
                }
                (None, true) => {
                    written = true;
                    break;
                }
                (Some(i), false) => list.repos[i] = entry.clone(),
                (None, false) => {
                    if list.repos.len() >= MAX_REPOS {
                        return Err(refused("too_many_repos"));
                    }
                    list.repos.push(entry.clone());
                    list.repos.sort_by(|a, b| a.repo.cmp(&b.repo));
                }
            }
            let bytes = serde_json::to_vec(&list).expect("plain data serializes");
            let put = self
                .io(None, self.0.broker.cursor_put(LIST, bytes, version))
                .await
                .map_err(Error::Felix)?;
            if put.is_some() {
                written = true;
                break;
            }
        }
        if !written {
            return Err(Error::Unavailable(
                "the list of architecture trees kept changing".into(),
            ));
        }
        let target = Target {
            source: entry.source.clone(),
            repo: repo.to_owned(),
        };
        let history = self
            .architecture_history_write(&target, commit, digest.as_deref(), &tree)
            .await;
        drop(tree);
        let drift = self.drift_write(repo, commit).await;
        Ok(json!({
            "repo": repo,
            "commit": commit,
            "digest": digest,
            "elements": elements,
            "problems": kept,
            "history": history,
            "drift": drift,
        }))
    }

    /// `POST /v1/ingest/architecture/request`: the architecture files of a
    /// root's request at its `head`, and of its merge `base` when the
    /// tracker asked for them. The tracker parses both, compares them and
    /// writes what the request does to the structure as `pr_architecture`
    /// (docs/work-tracker.md#structural-changes). The base tree comes from
    /// the repo's history or its stored tree when either is at `base`;
    /// otherwise the answer is `need_base` and ingest sends the base files.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn ingest_architecture_request(
        &self,
        source: Option<&str>,
        closed: Option<&Shut>,
        repo: &str,
        pr: &str,
        head: &str,
        base: &str,
        files: Vec<(String, String)>,
        base_files: Option<Vec<(String, String)>>,
    ) -> Result<Value, Error> {
        files_ok(head, &files)?;
        if !commit_ok(base) {
            return Err(refused("bad_commit"));
        }
        if let Some(b) = &base_files {
            files_ok(base, b)?;
        }
        self.begin().await?;
        let (item, known) = {
            let core = self.0.core.lock().await;
            let s = &core.state;
            if s.format() < kbl_core::work::FORMAT_V61 {
                return Err(refused("format"));
            }
            if Self::architecture_repo_wanted(s, repo, source, closed).is_none() {
                return Err(refused("not_wanted"));
            }
            let Some(root) = s.items.values().find(|i| {
                i.parent.is_none()
                    && i.closed.is_none()
                    && i.pr.as_deref() == Some(pr)
                    && i.target.as_ref().is_some_and(|t| {
                        t.repo == repo
                            && source.is_none_or(|w| w == t.source)
                            && closed.is_none_or(|c| c.has_target(&t.source, repo))
                    })
            }) else {
                return Err(refused("not_wanted"));
            };
            let target = root.target.clone().expect("checked above");
            // A tree the history holds at the base, by its digest.
            let known = s.architecture_history(&target).and_then(|h| {
                h.changes
                    .iter()
                    .rev()
                    .find(|c| c.commit == base)
                    .map(|c| c.digest.clone())
            });
            (root.id.clone(), known)
        };
        let parse = |f: &[(String, String)]| {
            if f.is_empty() {
                Architecture::default()
            } else {
                architecture::parse(f).0
            }
        };
        let old = match (&base_files, known) {
            (Some(b), _) => parse(b),
            // The history says the base had no files.
            (None, Some(None)) => Architecture::default(),
            (None, Some(Some(digest))) => {
                match self.get_blob(tree_name, &digest, MAX_TREE_BYTES).await? {
                    Some(b) => serde_json::from_slice::<Architecture>(&b)
                        .map_err(|_| refused("need_base"))?,
                    None => return Err(refused("need_base")),
                }
            }
            (None, None) => match self.architecture_tree(repo).await? {
                Some((_, commit, tree)) if commit == base => (*tree).clone(),
                _ => return Err(refused("need_base")),
            },
        };
        let new = parse(&files);
        let structure = architecture::structure(&old, &new);
        drop((old, new));
        let summary = json!({
            "item": item,
            "edges_added": structure.edges_added.len(),
            "edges_removed": structure.edges_removed.len(),
            "parts": structure.parts.len(),
            "elements": structure.elements.len(),
            "truncated": structure.truncated,
        });
        let record = WorkRecord::PrArchitecture {
            item: item.clone(),
            pr: pr.to_owned(),
            head: head.to_owned(),
            base: base.to_owned(),
            structure,
        };
        let mut core = self.0.core.lock().await;
        match self
            .append(&mut core, Actor::Tracker, self.0.me.clone(), record)
            .await
        {
            Ok(_) => Ok(summary),
            Err(Error::Refused { why }) if why == "duplicate" => Ok(summary),
            Err(e) => Err(e),
        }
    }

    /// Puts `architecture_changed` on the log when the tree just stored
    /// differs from the one the repo's records end at
    /// (docs/work-tracker.md#architecture-history). Best effort: the stored
    /// tree is the read, and a record that cannot go on is logged and named
    /// in the reply. The caller holds the architecture lock, so this
    /// tracker's records for a repo go on in turn.
    async fn architecture_history_write(
        &self,
        target: &Target,
        commit: &str,
        digest: Option<&str>,
        new: &Architecture,
    ) -> &'static str {
        let from = {
            let core = self.0.core.lock().await;
            if core.state.format() < kbl_core::work::FORMAT_V58 {
                return "off";
            }
            let h = core.state.architecture_history(target);
            let from = h.and_then(|h| h.digest.clone());
            if h.is_some() && from.as_deref() == digest {
                return "unchanged";
            }
            // A repo whose files declare nothing has no history to start.
            if h.is_none() && digest.is_none() {
                return "unchanged";
            }
            from
        };
        // The tree the records end at. A tree gone from the cache leaves the
        // change listing everything as added, and says so.
        let mut rebased = false;
        let old = match &from {
            None => Architecture::default(),
            Some(d) => match self.get_blob(tree_name, d, MAX_TREE_BYTES).await {
                Ok(Some(b)) => match serde_json::from_slice::<Architecture>(&b) {
                    Ok(t) => t,
                    Err(_) => {
                        rebased = true;
                        Architecture::default()
                    }
                },
                Ok(None) => {
                    rebased = true;
                    Architecture::default()
                }
                Err(e) => {
                    tracing::warn!(repo = %target.repo, error = %e, "reading the last architecture tree failed; no change recorded");
                    return "unavailable";
                }
            },
        };
        let delta = architecture::diff(&old, new);
        drop(old);
        let record = WorkRecord::ArchitectureChanged {
            target: target.clone(),
            commit: commit.to_owned(),
            from_digest: from.clone(),
            digest: digest.map(str::to_owned),
            delta,
            committed_ms: None,
            backfill: false,
        };
        let mut core = self.0.core.lock().await;
        // Checked again under the lock the write takes.
        if core
            .state
            .architecture_history(target)
            .and_then(|h| h.digest.as_deref())
            != from.as_deref()
        {
            return "stale";
        }
        match self
            .append(&mut core, Actor::Tracker, self.0.me.clone(), record)
            .await
        {
            Ok(_) if rebased => "rebased",
            Ok(_) => "recorded",
            Err(e) => {
                tracing::warn!(repo = %target.repo, error = %e, "recording an architecture change failed");
                "refused"
            }
        }
    }

    /// `POST /v1/work/architecture/backfill`: a person sends a repo's
    /// architecture files as they were at each commit, oldest first, and the
    /// tracker writes an `architecture_changed` with `backfill` for each one
    /// whose tree differs from the last (docs/work-tracker.md#backfill-from-git).
    /// Only before the repo's first change from ingest's reads. Commits up to
    /// the last one the history holds are skipped, so a history sent again
    /// writes nothing twice. It stops at the first commit the fold refuses
    /// and says which; the ones before it stay written.
    pub(crate) async fn architecture_backfill(
        &self,
        person: Key,
        target: &Target,
        commits: Vec<BackfillCommit>,
    ) -> Result<Value, Error> {
        if commits.is_empty() {
            return Err(Error::Invalid("commits: give at least one".into()));
        }
        if commits.len() > MAX_BACKFILL_COMMITS {
            return Err(refused("too_many_commits"));
        }
        if commits
            .iter()
            .flat_map(|c| &c.files)
            .map(|(_, t)| t.len())
            .sum::<usize>()
            > MAX_BACKFILL_BYTES
        {
            return Err(refused("too_large"));
        }
        for c in &commits {
            files_ok(&c.commit, &c.files)?;
        }
        self.begin().await?;
        let from = {
            let core = self.0.core.lock().await;
            if core.state.format() < kbl_core::work::FORMAT_V59 {
                return Err(Error::Format(format!(
                    "a backfill needs work log format {}; this log is at {}. A person raises it",
                    kbl_core::work::FORMAT_V59,
                    core.state.format()
                )));
            }
            if Self::architecture_repo_wanted(&core.state, &target.repo, Some(&target.source), None)
                .is_none()
            {
                return Err(refused("not_wanted"));
            }
            let h = core.state.architecture_history(target);
            if h.is_some_and(|h| h.live()) {
                return Err(refused("history_started"));
            }
            h.map(|h| {
                (
                    true,
                    h.digest.clone(),
                    h.changes.last().map(|c| c.commit.clone()),
                )
            })
        };
        let _one = self.0.architecture.lock().await;
        let (mut started, mut at, last) = from.unwrap_or((false, None, None));
        // Commits up to the last one the history has are already in it, so
        // the same history sent again writes nothing.
        let mut skip = last.filter(|l| commits.iter().any(|c| c.commit == *l));
        let mut already = 0usize;
        let mut old = match &at {
            None => Architecture::default(),
            Some(d) => self
                .get_blob(tree_name, d, MAX_TREE_BYTES)
                .await?
                .and_then(|b| serde_json::from_slice::<Architecture>(&b).ok())
                .ok_or_else(|| refused("no_such_tree"))?,
        };
        let (mut written, mut unchanged) = (0usize, 0usize);
        let mut last_written: Option<String> = None;
        for c in commits {
            if let Some(l) = &skip {
                if c.commit == *l {
                    skip = None;
                }
                already += 1;
                continue;
            }
            let (tree, _problems) = if c.files.is_empty() {
                (Architecture::default(), Vec::new())
            } else {
                architecture::parse(&c.files)
            };
            let digest = if tree.elements.is_empty() {
                None
            } else {
                let bytes = serde_json::to_vec(&tree).expect("plain data serializes");
                if bytes.len() > MAX_TREE_BYTES {
                    return Err(refused("too_large"));
                }
                Some(self.put_blob(tree_name, bytes).await?.as_str().to_owned())
            };
            if (started && digest == at) || (!started && digest.is_none()) {
                unchanged += 1;
                continue;
            }
            let record = WorkRecord::ArchitectureChanged {
                target: target.clone(),
                commit: c.commit.clone(),
                from_digest: at.clone(),
                digest: digest.clone(),
                delta: architecture::diff(&old, &tree),
                committed_ms: Some(c.committed_ms),
                backfill: true,
            };
            let mut core = self.0.core.lock().await;
            if let Err(e) = self
                .append(&mut core, Actor::Person, person.clone(), record)
                .await
            {
                drop(core);
                let why = match &e {
                    Error::Refused { why } => why.clone(),
                    e => e.to_string(),
                };
                return Ok(json!({
                    "repo": target.repo,
                    "written": written,
                    "unchanged": unchanged,
                    "already": already,
                    "stopped_at": { "commit": c.commit, "why": why },
                }));
            }
            drop(core);
            written += 1;
            last_written = Some(c.commit);
            started = true;
            at = digest;
            old = tree;
        }
        Ok(json!({
            "repo": target.repo,
            "written": written,
            "unchanged": unchanged,
            "already": already,
            "digest": at,
            "last": last_written,
        }))
    }

    /// The tree ingest last read for `repo`, with its source and commit. A
    /// tree read back is kept in memory by digest, so a claim does not parse
    /// it again.
    pub(super) async fn architecture_tree(
        &self,
        repo: &str,
    ) -> Result<Option<(String, String, Arc<Architecture>)>, Error> {
        let (list, _) = self.architecture_list().await?;
        let Some(entry) = list.repos.into_iter().find(|r| r.repo == repo) else {
            return Ok(None);
        };
        let Some(digest) = entry.digest else {
            return Ok(None);
        };
        let kept = {
            let trees = self.0.architecture_trees.lock().expect("not poisoned");
            trees
                .iter()
                .find(|(d, _)| *d == digest)
                .map(|(_, t)| t.clone())
        };
        let tree = match kept {
            Some(t) => t,
            None => {
                let Some(tree) = self
                    .get_blob(tree_name, &digest, MAX_TREE_BYTES)
                    .await?
                    .and_then(|b| serde_json::from_slice::<Architecture>(&b).ok())
                else {
                    return Ok(None);
                };
                let tree = Arc::new(tree);
                let mut trees = self.0.architecture_trees.lock().expect("not poisoned");
                trees.retain(|(d, _)| *d != digest);
                trees.push((digest, tree.clone()));
                if trees.len() > TREES_KEPT {
                    trees.remove(0);
                }
                tree
            }
        };
        Ok(Some((entry.source, entry.commit, tree)))
    }

    /// The slice of its repo's architecture that `item`'s work touches, for
    /// its holder (docs/work-tracker.md#the-architecture-slice): none when
    /// the item has no repo or the repo no tree. Read-only and best effort:
    /// a failed read leaves the slice out.
    pub(super) async fn architecture_slice(&self, item: &ItemId) -> Option<Slice> {
        let (repo, files_at) = {
            let core = self.0.core.lock().await;
            let repo = core.state.repo_of(item)?.repo.clone();
            let it = core.state.items.get(item)?;
            (repo, kbl_core::overlap::files_offset(it))
        };
        let files = match files_at {
            None => None,
            Some(o) => {
                let cached = {
                    let mut core = self.0.core.lock().await;
                    Self::cached_text(&mut core, o)
                };
                match cached {
                    Some(t) => Some(t),
                    None => match self.read_texts(&[o]).await.ok()?.remove(&o) {
                        Some(TextRead::Text(t)) => Some(t),
                        _ => None,
                    },
                }
            }
        };
        let (source, commit, tree) = match self.architecture_tree(&repo).await {
            Ok(Some(t)) => t,
            Ok(None) => return None,
            Err(e) => {
                tracing::warn!(%repo, error = %e, "reading the architecture tree for a slice failed");
                return None;
            }
        };
        let work = {
            let core = self.0.core.lock().await;
            let text = |_: u64| match &files {
                Some(Content::Text(t)) => Some(t.as_str()),
                _ => None,
            };
            core.state.architecture_work_of(&repo, item, text)?
        };
        Some(Slice {
            repo,
            source,
            commit,
            slice: tree.slice(&work),
        })
    }

    /// `POST /v1/work/code/architecture`: with no repo, the repos that have
    /// a tree, each with the commit read and how many problems it has; with
    /// one, that repo's tree and problems. Any person of the team.
    pub(crate) async fn architecture_read(&self, repo: Option<&str>) -> Result<Value, Error> {
        let (list, _) = self.architecture_list().await?;
        let Some(repo) = repo else {
            let repos: Vec<Value> = list
                .repos
                .iter()
                .map(|r| {
                    json!({
                        "repo": r.repo,
                        "source": r.source,
                        "commit": r.commit,
                        "problems": r.problem_count,
                        "violations": r.violations,
                    })
                })
                .collect();
            return Ok(json!({ "repos": repos }));
        };
        let Some(entry) = list.repos.into_iter().find(|r| r.repo == repo) else {
            let station = self.architecture_station(None, repo).await;
            return Ok(json!({
                "repo": repo,
                "commit": null,
                "tree": null,
                "problems": [],
                "station": station,
            }));
        };
        let station = self
            .architecture_station(Some(&entry.source), &entry.repo)
            .await;
        let history = {
            let core = self.0.core.lock().await;
            let target = Target {
                source: entry.source.clone(),
                repo: entry.repo.clone(),
            };
            let history = core
                .state
                .architecture_history(&target)
                .map_or(Value::Null, |h| {
                    json!({
                        "count": h.count,
                        "last": h.changes.last(),
                    })
                });
            (history, Self::drift_view(&core.state, &target))
        };
        let (history, drift) = history;
        let tree = match &entry.digest {
            None => Value::Null,
            Some(d) => self
                .get_blob(tree_name, d, MAX_TREE_BYTES)
                .await?
                .and_then(|b| serde_json::from_slice::<Architecture>(&b).ok())
                .map(|t| serde_json::to_value(t).expect("plain data serializes"))
                .ok_or_else(|| refused("no_such_tree"))?,
        };
        Ok(json!({
            "repo": entry.repo,
            "source": entry.source,
            "commit": entry.commit,
            "tree": tree,
            "problems": entry.problems,
            "problem_count": entry.problem_count,
            "violations": entry.violations,
            "station": station,
            "history": history,
            "drift": drift,
        }))
    }

    /// `POST /v1/work/code/architecture/history`: a repo's architecture
    /// changes, newest first, `limit` of them (at most
    /// [`MAX_HISTORY_PAGE`]) before offset `before`. With `at`, the one
    /// change at that offset with its delta read back from the log. Any
    /// person of the team.
    pub(crate) async fn architecture_history_read(
        &self,
        repo: &str,
        before: Option<u64>,
        limit: Option<usize>,
        at: Option<u64>,
    ) -> Result<Value, Error> {
        let limit = limit.unwrap_or(20).clamp(1, MAX_HISTORY_PAGE);
        let (history, one) = {
            let core = self.0.core.lock().await;
            let Some(h) = core
                .state
                .architecture_histories
                .iter()
                .find(|h| h.target.repo == repo)
            else {
                return Ok(json!({ "repo": repo, "count": 0, "changes": [] }));
            };
            let one = at.map(|at| h.changes.iter().find(|c| c.at == at).cloned());
            (h.clone(), one)
        };
        if let Some(one) = one {
            let Some(change) = one else {
                return Err(refused("no_such_change"));
            };
            let delta = match self.record_at(change.at).await? {
                Some(WorkRecord::ArchitectureChanged { delta, .. }) => delta,
                _ => return Err(refused("no_such_change")),
            };
            return Ok(json!({
                "repo": repo,
                "source": history.target.source,
                "change": change,
                "delta": delta,
            }));
        }
        let changes: Vec<_> = history
            .changes
            .iter()
            .rev()
            .filter(|c| before.is_none_or(|b| c.at < b))
            .take(limit)
            .collect();
        let more = history
            .changes
            .iter()
            .any(|c| changes.last().is_some_and(|l| c.at < l.at));
        Ok(json!({
            "repo": repo,
            "source": history.target.source,
            "digest": history.digest,
            "count": history.count,
            "changes": changes,
            "more": more,
        }))
    }

    /// Where the architecture station stands for a repo: its sweep interval,
    /// whether a person turned it off, the pass open now and the last one,
    /// and when the next sweep may open. Null when it has never run there.
    async fn architecture_station(&self, source: Option<&str>, repo: &str) -> Value {
        let core = self.0.core.lock().await;
        let state = &core.state;
        let Some(scope) = state
            .architectures
            .iter()
            .find(|s| s.target.repo == repo && source.is_none_or(|src| s.target.source == src))
        else {
            return Value::Null;
        };
        let pass = |id: &Option<kbl_core::names::ItemId>| {
            id.as_ref().and_then(|id| state.items.get(id)).map(|it| {
                json!({
                    "item": it.id,
                    "title": it.title,
                    "reason": it.architecture.as_ref().map(|n| n.reason.as_str()),
                    "closed": it.closed.is_some(),
                })
            })
        };
        json!({
            "source": scope.target.source,
            "every_days": scope.every_days(),
            "off": scope.off,
            "open": pass(&scope.open),
            "last": pass(&scope.last),
            "last_commit": scope.last_commit,
            "next_sweep_ms": scope.next_sweep_ms(),
        })
    }
}

mod drift;

#[cfg(test)]
mod tests {
    use super::{commit_ok, file_path_ok};

    // The rule is core's; these are the paths the tracker must refuse.

    #[test]
    fn only_plain_yaml_paths_and_full_commits_are_taken() {
        for ok in ["kbl.yaml", "lib/parts.yml", "a/b/c/d.yaml"] {
            assert!(file_path_ok(ok), "{ok}");
        }
        for bad in [
            "",
            "kbl.json",
            "../kbl.yaml",
            "lib/../kbl.yaml",
            "./kbl.yaml",
            "/kbl.yaml",
            "lib//kbl.yaml",
            "a/b/c/d/e.yaml",
            "lib\\kbl.yaml",
            "k bl.yaml",
        ] {
            assert!(!file_path_ok(bad), "{bad}");
        }
        assert!(commit_ok(&"a".repeat(40)));
        assert!(!commit_ok(&"A".repeat(40)));
        assert!(!commit_ok("main"));
    }
}
