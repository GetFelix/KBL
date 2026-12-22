//! The adapter interface. The tracker, the tools and the dashboard never see
//! which system an item came from: an adapter lists what changed since a
//! cursor, fetches one issue, maps its links, and writes back.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::future::Future;
use std::time::Duration;

use kbl_core::work::{
    CheckRun, FailedCheck, MAX_CHANGED_PATH, MAX_LABEL_LEN, MAX_LABELS, PrChecks, PrPhase,
    PrSnapshot,
};
use serde::{Deserialize, Serialize};

/// What the forge said to a merge of a pull request at a head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MergeAnswer {
    Merged,
    /// The request's head is no longer the one asked for.
    HeadMoved,
    /// Branch protection, a conflict or a closed request stops the merge.
    NotMergeable,
    /// The credential may not merge here.
    NotAllowed,
    /// This source does not merge.
    Unsupported,
}

/// An issue in an upstream tracker: `GetFelix/felix#812` on GitHub.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub(crate) struct IssueRef {
    pub(crate) repo: String,
    pub(crate) number: u64,
}

impl IssueRef {
    pub(crate) fn new(repo: &str, number: u64) -> Self {
        Self {
            repo: repo.to_owned(),
            number,
        }
    }

    /// `owner/repo#number`, exactly: one slash, names of letters, digits,
    /// `.`, `_` and `-`, and a number without sign or leading zero.
    pub(crate) fn parse(s: &str) -> Option<Self> {
        let (repo, number) = s.split_once('#')?;
        let (owner, name) = repo.split_once('/')?;
        let part = |p: &str| {
            !p.is_empty()
                && p != "."
                && p != ".."
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        };
        let plain = !number.starts_with('0') && number.bytes().all(|b| b.is_ascii_digit());
        (part(owner) && part(name) && plain).then_some(())?;
        Some(Self::new(repo, number.parse().ok()?))
    }
}

impl fmt::Display for IssueRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.repo, self.number)
    }
}

/// How an issue was closed upstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Closed {
    /// Closed as completed or fixed: the work is done.
    Completed,
    /// Closed as not planned, a duplicate, won't fix, or for a reason this
    /// version does not know: the work is dropped.
    Dropped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Issue {
    pub(crate) id: IssueRef,
    pub(crate) title: String,
    pub(crate) body: String,
    /// None while open.
    pub(crate) closed: Option<Closed>,
    pub(crate) labels: Vec<String>,
    pub(crate) milestone: Option<String>,
    pub(crate) assignees: Vec<String>,
    /// The issue type (Bug, Feature), where the system has one.
    pub(crate) kind: Option<String>,
    pub(crate) author: String,
    pub(crate) url: String,
    pub(crate) updated_at: String,
    /// The upstream priority name, where the system has one (Jira).
    pub(crate) priority: Option<String>,
    /// Jira components; empty elsewhere.
    pub(crate) components: Vec<String>,
    /// Names of the rules whose upstream query (a JQL filter) selects this
    /// issue. Empty for sources that filter locally.
    pub(crate) scopes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Comment {
    pub(crate) id: u64,
    pub(crate) issue: IssueRef,
    pub(crate) author: String,
    pub(crate) body: String,
    pub(crate) updated_at: String,
}

/// A comment someone with write access marked as a proposal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Marked {
    /// The account that added the marker.
    pub(crate) by: String,
    /// The comment's link, to show next to the proposal.
    pub(crate) url: String,
}

/// The comments on a feature's upstream issue, and which of them someone with
/// write access marked as a proposal for a ruling.
#[derive(Debug, Default)]
pub(crate) struct Thread {
    /// The comments read, oldest first.
    pub(crate) comments: Vec<Comment>,
    /// Marked comments by id.
    pub(crate) marked: BTreeMap<u64, Marked>,
    /// When each comment was first written, as the source spells it. Empty
    /// where the source does not say, so such a source relays no command.
    pub(crate) created: BTreeMap<u64, String>,
    /// The numeric id of each comment's author. A login can be renamed and
    /// taken by someone else; the id is the account.
    pub(crate) authors: BTreeMap<u64, u64>,
    /// The listing stopped short of the issue's last comment, so one missing
    /// from it may still be there.
    pub(crate) cut: bool,
    /// The watermark may pass no comment above this id: the read could not
    /// show that no earlier comment was deleted while its pages were fetched
    /// (a deletion shifts a comment from one page into a page already read).
    /// None where the source lists by a stable position.
    pub(crate) through_cap: Option<u64>,
    /// Requests the read made, for the poll's budget.
    pub(crate) requests: usize,
}

/// Where polling resumes. Opaque to the engine except that it is saved with
/// the rest of ingest's state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Cursor {
    /// Issues updated at or after this are listed again. Re-listing is safe:
    /// every step the engine takes from a listing is idempotent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) issues_since: Option<String>,
    /// Set when a listing hit its cap inside one instant: resume after this
    /// id within `issues_since`, so a tie wider than the cap still advances.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) issues_after_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) comments_since: Option<String>,
    /// Validators of the last answer per request, so an unchanged listing
    /// costs no rate limit.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) etags: BTreeMap<String, String>,
}

/// What changed since the cursors, and the cursor each repo resumes from.
#[derive(Debug, Default)]
pub(crate) struct Changes {
    /// Oldest change first.
    pub(crate) issues: Vec<Issue>,
    pub(crate) comments: Vec<Comment>,
    /// A cursor per repo read this poll. A repo that was not read keeps the
    /// one it had, so it is absent here.
    pub(crate) cursors: BTreeMap<String, Cursor>,
    /// Repos that answered 403 or 404, with the status. Their cursors did not move.
    pub(crate) denied: BTreeMap<String, u16>,
}

/// A pull request as upstream describes it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PullRequest {
    pub(crate) author: String,
    /// The head branch and the description, which tie it to an issue.
    pub(crate) head_ref: String,
    pub(crate) body: String,
    /// When it was created, in milliseconds since the epoch.
    pub(crate) created_ms: Option<u64>,
    /// None when the author is not one of ours: nothing more is read.
    pub(crate) status: Option<PrSnapshot>,
    /// The commit a counted merge made, and when, in milliseconds since the epoch.
    pub(crate) merge: Option<(String, u64)>,
    /// More about the checks than the status record keeps: the failing
    /// check's output, empty unless `status` is red, and each check's result
    /// once all have one.
    pub(crate) failure: Failure,
}

/// What a flake entry is matched against. It stays in ingest: the record
/// keeps only the check's name and link.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Failure {
    /// The failed check's output: its title, summary and text.
    pub(crate) output: String,
    /// Every job behind the failure, the failing check among them, sorted:
    /// empty when the source cannot tell.
    pub(crate) jobs: Vec<String>,
    /// Every counted check has a result, so `jobs` is the whole list.
    pub(crate) settled: bool,
    /// The head commit the checks ran on.
    pub(crate) head: String,
    /// The commit upstream made to test the head merged into its base branch,
    /// recomputed when the base moves; empty when upstream does not say.
    pub(crate) merge: String,
    /// The head commit and each counted check's result on it, once every
    /// one has one: the evidence the tracker keeps. None while any is pending.
    /// Its own head, since a source may report it without the rest.
    pub(crate) evidence: Option<(String, Vec<CheckRun>)>,
    /// The head commit of an open request of ours and its labels, read with
    /// it, for its risk lane; the paths it changes are read apart, once per
    /// head. None when the request is not open or names no head.
    pub(crate) changes: Option<HeadLabels>,
    /// What people with write access said on an open request of ours, as far
    /// as the read of it shows: its author, when it last changed, and the
    /// bodies of the reviews that asked for changes or commented. Its inline
    /// comments are read apart, once each time the request changes
    /// (docs/work-tracker.md#retro).
    pub(crate) said: Option<ReviewRead>,
}

/// An open request's review bodies and the stamp that says when to read its
/// comments again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ReviewRead {
    pub(crate) author: String,
    /// Upstream's own time of its last change, as it gave it.
    pub(crate) updated: String,
    pub(crate) bodies: Vec<kbl_core::work::ReviewComment>,
}

/// An open request's head and labels as one read of it showed them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HeadLabels {
    pub(crate) head: String,
    /// At most [`kbl_core::work::MAX_LABELS`], each within
    /// [`kbl_core::work::MAX_LABEL_LEN`]; `cut` says upstream had more or
    /// longer ones, so the lane cannot be read from them.
    pub(crate) labels: Vec<String>,
    pub(crate) cut: bool,
    /// How many files upstream says the request changes, when it says, so a
    /// request past the record's bound is not listed at all.
    pub(crate) files: Option<u64>,
}

/// The paths a request's head changes, a renamed file's old path too, and
/// whether upstream listed more than were read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ChangedPaths {
    pub(crate) paths: Vec<String>,
    pub(crate) truncated: bool,
}

impl HeadLabels {
    /// The head and labels as a read showed them, within the record's
    /// bounds: a label past them is dropped and the list marked `cut`, since
    /// a label left out could be the one that raises the lane.
    pub(crate) fn of<'a>(
        head: &str,
        names: impl IntoIterator<Item = &'a str>,
        files: Option<u64>,
    ) -> Self {
        let mut out = HeadLabels {
            head: head.to_owned(),
            files,
            ..HeadLabels::default()
        };
        for n in names.into_iter().filter(|n| !n.is_empty()) {
            if n.len() > MAX_LABEL_LEN || out.labels.len() >= MAX_LABELS {
                out.cut = true;
            } else {
                out.labels.push(n.to_owned());
            }
        }
        out.labels.sort();
        out.labels.dedup();
        out
    }
}

impl ChangedPaths {
    /// Adds the paths of one listing page; a path past the record's bound
    /// or past `max` makes the list `truncated`, never a cut path.
    pub(crate) fn add<'a>(&mut self, paths: impl IntoIterator<Item = &'a str>, max: usize) {
        for p in paths.into_iter().filter(|p| !p.is_empty()) {
            if self.paths.iter().any(|x| x == p) {
                continue;
            }
            if p.len() > MAX_CHANGED_PATH || self.paths.len() >= max {
                self.truncated = true;
            } else {
                self.paths.push(p.to_owned());
            }
        }
    }
}

/// The checks on a repo's default branch head, as upstream reports them now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MainRun {
    /// The head commit the checks ran on.
    pub(crate) head: String,
    pub(crate) checks: PrChecks,
    /// The first failing check by name, when `checks` is red.
    pub(crate) failing: Option<FailedCheck>,
    /// The failing check's own output, read when its job log cannot be.
    pub(crate) output: String,
    /// Every job behind the red, as on [`Failure`].
    pub(crate) jobs: Vec<String>,
    /// Every counted check has a result.
    pub(crate) settled: bool,
}

/// A published release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Release {
    pub(crate) tag: String,
    pub(crate) published_ms: u64,
}

/// What an environment runs now: its newest deployment whose latest status
/// is success.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LiveDeploy {
    pub(crate) env: String,
    /// The deployed commit, 40 lowercase hex digits.
    pub(crate) sha: String,
    /// The id of the environment's newest deployment when this was read.
    pub(crate) newest: u64,
    /// The newest deployment had reached a final status, so `sha` stays the
    /// answer for as long as `newest` is the newest. A deployment that is
    /// still pending may yet go live, so it is read again.
    pub(crate) settled: bool,
}

/// What a deploy read starts from.
#[derive(Debug, Default)]
pub(crate) struct DeployQuery {
    /// The environments to watch. Empty: every one that is not transient,
    /// production first.
    pub(crate) only: Vec<String>,
    /// Each environment's newest deployment id and the commit it resolved
    /// to when it was settled. An environment whose newest deployment is
    /// still that one costs no status reads.
    pub(crate) known: BTreeMap<String, (u64, String)>,
}

/// What one deploy read found, and what it spent.
#[derive(Debug, Default)]
pub(crate) struct LiveRead {
    pub(crate) live: Vec<LiveDeploy>,
    /// The requests made, even when the read then failed.
    pub(crate) used: u32,
    /// A failure that is not a rate limit; `live` is then incomplete.
    pub(crate) failed: Option<String>,
}

/// How a commit and a tag compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Compared {
    /// The tag has the commit.
    Contains,
    /// The tag is without the commit.
    Without,
    /// The vendor could not say, for example a 404 for a commit it does not
    /// have. Nothing may be concluded.
    Unknown,
}

/// A merged request that says it reverts another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RevertPr {
    /// The reverting request, `owner/repo#number`.
    pub(crate) pr: String,
    /// The request it reverts.
    pub(crate) reverts: IssueRef,
}

/// One listing of a repo's releases.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Releases {
    /// Stable releases published at or after the time asked for, oldest first.
    pub(crate) list: Vec<Release>,
    /// The listing ran out before the page cap.
    pub(crate) whole: bool,
    /// The earliest publish time on any page read, drafts and prereleases included.
    pub(crate) oldest_ms: Option<u64>,
}

impl Releases {
    /// Whether every release after a merge at `merged_ms` is in `list`: the
    /// listing ran out, or it reached a release published before the merge.
    pub(crate) fn covers(&self, merged_ms: u64) -> bool {
        self.whole || self.oldest_ms.is_some_and(|at| at < merged_ms)
    }
}

/// What a fetch of one issue found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Fetched {
    Issue(Box<Issue>),
    /// Transferred: the same issue under a new id.
    Moved(IssueRef),
    /// Deleted, or no longer visible to the credential.
    Gone,
}

/// The issues an issue is linked to.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Links {
    /// The issue waits on these.
    pub(crate) blocked_by: Vec<IssueRef>,
    /// The issue waits on its sub-issues.
    pub(crate) sub_issues: Vec<IssueRef>,
    /// Both lists were read in full. Only then may a link missing from them
    /// be removed: a failed, cut short or redirected read says nothing.
    pub(crate) complete: bool,
}

/// A change to make upstream. Always through the ingest worker, which holds the
/// credentials; agents never do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WriteBack {
    /// The issue was dropped upstream while an agent's pull request is open:
    /// make the pull request a draft and say why on it.
    DraftPullRequest {
        pr: IssueRef,
        note: String,
        /// See [`mark`].
        mark: String,
    },
    /// Say something on the upstream issue itself (Jira).
    Comment {
        issue: IssueRef,
        body: String,
        /// See [`mark`].
        mark: String,
    },
    /// Link the agent's pull request (`owner/repo#n`) from the issue.
    LinkPullRequest { issue: IssueRef, pr: IssueRef },
    /// Move the issue through the workflow transition of this name, if the
    /// workflow offers it now.
    Transition { issue: IssueRef, name: String },
}

/// The hidden tag on a comment KBL writes about `item`. A post cut short has
/// an unknown outcome, so the retry looks for this before posting again.
pub(crate) fn mark(item: &str, kind: &str, key: &str) -> String {
    format!("<!-- kbl:{item}:{kind}:{key} -->")
}

/// What became of the comment that tells a feature's issue about a ruling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Decided {
    /// Posted now, at this link.
    Posted(String),
    /// Our own comment with the mark was already there, at this link: an
    /// earlier post landed and its answer was lost.
    Found(String),
    /// The source will never take it: the issue is gone or locked, the
    /// credential may not comment, or the source cannot comment at all.
    Refused(String),
}

#[derive(Debug)]
pub(crate) enum SourceError {
    /// The system asked us to wait.
    RateLimited {
        wait: Duration,
    },
    Failed(anyhow::Error),
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SourceError::RateLimited { wait } => {
                write!(f, "rate limited; retry in {}s", wait.as_secs())
            }
            SourceError::Failed(e) => write!(f, "{e:#}"),
        }
    }
}

impl std::error::Error for SourceError {}

impl From<anyhow::Error> for SourceError {
    fn from(e: anyhow::Error) -> Self {
        match e.downcast::<crate::budget::Limited>() {
            Ok(limited) => SourceError::RateLimited { wait: limited.wait },
            Err(e) => SourceError::Failed(e),
        }
    }
}

/// A workflow run that ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunResult {
    /// GitHub's conclusion, or `not_found`.
    pub(crate) conclusion: String,
    /// The commit it ran on.
    pub(crate) head: String,
    /// The failing jobs and the end of the first one's log.
    pub(crate) failed: String,
}

pub(crate) trait Source: Send + Sync {
    /// The `source` field of the records, such as `github`.
    fn name(&self) -> &'static str;

    /// Whether pull requests can be read through this source. Jira holds no
    /// pull requests, so its worker skips that step; the worker of a source
    /// that does hold them records their state for every source's roots.
    fn reads_pull_requests(&self) -> bool {
        true
    }

    /// Logins the worker's own credential writes as. Their comments are not
    /// imported back.
    fn own_logins(&self) -> Vec<String>;

    /// Issues and comments changed in `repos` since each repo's own cursor.
    fn changed(
        &self,
        repos: &[String],
        cursors: &BTreeMap<String, Cursor>,
    ) -> impl Future<Output = Result<Changes, SourceError>> + Send;

    /// The pull request's phase, reviews and checks, or none if it is gone.
    fn pull_request(
        &self,
        id: &IssueRef,
    ) -> impl Future<Output = Result<Option<PullRequest>, SourceError>> + Send;

    /// The phase of a pull request a person opened, such as a doc's save, and
    /// its merge commit when merged; none if it is gone or the source holds no
    /// pull requests. Unlike `pull_request` it reads any author's request and
    /// nothing past its phase.
    fn pull_phase(
        &self,
        _id: &IssueRef,
    ) -> impl Future<Output = Result<Option<(PrPhase, Option<String>)>, SourceError>> + Send {
        async { Ok(None) }
    }

    fn fetch(&self, id: &IssueRef) -> impl Future<Output = Result<Fetched, SourceError>> + Send;

    /// Every comment on one issue, oldest first.
    fn issue_comments(
        &self,
        id: &IssueRef,
    ) -> impl Future<Output = Result<Vec<Comment>, SourceError>> + Send;

    fn links(&self, id: &IssueRef) -> impl Future<Output = Result<Links, SourceError>> + Send;

    fn write_back(&self, what: &WriteBack) -> impl Future<Output = Result<(), SourceError>> + Send;

    /// The repo's stable releases published at or after `since_ms`, oldest
    /// first, so the first that contains a merge is the oldest after it.
    /// Drafts and prereleases are left out. At most 5 pages of 100 are read,
    /// newest first. A merge the listing does not cover (see
    /// [`Releases::covers`]) gets no release at all, never one that may be
    /// later than the oldest that carries it.
    fn releases(
        &self,
        repo: &str,
        since_ms: u64,
    ) -> impl Future<Output = Result<Releases, SourceError>> + Send;

    /// Whether the release tagged `tag` contains the commit `sha`.
    fn contains(
        &self,
        repo: &str,
        tag: &str,
        sha: &str,
    ) -> impl Future<Output = Result<bool, SourceError>> + Send;
    /// Like [`Source::contains`], but says when the vendor could not tell.
    /// A source that cannot tell answers as `contains` does.
    fn compare(
        &self,
        repo: &str,
        tag: &str,
        sha: &str,
    ) -> impl Future<Output = Result<Compared, SourceError>> + Send {
        async move {
            Ok(if self.contains(repo, tag, sha).await? {
                Compared::Contains
            } else {
                Compared::Without
            })
        }
    }
    /// The commit where request `pr`'s `head` left its base branch, which a
    /// request's own architecture is compared with. None when the source
    /// cannot say.
    fn merge_base(
        &self,
        pr: &IssueRef,
        head: &str,
    ) -> impl Future<Output = Result<Option<String>, SourceError>> + Send {
        let _ = (pr, head);
        async { Ok(None) }
    }
    /// What each of `repo`'s environments runs now, production environments
    /// first and then the most recently deployed, at most
    /// [`kbl_core::work::MAX_DEPLOY_ENVS`] of them, and the requests that
    /// took. Transient environments are left out, and so is any the query's
    /// `only` list does not name. It makes at most `budget` requests and
    /// leaves out the environments it had no budget left for. A source that
    /// has no deployments lists none.
    fn live_deploys(
        &self,
        repo: &str,
        budget: u32,
        query: &DeployQuery,
    ) -> impl Future<Output = Result<LiveRead, SourceError>> + Send {
        let _ = (repo, budget, query);
        async { Ok(LiveRead::default()) }
    }

    /// The recently closed requests in `repo` that merged and say they
    /// revert another request in it, newest first, from one listing. A
    /// source that cannot tell lists none.
    fn reverts(
        &self,
        repo: &str,
    ) -> impl Future<Output = Result<Vec<RevertPr>, SourceError>> + Send {
        let _ = repo;
        async { Ok(Vec::new()) }
    }

    /// Merges the pull request `pr` if its head is still `head`, squashed, and
    /// says what came of it. A source that cannot merge says so.
    fn merge_pr(
        &self,
        pr: &IssueRef,
        head: &str,
    ) -> impl Future<Output = Result<MergeAnswer, SourceError>> + Send {
        let _ = (pr, head);
        async { Ok(MergeAnswer::Unsupported) }
    }

    /// Re-runs the failed jobs of the check at `url` in `repo` and says
    /// whether the re-run was started. A source that cannot re-run a check
    /// says no.
    fn rerun_failed(
        &self,
        repo: &str,
        url: &str,
    ) -> impl Future<Output = Result<bool, SourceError>> + Send {
        let _ = (repo, url);
        async { Ok(false) }
    }

    /// How the workflow run at `url` in `repo` ended. None while it goes on,
    /// or when the source cannot read runs.
    fn run_result(
        &self,
        repo: &str,
        url: &str,
    ) -> impl Future<Output = Result<Option<RunResult>, SourceError>> + Send {
        let _ = (repo, url);
        async { Ok(None) }
    }

    /// The end of the log of the check at `url` in `repo`, at most `max`
    /// bytes, if the source can read it. A log the vendor will not give reads
    /// as none; a lease fence that is closed, or closes during the read, is an
    /// error.
    fn check_log(
        &self,
        repo: &str,
        url: &str,
        max: usize,
    ) -> impl Future<Output = Result<Option<String>, SourceError>> + Send {
        let _ = (repo, url, max);
        async { Ok(None) }
    }

    /// The paths the request `id` changes, at most `max` of them, a renamed
    /// file's old path included. None when the source cannot list them or the
    /// listing could not be read; a listing longer than `max`, or a path past
    /// the record's bound, is `truncated`.
    fn pr_paths(
        &self,
        id: &IssueRef,
        max: usize,
    ) -> impl Future<Output = Result<Option<ChangedPaths>, SourceError>> + Send {
        let _ = (id, max);
        async { Ok(None) }
    }

    /// The newest inline review comments on request `id`, one page of 100,
    /// from people with write access other than `author`, never a bot's or
    /// one of ours. None when the source cannot list them or the read failed.
    fn review_comments(
        &self,
        id: &IssueRef,
        author: &str,
    ) -> impl Future<Output = Result<Option<Vec<kbl_core::work::ReviewComment>>, SourceError>> + Send
    {
        let _ = (id, author);
        async { Ok(None) }
    }

    /// The checks on `repo`'s default branch head, counting only the checks
    /// that branch requires when its protection can be read. None when the
    /// source cannot tell, follows no default branch, or the head is still
    /// `settled`, a commit whose checks were already read to green or red.
    fn main_run(
        &self,
        repo: &str,
        settled: Option<&str>,
    ) -> impl Future<Output = Result<Option<MainRun>, SourceError>> + Send {
        let _ = (repo, settled);
        async { Ok(None) }
    }

    /// Whether `login` may write to `repo`: Some(true) for write or admin
    /// access, Some(false) for less, a lookup that failed, or no such user.
    /// None when the source cannot tell, and then no root is gated on it.
    fn author_writes(
        &self,
        repo: &str,
        login: &str,
    ) -> impl Future<Output = Result<Option<bool>, SourceError>> + Send {
        let _ = (repo, login);
        async { Ok(None) }
    }

    /// The comments of `id` (in at most `requests` calls) and the ones marked as a ruling proposal. The
    /// marker counts only from an account with write access to the repo. A
    /// source with no marker reads as an empty, cut thread. Comments in
    /// `known` (already proposed) are not looked at for a marker.
    fn proposal_thread(
        &self,
        id: &IssueRef,
        known: &BTreeSet<u64>,
        requests: usize,
    ) -> impl Future<Output = Result<Thread, SourceError>> + Send {
        let _ = (id, known, requests);
        async {
            Ok(Thread {
                cut: true,
                ..Thread::default()
            })
        }
    }

    /// The comments of `id` with an id above `after`, oldest first, for the
    /// commands in them. A source makes at most `pages` requests a call,
    /// starting where `after` is, so a long thread is worked through over
    /// several calls (`cut` says more is left). A source that cannot list
    /// comments by id reads as an empty, cut thread.
    fn command_thread(
        &self,
        id: &IssueRef,
        after: u64,
        pages: usize,
    ) -> impl Future<Output = Result<Thread, SourceError>> + Send {
        let _ = (id, after, pages);
        async {
            Ok(Thread {
                cut: true,
                ..Thread::default()
            })
        }
    }

    /// The text of `path` in `repo` at `commit`, if it is a file of at most
    /// `max` bytes of UTF-8. None for anything else, including a source that
    /// cannot read files.
    fn file_at(
        &self,
        repo: &str,
        path: &str,
        commit: &str,
        max: usize,
    ) -> impl Future<Output = Result<Option<String>, SourceError>> + Send {
        let _ = (repo, path, commit, max);
        async { Ok(None) }
    }

    /// Like `file_at`, but says why there is no text: the file is missing, over
    /// `max` bytes, or not UTF-8 text (a directory or symlink included). A
    /// source that cannot say reports a missing file.
    fn read_file(
        &self,
        repo: &str,
        path: &str,
        commit: &str,
        max: usize,
    ) -> impl Future<Output = Result<FileRead, SourceError>> + Send {
        async move {
            Ok(match self.file_at(repo, path, commit, max).await? {
                Some(t) => FileRead::Text(t),
                None => FileRead::Missing,
            })
        }
    }

    /// The call-graph file CI wrote for `commit` of `repo`: the file
    /// `index/<commit>.json` on the index branch (`kbl-index`), read as
    /// `read_file` reads one. A source with no index branch reports a missing
    /// file.
    fn read_index(
        &self,
        repo: &str,
        commit: &str,
        max: usize,
    ) -> impl Future<Output = Result<FileRead, SourceError>> + Send {
        let _ = (repo, commit, max);
        async { Ok(FileRead::Missing) }
    }

    /// The entries of the directory `path` in `repo` at `commit`: files and
    /// directories only, by name, with the id of what each holds (a git blob
    /// or tree id), so a caller can tell an unchanged file without reading
    /// it. None when there is no such directory, or for a source that cannot
    /// list one.
    fn list_dir(
        &self,
        repo: &str,
        path: &str,
        commit: &str,
    ) -> impl Future<Output = Result<Option<Vec<DirEntry>>, SourceError>> + Send {
        let _ = (repo, path, commit);
        async { Ok(None) }
    }

    /// The commit the repo's default branch is at now, for reading docs. Never
    /// a pull request's head or any other branch. None for a source with no
    /// default branch it can read.
    fn default_head(
        &self,
        repo: &str,
    ) -> impl Future<Output = Result<Option<String>, SourceError>> + Send {
        let _ = repo;
        async { Ok(None) }
    }

    /// Posts `body` as one comment on a feature's upstream issue, unless a
    /// comment of our own credential that ends with `mark` is already there.
    /// The mark is the last line of `body`. A source that cannot comment
    /// refuses.
    fn post_decision(
        &self,
        issue: &IssueRef,
        body: &str,
        mark: &str,
    ) -> impl Future<Output = Result<Decided, SourceError>> + Send {
        let _ = (issue, body, mark);
        async {
            Ok(Decided::Refused(
                "this source cannot comment on an issue".into(),
            ))
        }
    }

    /// Opens an issue in `repo` as our own credential and says which it is.
    fn open_issue(
        &self,
        repo: &str,
        title: &str,
        body: &str,
    ) -> impl Future<Output = Result<IssueRef, SourceError>> + Send;
}

/// One entry of a directory [`Source::list_dir`] read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct DirEntry {
    pub(crate) name: String,
    pub(crate) dir: bool,
    /// The git id of the file's or directory's content.
    pub(crate) id: String,
}

/// What reading one file at a commit found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileRead {
    Text(String),
    Missing,
    TooLarge,
    NotText,
}
