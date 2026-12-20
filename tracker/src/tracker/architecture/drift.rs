//! Architecture drift (docs/architecture.md#drift): when the tracker holds a
//! repo's architecture tree and its call graph for the same commit, it runs
//! the count `arch calls` makes and writes `architecture_drift` if a count
//! changed. Either may arrive first, so both puts call [`Tracker::drift_write`].

use kbl_core::architecture::Architecture;
use kbl_core::artifact::ArtifactId;
use kbl_core::callgraph;

use super::super::code::index_name;
use super::*;

/// The newest call graph the tracker stored for a repo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::tracker) struct LatestIndex {
    repo: String,
    commit: String,
    digest: String,
}

/// The cache name of a repo's newest call graph.
fn latest_index_name(repo: &str) -> String {
    format!(
        "architecture-drift-index:{}",
        ArtifactId::of(repo.as_bytes()).as_str()
    )
}

impl<B: Broker> Tracker<B> {
    /// Whether the tracker counts drift for `repo`: from format 62, when its
    /// architecture history holds files, for a source the worker may serve
    /// and that is not closed to this team. Ingest then sends the repo's
    /// call graph whether or not a feature reads code in it.
    pub(in crate::tracker) fn drift_repo_wanted(
        state: &State,
        repo: &str,
        source: Option<&str>,
        closed: Option<&BTreeSet<String>>,
    ) -> bool {
        state.format() >= kbl_core::work::FORMAT_V62
            && state.architecture_histories.iter().any(|h| {
                let t = &h.target;
                t.repo == repo
                    && h.digest.is_some()
                    && source.is_none_or(|s| s == t.source)
                    && !closed.is_some_and(|c| {
                        c.contains(&format!("{}:{repo}", t.source).to_ascii_lowercase())
                    })
            })
    }

    /// Notes `digest` as `repo`'s newest call graph, at `commit`, so a tree
    /// read later can find it.
    pub(in crate::tracker) async fn drift_index_put(
        &self,
        repo: &str,
        commit: &str,
        digest: &str,
    ) -> Result<(), Error> {
        let name = latest_index_name(repo);
        let latest = LatestIndex {
            repo: repo.to_owned(),
            commit: commit.to_owned(),
            digest: digest.to_owned(),
        };
        let bytes = serde_json::to_vec(&latest).expect("plain data serializes");
        for _ in 0..3 {
            let version = self
                .io(None, self.0.broker.cursor_get(&name))
                .await
                .map_err(Error::Felix)?
                .map(|(_, v)| v);
            let put = self
                .io(
                    None,
                    self.0.broker.cursor_put(&name, bytes.clone(), version),
                )
                .await
                .map_err(Error::Felix)?;
            if put.is_some() {
                return Ok(());
            }
        }
        Err(Error::Unavailable(
            "the newest call graph of the repo kept changing".into(),
        ))
    }

    async fn drift_index_get(&self, repo: &str) -> Result<Option<LatestIndex>, Error> {
        let got = self
            .io(None, self.0.broker.cursor_get(&latest_index_name(repo)))
            .await
            .map_err(Error::Felix)?;
        Ok(got
            .and_then(|(b, _)| serde_json::from_slice::<LatestIndex>(&b).ok())
            .filter(|l| l.repo == repo))
    }

    /// Writes `repo`'s drift at `commit` if the tracker holds both its tree
    /// and its call graph there. Says what happened; a failure is logged
    /// and never fails the put that called it.
    pub(in crate::tracker) async fn drift_write(&self, repo: &str, commit: &str) -> &'static str {
        {
            let core = self.0.core.lock().await;
            if core.state.format() < kbl_core::work::FORMAT_V62 {
                return "off";
            }
        }
        let tree = match self.architecture_list().await {
            Ok((list, _)) => list.repos.into_iter().find(|r| r.repo == repo),
            Err(e) => {
                tracing::warn!(repo, error = %e, "reading the architecture list for drift failed");
                return "unavailable";
            }
        };
        let Some(RepoTree {
            source,
            commit: tree_commit,
            digest: Some(tree_digest),
            ..
        }) = tree
        else {
            return "no_tree";
        };
        if tree_commit != commit {
            return "no_tree";
        }
        let index = match self.drift_index_get(repo).await {
            Ok(Some(i)) if i.commit == commit => i,
            Ok(_) => return "no_index",
            Err(e) => {
                tracing::warn!(repo, error = %e, "reading the newest call graph for drift failed");
                return "unavailable";
            }
        };
        let target = Target {
            source,
            repo: repo.to_owned(),
        };
        if self.drift_recorded(&target, commit).await {
            return "unchanged";
        }
        let arch = match self.get_blob(tree_name, &tree_digest, MAX_TREE_BYTES).await {
            Ok(Some(b)) => serde_json::from_slice::<Architecture>(&b).ok(),
            Ok(None) => None,
            Err(e) => {
                tracing::warn!(repo, error = %e, "reading the architecture tree for drift failed");
                return "unavailable";
            }
        };
        let graph = match self
            .get_blob(index_name, &index.digest, callgraph::MAX_INDEX_BYTES)
            .await
        {
            Ok(Some(b)) => callgraph::parse(&b, Some(commit)).ok(),
            Ok(None) => None,
            Err(e) => {
                tracing::warn!(repo, error = %e, "reading the call graph for drift failed");
                return "unavailable";
            }
        };
        let (Some(arch), Some(graph)) = (arch, graph) else {
            return "missing";
        };
        let drift = arch.calls(&graph).drift();
        drop((arch, graph));
        let record = WorkRecord::ArchitectureDrift {
            target: target.clone(),
            commit: commit.to_owned(),
            tree: tree_digest,
            index: index.digest,
            calls: drift.calls,
            between: drift.between,
            parts: drift.parts.clone(),
            other: drift.other,
        };
        let mut core = self.0.core.lock().await;
        // Checked again under the lock the write takes.
        if let Some(last) = core.state.architecture_drift_of(&target)
            && (last.commit == commit
                || (last.calls, last.between, last.totals)
                    == (drift.calls, drift.between, drift.totals()))
        {
            return "unchanged";
        }
        match self
            .append(&mut core, Actor::Tracker, self.0.me.clone(), record)
            .await
        {
            Ok(_) => "recorded",
            Err(e) => {
                tracing::warn!(repo, error = %e, "recording architecture drift failed");
                "refused"
            }
        }
    }

    /// A repo's drift for the architecture read: the last count, its parts,
    /// the recent totals and the count when the station's last pass closed.
    /// Null before the tracker has counted it.
    pub(in crate::tracker) fn drift_view(state: &State, target: &Target) -> Value {
        let Some(d) = state.architecture_drift_of(target) else {
            return Value::Null;
        };
        let swept = state
            .architecture_scope(target)
            .and_then(|s| s.swept.as_ref())
            .map(|s| s.gate);
        json!({
            "commit": d.commit,
            "calls": d.calls,
            "between": d.between,
            "totals": d.totals,
            "parts": d.parts,
            "other": d.other,
            "points": d.points,
            "swept": swept,
        })
    }

    /// Whether the repo's last drift is already at `commit`.
    async fn drift_recorded(&self, target: &Target, commit: &str) -> bool {
        let core = self.0.core.lock().await;
        core.state
            .architecture_drift_of(target)
            .is_some_and(|d| d.commit == commit)
    }
}
