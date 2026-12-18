//! Each repo's architecture files as ingest last read them, and what a person
//! reads of them (docs/architecture.md#where-the-map-reads-them).
//!
//! Ingest reads the `.yaml` files under a repo's `architecture/` at the
//! default branch's head and sends their text here. The tracker parses them
//! with the same [`architecture::parse`] `kbl-tool arch` uses, stores the tree
//! in the team cache under its digest, and keeps one small list naming, per
//! repo, the commit read, the tree's digest and the problems the parse found.
//! Nothing here goes on `work.events`: the files are the record, and a newer
//! read replaces an older one.

use kbl_core::architecture::{self, Architecture, file_path_ok};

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
/// The cache name of a stored tree, or of a part of one.
fn tree_name(id: &str) -> String {
    format!("architecture:{id}")
}

fn refused(why: &str) -> Error {
    Error::Refused { why: why.into() }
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
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct List {
    repos: Vec<RepoTree>,
}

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
        closed: Option<&BTreeSet<String>>,
    ) -> Option<String> {
        state.items.values().find_map(|i| {
            let t = i.target.as_ref()?;
            (t.repo == repo
                && source.is_none_or(|s| s == t.source)
                && !closed.is_some_and(|c| {
                    c.contains(&format!("{}:{repo}", t.source).to_ascii_lowercase())
                }))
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
        closed: Option<&BTreeSet<String>>,
        repo: &str,
        commit: &str,
        files: Vec<(String, String)>,
    ) -> Result<Value, Error> {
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
        drop(tree);
        let entry = RepoTree {
            source: found_source,
            repo: repo.to_owned(),
            commit: commit.to_owned(),
            digest: digest.clone(),
            problem_count: problems.len(),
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
        Ok(json!({
            "repo": repo,
            "commit": commit,
            "digest": digest,
            "elements": elements,
            "problems": kept,
        }))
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
            "station": station,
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
