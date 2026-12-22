//! The GitHub adapter, over the REST API. Writes happen only in
//! [`Source::write_back`], and only to pull requests the tracker named.
//!
//! Rate limits: a response that says the budget is spent (or a 403/429 with
//! `retry-after`) makes every later call fail fast with the wait, instead of
//! spending requests on answers that will be refused. Listings are
//! conditional (`If-None-Match`), and GitHub does not charge a 304.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, anyhow};
use serde_json::{Value, json};

use kbl_core::work::{
    CheckResult, CheckRun, FailedCheck, MAX_CHECK_LOG, MAX_CHECK_NAME, MAX_CHECK_URL,
    MAX_EVIDENCE_CHECKS, MAX_FAILED_JOBS, MAX_HEAD, MAX_RUN_CONCLUSION, Mergeable, PrChecks,
    PrPhase, PrReview, PrSnapshot, REVERT_CHECK_PREFIX, RUN_NOT_FOUND, RUN_SUCCESS,
};

use crate::source::{
    ChangedPaths, Changes, Closed, Comment, Compared, Cursor, Decided, DeployQuery, DirEntry,
    Failure, Fetched, FileRead, HeadLabels, Issue, IssueRef, Links, LiveDeploy, LiveRead, MainRun,
    Marked, MergeAnswer, PullRequest, Release, Releases, RevertPr, ReviewRead, RunResult, Source,
    SourceError, Thread, WriteBack,
};
use crate::sync::tail;
use kbl_core::work::{MAX_DEPLOY_ENVS, ReviewComment};
use kbl_core::work_fold::{env_ok, sha_ok};

pub(crate) mod app;
pub(crate) mod transport;

pub(crate) use transport::{Req, Res, Transport};

/// Pages followed in one listing before the cursor stops where they ended.
const MAX_PAGES: usize = 20;
const REVIEWS_PER_PAGE: usize = 100;
/// The reaction that marks a comment as a ruling proposal. A rocket is rare
/// enough that a thumbs-up in passing does not propose anything.
const PROPOSAL_REACTION: &str = "rocket";
/// Confirmed candidates (a writer's rocket) one thread read keeps.
const MAX_MARKED_READ: usize = 20;
/// Unproposed rocketed comments whose reactions one thread read looks at, so
/// a thread full of unconfirmed rockets costs a bounded number of calls.
const MAX_SCANNED: usize = 500;
/// Rocket reactions read on one comment.
const MAX_REACTORS: usize = 100;
/// Release pages read looking for the first release before a merge: 500 releases.
const RELEASE_PAGES: usize = 5;
/// The longest a rate-limit wait is trusted to be; a bogus header must not park the worker for days.
const MAX_WAIT: Duration = Duration::from_secs(3600);
/// How long to back off when GitHub says it is limiting us but not for how long.
const SECONDARY_WAIT: Duration = Duration::from_secs(60);

/// The names of the checks a branch requires; `None` when GitHub does not say.
type RequiredChecks = Option<Vec<String>>;

pub(crate) struct Github<T> {
    api: String,
    http: T,
    own: Vec<String>,
    /// Until when GitHub told us to hold off, as seconds since the epoch.
    limited_until: Mutex<Option<u64>>,
    /// `repo list` pairs already reported as not offered, so each is logged once.
    unoffered: Mutex<BTreeSet<String>>,
    /// Whether a login may write to a repo, as answered this poll.
    writers: Mutex<BTreeMap<(String, String), bool>>,
    /// The checks a repo's branch requires, as answered this poll.
    required: Mutex<BTreeMap<(String, String), RequiredChecks>>,
}

impl<T: Transport> Github<T> {
    pub(crate) fn new(api: &str, http: T, own: Vec<String>) -> Self {
        Self {
            api: api.trim_end_matches('/').to_owned(),
            http,
            own,
            limited_until: Mutex::new(None),
            unoffered: Mutex::new(BTreeSet::new()),
            writers: Mutex::new(BTreeMap::new()),
            required: Mutex::new(BTreeMap::new()),
        }
    }

    pub(crate) fn add_own(&mut self, login: String) {
        self.own.push(login);
    }

    /// The login the credential acts as, if it is a user token. An App
    /// installation token has none, so the config lists its bot login.
    pub(crate) async fn login(&self) -> Option<String> {
        let res = self
            .call(Req::get(format!("{}/user", self.api)))
            .await
            .ok()?;
        res.body["login"].as_str().map(str::to_owned)
    }

    /// A GET of one API path, for `kbl-ingest check`'s credential and permission probes.
    pub(crate) async fn probe(&self, path: &str) -> Result<Res, SourceError> {
        self.call(Req::get(format!("{}{path}", self.api))).await
    }

    async fn call(&self, req: Req) -> Result<Res, SourceError> {
        if let Some(until) = *self.limited_until.lock().expect("lock") {
            let now = epoch();
            if until > now {
                return Err(SourceError::RateLimited {
                    wait: Duration::from_secs(until - now).min(MAX_WAIT),
                });
            }
        }
        let res = self.http.send(req).await?;
        if let Some(wait) = rate_limit_wait(&res) {
            *self.limited_until.lock().expect("lock") = Some(epoch() + wait.as_secs());
            // A spent budget on a success still answers; only refusals fail.
            if matches!(res.status, 403 | 429) {
                return Err(SourceError::RateLimited { wait });
            }
        }
        if res.status >= 500 {
            return Err(anyhow!("GitHub answered {}", res.status).into());
        }
        Ok(res)
    }

    /// Every page of a listing, oldest first. `etag_key` is set when a
    /// single-page answer may be cached; a 304 returns nothing.
    async fn pages(
        &self,
        first: String,
        known: &BTreeMap<String, String>,
        etags: &mut BTreeMap<String, String>,
    ) -> Result<Listing, SourceError> {
        let mut out = Vec::new();
        let mut url = first.clone();
        for page in 0..MAX_PAGES {
            let mut req = Req::get(url.clone());
            if page == 0 {
                req.if_none_match = known.get(&first).cloned();
            }
            let res = self.call(req).await?;
            match res.status {
                304 => {
                    if let Some(tag) = known.get(&first) {
                        etags.insert(first, tag.clone());
                    }
                    return Ok(Listing::default());
                }
                200 => {}
                // This repo is not ours to read (gone, renamed, no access): the
                // caller skips it so the other repos keep advancing.
                s @ (403 | 404) => {
                    return Ok(Listing {
                        denied: Some(s),
                        ..Listing::default()
                    });
                }
                s => return Err(anyhow!("GitHub answered {s} to {url}").into()),
            }
            let next = res.headers.get("link").and_then(|l| next_link(l));
            let items = res.body.as_array().cloned().unwrap_or_default();
            if page == 0 {
                // Only a listing that fits one page can be validated by the
                // first page alone: later pages change without it changing.
                if let (None, Some(tag)) = (&next, res.headers.get("etag")) {
                    etags.insert(first.clone(), tag.clone());
                }
            }
            out.extend(items);
            match next {
                Some(n) => url = n,
                None => {
                    return Ok(Listing {
                        items: out,
                        ..Listing::default()
                    });
                }
            }
        }
        // The page limit stopped it; the cursor resumes where the pages ended.
        Ok(Listing {
            items: out,
            ..Listing::default()
        })
    }
}

/// What [`Github::walk_comments`] read.
#[derive(Default)]
struct Walk {
    items: Vec<Value>,
    /// Pages are left, or the walk could not vouch for the pages it read.
    cut: bool,
    denied: bool,
    /// A check found a deletion, so the pages after the last passing check
    /// cannot be vouched for.
    unstable: bool,
    /// Every comment up to this id is in `items` or below where it began.
    safe: u64,
    requests: usize,
}

/// One page of an issue's comments.
#[derive(Clone)]
struct CommentPage {
    items: Vec<Value>,
    /// GitHub names a next page.
    next: bool,
    /// The listing's last page number, named on every page but the last.
    last: Option<usize>,
}

impl<T: Transport> Github<T> {
    /// The merged request into the default branch that brought `sha` in, if
    /// GitHub knows one.
    async fn request_of(&self, repo: &str, sha: &str) -> Result<Option<IssueRef>, SourceError> {
        let url = format!("{}/repos/{repo}/commits/{sha}/pulls", self.api);
        let res = self.call(Req::get(url)).await?;
        match res.status {
            200 => {}
            // A commit GitHub does not have, or one that came by no request.
            404 | 422 => return Ok(None),
            s => {
                return Err(
                    anyhow!("GitHub answered {s} for the requests of {sha} in {repo}").into(),
                );
            }
        }
        Ok(res
            .body
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| merged_into_default(p))
            .find_map(|p| IssueRef::parse(&format!("{repo}#{}", p["number"].as_u64()?))))
    }

    /// One page of comments. None when the thread is not ours to read.
    async fn comment_page(&self, url: String) -> Result<Option<CommentPage>, SourceError> {
        let res = self.call(Req::get(url.clone())).await?;
        match res.status {
            200 => {}
            403 | 404 => return Ok(None),
            s => return Err(anyhow!("GitHub answered {s} to {url}").into()),
        }
        Ok(Some(CommentPage {
            items: res.body.as_array().cloned().unwrap_or_default(),
            next: res
                .headers
                .get("link")
                .is_some_and(|l| next_link(l).is_some()),
            last: res.headers.get("link").and_then(|l| last_page(l)),
        }))
    }

    /// Walks an issue's comments by page from the one holding id `after`,
    /// making at most `budget` requests. Comment ids rise with creation, so
    /// the pages are in id order and that page is found by bisection.
    ///
    /// A page number is a position, and deleting a comment moves every later
    /// one up a place: a comment on the next page can slide into a page
    /// already read and appear in no fetch. The walk takes a baseline first
    /// (the last page: its comment count and last id), and re-reads that page
    /// after the first fresh page and every 10 after it, checking that last
    /// comment is still at the same position. Appends leave it there and a
    /// deletion before it does not. Pages read up to the last passing check
    /// are consistent with each other, so `safe` is the last id of that
    /// prefix; a failed check ends the walk there and reports it cut.
    async fn walk_comments(
        &self,
        id: &IssueRef,
        after: u64,
        budget: usize,
    ) -> Result<Walk, SourceError> {
        // A deletion before the first check leaves nothing verified, but it
        // happened once: a second walk takes a fresh baseline after it.
        let mut w = self.walk_once(id, after, budget).await?;
        let mut spent = w.requests;
        if w.unstable && w.safe <= after && spent + 8 <= budget {
            w = self.walk_once(id, after, budget - spent).await?;
            spent += w.requests;
        }
        w.requests = spent;
        Ok(w)
    }

    async fn walk_once(
        &self,
        id: &IssueRef,
        after: u64,
        budget: usize,
    ) -> Result<Walk, SourceError> {
        let page_url = |n: usize| {
            format!(
                "{}/repos/{}/issues/{}/comments?per_page=100&page={n}",
                self.api, id.repo, id.number
            )
        };
        let newest = |p: &CommentPage| p.items.last().and_then(|c| c["id"].as_u64());
        let denied = || {
            Ok(Walk {
                denied: true,
                cut: true,
                ..Walk::default()
            })
        };
        let Some(first) = self.comment_page(page_url(1)).await? else {
            return denied();
        };
        let mut w = Walk {
            requests: 1,
            safe: after,
            ..Walk::default()
        };
        // GitHub names no next page on the last one, and no last page either:
        // the count comes from the first page's `rel="last"`.
        if !first.next {
            w.safe = newest(&first).unwrap_or(0).max(after);
            w.items = first.items;
            return Ok(w);
        }
        // The first page only said how long the thread is. It was fetched
        // before the baseline, so it is not read as data.
        let mut n = first.last.unwrap_or(2);
        let mut base = None;
        for _ in 0..3 {
            if w.requests >= budget {
                break;
            }
            let Some(p) = self.comment_page(page_url(n)).await? else {
                return denied();
            };
            w.requests += 1;
            if p.next {
                n = p.last.unwrap_or(n + 1);
                continue;
            }
            if p.items.is_empty() {
                // The thread shrank past this page: measure it again.
                let Some(again) = self.comment_page(page_url(1)).await? else {
                    return denied();
                };
                w.requests += 1;
                if !again.next {
                    // Every comment is gone: nothing to read, nothing cut.
                    if again.items.is_empty() {
                        return Ok(w);
                    }
                    n = 1;
                    base = Some(again);
                    break;
                }
                n = again.last.unwrap_or(2);
                continue;
            }
            base = Some(p);
            break;
        }
        let Some(base) = base else {
            w.cut = true;
            return Ok(w);
        };
        let at = base.items.len() - 1;
        let newest_id = newest(&base).unwrap_or(0);
        if after >= newest_id {
            w.safe = newest_id;
            return Ok(w);
        }
        // The first page with a comment above `after`; the last page has one.
        let mut start = 1;
        let mut kept: Option<CommentPage> = None;
        if after > 0 {
            let (mut lo, mut hi) = (1, n);
            while lo < hi {
                if w.requests + 2 > budget {
                    w.cut = true;
                    return Ok(w);
                }
                let mid = lo + (hi - lo) / 2;
                let Some(p) = self.comment_page(page_url(mid)).await? else {
                    return denied();
                };
                w.requests += 1;
                if newest(&p).is_some_and(|i| i > after) {
                    hi = mid;
                    kept = Some(p);
                } else {
                    lo = mid + 1;
                }
            }
            start = lo;
        }
        let mut k = start;
        let mut fresh_page = start < n;
        let mut page = match kept {
            Some(p) if start < n => p,
            _ if start == n => base.clone(),
            _ => match self.comment_page(page_url(start)).await? {
                Some(p) => {
                    w.requests += 1;
                    p
                }
                None => return denied(),
            },
        };
        let mut fresh = 0;
        let mut verified = 0;
        let mut stable = true;
        loop {
            w.items.append(&mut page.items);
            if fresh_page {
                fresh += 1;
                if fresh == 1 || fresh % 10 == 0 {
                    if !self.still_at(&page_url(n), at, newest_id, &mut w).await? {
                        stable = false;
                        break;
                    }
                    verified = w.items.len();
                }
            }
            if k >= n {
                break;
            }
            if w.requests + 2 > budget {
                w.cut = true;
                break;
            }
            k += 1;
            if k == n {
                page = base.clone();
                fresh_page = false;
            } else {
                let Some(p) = self.comment_page(page_url(k)).await? else {
                    return denied();
                };
                w.requests += 1;
                page = p;
                fresh_page = true;
            }
        }
        if stable && fresh > 0 && verified < w.items.len() {
            stable = self.still_at(&page_url(n), at, newest_id, &mut w).await?;
            if stable {
                verified = w.items.len();
            }
        }
        if stable {
            w.safe = newest_id;
        } else {
            w.cut = true;
            w.unstable = true;
            if let Some(i) = verified
                .checked_sub(1)
                .and_then(|i| w.items.get(i))
                .and_then(|c| c["id"].as_u64())
            {
                w.safe = i.min(newest_id).max(after);
            }
        }
        Ok(w)
    }

    /// Whether the baseline's last comment is still where it was.
    async fn still_at(
        &self,
        url: &str,
        at: usize,
        newest_id: u64,
        w: &mut Walk,
    ) -> Result<bool, SourceError> {
        let again = self.comment_page(url.to_owned()).await?;
        w.requests += 1;
        Ok(again
            .and_then(|p| p.items.get(at).and_then(|c| c["id"].as_u64()))
            .is_some_and(|i| i == newest_id))
    }

    /// The first account whose rocket on the comment came after its last
    /// edit and who has write access to `repo`, if any. A rocket older than
    /// the comment's text was given to a version the writer did not see. An
    /// answer that is not a clear "yes" counts as no.
    async fn marker_with_write(
        &self,
        repo: &str,
        comment: u64,
        updated_at: &str,
    ) -> Result<Option<String>, SourceError> {
        let url = format!(
            "{}/repos/{repo}/issues/comments/{comment}/reactions?content={PROPOSAL_REACTION}&per_page={MAX_REACTORS}",
            self.api
        );
        let res = self.call(Req::get(url)).await?;
        if res.status != 200 {
            return Ok(None);
        }
        let reactors: Vec<String> = res
            .body
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["content"].as_str() == Some(PROPOSAL_REACTION))
            // ISO 8601 UTC strings order the same as the instants.
            .filter(|r| r["created_at"].as_str().is_some_and(|t| t >= updated_at))
            .filter_map(|r| r["user"]["login"].as_str().map(str::to_owned))
            .collect();
        for login in reactors {
            if self.may_write(repo, &login).await? {
                return Ok(Some(login));
            }
        }
        Ok(None)
    }

    /// Whether `login` has write access to `repo`. Asked once per poll.
    async fn may_write(&self, repo: &str, login: &str) -> Result<bool, SourceError> {
        let key = (repo.to_owned(), login.to_ascii_lowercase());
        if let Some(known) = self.writers.lock().expect("writers").get(&key) {
            return Ok(*known);
        }
        let url = format!(
            "{}/repos/{repo}/collaborators/{}/permission",
            self.api,
            percent_encode(login)
        );
        let res = self.call(Req::get(url)).await?;
        let level = res.body["permission"].as_str().unwrap_or_default();
        let yes = res.status == 200 && matches!(level, "admin" | "write");
        self.writers.lock().expect("writers").insert(key, yes);
        Ok(yes)
    }

    /// Every commit status on `sha`, paged. `incomplete` is set when fewer
    /// came back than GitHub counts. `None` when the call failed.
    async fn commit_statuses(&self, repo: &str, sha: &str) -> Result<Option<Value>, SourceError> {
        let mut all: Vec<Value> = Vec::new();
        let mut total = 0;
        for page in 1..=MAX_PAGES {
            let url = format!(
                "{}/repos/{repo}/commits/{sha}/status?per_page=100&page={page}",
                self.api
            );
            let res = self.call(Req::get(url)).await?;
            if res.status != 200 {
                return Ok(None);
            }
            total = res.body["total_count"].as_u64().unwrap_or(0);
            let got = res.body["statuses"].as_array().cloned().unwrap_or_default();
            let empty = got.is_empty();
            all.extend(got);
            if empty || all.len() as u64 >= total {
                break;
            }
        }
        Ok(Some(json!({
            "statuses": all,
            "incomplete": (all.len() as u64) < total,
        })))
    }

    /// Every review on a pull request, oldest first, paged. `None` when a call
    /// failed or the list was cut short: a later review can undo an approval,
    /// so part of the list is not read as the whole.
    async fn reviews(&self, pull: &str) -> Result<Option<Value>, SourceError> {
        let mut all: Vec<Value> = Vec::new();
        for page in 1..=MAX_PAGES {
            let url = format!("{pull}/reviews?per_page={REVIEWS_PER_PAGE}&page={page}");
            let res = self.call(Req::get(url)).await?;
            if res.status != 200 {
                return Ok(None);
            }
            let got = res.body.as_array().cloned().unwrap_or_default();
            let last = got.len() < REVIEWS_PER_PAGE;
            all.extend(got);
            if last {
                return Ok(Some(Value::Array(all)));
            }
        }
        Ok(None)
    }

    /// The checks the base branch requires, by its protection or by the
    /// rulesets that apply to it: GitHub enforces both. Asked once per poll.
    /// `None` when neither can be read, and then every check counts.
    async fn required_checks(
        &self,
        repo: &str,
        base: Option<&str>,
    ) -> Result<RequiredChecks, SourceError> {
        let Some(base) = base else { return Ok(None) };
        let key = (repo.to_owned(), base.to_owned());
        if let Some(known) = self.required.lock().expect("required").get(&key) {
            return Ok(known.clone());
        }
        let branch = percent_encode(base);
        let protection = self
            .call(Req::get(format!(
                "{}/repos/{repo}/branches/{branch}/protection/required_status_checks",
                self.api
            )))
            .await?;
        let rules = self
            .call(Req::get(format!(
                "{}/repos/{repo}/rules/branches/{branch}?per_page=100",
                self.api
            )))
            .await?;
        let readable = protection.status == 200 || rules.status == 200;
        let names = readable.then(|| {
            let mut names = BTreeSet::new();
            if protection.status == 200 {
                let contexts = protection.body["contexts"].as_array();
                names.extend(contexts.into_iter().flatten().filter_map(Value::as_str));
                names.extend(check_contexts(&protection.body["checks"]));
            }
            if rules.status == 200 {
                for rule in rules.body.as_array().into_iter().flatten() {
                    if rule["type"] == "required_status_checks" {
                        names.extend(check_contexts(
                            &rule["parameters"]["required_status_checks"],
                        ));
                    }
                }
            }
            names.into_iter().map(str::to_owned).collect::<Vec<_>>()
        });
        self.required
            .lock()
            .expect("required")
            .insert(key, names.clone());
        Ok(names)
    }
}

#[derive(Default)]
struct Listing {
    items: Vec<Value>,
    /// The status that said this repo cannot be listed.
    denied: Option<u16>,
}

impl<T: Transport> Source for Github<T> {
    fn name(&self) -> &'static str {
        "github"
    }

    fn own_logins(&self) -> Vec<String> {
        self.own.clone()
    }

    async fn changed(
        &self,
        repos: &[String],
        cursors: &BTreeMap<String, Cursor>,
    ) -> Result<Changes, SourceError> {
        // A new poll: a login's access and the required checks are asked again.
        self.writers.lock().expect("writers").clear();
        self.required.lock().expect("required").clear();
        let mut out = Changes::default();
        for repo in repos {
            let old = cursors.get(repo).cloned().unwrap_or_default();
            // Only this poll's validators are kept, so old `since` values do not pile up.
            let mut etags = BTreeMap::new();
            let state = if old.issues_since.is_some() {
                "all"
            } else {
                "open"
            };
            let mut url = format!(
                "{}/repos/{repo}/issues?state={state}&sort=updated&direction=asc&per_page=100",
                self.api
            );
            if let Some(since) = &old.issues_since {
                url.push_str(&format!("&since={since}"));
            }
            let listing = self.pages(url, &old.etags, &mut etags).await?;
            if let Some(code) = listing.denied {
                eprintln!("kbl-ingest: {repo} answered {code}; skipping it this poll");
                out.denied.insert(repo.clone(), code);
                continue;
            }
            let mut last = None;
            for raw in &listing.items {
                // Pull requests count toward the cursor too, or a listing of
                // nothing else would never move it.
                if let Some(at) = raw["updated_at"].as_str() {
                    last = Some(at.to_owned());
                }
                // The issues endpoint lists pull requests too.
                if raw.get("pull_request").is_some() {
                    continue;
                }
                match parse_issue(repo, raw) {
                    Ok(issue) => out.issues.push(issue),
                    Err(e) => eprintln!("kbl-ingest: skipped an item of {repo}: {e:#}"),
                }
            }
            let issues_since = last.or_else(|| old.issues_since.clone());

            let mut comments_last = None;
            if let Some(since) = &old.comments_since {
                let url = format!(
                    "{}/repos/{repo}/issues/comments?sort=updated&direction=asc&per_page=100&since={since}",
                    self.api
                );
                let listing = self.pages(url, &old.etags, &mut etags).await?;
                if let Some(code) = listing.denied {
                    eprintln!("kbl-ingest: comments of {repo} answered {code}; skipping them");
                    out.denied.insert(repo.clone(), code);
                    continue;
                }
                for raw in &listing.items {
                    if let Some(at) = raw["updated_at"].as_str() {
                        comments_last = Some(at.to_owned());
                    }
                    match parse_comment(repo, raw) {
                        Ok(c) => out.comments.push(c),
                        Err(e) => eprintln!("kbl-ingest: skipped a comment of {repo}: {e:#}"),
                    }
                }
            }
            // The first poll sees no comments; later ones start where the issues
            // were, since a comment bumps its issue's update time.
            let comments_since = match &old.comments_since {
                Some(prev) => comments_last.or_else(|| Some(prev.clone())),
                None => issues_since.clone(),
            };
            out.cursors.insert(
                repo.clone(),
                Cursor {
                    issues_since,
                    comments_since,
                    etags,
                    ..Cursor::default()
                },
            );
        }
        out.issues.sort_by(|a, b| a.updated_at.cmp(&b.updated_at));
        out.comments.sort_by(|a, b| a.updated_at.cmp(&b.updated_at));
        Ok(out)
    }

    async fn pull_phase(
        &self,
        id: &IssueRef,
    ) -> Result<Option<(PrPhase, Option<String>)>, SourceError> {
        let url = format!("{}/repos/{}/pulls/{}", self.api, id.repo, id.number);
        let res = self.call(Req::get(url)).await?;
        match res.status {
            200 => {}
            404 | 410 => return Ok(None),
            s => return Err(anyhow!("GitHub answered {s} for {id}").into()),
        }
        let pull = &res.body;
        Ok(Some(
            match (pull["state"].as_str(), pull["merged"].as_bool()) {
                (_, Some(true)) => (
                    PrPhase::Merged,
                    pull["merge_commit_sha"]
                        .as_str()
                        .filter(|c| c.len() == 40 && c.bytes().all(|b| b.is_ascii_hexdigit()))
                        .map(str::to_owned),
                ),
                (Some("open"), _) => (PrPhase::Open, None),
                _ => (PrPhase::Closed, None),
            },
        ))
    }

    async fn pull_request(&self, id: &IssueRef) -> Result<Option<PullRequest>, SourceError> {
        let base = format!("{}/repos/{}/pulls/{}", self.api, id.repo, id.number);
        let res = self.call(Req::get(base.clone())).await?;
        match res.status {
            200 => {}
            404 | 410 => return Ok(None),
            s => return Err(anyhow!("GitHub answered {s} for {id}").into()),
        }
        let pull = &res.body;
        let author = pull["user"]["login"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let head_ref = pull["head"]["ref"].as_str().unwrap_or_default().to_owned();
        let body = pull["body"].as_str().unwrap_or_default().to_owned();
        let created_ms = pull["created_at"].as_str().and_then(parse_utc_ms);
        // Only a request our credential opened is read further: the name
        // comes from an agent, and its checks and reviews steer a person.
        if !self.own.iter().any(|o| o.eq_ignore_ascii_case(&author)) {
            return Ok(Some(PullRequest {
                author,
                head_ref,
                body,
                created_ms,
                status: None,
                merge: None,
                failure: Default::default(),
            }));
        }
        // A merge counts only into the repo's default branch and by someone
        // other than us: agents never merge their own work.
        let into_default = pull["base"]["repo"]["default_branch"]
            .as_str()
            .is_some_and(|d| pull["base"]["ref"].as_str() == Some(d));
        let by_us = pull["merged_by"]["login"]
            .as_str()
            .is_some_and(|m| self.own.iter().any(|o| o.eq_ignore_ascii_case(m)));
        let phase = match (pull["state"].as_str(), pull["merged"].as_bool()) {
            (_, Some(true)) if into_default && !by_us => PrPhase::Merged,
            (Some("open"), _) => PrPhase::Open,
            _ => PrPhase::Closed,
        };
        let mut status = PrSnapshot {
            pr: id.to_string(),
            phase,
            review: PrReview::Unreviewed,
            checks: PrChecks::NoChecks,
            failing: None,
            mergeable: None,
            merged_as: None,
        };
        if phase != PrPhase::Open {
            // The commit the merge landed as, which a provenance statement names.
            status.merged_as = (phase == PrPhase::Merged)
                .then(|| pull["merge_commit_sha"].as_str())
                .flatten()
                .filter(|c| c.len() == 40 && c.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_owned);
            // Without the merge time no release can be placed after it.
            let merge = (phase == PrPhase::Merged)
                .then(|| {
                    let sha = pull["merge_commit_sha"].as_str()?;
                    let at = pull["merged_at"].as_str().and_then(parse_utc_ms)?;
                    Some((sha.to_owned(), at))
                })
                .flatten();
            return Ok(Some(PullRequest {
                author,
                head_ref,
                body,
                created_ms,
                status: Some(status),
                merge,
                failure: Default::default(),
            }));
        }
        let asked = pull["requested_reviewers"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
            || pull["requested_teams"]
                .as_array()
                .is_some_and(|a| !a.is_empty());
        let mut said = ReviewRead {
            author: author.clone(),
            updated: pull["updated_at"].as_str().unwrap_or_default().to_owned(),
            bodies: Vec::new(),
        };
        status.review = if let Some(reviews) = self.reviews(&base).await? {
            said.bodies = review_bodies(&reviews, &author, &self.own);
            review_state(&reviews, &author, asked)
        } else if asked {
            PrReview::Requested
        } else {
            PrReview::Unreviewed
        };
        // Null while GitHub computes it, which a read after the base moved starts.
        status.mergeable = pull["mergeable"].as_bool().map(|m| {
            if m {
                Mergeable::Clean
            } else {
                Mergeable::Conflicting
            }
        });
        let mut failure = Failure {
            merge: pull["merge_commit_sha"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            said: Some(said),
            ..Failure::default()
        };
        if let Some(sha) = pull["head"]["sha"].as_str() {
            failure.changes = Some(HeadLabels::of(
                sha,
                pull["labels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|l| l["name"].as_str()),
                pull["changed_files"].as_u64(),
            ));
            let required = self
                .required_checks(&id.repo, pull["base"]["ref"].as_str())
                .await?;
            let runs = self
                .call(Req::get(format!(
                    "{}/repos/{}/commits/{sha}/check-runs?per_page=100",
                    self.api, id.repo
                )))
                .await?;
            let statuses = self.commit_statuses(&id.repo, sha).await?;
            // A call that failed is unknown, never "no checks".
            let runs = (runs.status == 200).then_some(&runs.body);
            let read = check_state(runs, statuses.as_ref(), &self.own, required.as_ref());
            (status.checks, status.failing) = (read.checks, read.failing);
            (failure.jobs, failure.settled) = (read.jobs, read.settled);
            failure.evidence =
                check_evidence(runs, statuses.as_ref(), &self.own, required.as_ref())
                    .map(|checks| (sha.to_owned(), checks));
            failure.head = sha.to_owned();
            if let Some(f) = &status.failing {
                failure.output = failing_output(runs, statuses.as_ref(), f);
            }
        } else {
            status.checks = PrChecks::Pending;
        }
        Ok(Some(PullRequest {
            author,
            head_ref,
            body,
            created_ms,
            status: Some(status),
            merge: None,
            failure,
        }))
    }

    /// The newest 100 inline comments on the pull request, from people whose
    /// words count toward a retro, a reply under its thread's id. `None` when
    /// GitHub does not list them.
    async fn review_comments(
        &self,
        id: &IssueRef,
        author: &str,
    ) -> Result<Option<Vec<ReviewComment>>, SourceError> {
        let url = format!(
            "{}/repos/{}/pulls/{}/comments?per_page=100&sort=created&direction=desc",
            self.api, id.repo, id.number
        );
        let res = self.call(Req::get(url)).await?;
        let Some(list) = res.body.as_array().filter(|_| res.status == 200) else {
            return Ok(None);
        };
        Ok(Some(
            list.iter()
                .filter(|c| counted_voice(c, author, &self.own))
                .filter_map(|c| {
                    let body = c["body"].as_str().filter(|b| !b.trim().is_empty())?;
                    Some(ReviewComment {
                        // A reply takes its thread's id, so a thread counts once.
                        id: format!(
                            "comment-{}",
                            c["in_reply_to_id"].as_u64().or_else(|| c["id"].as_u64())?
                        ),
                        path: comment_path(c["path"].as_str()),
                        line: c["line"]
                            .as_u64()
                            .or_else(|| c["original_line"].as_u64())
                            .and_then(|l| u32::try_from(l).ok()),
                        body: comment_body(body),
                        at_ms: c["created_at"].as_str().and_then(parse_utc_ms).unwrap_or(0),
                    })
                })
                .collect(),
        ))
    }

    /// The pull request's files, 100 to a page, following GitHub's next
    /// links for as many pages as `max` needs. A renamed file counts by both
    /// its names. GitHub lists at most 3000 files; a listing it would page
    /// past `max` is `truncated`.
    async fn pr_paths(
        &self,
        id: &IssueRef,
        max: usize,
    ) -> Result<Option<ChangedPaths>, SourceError> {
        let mut out = ChangedPaths::default();
        let mut url = format!(
            "{}/repos/{}/pulls/{}/files?per_page=100",
            self.api, id.repo, id.number
        );
        for _ in 0..max.div_ceil(100).max(1) {
            let res = self.call(Req::get(url.clone())).await?;
            // Unreadable is no list: the lane stays high until one is read.
            let Some(files) = res.body.as_array().filter(|_| res.status == 200) else {
                return Ok(None);
            };
            out.add(
                files.iter().flat_map(|f| {
                    [f["filename"].as_str(), f["previous_filename"].as_str()]
                        .into_iter()
                        .flatten()
                }),
                max,
            );
            match res.headers.get("link").and_then(|l| next_link(l)) {
                Some(next) => url = next,
                None => return Ok(Some(out)),
            }
        }
        out.truncated = true;
        Ok(Some(out))
    }

    async fn issue_comments(&self, id: &IssueRef) -> Result<Vec<Comment>, SourceError> {
        let url = format!(
            "{}/repos/{}/issues/{}/comments?per_page=100",
            self.api, id.repo, id.number
        );
        let listing = self
            .pages(url, &BTreeMap::new(), &mut BTreeMap::new())
            .await?;
        if let Some(code) = listing.denied {
            eprintln!("kbl-ingest: the comments of {id} answered {code}; skipping them");
        }
        Ok(listing
            .items
            .iter()
            .filter_map(|raw| match parse_comment(&id.repo, raw) {
                Ok(c) => Some(c),
                Err(e) => {
                    eprintln!("kbl-ingest: skipped a comment of {id}: {e:#}");
                    None
                }
            })
            .collect())
    }

    async fn fetch(&self, id: &IssueRef) -> Result<Fetched, SourceError> {
        let url = format!("{}/repos/{}/issues/{}", self.api, id.repo, id.number);
        let res = self.call(Req::get(url)).await?;
        match res.status {
            200 if res.body.get("pull_request").is_some() => Ok(Fetched::Gone),
            200 => Ok(Fetched::Issue(Box::new(parse_issue(&id.repo, &res.body)?))),
            301 | 302 | 307 | 308 => {
                let to = res
                    .headers
                    .get("location")
                    .and_then(|l| issue_path(l))
                    .context("a redirect for an issue that names no issue")?;
                Ok(Fetched::Moved(to))
            }
            404 | 410 => Ok(Fetched::Gone),
            s => Err(anyhow!("GitHub answered {s} for {id}").into()),
        }
    }

    async fn links(&self, id: &IssueRef) -> Result<Links, SourceError> {
        let base = format!("{}/repos/{}/issues/{}", self.api, id.repo, id.number);
        let mut links = Links {
            complete: true,
            ..Links::default()
        };
        let mut missing = Vec::new();
        for (suffix, into) in [
            ("dependencies/blocked_by", &mut links.blocked_by),
            ("sub_issues", &mut links.sub_issues),
        ] {
            let res = self
                .call(Req::get(format!("{base}/{suffix}?per_page=100")))
                .await?;
            match res.status {
                200 => {
                    // A second page is not read, so a listing with one is partial.
                    if res.headers.get("link").and_then(|l| next_link(l)).is_some() {
                        links.complete = false;
                    }
                    let Some(list) = res.body.as_array() else {
                        links.complete = false;
                        continue;
                    };
                    for raw in list {
                        let repo = raw["repository_url"]
                            .as_str()
                            .and_then(|u| u.split_once("/repos/"))
                            .map_or(id.repo.as_str(), |(_, r)| r);
                        match raw["number"].as_u64() {
                            Some(n) => into.push(IssueRef::new(repo, n)),
                            None => links.complete = false,
                        }
                    }
                }
                // A list this repository does not offer is empty, as long as
                // the other one answers: both missing may mean the issue is.
                404 => missing.push(suffix),
                // The issue moved: nothing to link, and nothing known about what to unlink.
                301 | 302 | 307 | 308 | 410 => links.complete = false,
                s => return Err(anyhow!("GitHub answered {s} for the links of {id}").into()),
            }
        }
        match missing[..] {
            [suffix] => {
                if self
                    .unoffered
                    .lock()
                    .expect("unoffered")
                    .insert(format!("{} {suffix}", id.repo))
                {
                    eprintln!("kbl-ingest: {} does not offer {suffix}", id.repo);
                }
            }
            [_, _] => links.complete = false,
            _ => {}
        }
        Ok(links)
    }

    async fn author_writes(&self, repo: &str, login: &str) -> Result<Option<bool>, SourceError> {
        if login.is_empty() {
            return Ok(Some(false));
        }
        Ok(Some(self.may_write(repo, login).await?))
    }

    async fn proposal_thread(
        &self,
        id: &IssueRef,
        known: &BTreeSet<u64>,
        requests: usize,
    ) -> Result<Thread, SourceError> {
        let walk = self.walk_comments(id, 0, requests).await?;
        if walk.denied {
            return Ok(Thread {
                cut: true,
                ..Thread::default()
            });
        }
        let mut thread = Thread {
            cut: walk.cut,
            through_cap: Some(walk.safe),
            requests: walk.requests,
            ..Thread::default()
        };
        let mut scanned = 0;
        for raw in &walk.items {
            let Ok(c) = parse_comment(&id.repo, raw) else {
                continue;
            };
            // Filter before any call: what is already proposed, our own
            // comments and empty ones never cost a request.
            let skip = known.contains(&c.id)
                || c.body.trim().is_empty()
                || self.own.iter().any(|o| o.eq_ignore_ascii_case(&c.author));
            let rocketed = raw["reactions"][PROPOSAL_REACTION].as_u64().unwrap_or(0) > 0;
            if !skip && rocketed && scanned < MAX_SCANNED && thread.marked.len() < MAX_MARKED_READ {
                scanned += 1;
                if let Some(by) = self
                    .marker_with_write(&id.repo, c.id, &c.updated_at)
                    .await?
                {
                    let url = raw["html_url"].as_str().unwrap_or_default().to_owned();
                    thread.marked.insert(c.id, Marked { by, url });
                }
            }
            note_comment(&mut thread, raw, c);
        }
        Ok(thread)
    }

    async fn command_thread(
        &self,
        id: &IssueRef,
        after: u64,
        pages: usize,
    ) -> Result<Thread, SourceError> {
        let walk = self.walk_comments(id, after, pages).await?;
        let mut thread = Thread {
            cut: walk.cut || walk.denied,
            through_cap: Some(walk.safe),
            requests: walk.requests,
            ..Thread::default()
        };
        for raw in &walk.items {
            if raw["id"].as_u64().is_some_and(|i| i > after)
                && let Ok(c) = parse_comment(&id.repo, raw)
            {
                note_comment(&mut thread, raw, c);
            }
        }
        Ok(thread)
    }

    async fn read_file(
        &self,
        repo: &str,
        path: &str,
        commit: &str,
        max: usize,
    ) -> Result<FileRead, SourceError> {
        let plain = |p: &str| {
            !p.is_empty()
                && p != "."
                && p != ".."
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        };
        let in_repo = repo
            .split_once('/')
            .is_some_and(|(o, n)| plain(o) && plain(n));
        let segments: Vec<&str> = path.split('/').collect();
        // A path with a dot segment, a backslash or a control byte names
        // nothing a person linked on purpose.
        let clean = segments
            .iter()
            .all(|s| !s.is_empty() && *s != "." && *s != "..")
            && !path.bytes().any(|b| b == b'\\' || b.is_ascii_control());
        let sha = commit.len() == 40
            && commit
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if !(in_repo && clean && sha) {
            return Ok(FileRead::Missing);
        }
        self.read_raw(repo, &segments, commit, max).await
    }

    async fn read_index(
        &self,
        repo: &str,
        commit: &str,
        max: usize,
    ) -> Result<FileRead, SourceError> {
        let plain = |p: &str| {
            !p.is_empty()
                && p != "."
                && p != ".."
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        };
        let in_repo = repo
            .split_once('/')
            .is_some_and(|(o, n)| plain(o) && plain(n));
        let sha = commit.len() == 40
            && commit
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if !(in_repo && sha) {
            return Ok(FileRead::Missing);
        }
        // The file CI wrote for the commit, on the index branch: never a
        // path or a ref anything upstream chose.
        let name = format!("{commit}.json");
        self.read_raw(
            repo,
            &["index", &name],
            kbl_core::callgraph::INDEX_BRANCH,
            max,
        )
        .await
    }

    async fn file_at(
        &self,
        repo: &str,
        path: &str,
        commit: &str,
        max: usize,
    ) -> Result<Option<String>, SourceError> {
        Ok(match self.read_file(repo, path, commit, max).await? {
            FileRead::Text(t) => Some(t),
            _ => None,
        })
    }

    async fn list_dir(
        &self,
        repo: &str,
        path: &str,
        commit: &str,
    ) -> Result<Option<Vec<DirEntry>>, SourceError> {
        let plain = |p: &str| {
            !p.is_empty()
                && p != "."
                && p != ".."
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        };
        let in_repo = repo
            .split_once('/')
            .is_some_and(|(o, n)| plain(o) && plain(n));
        let segments: Vec<&str> = path.split('/').collect();
        let sha =
            |c: &str| c.len() == 40 && c.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if !(in_repo && segments.iter().all(|s| plain(s)) && sha(commit)) {
            return Ok(None);
        }
        let encoded: Vec<String> = segments.iter().map(|s| percent_encode(s)).collect();
        let res = self
            .call(Req::get(format!(
                "{}/repos/{repo}/contents/{}?ref={commit}",
                self.api,
                encoded.join("/")
            )))
            .await?;
        // A file answers with an object, a directory with a list.
        let Some(listed) = res.body.as_array().filter(|_| res.status == 200) else {
            return Ok(None);
        };
        // GitHub lists at most 1000 entries of a directory.
        Ok(Some(
            listed
                .iter()
                .take(MAX_DIR_ENTRIES)
                .filter_map(|e| {
                    let name = e["name"].as_str().filter(|n| plain(n))?;
                    let dir = match e["type"].as_str()? {
                        "file" => false,
                        "dir" => true,
                        // A symlink or a submodule names something outside.
                        _ => return None,
                    };
                    let id = e["sha"].as_str().filter(|s| sha(s))?;
                    Some(DirEntry {
                        name: name.to_owned(),
                        dir,
                        id: id.to_owned(),
                    })
                })
                .collect(),
        ))
    }

    async fn default_head(&self, repo: &str) -> Result<Option<String>, SourceError> {
        let res = self
            .call(Req::get(format!("{}/repos/{repo}", self.api)))
            .await?;
        if res.status != 200 {
            return Ok(None);
        }
        let Some(branch) = res.body["default_branch"]
            .as_str()
            .filter(|b| plain_ref(b))
            .map(str::to_owned)
        else {
            return Ok(None);
        };
        let res = self
            .call(Req::get(format!(
                "{}/repos/{repo}/branches/{branch}",
                self.api
            )))
            .await?;
        if res.status != 200 {
            return Ok(None);
        }
        // A commit id and nothing else: a branch or a pull request ref is never read.
        Ok(res.body["commit"]["sha"]
            .as_str()
            .filter(|s| s.len() == 40 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
            .map(str::to_owned))
    }

    async fn open_issue(
        &self,
        repo: &str,
        title: &str,
        body: &str,
    ) -> Result<IssueRef, SourceError> {
        // The repo comes from an agent's prerequisite, so it must be a plain name.
        if IssueRef::parse(&format!("{repo}#1")).is_none() {
            return Err(anyhow!("{repo:?} is not owner/name").into());
        }
        let url = format!("{}/repos/{repo}/issues", self.api);
        let out = self
            .call(Req::post(url, json!({ "title": title, "body": body })))
            .await?;
        let number = out.body["number"].as_u64();
        match (out.status, number) {
            (201, Some(n)) => Ok(IssueRef::new(repo, n)),
            (s, _) => Err(anyhow!("could not open an issue in {repo}: {s}").into()),
        }
    }

    async fn merge_pr(&self, pr: &IssueRef, head: &str) -> Result<MergeAnswer, SourceError> {
        let out = self
            .call(Req::put(
                format!("{}/repos/{}/pulls/{}/merge", self.api, pr.repo, pr.number),
                json!({ "sha": head, "merge_method": "squash" }),
            ))
            .await?;
        match out.status {
            200 => Ok(MergeAnswer::Merged),
            // The head is not the one asked for.
            409 => Ok(MergeAnswer::HeadMoved),
            // Not mergeable: protection, a conflict, a draft or a closed request.
            405 | 422 => {
                eprintln!(
                    "kbl-ingest: GitHub would not merge {pr}: {}",
                    out.body["message"].as_str().unwrap_or("not mergeable")
                );
                Ok(MergeAnswer::NotMergeable)
            }
            403 | 404 => {
                eprintln!(
                    "kbl-ingest: the credential may not merge {pr}: {}",
                    out.status
                );
                Ok(MergeAnswer::NotAllowed)
            }
            s => Err(anyhow!("could not merge {pr}: {s}").into()),
        }
    }

    async fn rerun_failed(&self, repo: &str, url: &str) -> Result<bool, SourceError> {
        let Some(run) = actions_run(repo, url) else {
            return Ok(false);
        };
        let out = self
            .call(Req::post(
                format!(
                    "{}/repos/{repo}/actions/runs/{run}/rerun-failed-jobs",
                    self.api
                ),
                json!({}),
            ))
            .await?;
        match out.status {
            201 => Ok(true),
            // Too old to re-run, still running, or no `actions: write`.
            403 | 404 | 409 | 422 => {
                eprintln!("kbl-ingest: GitHub would not re-run {url}: {}", out.status);
                Ok(false)
            }
            s => Err(anyhow!("could not re-run {url}: {s}").into()),
        }
    }

    async fn main_run(
        &self,
        repo: &str,
        settled: Option<&str>,
    ) -> Result<Option<MainRun>, SourceError> {
        let res = self
            .call(Req::get(format!("{}/repos/{repo}", self.api)))
            .await?;
        if res.status != 200 {
            return Ok(None);
        }
        let Some(branch) = res.body["default_branch"]
            .as_str()
            .filter(|b| plain_ref(b))
            .map(str::to_owned)
        else {
            return Ok(None);
        };
        let res = self
            .call(Req::get(format!(
                "{}/repos/{repo}/branches/{branch}",
                self.api
            )))
            .await?;
        if res.status != 200 {
            return Ok(None);
        }
        let Some(sha) = res.body["commit"]["sha"]
            .as_str()
            .filter(|s| plain_ref(s) && s.len() <= MAX_HEAD)
            .map(str::to_owned)
        else {
            return Ok(None);
        };
        if settled == Some(sha.as_str()) {
            return Ok(None);
        }
        let required = self.required_checks(repo, Some(&branch)).await?;
        let runs = self
            .call(Req::get(format!(
                "{}/repos/{repo}/commits/{sha}/check-runs?per_page=100",
                self.api
            )))
            .await?;
        let statuses = self.commit_statuses(repo, &sha).await?;
        let runs = (runs.status == 200).then_some(&runs.body);
        let read = check_state(runs, statuses.as_ref(), &self.own, required.as_ref());
        let output = read
            .failing
            .as_ref()
            .map(|f| failing_output(runs, statuses.as_ref(), f))
            .unwrap_or_default();
        Ok(Some(MainRun {
            head: sha,
            checks: read.checks,
            failing: read.failing,
            output,
            jobs: read.jobs,
            settled: read.settled,
        }))
    }

    async fn run_result(&self, repo: &str, url: &str) -> Result<Option<RunResult>, SourceError> {
        let id = url.rsplit('/').next().and_then(|id| id.parse::<u64>().ok());
        let Some(id) = id else {
            return Ok(None);
        };
        let api = format!("{}/repos/{repo}/actions/runs/{id}", self.api);
        let run = self.call(Req::get(api.clone())).await?;
        match run.status {
            200 => {}
            404 => {
                return Ok(Some(RunResult {
                    conclusion: RUN_NOT_FOUND.to_owned(),
                    head: String::new(),
                    failed: String::new(),
                }));
            }
            // No `actions: read`, or a passing fault: asked again next poll.
            s => {
                eprintln!("kbl-ingest: GitHub would not give the run {url}: {s}");
                return Ok(None);
            }
        }
        if run.body["status"].as_str() != Some("completed") {
            return Ok(None);
        }
        let Some(conclusion) = run.body["conclusion"].as_str() else {
            return Ok(None);
        };
        let conclusion = cut_bytes(conclusion, MAX_RUN_CONCLUSION);
        let head = cut_bytes(run.body["head_sha"].as_str().unwrap_or_default(), MAX_HEAD);
        let mut failed = String::new();
        if conclusion != RUN_SUCCESS {
            let jobs = self
                .call(Req::get(format!("{api}/jobs?filter=latest&per_page=100")))
                .await?;
            let jobs = (jobs.status == 200)
                .then(|| jobs.body["jobs"].as_array().cloned())
                .flatten()
                .unwrap_or_default();
            let mut first = None;
            for job in &jobs {
                let ended = job["conclusion"].as_str().unwrap_or_default();
                if matches!(ended, "success" | "skipped" | "neutral" | "") {
                    continue;
                }
                let link = job["html_url"].as_str().unwrap_or_default();
                first.get_or_insert(link);
                failed.push_str(&format!(
                    "{}: {ended} {link}\n",
                    job["name"].as_str().unwrap_or("?")
                ));
            }
            failed = cut_bytes(&failed, MAX_CHECK_LOG / 4);
            if let Some(link) = first {
                let room = MAX_CHECK_LOG - failed.len() - 1;
                if let Some(log) = self.check_log(repo, link, room).await? {
                    failed.push('\n');
                    failed.push_str(&log);
                }
            }
        }
        Ok(Some(RunResult {
            conclusion,
            head,
            failed,
        }))
    }

    async fn check_log(
        &self,
        repo: &str,
        url: &str,
        max: usize,
    ) -> Result<Option<String>, SourceError> {
        let Some(job) = actions_job(repo, url) else {
            return Ok(None);
        };
        let api = format!("{}/repos/{repo}/actions/jobs/{job}/logs", self.api);
        let mut res = self.call(Req::log(api, max, false)).await;
        // GitHub answers with a redirect to a signed link, which takes no token.
        if let Ok(r) = &res
            && matches!(r.status, 301 | 302 | 303 | 307 | 308)
            && let Some(to) = r
                .headers
                .get("location")
                .filter(|l| l.starts_with("https://"))
        {
            res = self.call(Req::log(to.clone(), max, true)).await;
        }
        Ok(match res {
            Ok(res) if res.status == 200 => res.body.as_str().map(|log| tail(log, max)),
            Ok(res) => {
                eprintln!(
                    "kbl-ingest: GitHub would not give the log of {url}: {}",
                    res.status
                );
                None
            }
            // A fence that closed mid-read is not "no log": the poll stops
            // and the report waits for the worker that holds the lease.
            Err(e) if crate::lease::is_fenced(&e) => return Err(e),
            Err(e) => {
                eprintln!("kbl-ingest: could not read the log of {url}: {e}");
                None
            }
        })
    }

    async fn write_back(&self, what: &WriteBack) -> Result<(), SourceError> {
        let WriteBack::DraftPullRequest { pr, note, mark } = what else {
            return Err(anyhow!("GitHub takes only the draft write-back").into());
        };
        let pull = format!("{}/repos/{}/pulls/{}", self.api, pr.repo, pr.number);
        let res = self.call(Req::get(pull)).await?;
        match res.status {
            200 => {}
            404 | 410 => return Ok(()),
            s => return Err(anyhow!("GitHub answered {s} for {pr}").into()),
        }
        // A merged or closed pull request needs nothing from us.
        if res.body["state"] != "open" {
            return Ok(());
        }
        // The request is named by an agent, so only one our credential's
        // identities opened may be touched.
        let author = res.body["user"]["login"].as_str().unwrap_or_default();
        if !self.own.iter().any(|o| o.eq_ignore_ascii_case(author)) {
            eprintln!("kbl-ingest: {pr} was not opened by us; leaving it alone");
            return Ok(());
        }
        if res.body["draft"] != true {
            let node = res.body["node_id"]
                .as_str()
                .context("the pull request has no node id")?;
            let mutation = json!({
                "query": "mutation($id: ID!) { convertPullRequestToDraft(input: {pullRequestId: $id}) { pullRequest { isDraft } } }",
                "variables": { "id": node },
            });
            let out = self
                .call(Req::post(format!("{}/graphql", self.api), mutation))
                .await?;
            if out.status != 200 || !out.body["errors"].is_null() {
                return Err(anyhow!("could not make {pr} a draft: {}", out.body).into());
            }
        }
        // A post the fence cut short may have landed.
        if self.issue_comments(pr).await?.iter().any(|c| {
            c.body.contains(mark.as_str())
                && self.own.iter().any(|o| o.eq_ignore_ascii_case(&c.author))
        }) {
            return Ok(());
        }
        let comment = format!(
            "{}/repos/{}/issues/{}/comments",
            self.api, pr.repo, pr.number
        );
        let body = format!("{note}\n\n{mark}");
        let out = self
            .call(Req::post(comment, json!({ "body": body })))
            .await?;
        if out.status != 201 {
            return Err(anyhow!("could not comment on {pr}: {}", out.status).into());
        }
        Ok(())
    }

    async fn post_decision(
        &self,
        issue: &IssueRef,
        body: &str,
        mark: &str,
    ) -> Result<Decided, SourceError> {
        // Without our own login the lookup below cannot recognise an earlier
        // post, so a lost ack would post the comment twice.
        if self.own.is_empty() {
            return Ok(Decided::Refused(
                "the credential's own login is unknown, so an earlier comment could not be told from someone else's; set github.own_logins".into(),
            ));
        }
        // A post cut short may have landed, so look for our own comment with
        // the mark first. Only our login counts, so nobody else's text can
        // pass for it, and a mark is the last line, so quoting one inside a
        // ruling's text cannot either.
        let list = format!(
            "{}/repos/{}/issues/{}/comments?per_page=100",
            self.api, issue.repo, issue.number
        );
        let listing = self
            .pages(list, &BTreeMap::new(), &mut BTreeMap::new())
            .await?;
        if let Some(code) = listing.denied {
            return Ok(Decided::Refused(format!(
                "GitHub answered {code} when the comments were read"
            )));
        }
        for raw in &listing.items {
            let Ok(c) = parse_comment(&issue.repo, raw) else {
                continue;
            };
            if c.body.trim_end().ends_with(mark)
                && self.own.iter().any(|o| o.eq_ignore_ascii_case(&c.author))
            {
                let url = raw["html_url"].as_str().unwrap_or_default();
                return Ok(Decided::Found(url.to_owned()));
            }
        }
        // A listing cut at the page limit may hide the comment. Better not to
        // post than to post twice.
        if listing.items.len() >= MAX_PAGES * 100 {
            return Err(anyhow!(
                "the comments of {issue} are too many to check for an earlier post"
            )
            .into());
        }
        let post = format!(
            "{}/repos/{}/issues/{}/comments",
            self.api, issue.repo, issue.number
        );
        let out = self.call(Req::post(post, json!({ "body": body }))).await?;
        match out.status {
            201 => {
                let url = out.body["html_url"].as_str().unwrap_or_default();
                Ok(Decided::Posted(url.to_owned()))
            }
            403 | 404 | 410 | 422 => Ok(Decided::Refused(format!(
                "GitHub answered {} when {issue} was commented on",
                out.status
            ))),
            s => Err(anyhow!("GitHub answered {s} when {issue} was commented on").into()),
        }
    }

    async fn releases(&self, repo: &str, since_ms: u64) -> Result<Releases, SourceError> {
        // GitHub lists by creation time, newest first, which is publish order
        // except for a draft published later. One more page past the first
        // release before `since_ms` catches most of those.
        let mut out = Releases::default();
        let mut past = false;
        for page in 1..=RELEASE_PAGES {
            let url = format!(
                "{}/repos/{repo}/releases?per_page=100&page={page}",
                self.api
            );
            let res = self.call(Req::get(url)).await?;
            match res.status {
                200 => {}
                404 => {
                    out.whole = true;
                    break;
                }
                s => return Err(anyhow!("GitHub answered {s} for the releases of {repo}").into()),
            }
            let listed = res.body.as_array().cloned().unwrap_or_default();
            let mut older = false;
            for r in &listed {
                let Some(at) = r["published_at"].as_str().and_then(parse_utc_ms) else {
                    continue;
                };
                out.oldest_ms = Some(out.oldest_ms.map_or(at, |o| o.min(at)));
                if at < since_ms {
                    older = true;
                    continue;
                }
                if r["draft"] == true || r["prerelease"] == true {
                    continue;
                }
                if let Some(tag) = r["tag_name"].as_str().filter(|t| plain_ref(t)) {
                    out.list.push(Release {
                        tag: tag.to_owned(),
                        published_ms: at,
                    });
                }
            }
            if listed.len() < 100 {
                out.whole = true;
                break;
            }
            if past {
                break;
            }
            past = older;
        }
        out.list
            .sort_by(|a, b| (a.published_ms, &a.tag).cmp(&(b.published_ms, &b.tag)));
        out.list.dedup();
        Ok(out)
    }

    async fn live_deploys(
        &self,
        repo: &str,
        budget: u32,
        query: &DeployQuery,
    ) -> Result<LiveRead, SourceError> {
        let mut out = LiveRead::default();
        if budget == 0 {
            return Ok(out);
        }
        // A failure that is not a rate limit ends the read but keeps the
        // count of what it spent, so the caller charges for it.
        macro_rules! fail {
            ($e:expr) => {
                match $e {
                    Ok(v) => v,
                    Err(e) => match SourceError::from(e) {
                        e @ SourceError::RateLimited { .. } => return Err(e),
                        e => {
                            out.failed = Some(e.to_string());
                            return Ok(out);
                        }
                    },
                }
            };
        }
        let url = format!("{}/repos/{repo}/deployments?per_page=100", self.api);
        out.used = 1;
        let res = fail!(self.call(Req::get(url)).await);
        match res.status {
            200 => {}
            404 => return Ok(out),
            s => {
                out.failed = Some(format!("GitHub answered {s} for the deployments of {repo}"));
                return Ok(out);
            }
        }
        // Newest first; each environment keeps its deployments in that order.
        struct Env {
            name: String,
            production: bool,
            list: Vec<(u64, String)>,
        }
        let mut envs: Vec<Env> = Vec::new();
        for d in res.body.as_array().into_iter().flatten() {
            let (Some(env), Some(id), Some(sha)) = (
                d["environment"].as_str(),
                d["id"].as_u64(),
                d["sha"].as_str(),
            ) else {
                continue;
            };
            // A preview environment per pull request would push the real
            // ones out of the cap, and one shared between branches shows
            // another branch's commit.
            if !env_ok(env)
                || !sha_ok(sha)
                || d["transient_environment"].as_bool() == Some(true)
                || (!query.only.is_empty() && !query.only.iter().any(|o| o == env))
            {
                continue;
            }
            match envs.iter().position(|e| e.name == env) {
                Some(i) => envs[i].list.push((id, sha.to_owned())),
                None => envs.push(Env {
                    name: env.to_owned(),
                    production: d["production_environment"].as_bool() == Some(true),
                    list: vec![(id, sha.to_owned())],
                }),
            }
        }
        // Production first; the sort is stable, so each group stays in the
        // order of its newest deployment.
        envs.sort_by_key(|e| !e.production);
        envs.truncate(MAX_DEPLOY_ENVS);
        'envs: for Env {
            name: env, list, ..
        } in envs
        {
            let newest = list[0].0;
            if let Some((id, sha)) = query.known.get(&env)
                && *id == newest
            {
                out.live.push(LiveDeploy {
                    env,
                    sha: sha.clone(),
                    newest,
                    settled: true,
                });
                continue;
            }
            let mut newest_final = false;
            for (i, (id, sha)) in list.into_iter().take(DEPLOY_STATUS_READS).enumerate() {
                if out.used >= budget {
                    break 'envs;
                }
                out.used += 1;
                let url = format!(
                    "{}/repos/{repo}/deployments/{id}/statuses?per_page=1",
                    self.api
                );
                let res = fail!(self.call(Req::get(url)).await);
                match res.status {
                    200 => {}
                    404 => continue,
                    s => {
                        out.failed = Some(format!(
                            "GitHub answered {s} for the statuses of a deployment in {repo}"
                        ));
                        return Ok(out);
                    }
                }
                // The latest status says what the deployment is now: an
                // inactive one was replaced, a failed one never ran, and a
                // pending one is not live yet. Each sends us to the one before.
                let state = res.body[0]["state"].as_str();
                if i == 0 {
                    // A final status of the newest deployment does not change
                    // while it stays the newest; a pending one may yet go live.
                    newest_final =
                        matches!(state, Some("success" | "failure" | "error" | "inactive"));
                }
                if state == Some("success") {
                    out.live.push(LiveDeploy {
                        env,
                        sha,
                        newest,
                        settled: newest_final,
                    });
                    continue 'envs;
                }
            }
        }
        Ok(out)
    }

    async fn reverts(&self, repo: &str) -> Result<Vec<RevertPr>, SourceError> {
        let url = format!(
            "{}/repos/{repo}/pulls?state=closed&sort=updated&direction=desc&per_page=100",
            self.api
        );
        let res = self.call(Req::get(url)).await?;
        match res.status {
            200 => {}
            404 => return Ok(Vec::new()),
            s => {
                return Err(
                    anyhow!("GitHub answered {s} for the closed requests of {repo}").into(),
                );
            }
        }
        let mut out = Vec::new();
        let mut lookups = 0;
        for pull in res.body.as_array().into_iter().flatten() {
            // Only a merge into the default branch undoes anything.
            if !merged_into_default(pull) {
                continue;
            }
            let (Some(n), Some(body)) = (pull["number"].as_u64(), pull["body"].as_str()) else {
                continue;
            };
            let mut named = reverted_by(repo, body);
            // `git revert` writes the commit it undoes, not the request: ask
            // GitHub which merged request brought that commit in.
            for sha in reverted_commits(body) {
                if lookups == MAX_REVERT_LOOKUPS {
                    break;
                }
                lookups += 1;
                if let Some(i) = self.request_of(repo, &sha).await?
                    && !named.contains(&i)
                {
                    named.push(i);
                }
            }
            for reverts in named {
                if reverts.number != n {
                    out.push(RevertPr {
                        pr: format!("{repo}#{n}"),
                        reverts,
                    });
                }
            }
        }
        Ok(out)
    }

    async fn contains(&self, repo: &str, tag: &str, sha: &str) -> Result<bool, SourceError> {
        Ok(self.compare(repo, tag, sha).await? == Compared::Contains)
    }

    async fn compare(&self, repo: &str, tag: &str, sha: &str) -> Result<Compared, SourceError> {
        if !plain_ref(tag) || !plain_ref(sha) {
            return Ok(Compared::Without);
        }
        // One commit per page: only the status is read.
        let url = format!("{}/repos/{repo}/compare/{sha}...{tag}?per_page=1", self.api);
        let res = self.call(Req::get(url)).await?;
        match res.status {
            // `behind` and `diverged` are both a tag without the commit: a
            // diverged one is running without the merge, whatever else it has.
            200 => Ok(match res.body["status"].as_str() {
                Some("ahead" | "identical") => Compared::Contains,
                _ => Compared::Without,
            }),
            // GitHub does not have the commit or the tag (a force-push, a
            // deleted branch, a repo it cannot read): it says nothing about
            // whether the tag has the commit.
            404 => Ok(Compared::Unknown),
            s => Err(anyhow!("GitHub answered {s} comparing {sha} with {tag} in {repo}").into()),
        }
    }

    /// The request's base branch from the pull request, then where `head`
    /// left it from the compare's `merge_base_commit`: two requests.
    async fn merge_base(&self, pr: &IssueRef, head: &str) -> Result<Option<String>, SourceError> {
        let repo = &pr.repo;
        let url = format!("{}/repos/{repo}/pulls/{}", self.api, pr.number);
        let res = self.call(Req::get(url)).await?;
        if res.status != 200 {
            return Ok(None);
        }
        let Some(base) = res.body["base"]["ref"].as_str().filter(|b| plain_ref(b)) else {
            return Ok(None);
        };
        if !plain_ref(head) {
            return Ok(None);
        }
        let url = format!(
            "{}/repos/{repo}/compare/{base}...{head}?per_page=1",
            self.api
        );
        let res = self.call(Req::get(url)).await?;
        if res.status != 200 {
            return Ok(None);
        }
        Ok(res.body["merge_base_commit"]["sha"]
            .as_str()
            .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_ascii_lowercase))
    }
}

/// How many deployments of one environment the deploy read looks at, newest
/// first, for the one that is live.
const DEPLOY_STATUS_READS: usize = 3;

/// Commits one reverts read looks up, so a burst of `git revert`s costs a
/// bounded number of calls; the rest are read on a later poll.
const MAX_REVERT_LOOKUPS: usize = 5;

/// Whether a pull request merged into its repo's default branch.
fn merged_into_default(pull: &Value) -> bool {
    !pull["merged_at"].is_null()
        && pull["base"]["ref"].as_str().is_some()
        && pull["base"]["ref"] == pull["base"]["repo"]["default_branch"]
}

/// The commits a revert's body names in the words `git revert` writes: a
/// line `This reverts commit <sha>.` with the full 40-digit hash. Lines
/// inside a fenced code block are quoted text, not claims.
pub(crate) fn reverted_commits(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut fenced = false;
    for line in body.lines() {
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let Some(rest) = line.strip_prefix("This reverts commit ") else {
            continue;
        };
        let sha = rest.trim().trim_end_matches('.');
        if sha.len() == 40
            && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && !out.iter().any(|s| s == sha)
        {
            out.push(sha.to_owned());
        }
    }
    out
}

/// The requests a revert's body names, in the words GitHub's Revert button
/// writes: a line that is exactly `Reverts owner/repo#N` or `Reverts #N` for
/// this repo, with at most a final period. A batch revert has one line per
/// request. Lines inside a fenced code block are quoted text, not claims.
pub(crate) fn reverted_by(repo: &str, body: &str) -> Vec<IssueRef> {
    let mut out: Vec<IssueRef> = Vec::new();
    let mut fence: Option<char> = None;
    for line in body.lines() {
        let line = line.trim();
        let mark = ["```", "~~~"]
            .iter()
            .find(|f| line.starts_with(**f))
            .and_then(|f| f.chars().next());
        match (fence, mark) {
            (None, Some(c)) => {
                fence = Some(c);
                continue;
            }
            (Some(open), Some(c)) if open == c => {
                fence = None;
                continue;
            }
            (Some(_), _) => continue,
            _ => {}
        }
        let Some(named) = line.strip_prefix("Reverts ") else {
            continue;
        };
        let named = named.trim();
        let named = named.strip_suffix('.').unwrap_or(named);
        let Some((r, digits)) = named.split_once('#') else {
            continue;
        };
        if !(r.is_empty() || r.eq_ignore_ascii_case(repo))
            || digits.is_empty()
            || !digits.bytes().all(|b| b.is_ascii_digit())
        {
            continue;
        }
        if let Some(i) = IssueRef::parse(&format!("{repo}#{digits}"))
            && !out.contains(&i)
        {
            out.push(i);
        }
    }
    out
}

/// A tag or commit that can go into a URL path as it is.
pub(crate) fn plain_ref(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+' | b'/'))
}

/// Whether `x`, a review or a comment, is from a person with write access to
/// the repo who is not the request's author, a bot or one of ours: the only
/// words that count toward a retro.
fn counted_voice(x: &Value, author: &str, own: &[String]) -> bool {
    let who = x["user"]["login"].as_str().unwrap_or_default();
    matches!(
        x["author_association"].as_str(),
        Some("OWNER" | "MEMBER" | "COLLABORATOR")
    ) && !who.is_empty()
        && !who.eq_ignore_ascii_case(author)
        && x["user"]["type"].as_str() != Some("Bot")
        && !own.iter().any(|o| o.eq_ignore_ascii_case(who))
}

/// A comment's text cut to the record's bound, on a character boundary.
fn comment_body(s: &str) -> String {
    let max = kbl_core::work::MAX_REVIEW_COMMENT_BODY;
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

/// A comment's file as the record takes it: already plain, or none.
fn comment_path(p: Option<&str>) -> Option<String> {
    let p = p?;
    (p.len() <= kbl_core::work::MAX_REVIEW_COMMENT_PATH
        && !p.ends_with('/')
        && kbl_core::overlap::normalise(p).as_deref() == Some(p))
    .then(|| p.to_owned())
}

/// The bodies of reviews that asked for changes or commented, from people
/// whose words count, as review comments with no file. The id is the
/// review's, marked apart from inline comments'.
fn review_bodies(reviews: &Value, author: &str, own: &[String]) -> Vec<ReviewComment> {
    reviews
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| matches!(r["state"].as_str(), Some("CHANGES_REQUESTED" | "COMMENTED")))
        .filter(|r| counted_voice(r, author, own))
        .filter_map(|r| {
            let body = r["body"].as_str().filter(|b| !b.trim().is_empty())?;
            Some(ReviewComment {
                id: format!("review-{}", r["id"].as_u64()?),
                path: None,
                line: None,
                body: comment_body(body),
                at_ms: r["submitted_at"]
                    .as_str()
                    .and_then(parse_utc_ms)
                    .unwrap_or(0),
            })
        })
        .collect()
}

/// The review state from a pull request's reviews: each reviewer's latest
/// verdict counts, and only from people with write access to the repo.
fn review_state(reviews: &Value, author: &str, asked: bool) -> PrReview {
    let mut latest: BTreeMap<String, &str> = BTreeMap::new();
    for r in reviews.as_array().into_iter().flatten() {
        let who = r["user"]["login"].as_str().unwrap_or_default();
        let may = matches!(
            r["author_association"].as_str(),
            Some("OWNER" | "MEMBER" | "COLLABORATOR")
        );
        if !may || who.eq_ignore_ascii_case(author) {
            continue;
        }
        match r["state"].as_str() {
            Some(v @ ("APPROVED" | "CHANGES_REQUESTED")) => {
                latest.insert(who.to_ascii_lowercase(), v);
            }
            // A dismissed review no longer counts; a comment changes nothing.
            Some("DISMISSED") => {
                latest.remove(&who.to_ascii_lowercase());
            }
            _ => {}
        }
    }
    if latest.values().any(|v| *v == "CHANGES_REQUESTED") {
        PrReview::ChangesRequested
    } else if latest.values().any(|v| *v == "APPROVED") {
        PrReview::Approved
    } else if asked {
        PrReview::Requested
    } else {
        PrReview::Unreviewed
    }
}

/// The names in a list of `{ "context": name }` objects.
fn check_contexts(list: &Value) -> impl Iterator<Item = &str> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["context"].as_str())
}

enum Outcome {
    Pass,
    Fail,
    Pending,
}

/// One check on a head commit: its name, outcome, link, and whether it ran
/// the code (a skipped or neutral run did not).
struct Counted {
    name: String,
    outcome: Outcome,
    url: String,
    ran: bool,
    /// When a check run started and completed, in milliseconds.
    started: Option<u64>,
    completed: Option<u64>,
}

impl Counted {
    fn failed(&self) -> bool {
        matches!(self.outcome, Outcome::Fail)
    }

    /// Whether this failure was over before `later` began in the same
    /// workflow run. A job that waits for others and fails with them (`needs`
    /// with `if: always()`) began after them; GitHub does not say which jobs
    /// it waited for.
    fn failed_before(&self, later: &Counted) -> bool {
        let run = |c: &Counted| {
            let (run, _) = c.url.split_once("/job/")?;
            run.contains("/actions/runs/").then(|| run.to_owned())
        };
        let in_order = match (self.completed, later.started) {
            (Some(done), Some(began)) => done <= began,
            _ => false,
        };
        self.failed() && in_order && run(self).is_some_and(|r| run(later) == Some(r))
    }
}

/// What the checks on a head commit say.
struct ChecksRead {
    checks: PrChecks,
    /// The check to look at first when red.
    failing: Option<FailedCheck>,
    /// Every job behind the red, sorted, up to the record's bound.
    jobs: Vec<String>,
    /// Every counted check has a result.
    settled: bool,
}

/// The check runs and commit statuses on the head commit that count, the ones
/// that do not, and whether the listing alone keeps it pending. Only the
/// `required` names count when they are known; a required check not seen keeps
/// it pending, and so does a listing longer than what was read.
fn counted_checks(
    runs: Option<&Value>,
    statuses: Option<&Value>,
    own: &[String],
    required: Option<&Vec<String>>,
) -> (Vec<Counted>, Vec<Counted>, bool) {
    // An empty list means no check is required by name, so every check counts.
    let required = required.filter(|r| !r.is_empty());
    let list = runs
        .and_then(|r| r["check_runs"].as_array())
        .cloned()
        .unwrap_or_default();
    let mut results: Vec<Counted> = Vec::new();
    for r in &list {
        // Only an App writes check runs. One run by our own App (`<slug>[bot]` in
        // `own_logins`) is skipped like our own status below.
        let app = r["app"]["slug"].as_str().unwrap_or_default();
        if !app.is_empty()
            && own
                .iter()
                .any(|o| o.eq_ignore_ascii_case(&format!("{app}[bot]")))
        {
            continue;
        }
        let conclusion = r["conclusion"].as_str();
        let outcome = match conclusion {
            Some("failure" | "timed_out" | "action_required" | "startup_failure") => Outcome::Fail,
            Some("success" | "neutral" | "skipped") => Outcome::Pass,
            // Queued, running or cancelled: not green yet.
            _ => Outcome::Pending,
        };
        results.push(Counted {
            name: r["name"].as_str().unwrap_or_default().to_owned(),
            outcome,
            url: r["html_url"].as_str().unwrap_or_default().to_owned(),
            ran: !matches!(conclusion, Some("neutral" | "skipped")),
            started: r["started_at"].as_str().and_then(parse_utc_ms),
            completed: r["completed_at"].as_str().and_then(parse_utc_ms),
        });
    }
    for st in statuses
        .and_then(|s| s["statuses"].as_array())
        .into_iter()
        .flatten()
    {
        // A status our own credential wrote says nothing about the code: an
        // agent that can reach it could forge a green one.
        let by = st["creator"]["login"].as_str().unwrap_or_default();
        if own.iter().any(|o| o.eq_ignore_ascii_case(by)) {
            continue;
        }
        let outcome = match st["state"].as_str() {
            Some("success") => Outcome::Pass,
            Some("failure" | "error") => Outcome::Fail,
            _ => Outcome::Pending,
        };
        results.push(Counted {
            name: st["context"].as_str().unwrap_or_default().to_owned(),
            outcome,
            url: st["target_url"].as_str().unwrap_or_default().to_owned(),
            ran: true,
            started: None,
            completed: None,
        });
    }
    let (results, others): (Vec<_>, Vec<_>) = results
        .into_iter()
        .partition(|c| required.is_none_or(|req| req.contains(&c.name)));
    // A listing that failed, or is longer than what was read, cannot show green.
    let mut pending = runs
        .is_none_or(|r| r["total_count"].as_u64().unwrap_or(0) > list.len() as u64)
        || statuses.is_none_or(|s| s["incomplete"].as_bool().unwrap_or(false));
    if let Some(req) = required {
        pending |= req.iter().any(|n| !results.iter().any(|c| c.name == *n));
    }
    (results, others, pending)
}

/// Each counted check's result on the head commit, once every one of them has
/// one: evidence KBL keeps that the author did not produce. None while any is
/// pending, when none counts, or past the record's bound. The checks that are
/// not required follow as far as the bound allows, unless they failed or have
/// no result: a rule may name one that passed, and one that failed does not
/// make the head red. A skipped or neutral check is `not_run`, never a pass.
/// Sorted by name, so the same results read the same each poll.
fn check_evidence(
    runs: Option<&Value>,
    statuses: Option<&Value>,
    own: &[String],
    required: Option<&Vec<String>>,
) -> Option<Vec<CheckRun>> {
    let (mut counted, mut others, pending) = counted_checks(runs, statuses, own, required);
    // A revert check is named after its test, so no protection rule can list
    // it: the tracker still needs its result, a failed one too.
    let (reverts, rest) = others
        .into_iter()
        .partition(|c: &Counted| c.name.starts_with(REVERT_CHECK_PREFIX));
    others = rest;
    counted.extend::<Vec<_>>(reverts);
    if pending
        || counted.is_empty()
        || counted.len() > MAX_EVIDENCE_CHECKS
        || counted
            .iter()
            .any(|c| matches!(c.outcome, Outcome::Pending))
    {
        return None;
    }
    others.retain(|c| matches!(c.outcome, Outcome::Pass));
    others.sort_by(|a, b| a.name.cmp(&b.name).then(a.url.cmp(&b.url)));
    others.truncate(MAX_EVIDENCE_CHECKS - counted.len());
    counted.extend(others);
    let mut checks: Vec<CheckRun> = counted
        .into_iter()
        .filter(|c| !c.name.is_empty())
        .map(|c| CheckRun {
            name: cut_bytes(&c.name, MAX_CHECK_NAME),
            result: match (c.outcome, c.ran) {
                (Outcome::Fail, _) => CheckResult::Failed,
                (_, false) => CheckResult::NotRun,
                _ => CheckResult::Passed,
            },
            // A link cut short leads nowhere, so a long one is left out.
            url: if c.url.len() <= MAX_CHECK_URL {
                c.url
            } else {
                String::new()
            },
        })
        .collect();
    checks.sort_by(|a, b| a.name.cmp(&b.name).then(a.url.cmp(&b.url)));
    checks.dedup();
    (!checks.is_empty()).then_some(checks)
}

/// Green, pending or red from the check runs and commit statuses on the head
/// commit. Only the `required` names count when they are known, and one with
/// no result yet keeps the request pending. A listing longer than what was
/// read is pending too, since green cannot be shown.
///
/// A required check may only sum up other jobs, so the failure is told by the
/// jobs behind it: the counted checks that failed, and every job of the same
/// workflow run that had failed before one of them began.
fn check_state(
    runs: Option<&Value>,
    statuses: Option<&Value>,
    own: &[String],
    required: Option<&Vec<String>>,
) -> ChecksRead {
    let (counted, others, unread) = counted_checks(runs, statuses, own, required);
    let pending = unread
        || counted
            .iter()
            .any(|c| matches!(c.outcome, Outcome::Pending));
    let mut failed: Vec<&Counted> = counted.iter().filter(|c| c.failed()).collect();
    let behind: Vec<&Counted> = others
        .iter()
        .filter(|o| failed.iter().any(|c| o.failed_before(c)))
        .collect();
    failed.extend(behind);
    // The first by name of those no other failure came before, so the same
    // failure reads the same each poll.
    let failing = failed
        .iter()
        .filter(|c| !failed.iter().any(|o| o.failed_before(c)))
        .map(|c| FailedCheck {
            name: cut_bytes(&c.name, MAX_CHECK_NAME),
            url: cut_bytes(&c.url, MAX_CHECK_URL),
        })
        .min_by(|a, b| a.name.cmp(&b.name));
    let names: BTreeSet<String> = failed
        .iter()
        .filter(|c| !c.name.is_empty())
        .map(|c| cut_bytes(&c.name, MAX_CHECK_NAME))
        .collect();
    let checks = if failing.is_some() {
        PrChecks::Red
    } else if counted.is_empty() && !pending {
        PrChecks::NoChecks
    } else if pending {
        PrChecks::Pending
    } else {
        PrChecks::Green
    };
    ChecksRead {
        checks,
        failing,
        jobs: names.into_iter().take(MAX_FAILED_JOBS).collect(),
        settled: !pending,
    }
}

/// The output of the check `check_state` chose as failing, which flake
/// patterns match: a check run's title, summary and text, or a status's
/// description.
fn failing_output(runs: Option<&Value>, statuses: Option<&Value>, f: &FailedCheck) -> String {
    let same = |name: &str, url: &str| {
        cut_bytes(name, MAX_CHECK_NAME) == f.name && cut_bytes(url, MAX_CHECK_URL) == f.url
    };
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    for r in runs
        .and_then(|r| r["check_runs"].as_array())
        .into_iter()
        .flatten()
    {
        if same(&text(&r["name"]), &text(&r["html_url"])) {
            let o = &r["output"];
            return [text(&o["title"]), text(&o["summary"]), text(&o["text"])].join("\n");
        }
    }
    statuses
        .and_then(|s| s["statuses"].as_array())
        .into_iter()
        .flatten()
        .find(|st| same(&text(&st["context"]), &text(&st["target_url"])))
        .map(|st| text(&st["description"]))
        .unwrap_or_default()
}

/// The workflow run of an Actions job link in `repo`, such as
/// `https://github.com/{repo}/actions/runs/{run}/job/{job}`. Any other link
/// (a commit status, another App's check) is not one ingest can re-run.
fn actions_run(repo: &str, url: &str) -> Option<u64> {
    actions_link(repo, url).map(|(run, _)| run)
}

/// The job of an Actions job link in `repo`, whose log ingest can read.
fn actions_job(repo: &str, url: &str) -> Option<u64> {
    actions_link(repo, url).map(|(_, job)| job)
}

fn actions_link(repo: &str, url: &str) -> Option<(u64, u64)> {
    let at = format!("/{}/actions/runs/", repo.to_ascii_lowercase());
    let start = url.to_ascii_lowercase().find(&at)? + at.len();
    let (run, job) = url.get(start..)?.split_once("/job/")?;
    let job = job.split(['?', '#']).next()?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !(digits(run) && digits(job)) {
        return None;
    }
    Some((run.parse().ok()?, job.parse().ok()?))
}

/// Milliseconds since the epoch from `YYYY-MM-DDTHH:MM:SSZ`, as GitHub writes times.
pub(crate) fn parse_utc_ms(t: &str) -> Option<u64> {
    let b = t.as_bytes();
    if b.len() != 20 || b[19] != b'Z' || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| t.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (h, mi, s) = (n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    // Days from the civil date (proleptic Gregorian).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(((days * 24 + h) * 60 + mi) * 60 + s)
        .ok()
        .map(|x| x * 1000)
}

pub(crate) fn cut_bytes(s: &str, max: usize) -> String {
    let mut end = max.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}
impl<T: Transport> Github<T> {
    /// The raw text of the file at `segments` in `repo` at `reference`, if it
    /// is a file of at most `max` bytes of UTF-8. The caller checks the repo,
    /// the segments and the reference.
    async fn read_raw(
        &self,
        repo: &str,
        segments: &[&str],
        reference: &str,
        max: usize,
    ) -> Result<FileRead, SourceError> {
        let encoded: Vec<String> = segments.iter().map(|s| percent_encode(s)).collect();
        let url = format!(
            "{}/repos/{repo}/contents/{}?ref={reference}",
            self.api,
            encoded.join("/")
        );
        let res = self.call(Req::file(url, max)).await?;
        let raw = res
            .headers
            .get("content-type")
            .is_some_and(|t| t.contains("raw"));
        Ok(match (res.status, res.body.as_str()) {
            (200, Some(text)) if raw && text.len() <= max => FileRead::Text(text.to_owned()),
            (413, _) => FileRead::TooLarge,
            (415, _) => FileRead::NotText,
            // A directory, a symlink or a submodule answers 200 with JSON rather than raw text.
            (200, _) => FileRead::NotText,
            _ => FileRead::Missing,
        })
    }
}

/// The most entries of one directory [`Github::list_dir`] takes.
const MAX_DIR_ENTRIES: usize = 1000;

/// `s` with everything but letters, digits and `-._~` as `%XX`.
fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn rate_limit_wait(res: &Res) -> Option<Duration> {
    let num = |k: &str| {
        res.headers
            .get(k)
            .and_then(|v| v.trim().parse::<u64>().ok())
    };
    if let Some(s) = num("retry-after") {
        return Some(Duration::from_secs(s.max(1)).min(MAX_WAIT));
    }
    if num("x-ratelimit-remaining") == Some(0) {
        let wait = num("x-ratelimit-reset").map_or(SECONDARY_WAIT, |reset| {
            Duration::from_secs(reset.saturating_sub(epoch()) + 1)
        });
        return Some(wait.min(MAX_WAIT));
    }
    // GitHub's secondary limits answer 403 or 429 with only a message. It
    // asks for at least a minute.
    if matches!(res.status, 403 | 429) {
        let message = res.body["message"].as_str().unwrap_or_default();
        let message = message.to_ascii_lowercase();
        if message.contains("rate limit") || message.contains("abuse") {
            return Some(SECONDARY_WAIT.min(MAX_WAIT));
        }
    }
    None
}

fn epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The `rel="next"` target of a `Link` header.
fn next_link(header: &str) -> Option<String> {
    header.split(',').find_map(|part| {
        let (url, rel) = part.split_once(';')?;
        rel.contains("rel=\"next\"").then(|| {
            url.trim()
                .trim_start_matches('<')
                .trim_end_matches('>')
                .to_owned()
        })
    })
}

/// The page number of a `Link` header's `rel="last"` entry.
fn last_page(header: &str) -> Option<usize> {
    header.split(',').find_map(|part| {
        let (url, rel) = part.split_once(';')?;
        rel.contains("rel=\"last\"").then_some(())?;
        let query = url.split_once('?')?.1.trim_end_matches('>');
        query
            .split('&')
            .find_map(|kv| kv.strip_prefix("page=")?.parse().ok())
    })
}

/// `owner/repo#n` from a path like `/repos/owner/repo/issues/n`.
fn issue_path(location: &str) -> Option<IssueRef> {
    let (_, rest) = location.split_once("/repos/")?;
    let mut parts = rest.split('/');
    let (owner, repo, kind, n) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    (kind == "issues").then_some(())?;
    Some(IssueRef::new(&format!("{owner}/{repo}"), n.parse().ok()?))
}

fn parse_issue(repo: &str, raw: &Value) -> anyhow::Result<Issue> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let number = raw["number"].as_u64().context("an issue has no number")?;
    let closed = (raw["state"] == "closed").then(|| match raw["state_reason"].as_str() {
        // No reason is how GitHub records issues closed before it kept one,
        // and a plain close is a completion.
        Some("completed") | None => Closed::Completed,
        // Not planned, a duplicate, or a reason this version does not know:
        // dropped is the reading that stops dependents instead of freeing them.
        Some(_) => Closed::Dropped,
    });
    let names = |v: &Value, field: &str| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().or_else(|| x[field].as_str()).map(str::to_owned))
            .collect()
    };
    Ok(Issue {
        id: IssueRef::new(repo, number),
        title: text(&raw["title"]),
        body: text(&raw["body"]),
        closed,
        labels: names(&raw["labels"], "name"),
        milestone: raw["milestone"]["title"].as_str().map(str::to_owned),
        assignees: names(&raw["assignees"], "login"),
        kind: raw["type"]["name"].as_str().map(str::to_owned),
        author: text(&raw["user"]["login"]),
        url: text(&raw["html_url"]),
        updated_at: text(&raw["updated_at"]),
        priority: None,
        components: Vec::new(),
        scopes: Vec::new(),
    })
}

/// Adds a listed comment to `thread` with the facts a command needs.
fn note_comment(thread: &mut Thread, raw: &Value, c: Comment) {
    if let Some(at) = raw["created_at"].as_str() {
        thread.created.insert(c.id, at.to_owned());
    }
    if let Some(user) = raw["user"]["id"].as_u64() {
        thread.authors.insert(c.id, user);
    }
    thread.comments.push(c);
}

fn parse_comment(repo: &str, raw: &Value) -> anyhow::Result<Comment> {
    let number = raw["issue_url"]
        .as_str()
        .and_then(|u| u.rsplit('/').next())
        .and_then(|n| n.parse().ok())
        .context("a comment names no issue")?;
    Ok(Comment {
        id: raw["id"].as_u64().context("a comment has no id")?,
        issue: IssueRef::new(repo, number),
        author: raw["user"]["login"].as_str().unwrap_or_default().to_owned(),
        body: raw["body"].as_str().unwrap_or_default().to_owned(),
        updated_at: raw["updated_at"].as_str().unwrap_or_default().to_owned(),
    })
}

#[cfg(test)]
mod tests;
