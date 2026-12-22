//! Ingest's side of the tracker's REST API. Ingest never writes to Felix
//! itself: every record goes through the tracker under ingest's own token.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use kbl_core::names::{ItemId, Key};
use kbl_core::work::{Actor, WorkRecord};
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::Instrument as _;

use crate::config::Rule;
use crate::lease::Lessee;
use crate::per_source::{self, Loaded, Store, source_id};

/// An imported root, as the tracker folds it.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Root {
    pub(crate) item: ItemId,
    pub(crate) source: String,
    pub(crate) upstream_id: String,
    pub(crate) stage: String,
    pub(crate) closed: bool,
    /// Upstream sync wrote the close, not a person. Only such a root is
    /// reopened when its issue is.
    #[serde(default)]
    pub(crate) closed_by_sync: bool,
    /// The close was the merge of the item's pull request, which an open issue
    /// does not undo. `None` from a tracker that predates the field: it is not
    /// known, so ingest leaves the root closed rather than reopen a merge on
    /// every poll.
    #[serde(default)]
    pub(crate) closed_by_merge: Option<bool>,
    /// Upstream sync took it out of scope, so sync brings it back when the
    /// issue matches its rule again.
    #[serde(default)]
    pub(crate) left_scope_by_sync: bool,
    /// Who wrote the last reopen, if anyone did. An open root whose issue is
    /// closed is a person's choice only when a person reopened it.
    #[serde(default)]
    pub(crate) reopened_by: Option<Actor>,
    /// It has its triage and augment items. A root back in Triage that has
    /// them was reopened, so a person, not ingest, accepts it again.
    #[serde(default)]
    pub(crate) has_children: bool,
    /// The agent's pull request, `owner/repo#number`.
    pub(crate) pr: Option<String>,
    /// When the item was first claimed, in milliseconds since the epoch.
    #[serde(default)]
    pub(crate) claimed_at_ms: Option<u64>,
    /// What the fold holds for `pr`, which differs from what ingest last
    /// wrote when the agent changed `pr` in between.
    #[serde(default)]
    pub(crate) pr_status: Option<kbl_core::work::PrSnapshot>,
    /// The workflow runs items under this root wait on.
    #[serde(default)]
    pub(crate) waiting_runs: Vec<WaitingRun>,
    /// The release that carries it, once a `shipped` record names one.
    #[serde(default)]
    pub(crate) release: Option<String>,
    /// A link waits for its release.
    #[serde(default)]
    pub(crate) awaits_release: bool,
    /// When the tracker saw the request merge. An older tracker sends none,
    /// and a root without it is not read for deploys.
    #[serde(default)]
    pub(crate) merged_at_ms: Option<u64>,
    /// The environments the merge reached, as the log holds them.
    #[serde(default)]
    pub(crate) deploys: Vec<RootDeploy>,
    /// A later request reverted it.
    #[serde(default)]
    pub(crate) reverted: bool,
    /// The request and head a lane-based merge would merge now, and whether
    /// its start is already recorded. An older tracker sends none.
    #[serde(default)]
    pub(crate) auto_merge: Option<RootAutoMerge>,
}

/// A run an item waits on.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct WaitingRun {
    pub(crate) item: ItemId,
    pub(crate) url: String,
}

/// A root a lane-based merge would merge now (format 57).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct RootAutoMerge {
    pub(crate) pr: String,
    pub(crate) head: String,
    #[serde(default)]
    pub(crate) started: bool,
}

/// One environment a merged root's merge reached, as the log holds it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct RootDeploy {
    pub(crate) env: String,
    pub(crate) sha: String,
    /// Set once the environment went back to a commit without the merge.
    #[serde(default)]
    pub(crate) rolled_back: Option<serde_json::Value>,
}

/// A prerequisite a person accepted that has no upstream issue yet.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Prerequisite {
    pub(crate) item: ItemId,
    pub(crate) title: String,
    pub(crate) source: String,
    pub(crate) repo: String,
    /// Why the waiting item needs it, when the agent wrote it inline.
    #[serde(default)]
    pub(crate) why: Option<String>,
    /// The upstream id of a root waiting on it.
    #[serde(default)]
    pub(crate) needed_by: Option<String>,
}

/// An entry on the team's flake list: a failed check ingest re-runs once.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Flake {
    pub(crate) flake: Key,
    pub(crate) check: String,
    /// Text the check's output must contain; none matches any failure of it.
    #[serde(default)]
    pub(crate) pattern: Option<String>,
}

/// One `/v1/ingest/roots` answer: the imported roots, the prerequisites
/// with no upstream issue yet, and the flake list.
#[derive(Debug, Clone, Default)]
pub(crate) struct Listed {
    pub(crate) roots: Vec<Root>,
    pub(crate) prerequisites: Vec<Prerequisite>,
    pub(crate) flakes: Vec<Flake>,
}

/// A doc of a feature, and where ingest last read it.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct UpDoc {
    pub(crate) a: u32,
    pub(crate) kind: kbl_core::work::DocKind,
    pub(crate) repo: String,
    pub(crate) path: String,
    /// The default-branch commit of the last good read.
    #[serde(default)]
    pub(crate) read_commit: Option<String>,
    /// The commit of a failed read that no good one has followed.
    #[serde(default)]
    pub(crate) error_commit: Option<String>,
    /// The pull request the doc was last saved to, while it is not known to
    /// be merged or closed.
    #[serde(default)]
    pub(crate) pr: Option<UpDocPr>,
}

/// A saved doc's pull request and the phase the log holds for it.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct UpDocPr {
    pub(crate) url: String,
    #[serde(default)]
    pub(crate) phase: Option<kbl_core::work::PrPhase>,
}

/// An open feature as ingest needs it: where its upstream issue and spec are
/// and what ingest already read.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct UpFeature {
    pub(crate) item: ItemId,
    pub(crate) source: String,
    pub(crate) repo: String,
    #[serde(default)]
    pub(crate) upstream: Option<String>,
    #[serde(default)]
    pub(crate) spec: Option<UpSpec>,
    /// Published commits with no stored copy yet, newest first.
    #[serde(default)]
    pub(crate) unfetched: Vec<String>,
    /// The files linked to the feature, to read at the default branch.
    #[serde(default)]
    pub(crate) docs: Vec<UpDoc>,
    #[serde(default)]
    pub(crate) proposals: Vec<UpProposal>,
    /// Committed rulings whose comment on the upstream issue is still queued.
    #[serde(default)]
    pub(crate) writebacks: Vec<UpWriteBack>,
    /// Upstream comments whose `/decide` the tracker already handled.
    #[serde(default)]
    pub(crate) decided: Vec<String>,
    /// Logins that started a challenge and have not proven it, lower case.
    #[serde(default)]
    pub(crate) pending_logins: Vec<String>,
    /// Upstream account ids that map to a person on this source. A command
    /// from any other account is dropped before it is relayed.
    #[serde(default)]
    pub(crate) mapped_users: Vec<u64>,
    /// Every comment with an id at or below this reached a final outcome, so
    /// the next read starts after it.
    #[serde(default)]
    pub(crate) commands_through: Option<u64>,
    /// Per repo the feature's code is in: its code links, the call graph
    /// in force and whether the analysis the log holds is current. A
    /// tracker older than the call graph lists none.
    #[serde(default)]
    pub(crate) code: Vec<kbl_core::work_fold::CodeWork>,
}

/// What the tracker made of a call-graph file it stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GraphStored {
    pub(crate) digest: String,
    pub(crate) symbols: u64,
    pub(crate) edges: u64,
}

/// A committed ruling to tell the upstream issue about, as committed.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct UpWriteBack {
    pub(crate) ruling: u32,
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) committer: String,
    #[serde(default)]
    pub(crate) supersedes: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct UpSpec {
    pub(crate) repo: String,
    pub(crate) path: String,
}

/// A proposal made from an upstream comment.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct UpProposal {
    pub(crate) p: u32,
    pub(crate) comment: String,
    /// The artifact id of the comment body as first read.
    pub(crate) digest: String,
    pub(crate) open: bool,
    #[serde(default)]
    pub(crate) change: Option<kbl_core::work::SourceChange>,
}

/// Which open features to list: this worker's source and repos, the page
/// after `after` (wrapping to the start), at most `limit`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FeatureQuery<'a> {
    pub(crate) source: &'a str,
    pub(crate) repos: &'a [String],
    pub(crate) after: Option<&'a str>,
    pub(crate) limit: usize,
}

/// What the tracker did with a record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Appended {
    Written,
    /// The fold refused it, for this reason. `duplicate` means it was already there.
    Refused(String),
}

/// A `/decide` comment, as read. Ingest sends the comment's own facts and
/// nothing it decided: the tracker checks the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DecideRelay {
    pub(crate) feature: ItemId,
    pub(crate) comment: String,
    /// The comment author's numeric id upstream, which the mapping is matched on.
    pub(crate) user_id: u64,
    pub(crate) login: String,
    pub(crate) proposal: u32,
    pub(crate) digest: String,
    pub(crate) created_ms: u64,
    pub(crate) edited: bool,
}

/// A comment carrying a login challenge's code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProofRelay {
    pub(crate) source: String,
    pub(crate) user_id: u64,
    pub(crate) login: String,
    pub(crate) code: String,
    pub(crate) comment: String,
    pub(crate) created_ms: u64,
    pub(crate) edited: bool,
}

/// What the tracker did with a relayed comment: `committed`, `refused`,
/// `seen`, `full`, `closed` or `mapped`, and the reason for a refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Relayed {
    pub(crate) outcome: String,
    pub(crate) why: Option<String>,
}

/// Saved state and the version it was read at.
pub(crate) type Saved = (Option<Value>, Option<u64>);

pub(crate) trait Tracker: Send + Sync {
    fn roots(&self) -> impl Future<Output = Result<Listed>> + Send;

    fn append(&self, record: &WorkRecord) -> impl Future<Output = Result<Appended>> + Send;

    /// A page of the open features of this worker's source and repos, in item
    /// order, starting after `query.after` and wrapping past the last.
    fn features(
        &self,
        query: &FeatureQuery<'_>,
    ) -> impl Future<Output = Result<Vec<UpFeature>>> + Send;

    /// Stores a spec copy and returns its artifact id.
    fn put_spec(&self, text: &str) -> impl Future<Output = Result<String>> + Send;

    /// Stores a copy of a linked doc's text that a recorded read names, and
    /// returns its artifact id.
    fn put_doc(&self, text: &str) -> impl Future<Output = Result<String>> + Send;

    /// Stores the call-graph file CI wrote for `commit` of `repo`, which the
    /// tracker checks again, and returns its digest and counts.
    fn put_callgraph(
        &self,
        repo: &str,
        commit: &str,
        bytes: &[u8],
    ) -> impl Future<Output = Result<GraphStored>> + Send;

    /// Sends the architecture files read from `repo` at `commit`, each as
    /// its path under `architecture/` and its text, for the tracker to parse
    /// and keep in place of the repo's last tree. No files: the repo has none.
    fn put_architecture(
        &self,
        repo: &str,
        commit: &str,
        files: &[(String, String)],
    ) -> impl Future<Output = Result<()>> + Send;

    /// Sends the architecture files of request `pr` of `repo` at `head`,
    /// and of its merge `base` when the tracker asked for them, for the
    /// tracker to record what the request does to the structure
    /// (docs/work-tracker.md#structural-changes). A refusal comes back as its
    /// reason; `need_base` asks for the base files.
    #[allow(clippy::too_many_arguments)]
    fn put_pr_architecture(
        &self,
        repo: &str,
        pr: &str,
        head: &str,
        base: &str,
        files: &[(String, String)],
        base_files: Option<&[(String, String)]>,
    ) -> impl Future<Output = Result<Appended>> + Send;

    /// Stores the slice an analysis names and returns its digest.
    fn put_slice(&self, bytes: &[u8]) -> impl Future<Output = Result<String>> + Send;

    /// Relays a `/decide` comment.
    fn decide(&self, relay: &DecideRelay) -> impl Future<Output = Result<Relayed>> + Send;

    /// Relays a comment that carries a login challenge's code.
    fn prove_login(&self, relay: &ProofRelay) -> impl Future<Output = Result<Relayed>> + Send;

    fn load(&self, source: &str) -> impl Future<Output = Result<Saved>> + Send;

    /// Saves if the version is still `version`; returns the new one.
    fn save(
        &self,
        source: &str,
        state: &Value,
        version: Option<u64>,
    ) -> impl Future<Output = Result<u64>> + Send;

    /// Reports how the last poll went to each source's `ingest/status`.
    fn status(&self, _ok: bool) -> impl Future<Output = Result<()>> + Send {
        async { Ok(()) }
    }
}

pub(crate) struct Http {
    base: String,
    token: String,
    client: reqwest::Client,
    /// Says on the config call that this worker's file has rules, so the
    /// tracker refuses it in a team whose sources it manages.
    file_managed: bool,
    /// Set for the worker that polls, whose state is kept per source.
    keeper: Option<Keeper>,
}

/// What keeping one source's state needs.
struct Keeper {
    vendor: &'static str,
    /// Rule name to the repo it reads.
    rules: BTreeMap<String, String>,
    /// The configured repos, polled when no lease says otherwise.
    repos: Vec<String>,
    lessee: Arc<Lessee>,
    loaded: tokio::sync::Mutex<Loaded>,
}

impl Keeper {
    /// The sources this poll works on: the ones held, or every configured
    /// repo for a file-managed worker.
    fn sources(&self) -> Vec<String> {
        let mut sources: Vec<String> = if self.lessee.leased() {
            self.lessee
                .held()
                .iter()
                .filter_map(|s| s.split_once(':'))
                .map(|(_, repo)| source_id(self.vendor, repo))
                .collect()
        } else {
            self.repos
                .iter()
                .map(|r| source_id(self.vendor, r))
                .collect()
        };
        sources.sort();
        sources.dedup();
        sources
    }
}

impl Http {
    pub(crate) fn new(base: &str, token: String) -> Result<Self> {
        Ok(Self {
            base: base.trim_end_matches('/').to_owned(),
            token,
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(30))
                .build()?,
            file_managed: false,
            keeper: None,
        })
    }

    /// Keeps state per source, under the leases `lessee` holds.
    pub(crate) fn keeping(
        mut self,
        vendor: &'static str,
        rules: &[Rule],
        repos: Vec<String>,
        lessee: Arc<Lessee>,
    ) -> Self {
        self.keeper = Some(Keeper {
            vendor,
            rules: rules
                .iter()
                .map(|r| (r.name.clone(), r.repo.clone()))
                .collect(),
            repos,
            lessee,
            loaded: tokio::sync::Mutex::default(),
        });
        self
    }

    /// The URL of one source's `what` route. A source id holds `/`, so it is
    /// pushed as one segment.
    fn source_url(&self, what: &str, source: &str) -> Result<reqwest::Url> {
        let mut url = reqwest::Url::parse(&self.base).context("the tracker URL")?;
        url.path_segments_mut()
            .map_err(|()| anyhow::anyhow!("the tracker URL has no path"))?
            .pop_if_empty()
            .extend(["v1", "ingest", what, source]);
        Ok(url)
    }

    fn claim(&self) -> Option<Value> {
        self.keeper.as_ref().and_then(|k| k.lessee.claim())
    }

    /// Marks the config calls as from a worker whose file has rules.
    pub(crate) fn declaring_file_managed(mut self) -> Self {
        self.file_managed = true;
        self
    }

    /// `route` is the tracker route template, so a source name in the URL never
    /// reaches a span.
    async fn send(
        &self,
        route: &'static str,
        req: reqwest::RequestBuilder,
    ) -> Result<(u16, Value)> {
        let span = tracing::info_span!(
            "tracker.request",
            otel.kind = "client",
            http.route = route,
            http.response.status_code = tracing::field::Empty,
        );
        let res = req
            .bearer_auth(&self.token)
            .headers(span.in_scope(kbl_trace::headers))
            .send()
            .instrument(span.clone())
            .await
            .context("reach the tracker")?;
        let status = res.status().as_u16();
        span.record("http.response.status_code", status);
        let body = res.json().await.unwrap_or(Value::Null);
        Ok((status, body))
    }
}

impl Http {
    /// A relayed comment: 200 says what became of it, a 409 is a refusal with
    /// its reason, and a tracker without the route has nothing to do with it.
    async fn relay(&self, route: &'static str, body: &Value) -> Result<Relayed> {
        let (status, answer) = self
            .send(
                route,
                self.client.post(format!("{}{route}", self.base)).json(body),
            )
            .await?;
        let word = |k: &str| answer[k].as_str().map(str::to_owned);
        match status {
            200 => Ok(Relayed {
                outcome: word("outcome").unwrap_or_default(),
                why: word("why"),
            }),
            404 | 405 => Ok(Relayed {
                outcome: "unsupported".into(),
                why: None,
            }),
            409 => Ok(Relayed {
                outcome: "error".into(),
                why: word("why"),
            }),
            _ => bail!("the tracker answered {status} to a relayed comment: {answer}"),
        }
    }

    pub(crate) async fn put_json(&self, route: &'static str, body: &Value) -> Result<(u16, Value)> {
        self.send(
            route,
            self.client.put(format!("{}{route}", self.base)).json(body),
        )
        .await
    }

    /// `PUT /v1/ingest/checks/{id}`: the report of a check the tracker queued.
    pub(crate) async fn put_check(&self, id: &str, report: &Value) -> Result<(u16, Value)> {
        self.send(
            "/v1/ingest/checks/{id}",
            self.client
                .put(format!("{}/v1/ingest/checks/{id}", self.base))
                .json(&json!({ "report": report })),
        )
        .await
    }

    /// `PUT /v1/ingest/backoff/{pool}`: holds the pool off for `wait_s`.
    pub(crate) async fn pool_backoff_put(&self, pool: &str, wait_s: u64) -> Result<(u16, Value)> {
        self.send(
            "/v1/ingest/backoff/{pool}",
            self.client
                .put(format!("{}/v1/ingest/backoff/{pool}", self.base))
                .json(&json!({ "wait_s": wait_s })),
        )
        .await
    }

    /// `GET /v1/ingest/secrets/{connection}`: the sealed secret at `version`.
    pub(crate) async fn get_sealed_secret(
        &self,
        connection: &str,
        version: u64,
    ) -> Result<(u16, Value)> {
        self.send(
            "/v1/ingest/secrets/{connection}",
            self.client
                .get(format!("{}/v1/ingest/secrets/{connection}", self.base))
                .query(&[("version", version)]),
        )
        .await
    }

    /// `PUT /v1/ingest/secrets/{connection}`: a re-seal of its secret.
    pub(crate) async fn put_sealed_secret(
        &self,
        connection: &str,
        body: &Value,
    ) -> Result<(u16, Value)> {
        self.send(
            "/v1/ingest/secrets/{connection}",
            self.client
                .put(format!("{}/v1/ingest/secrets/{connection}", self.base))
                .json(body),
        )
        .await
    }

    /// `GET /v1/ingest/backoff/{pool}`: what is left of the pool's backoff.
    pub(crate) async fn pool_backoff_get(&self, pool: &str) -> Result<(u16, Value)> {
        self.send(
            "/v1/ingest/backoff/{pool}",
            self.client
                .get(format!("{}/v1/ingest/backoff/{pool}", self.base)),
        )
        .await
    }

    /// A config poll: status, body and `ETag`. The client's own timeout is
    /// lifted past the hold.
    pub(crate) async fn get_config(
        &self,
        group: &str,
        instance: &str,
        etag: Option<&str>,
        wait_s: u64,
    ) -> Result<(u16, Value, Option<String>)> {
        let mut req = self
            .client
            .get(format!("{}/v1/ingest/config", self.base))
            .query(&[("group", group), ("instance", instance)])
            .query(&[("wait", wait_s)])
            .query(&[(
                "managed",
                if self.file_managed { "file" } else { "tracker" },
            )])
            .timeout(std::time::Duration::from_secs(wait_s + 30))
            .bearer_auth(&self.token);
        if let Some(e) = etag {
            req = req.header(reqwest::header::IF_NONE_MATCH, e);
        }
        let res = req.send().await.context("reach the tracker")?;
        let status = res.status().as_u16();
        let tag = res
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let body = res.json().await.unwrap_or(Value::Null);
        Ok((status, body, tag))
    }
}

impl Tracker for Http {
    async fn roots(&self) -> Result<Listed> {
        let (status, body) = self
            .send(
                "/v1/ingest/roots",
                self.client.get(format!("{}/v1/ingest/roots", self.base)),
            )
            .await?;
        if status != 200 {
            bail!("the tracker answered {status} to the roots call: {body}");
        }
        let roots = serde_json::from_value(body["roots"].clone())?;
        // A tracker older than format 6 lists none.
        let prerequisites = if body["prerequisites"].is_null() {
            Vec::new()
        } else {
            serde_json::from_value(body["prerequisites"].clone())?
        };
        // A tracker older than format 22 has no flake list.
        let flakes = if body["flakes"].is_null() {
            Vec::new()
        } else {
            serde_json::from_value(body["flakes"].clone())?
        };
        Ok(Listed {
            roots,
            prerequisites,
            flakes,
        })
    }

    async fn features(&self, query: &FeatureQuery<'_>) -> Result<Vec<UpFeature>> {
        let mut params = vec![
            ("source", query.source.to_owned()),
            ("repos", query.repos.join(",")),
            ("limit", query.limit.to_string()),
        ];
        if let Some(after) = query.after {
            params.push(("after", after.to_owned()));
        }
        let (status, body) = self
            .send(
                "/v1/ingest/features",
                self.client
                    .get(format!("{}/v1/ingest/features", self.base))
                    .query(&params),
            )
            .await?;
        match status {
            200 => Ok(serde_json::from_value(body["features"].clone())?),
            // A tracker older than feature spaces has no such route.
            404 | 405 => Ok(Vec::new()),
            _ => bail!("the tracker answered {status} to the features call: {body}"),
        }
    }

    async fn put_spec(&self, text: &str) -> Result<String> {
        let (status, body) = self
            .send(
                "/v1/ingest/specs",
                self.client
                    .post(format!("{}/v1/ingest/specs", self.base))
                    .json(&json!({ "text": text })),
            )
            .await?;
        match (status, body["digest"].as_str()) {
            (200, Some(d)) => Ok(d.to_owned()),
            _ => bail!("could not store a spec copy: {status}: {body}"),
        }
    }

    async fn put_doc(&self, text: &str) -> Result<String> {
        let (status, body) = self
            .send(
                "/v1/ingest/docs",
                self.client
                    .post(format!("{}/v1/ingest/docs", self.base))
                    .json(&json!({ "text": text })),
            )
            .await?;
        match (status, body["digest"].as_str()) {
            (200, Some(d)) => Ok(d.to_owned()),
            _ => bail!("could not store a doc copy: {status}: {body}"),
        }
    }

    async fn put_architecture(
        &self,
        repo: &str,
        commit: &str,
        files: &[(String, String)],
    ) -> Result<()> {
        let files: Vec<Value> = files
            .iter()
            .map(|(path, text)| json!({ "path": path, "text": text }))
            .collect();
        let (status, body) = self
            .send(
                "/v1/ingest/architecture",
                self.client
                    .post(format!("{}/v1/ingest/architecture", self.base))
                    .json(&json!({ "repo": repo, "commit": commit, "files": files })),
            )
            .await?;
        match status {
            200 => Ok(()),
            _ => bail!("could not store the architecture of {repo}: {status}: {body}"),
        }
    }

    async fn put_pr_architecture(
        &self,
        repo: &str,
        pr: &str,
        head: &str,
        base: &str,
        files: &[(String, String)],
        base_files: Option<&[(String, String)]>,
    ) -> Result<Appended> {
        let list = |f: &[(String, String)]| -> Vec<Value> {
            f.iter()
                .map(|(path, text)| json!({ "path": path, "text": text }))
                .collect()
        };
        let mut body = json!({
            "repo": repo,
            "pr": pr,
            "head": head,
            "base": base,
            "files": list(files),
        });
        if let Some(b) = base_files {
            body["base_files"] = Value::Array(list(b));
        }
        let (status, body) = self
            .send(
                "/v1/ingest/architecture/request",
                self.client
                    .post(format!("{}/v1/ingest/architecture/request", self.base))
                    .json(&body),
            )
            .await?;
        match status {
            200 => Ok(Appended::Written),
            409 => Ok(Appended::Refused(
                body["why"].as_str().unwrap_or("invalid").to_owned(),
            )),
            _ => bail!("could not send the architecture of {pr}: {status}: {body}"),
        }
    }

    async fn put_callgraph(&self, repo: &str, commit: &str, bytes: &[u8]) -> Result<GraphStored> {
        let (status, body) = self
            .send(
                "/v1/ingest/callgraphs",
                self.client
                    .post(format!("{}/v1/ingest/callgraphs", self.base))
                    .query(&[("repo", repo), ("commit", commit)])
                    .header("content-type", "application/octet-stream")
                    .body(bytes.to_vec()),
            )
            .await?;
        let count = |k: &str| body[k].as_u64();
        match (
            status,
            body["digest"].as_str(),
            count("symbols"),
            count("edges"),
        ) {
            (200, Some(d), Some(symbols), Some(edges)) => Ok(GraphStored {
                digest: d.to_owned(),
                symbols,
                edges,
            }),
            _ => bail!("could not store a call graph: {status}: {body}"),
        }
    }

    async fn put_slice(&self, bytes: &[u8]) -> Result<String> {
        let (status, body) = self
            .send(
                "/v1/ingest/slices",
                self.client
                    .post(format!("{}/v1/ingest/slices", self.base))
                    .header("content-type", "application/json")
                    .body(bytes.to_vec()),
            )
            .await?;
        match (status, body["digest"].as_str()) {
            (200, Some(d)) => Ok(d.to_owned()),
            _ => bail!("could not store a slice: {status}: {body}"),
        }
    }

    async fn decide(&self, r: &DecideRelay) -> Result<Relayed> {
        let body = json!({
            "feature": r.feature, "comment": r.comment,
            "user_id": r.user_id, "login": r.login,
            "proposal": r.proposal, "digest": r.digest,
            "created_ms": r.created_ms, "edited": r.edited,
        });
        self.relay("/v1/ingest/decide", &body).await
    }

    async fn prove_login(&self, r: &ProofRelay) -> Result<Relayed> {
        let body = json!({
            "source": r.source, "user_id": r.user_id, "login": r.login, "code": r.code,
            "comment": r.comment, "created_ms": r.created_ms, "edited": r.edited,
        });
        self.relay("/v1/ingest/logins/prove", &body).await
    }

    async fn append(&self, record: &WorkRecord) -> Result<Appended> {
        let mut sent = json!({ "record": record });
        if let Some(claim) = self.claim() {
            sent["lease"] = claim;
        }
        let (status, body) = self
            .send(
                "/v1/ingest/records",
                self.client
                    .post(format!("{}/v1/ingest/records", self.base))
                    .json(&sent),
            )
            .await?;
        match status {
            200 => Ok(Appended::Written),
            409 => Ok(Appended::Refused(
                body["why"].as_str().unwrap_or("invalid").to_owned(),
            )),
            _ => bail!(
                "the tracker answered {status} to a {} record: {body}",
                record.kind()
            ),
        }
    }

    async fn load(&self, source: &str) -> Result<Saved> {
        let Some(k) = &self.keeper else {
            return self.get(source).await;
        };
        let mut loaded = k.loaded.lock().await;
        per_source::load(self, k.vendor, &k.sources(), &k.rules, &mut loaded).await
    }

    async fn save(&self, source: &str, state: &Value, version: Option<u64>) -> Result<u64> {
        let Some(k) = &self.keeper else {
            return self.put(source, state, version).await;
        };
        let mut loaded = k.loaded.lock().await;
        per_source::save(self, k.vendor, &k.rules, state, version, &mut loaded).await
    }

    async fn status(&self, ok: bool) -> Result<()> {
        let Some(k) = &self.keeper else {
            return Ok(());
        };
        let sizes = k.loaded.lock().await.sizes();
        for (source, bytes, items) in sizes {
            if bytes >= per_source::MAX_ENTRY_BYTES / 4 * 3 {
                eprintln!(
                    "kbl-ingest: warning: the state of {source} is {bytes} bytes of the {} it may take",
                    per_source::MAX_ENTRY_BYTES
                );
            }
            let mut sent = json!({ "ok": ok, "items": items });
            if let Some(claim) = self.claim() {
                sent["lease"] = claim;
            }
            let (status, body) = self
                .send(
                    "/v1/ingest/status/{source}",
                    self.client
                        .put(self.source_url("status", &source)?)
                        .json(&sent),
                )
                .await?;
            // A tracker older than per-source status has no such route.
            if !matches!(status, 200 | 404 | 405) {
                bail!("could not report the status of {source}: {status}: {body}");
            }
        }
        Ok(())
    }
}

impl Store for Http {
    async fn get(&self, name: &str) -> Result<Saved> {
        let (status, body) = self
            .send(
                "/v1/ingest/state/{source}",
                self.client.get(self.source_url("state", name)?),
            )
            .await?;
        if status != 200 {
            bail!("the tracker answered {status} to the state call: {body}");
        }
        let state = (!body["state"].is_null()).then(|| body["state"].clone());
        Ok((state, body["version"].as_u64()))
    }

    async fn put(&self, name: &str, state: &Value, version: Option<u64>) -> Result<u64> {
        let mut sent = json!({ "state": state, "version": version });
        if let Some(claim) = self.claim() {
            sent["lease"] = claim;
        }
        let (status, body) = self
            .send(
                "/v1/ingest/state/{source}",
                self.client.put(self.source_url("state", name)?).json(&sent),
            )
            .await?;
        match (status, body["version"].as_u64()) {
            (200, Some(v)) => Ok(v),
            _ => bail!("could not save the state: {status}: {body}"),
        }
    }

    async fn delete(&self, name: &str, version: u64) -> Result<()> {
        let (status, body) = self
            .send(
                "/v1/ingest/state/{source}",
                self.client
                    .delete(self.source_url("state", name)?)
                    .query(&[("version", version)]),
            )
            .await?;
        match status {
            200 => Ok(()),
            _ => bail!("could not delete the old state: {status}: {body}"),
        }
    }
}

#[cfg(test)]
mod tests;
