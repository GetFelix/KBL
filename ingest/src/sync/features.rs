//! Feature spaces upstream: copy each published spec commit into the
//! tracker, and turn comments that someone with write access marked into
//! proposals for a decider. Ingest never writes a ruling, and everything it
//! reads is bounded before it is sent (docs/design/feature-spaces.md).

use std::collections::{BTreeSet, HashSet};

use kbl_core::artifact::ArtifactId;
use kbl_core::callgraph::{IndexCode, MAX_INDEX_BYTES};
use kbl_core::doc_read::{MAX_DOC_BYTES, ReadCode, summarize};
use kbl_core::work::{MAX_OPEN_UPSTREAM_PROPOSALS, WorkRecord};
use kbl_core::work::{MAX_RULING_TEXT, MAX_RULING_TITLE, MAX_SPEC_BYTES, Source, SourceChange};

use super::Ingest;
use super::Poll;
use crate::github::cut_bytes;
use crate::source::{
    Comment, Decided, FileRead, IssueRef, Source as Upstream, SourceError, Thread,
};
use crate::tracker_api::{
    Appended, DecideRelay, FeatureQuery, ProofRelay, Relayed, Tracker, UpFeature, UpWriteBack,
};

/// Features read in one poll. The tracker pages them from where the last poll
/// stopped and wraps, so every open feature is read within ceil(n / this) polls.
const MAX_FEATURES_PER_POLL: usize = 50;
/// New proposals one feature takes in one poll.
pub(super) const NEW_PER_FEATURE: usize = 5;
/// New proposals one repo takes in one poll, so a noisy repo leaves room for the others.
pub(super) const NEW_PER_REPO: usize = 20;
/// New proposals a poll makes in all.
const NEW_PER_POLL: usize = 100;
/// Comment commands (`/decide`, a login code) relayed for one feature in one
/// poll, and in all. A command that wrote nothing is not sent again.
const COMMANDS_PER_FEATURE: usize = 5;
const COMMANDS_PER_POLL: usize = 20;
/// Comments remembered as relayed with no effect, before the set starts over.
const MAX_RELAYED: usize = 2000;
/// Comment requests (a page of 100 comments each, plus the few that probe and
/// check) a poll makes across all features, the proposals' listings included.
/// Charged per request: a walk stops when its share runs out.
const PAGES_PER_POLL: usize = 300;
/// Requests the proposals' listing of one feature may make in a poll.
const LISTING_REQUESTS: usize = 32;
/// Requests one feature's command read makes in a poll when it is up to date.
const COMMAND_PAGES: usize = 12;
/// Requests it makes when it is behind: the batch it held last time (read
/// again so the held comments can be dropped) and a new one, about 30 pages
/// each, so a flood of 10 comments a second is kept up with.
const BEHIND_PAGES: usize = 70;
/// Features a poll's page budget is shared among when more than this many
/// remain, so the first of them does not take it all.
const SHARERS: usize = 5;
/// Files a poll reads for docs in all, so a feature with many docs on a busy
/// branch cannot spend the poll's requests. The rest wait for the next poll.
const DOC_READS_PER_POLL: usize = 30;
/// Call-graph files a poll reads in all, each up to 16 MiB. A read of a file
/// for an analysis when no read this run kept its graph counts too. The rest
/// wait for the next poll.
const INDEX_READS_PER_POLL: usize = 4;
/// Polls a head's call-graph file is asked for while it is missing: CI writes
/// it after the push, so the first poll at a new head often finds none. After
/// these, a repo with no index costs nothing until its branch moves.
pub(super) const MISSING_INDEX_TRIES: u32 = 6;
/// Ruling comments one feature gets in one poll.
const WRITEBACKS_PER_FEATURE: usize = 3;
/// Ruling comments one repo gets in one poll, so one busy repo cannot spend
/// the request budget the others need.
const WRITEBACKS_PER_REPO: usize = 5;
/// Ruling comments a poll posts in all.
const WRITEBACKS_PER_POLL: usize = 20;
/// Failed tries at one comment before it is recorded as failed. Each wait is
/// twice as long in polls as the last.
const MAX_DECISION_TRIES: u8 = 4;
/// The most a ruling comment's text may be, in bytes, before the note.
const DECISION_TEXT_CUT: usize = MAX_RULING_TEXT;
/// A comment longer than this is cut. The record limit is 2048 bytes and the
/// tracker cuts secret shapes after, which can only shorten the text.
pub(super) const TEXT_CUT: usize = MAX_RULING_TEXT - 128;
pub(super) const CUT_NOTE: &str = "\n[cut: the comment is longer; the link has the rest]";

/// What one feature's last command read leaves for the next. O(1), whatever
/// the thread holds.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(in crate::sync) struct Pending {
    /// The highest comment held for an author no listing knew yet, and the
    /// snapshot (poll) whose mapping listing held it.
    unmapped: Option<(u64, u64)>,
    /// The last read stopped short of the thread's end.
    cut: bool,
}

/// Comments from accounts the mapping listing does not know. The listing a
/// poll works from is taken before its thread is read, so a mapping made in
/// between is not in it. A later poll's listing is newer than everything an
/// earlier poll read, so it drops, for good, every such comment up to the
/// highest one that poll held.
struct Strangers {
    drop_through: Option<u64>,
    held_max: u64,
}

impl Strangers {
    /// Whether the comment must wait for a newer listing. `real_held` says a
    /// comment that waits for another reason is already ahead of it: holding
    /// this one would be remembered past that.
    fn waits(&mut self, id: u64, real_held: bool) -> bool {
        if self.drop_through.is_some_and(|d| id <= d) {
            return false;
        }
        if !real_held {
            self.held_max = self.held_max.max(id);
        }
        true
    }
}

/// What one poll's code step has done so far, across features.
#[derive(Default)]
struct CodePoll {
    /// Call-graph files read.
    reads: usize,
    /// Repos whose index this poll read: the read now in force, or None when
    /// nothing new was written.
    indexed: std::collections::HashMap<String, Option<(String, String)>>,
    /// Feature and repo pairs analysed.
    analysed: HashSet<(String, String)>,
}

impl<S: Upstream, T: Tracker> Ingest<S, T> {
    /// One pass over the open features of this source: spec copies, then
    /// proposals. A feature whose read fails is left for the next poll; only a
    /// rate limit or a closed fence ends the pass.
    pub(super) async fn features(&self, p: &mut Poll) -> Result<(), SourceError> {
        self.relays.store(0, std::sync::atomic::Ordering::Relaxed);
        self.pages
            .store(PAGES_PER_POLL, std::sync::atomic::Ordering::Relaxed);
        // The listing below is this snapshot's mapping.
        self.snapshot
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // Once per poll, whether or not a feature is visited, so a wait is
        // counted in polls.
        for t in p.state.decisions.values_mut() {
            t.wait = t.wait.saturating_sub(1);
        }
        let query = FeatureQuery {
            source: self.source.name(),
            repos: &self.settings.repos,
            after: p.state.features_after.as_deref(),
            limit: MAX_FEATURES_PER_POLL,
        };
        let listed = match self.tracker.features(&query).await {
            Ok(l) => l,
            Err(e) => {
                eprintln!("kbl-ingest: could not list the features: {e:#}");
                return Ok(());
            }
        };
        let mut made = 0;
        let mut posted = 0;
        let mut writebacks_off = false;
        let mut posted_repo: std::collections::HashMap<String, usize> = Default::default();
        let mut per_repo: std::collections::HashMap<String, usize> = Default::default();
        // The tracker filters too; this keeps a grant the worker lacks out
        // even if an older tracker listed it.
        let page = listed.len();
        let ours = listed
            .into_iter()
            .filter(|f| f.source == self.source.name() && self.settings.repos.contains(&f.repo))
            .take(MAX_FEATURES_PER_POLL)
            .collect::<Vec<_>>();
        let total = ours.len();
        let mut spent = false;
        // The default branch's head, asked once per repo a poll.
        let mut heads: std::collections::HashMap<String, Option<String>> = Default::default();
        let mut doc_reads = 0;
        let mut code = CodePoll::default();
        for (at, f) in ours.into_iter().enumerate() {
            // Out of pages: the next poll starts at this feature, so every
            // feature gets its turn.
            if self.pages_left() < COMMAND_PAGES {
                spent = true;
                break;
            }
            let remaining = total - at;
            for step in [
                Step::Spec,
                Step::Docs,
                Step::Code,
                Step::Proposals,
                Step::Decisions,
            ] {
                let room = NEW_PER_POLL
                    .saturating_sub(made)
                    .min(NEW_PER_REPO.saturating_sub(per_repo.get(&f.repo).copied().unwrap_or(0)));
                let post_room = WRITEBACKS_PER_POLL.saturating_sub(posted).min(
                    WRITEBACKS_PER_REPO
                        .saturating_sub(posted_repo.get(&f.repo).copied().unwrap_or(0)),
                );
                if matches!(step, Step::Decisions) {
                    if writebacks_off {
                        continue;
                    }
                    let (n, halt) = self.post_decisions(p, &f, post_room).await;
                    posted += n;
                    *posted_repo.entry(f.repo.clone()).or_default() += n;
                    match halt {
                        Some(Halt::Poll(e)) => return Err(e),
                        Some(Halt::Writebacks) => writebacks_off = true,
                        None => {}
                    }
                    continue;
                }
                let done = match step {
                    Step::Spec => self.copy_specs(&f).await.map(|()| 0),
                    Step::Docs => self
                        .read_docs(&f, &mut heads, &mut doc_reads)
                        .await
                        .map(|()| 0),
                    Step::Code => self.read_code(&f, &mut heads, &mut code).await.map(|()| 0),
                    _ => self.propose_from_comments(&f, room, remaining).await,
                };
                match done {
                    Ok(n) => {
                        made += n;
                        *per_repo.entry(f.repo.clone()).or_default() += n;
                    }
                    Err(e @ SourceError::RateLimited { .. }) => return Err(e),
                    Err(e) if crate::lease::is_fenced(&e) => return Err(e),
                    Err(e) => eprintln!("kbl-ingest: feature {}: {e}", f.item),
                }
            }
            p.state.features_after = Some(f.item.to_string());
        }
        // Each repo's architecture files, with the heads asked above, then
        // the call graph of one repo that has them, for its drift.
        let read = match self.architecture(&mut heads).await {
            Ok(()) => self.drift_index().await,
            Err(e) => Err(e),
        };
        match read {
            Ok(()) => {}
            Err(e @ SourceError::RateLimited { .. }) => return Err(e),
            Err(e) if crate::lease::is_fenced(&e) => return Err(e),
            Err(e) => eprintln!("kbl-ingest: architecture: {e}"),
        }
        // A short page reached the end of the list: start over next poll.
        if page < MAX_FEATURES_PER_POLL && !spent {
            p.state.features_after = None;
        }
        Ok(())
    }

    pub(super) fn pages_left(&self) -> usize {
        self.pages.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(super) fn spend_pages(&self, n: usize) {
        use std::sync::atomic::Ordering::Relaxed;
        let mut left = self.pages.load(Relaxed);
        while let Err(now) =
            self.pages
                .compare_exchange_weak(left, left.saturating_sub(n), Relaxed, Relaxed)
        {
            left = now;
        }
    }

    /// Stores the file at each published commit that has no copy yet. A file
    /// that is gone, too big or not text leaves the commit without a copy.
    async fn copy_specs(&self, f: &UpFeature) -> Result<(), SourceError> {
        let Some(spec) = &f.spec else {
            return Ok(());
        };
        // The spec's repo is read under the same grant as the feature's.
        if !self.settings.repos.contains(&spec.repo) {
            return Ok(());
        }
        for commit in &f.unfetched {
            let Some(text) = self
                .source
                .file_at(&spec.repo, &spec.path, commit, MAX_SPEC_BYTES)
                .await?
            else {
                continue;
            };
            let digest = self.tracker.put_spec(&text).await?;
            let record = WorkRecord::SpecFetched {
                item: f.item.clone(),
                commit: commit.clone(),
                digest,
            };
            self.send(&record).await?;
        }
        Ok(())
    }

    /// Reads each linked file at the head of its repo's default branch when that
    /// has moved since the last read, and writes what the file says. The head is
    /// a commit on the default branch and never a pull request's, so a branch
    /// cannot put its own text into the summary. A file that cannot be read as
    /// text or is over a limit is recorded with a code, once per commit.
    ///
    /// The pull requests the docs were saved to are read first, so a merge is in
    /// the log before the read of the commit it made, and the editor can tell
    /// when the published text has caught up with it.
    async fn read_docs(
        &self,
        f: &UpFeature,
        heads: &mut std::collections::HashMap<String, Option<String>>,
        reads: &mut usize,
    ) -> Result<(), SourceError> {
        self.read_doc_prs(f, reads).await?;
        for doc in &f.docs {
            if *reads >= DOC_READS_PER_POLL || self.pages_left() < 2 {
                break;
            }
            // Under the same grant as the feature's own repo.
            if !self.settings.repos.contains(&doc.repo) {
                continue;
            }
            let Some(head) = self.head_of(&doc.repo, heads).await? else {
                continue;
            };
            if doc.read_commit.as_deref() == Some(&head)
                || doc.error_commit.as_deref() == Some(&head)
            {
                continue;
            }
            *reads += 1;
            self.spend_pages(1);
            let read = self
                .source
                .read_file(&doc.repo, &doc.path, &head, MAX_DOC_BYTES)
                .await?;
            let record = match read {
                FileRead::Missing => doc_read(f, doc.a, &head, None, 0, Err(ReadCode::NotFound)),
                FileRead::TooLarge => doc_read(f, doc.a, &head, None, 0, Err(ReadCode::TooLarge)),
                FileRead::NotText => doc_read(f, doc.a, &head, None, 0, Err(ReadCode::NotText)),
                FileRead::Text(text) => {
                    let bytes = text.as_bytes();
                    let digest = Some(ArtifactId::of(bytes).as_str().to_owned());
                    let found = summarize(doc.kind, &doc.path, bytes);
                    let good = found.is_ok();
                    let record = doc_read(f, doc.a, &head, digest, bytes.len() as u64, found);
                    self.send(&record).await?;
                    // The copy goes after the read, since the tracker stores only text a
                    // recorded read names. A failed copy leaves the editor to open a file
                    // from the person's computer until the next read stores one.
                    if good && let Err(e) = self.tracker.put_doc(&text).await {
                        eprintln!("kbl-ingest: feature {} doc {}: {e:#}", f.item, doc.a);
                    }
                    continue;
                }
            };
            self.send(&record).await?;
        }
        Ok(())
    }

    /// Reads the pull request each doc was last saved to, while the log does
    /// not hold it merged or closed, and writes its phase when that changed,
    /// so the editor can say a pull request merged or closed and a save
    /// opens a new one.
    async fn read_doc_prs(&self, f: &UpFeature, reads: &mut usize) -> Result<(), SourceError> {
        for doc in &f.docs {
            let Some(held) = &doc.pr else { continue };
            if *reads >= DOC_READS_PER_POLL || self.pages_left() < 2 {
                break;
            }
            // Only a pull request in the doc's own repo, under the feature's grant.
            let Some(id) = pr_of(&held.url).filter(|id| id.repo.eq_ignore_ascii_case(&doc.repo))
            else {
                continue;
            };
            if !self.settings.repos.contains(&doc.repo) {
                continue;
            }
            *reads += 1;
            self.spend_pages(1);
            let Some((phase, merged)) = self.source.pull_phase(&id).await? else {
                continue;
            };
            if held.phase == Some(phase) && merged.is_none() {
                continue;
            }
            let record = WorkRecord::DocPrRead {
                item: f.item.clone(),
                a: doc.a,
                pr: held.url.clone(),
                phase,
                merged,
            };
            self.send(&record).await?;
        }
        Ok(())
    }

    /// The default branch's head of `repo`, asked once per repo a poll.
    pub(super) async fn head_of(
        &self,
        repo: &str,
        heads: &mut std::collections::HashMap<String, Option<String>>,
    ) -> Result<Option<String>, SourceError> {
        if let Some(h) = heads.get(repo) {
            return Ok(h.clone());
        }
        self.spend_pages(2);
        let h = self.source.default_head(repo).await?;
        heads.insert(repo.to_owned(), h.clone());
        Ok(h)
    }

    /// Reads the call graph CI wrote for the head of each repo the feature's
    /// code is in, when the log has no read of that head, and writes
    /// `code_index_read`. Then, for each repo with code links whose analysis
    /// is not current, runs the edge function `kbl-tool code-edges` runs,
    /// stores the slice and writes `code_analysis_read`
    /// (docs/design/spec-editor.md#call-graph).
    async fn read_code(
        &self,
        f: &UpFeature,
        heads: &mut std::collections::HashMap<String, Option<String>>,
        poll: &mut CodePoll,
    ) -> Result<(), SourceError> {
        for work in &f.code {
            // Under the same grant as the feature's own repo.
            if !self.settings.repos.contains(&work.repo) {
                continue;
            }
            let index = self.read_index(work, heads, poll).await?;
            let fresh = poll.indexed.contains_key(&work.repo);
            if work.links.links.is_empty() || (work.analysed && !fresh) {
                continue;
            }
            let Some((commit, digest)) = index else {
                continue;
            };
            if !poll
                .analysed
                .insert((f.item.to_string(), work.repo.clone()))
            {
                continue;
            }
            let Some(graph) = self.graph_of(&work.repo, &commit, &digest, poll).await? else {
                continue;
            };
            let analysis = kbl_core::callgraph::analyse(&graph, &digest, &work.links);
            let slice = match self.tracker.put_slice(&analysis.slice_bytes).await {
                Ok(d) => d,
                Err(e) => {
                    eprintln!("kbl-ingest: feature {}: {e:#}", f.item);
                    continue;
                }
            };
            if let WorkRecord::CodeAnalysisRead { slice: named, .. } = &analysis.record
                && *named != slice
            {
                eprintln!(
                    "kbl-ingest: feature {}: the tracker stored the slice as {slice}",
                    f.item
                );
                continue;
            }
            self.send(&analysis.record).await?;
        }
        Ok(())
    }

    /// The index in force for `work.repo` after reading the head's file if
    /// the log has not: its commit and digest.
    async fn read_index(
        &self,
        work: &kbl_core::work_fold::CodeWork,
        heads: &mut std::collections::HashMap<String, Option<String>>,
        poll: &mut CodePoll,
    ) -> Result<Option<(String, String)>, SourceError> {
        if let Some(done) = poll.indexed.get(&work.repo) {
            return Ok(done.clone().or_else(|| work.index.clone()));
        }
        if poll.reads >= INDEX_READS_PER_POLL || self.pages_left() < 3 {
            return Ok(work.index.clone());
        }
        let Some(head) = self.head_of(&work.repo, heads).await? else {
            return Ok(work.index.clone());
        };
        // A missing file is asked for again at the same head, as CI may not
        // have written it yet; any other outcome stands for the head.
        let read_already = work.index.as_ref().is_some_and(|(c, _)| *c == head)
            || work
                .error
                .as_ref()
                .is_some_and(|(c, code)| *c == head && *code != IndexCode::NotFound);
        // What this run already tried at the head: a file it read, or one
        // still missing after every try, is not asked for again until it moves.
        let tries_left = match self.code_tried.lock().unwrap().get(&work.repo) {
            Some((h, left)) if *h == head => *left,
            _ => MISSING_INDEX_TRIES,
        };
        if read_already || tries_left == 0 {
            return Ok(work.index.clone());
        }
        poll.reads += 1;
        self.spend_pages(1);
        self.code_tried
            .lock()
            .unwrap()
            .insert(work.repo.clone(), (head.clone(), 0));
        let read = self
            .source
            .read_index(&work.repo, &head, MAX_INDEX_BYTES)
            .await?;
        if matches!(read, FileRead::Missing) {
            self.code_tried
                .lock()
                .unwrap()
                .insert(work.repo.clone(), (head.clone(), tries_left - 1));
        }
        let failed = |code| WorkRecord::CodeIndexRead {
            repo: work.repo.clone(),
            commit: head.clone(),
            digest: None,
            symbols: 0,
            edges: 0,
            error: Some(code),
        };
        let parsed = match read {
            FileRead::Missing => Err(IndexCode::NotFound),
            FileRead::TooLarge => Err(IndexCode::TooLarge),
            FileRead::NotText => Err(IndexCode::NotText),
            FileRead::Text(text) => kbl_core::callgraph::parse(text.as_bytes(), Some(&head))
                .map(|g| (g, text.into_bytes())),
        };
        let (graph, bytes) = match parsed {
            Ok(p) => p,
            Err(code) => {
                // The log says a missing file once, not at every try or commit.
                let said = code == IndexCode::NotFound
                    && work
                        .error
                        .as_ref()
                        .is_some_and(|(_, c)| *c == IndexCode::NotFound);
                if !said {
                    self.send(&failed(code)).await?;
                }
                poll.indexed.insert(work.repo.clone(), None);
                return Ok(work.index.clone());
            }
        };
        let stored = match self.tracker.put_callgraph(&work.repo, &head, &bytes).await {
            Ok(s) => s,
            Err(e) => {
                eprintln!("kbl-ingest: repo {}: {e:#}", work.repo);
                poll.indexed.insert(work.repo.clone(), None);
                return Ok(work.index.clone());
            }
        };
        let record = WorkRecord::CodeIndexRead {
            repo: work.repo.clone(),
            commit: head.clone(),
            digest: Some(stored.digest.clone()),
            symbols: stored.symbols,
            edges: stored.edges,
            error: None,
        };
        if !matches!(self.send(&record).await?, Sent::Written) {
            poll.indexed.insert(work.repo.clone(), None);
            return Ok(work.index.clone());
        }
        let now = (head, stored.digest.clone());
        *self.code_graph.lock().unwrap() = Some((stored.digest, std::sync::Arc::new(graph)));
        poll.indexed.insert(work.repo.clone(), Some(now.clone()));
        Ok(Some(now))
    }

    /// The checked graph of digest `digest`: the one this run kept, or the
    /// file at `commit` read again. None when it cannot be had this poll or
    /// the file is no longer the one the log names.
    async fn graph_of(
        &self,
        repo: &str,
        commit: &str,
        digest: &str,
        poll: &mut CodePoll,
    ) -> Result<Option<std::sync::Arc<kbl_core::callgraph::CallGraph>>, SourceError> {
        if let Some((d, g)) = &*self.code_graph.lock().unwrap()
            && d == digest
        {
            return Ok(Some(g.clone()));
        }
        if poll.reads >= INDEX_READS_PER_POLL || self.pages_left() < 1 {
            return Ok(None);
        }
        poll.reads += 1;
        self.spend_pages(1);
        let FileRead::Text(text) = self
            .source
            .read_index(repo, commit, MAX_INDEX_BYTES)
            .await?
        else {
            return Ok(None);
        };
        if ArtifactId::of(text.as_bytes()).as_str() != digest {
            eprintln!(
                "kbl-ingest: repo {repo}: the call graph of {commit} has changed since it was read"
            );
            return Ok(None);
        }
        let Ok(graph) = kbl_core::callgraph::parse(text.as_bytes(), Some(commit)) else {
            return Ok(None);
        };
        let graph = std::sync::Arc::new(graph);
        *self.code_graph.lock().unwrap() = Some((digest.to_owned(), graph.clone()));
        Ok(Some(graph))
    }

    /// Reads the feature's upstream issue: new marked comments become
    /// proposals (at most `room`), and a proposal whose comment changed or
    /// went away says so. Returns how many proposals it made.
    async fn propose_from_comments(
        &self,
        f: &UpFeature,
        room: usize,
        remaining: usize,
    ) -> Result<usize, SourceError> {
        let Some(issue) = f.upstream.as_deref().and_then(IssueRef::parse) else {
            return Ok(0);
        };
        // The feature's issue lives in the feature's repo, which is granted.
        if issue.repo != f.repo {
            return Ok(0);
        }
        let known: HashSet<&str> = f.proposals.iter().map(|q| q.comment.as_str()).collect();
        let seen: BTreeSet<u64> = known.iter().filter_map(|c| c.parse().ok()).collect();
        let thread = self
            .source
            .proposal_thread(&issue, &seen, LISTING_REQUESTS.min(self.pages_left()))
            .await?;
        self.spend_pages(thread.requests);
        self.note_changes(f, &thread).await?;
        let open = f.proposals.iter().filter(|q| q.open).count();
        let mut left = room
            .min(NEW_PER_FEATURE)
            .min(MAX_OPEN_UPSTREAM_PROPOSALS.saturating_sub(open));
        let mut made = 0;
        if self.settings.decide_commands {
            self.relay_commands(f, &thread, &issue, remaining).await?;
        }
        for c in &thread.comments {
            if left == 0 {
                break;
            }
            let Some(marked) = thread.marked.get(&c.id) else {
                continue;
            };
            // Our own write-back comment is never a proposal.
            if known.contains(c.id.to_string().as_str())
                || self.own.contains(&c.author.to_ascii_lowercase())
                || c.body.trim().is_empty()
                // A command acts as a command, never as a proposal's text.
                || command_of(&c.body).is_some()
            {
                continue;
            }
            let record = proposal(f, &issue, c, &marked.by, &marked.url);
            match self.send(&record).await? {
                Sent::Written => {
                    made += 1;
                    left -= 1;
                }
                // One marker's share or the open room is used up; a comment
                // another writer marked may still fit.
                Sent::Full => {}
                Sent::Refused => {}
            }
        }
        Ok(made)
    }

    /// Relays the commands in a feature's issue thread: a `/decide` comment
    /// and a comment with a login challenge's code. Ingest sends only what the
    /// comment says about itself (its author's id, its time, whether it was
    /// edited) and the tracker decides everything else.
    ///
    /// Progress is by comment id. The tracker keeps a watermark: every comment
    /// at or below it reached a final outcome. Ids rise with creation, and an
    /// edit to an old comment changes no id, so a flood of junk can slow a
    /// poll (it reads a bounded number of pages) but never freezes the
    /// watermark. Comments above it are read in id order. Only a final
    /// outcome lets the watermark pass a comment: a note written, a mapping
    /// made, a settled refusal, or nothing to act on. Anything else holds it
    /// at that comment, and the comments after it are still relayed, once:
    /// a cap, a transport error, a refusal that is not about the comment
    /// (source closed, no org log, a lost reply), a feature full of notes.
    /// A held `/decide` also holds every later one on the same proposal, so
    /// rulings land in comment order; other proposals go on.
    ///
    /// Anyone can type `/decide`, so a command counts only when its author's
    /// account maps to a person: any other is dropped before it is counted or
    /// noted, and cannot crowd out a real one. The mapping comes from the
    /// listing taken before the thread was read, so such a comment waits for
    /// a poll with a newer listing ([`Strangers`]). At most
    /// [`COMMANDS_PER_FEATURE`] a feature, [`COMMANDS_PER_POLL`] in all.
    /// `read` is the whole-thread listing the proposals were read from; only
    /// when it was cut is the thread read again from the watermark.
    async fn relay_commands(
        &self,
        f: &UpFeature,
        read: &Thread,
        issue: &IssueRef,
        remaining: usize,
    ) -> Result<(), SourceError> {
        use std::sync::atomic::Ordering::Relaxed;
        let through = f.commands_through.unwrap_or(0);
        let key = f.item.to_string();
        let seq = self.snapshot.load(Relaxed);
        let pending = self
            .reads
            .lock()
            .expect("reads lock")
            .get(&key)
            .copied()
            .unwrap_or_default();
        let newer;
        let mut thread = read;
        if read.cut {
            let want = if pending.unmapped.is_some() || pending.cut {
                BEHIND_PAGES
            } else {
                COMMAND_PAGES
            };
            let left = self.pages_left();
            let pages = want
                .min((left / remaining.clamp(1, SHARERS)).max(COMMAND_PAGES))
                .min(left);
            if pages > 0 {
                newer = self.source.command_thread(issue, through, pages).await?;
                self.spend_pages(newer.requests);
                thread = &newer;
            }
        }
        let handled: HashSet<&str> = f.decided.iter().map(String::as_str).collect();
        let mapped: HashSet<u64> = f.mapped_users.iter().copied().collect();
        let mut strangers = Strangers {
            drop_through: pending
                .unmapped
                .filter(|&(_, at)| at < seq)
                .map(|(id, _)| id),
            held_max: 0,
        };
        let mut left = COMMANDS_PER_FEATURE;
        // Accounts a cap already turned away this poll: more from them would
        // only spend relays on the same answer.
        let mut capped: HashSet<u64> = HashSet::new();
        // Proposals with a command that waits: later ones wait behind it.
        let mut blocked: HashSet<u32> = HashSet::new();
        // The newest comment read, and the first one still waiting.
        let mut last = through;
        let mut held: Option<u64> = None;
        // A comment is waiting for a reason other than its author's mapping.
        let mut real_held = false;
        let mut failed = None;
        let mut comments: Vec<&Comment> =
            thread.comments.iter().filter(|c| c.id > through).collect();
        comments.sort_by_key(|c| c.id);
        for c in comments {
            let id = c.id.to_string();
            let login = c.author.to_ascii_lowercase();
            // Our own comments are never commands, and a settled one is not
            // sent again.
            if self.own.contains(&login)
                || handled.contains(id.as_str())
                || self.relayed.lock().expect("relayed lock").contains(&id)
            {
                last = c.id;
                continue;
            }
            let Some(command) = command_of(&c.body) else {
                last = c.id;
                continue;
            };
            // A source that does not say when a comment was written, or who
            // wrote it, relays none, and never will.
            let created_ms = thread
                .created
                .get(&c.id)
                .and_then(|t| crate::github::parse_utc_ms(t));
            let (Some(created_ms), Some(&user_id)) = (created_ms, thread.authors.get(&c.id)) else {
                last = c.id;
                continue;
            };
            let edited = thread
                .created
                .get(&c.id)
                .is_some_and(|t| c.updated_at != *t);
            let wait = match command {
                Command::Decide { proposal, digest } => {
                    if !mapped.contains(&user_id) {
                        strangers.waits(c.id, real_held)
                    } else if capped.contains(&user_id) || blocked.contains(&proposal) {
                        blocked.insert(proposal);
                        real_held = true;
                        true
                    } else if left == 0 || self.relays.load(Relaxed) >= COMMANDS_PER_POLL {
                        held.get_or_insert(c.id);
                        break;
                    } else {
                        left -= 1;
                        self.relays.fetch_add(1, Relaxed);
                        let relay = DecideRelay {
                            feature: f.item.clone(),
                            comment: id.clone(),
                            user_id,
                            login,
                            proposal,
                            digest,
                            created_ms,
                            edited,
                        };
                        match self.tracker.decide(&relay).await {
                            Ok(done) => {
                                if done.outcome == "full" {
                                    capped.insert(user_id);
                                }
                                let wait = !final_for_decide(&done);
                                if wait {
                                    blocked.insert(proposal);
                                    real_held = true;
                                }
                                wait
                            }
                            Err(e) => {
                                failed = Some(e);
                                real_held = true;
                                true
                            }
                        }
                    }
                }
                Command::Link { code } => {
                    // Only a login that started a challenge: any other comment
                    // would cost a request for nothing.
                    if !f.pending_logins.contains(&login) {
                        strangers.waits(c.id, real_held)
                    } else if left == 0 || self.relays.load(Relaxed) >= COMMANDS_PER_POLL {
                        held.get_or_insert(c.id);
                        break;
                    } else {
                        left -= 1;
                        self.relays.fetch_add(1, Relaxed);
                        let relay = ProofRelay {
                            source: f.source.clone(),
                            user_id,
                            login,
                            code,
                            comment: id.clone(),
                            created_ms,
                            edited,
                        };
                        match self.tracker.prove_login(&relay).await {
                            Ok(done) => {
                                let wait = !final_for_link(&done);
                                real_held |= wait;
                                wait
                            }
                            Err(e) => {
                                failed = Some(e);
                                real_held = true;
                                true
                            }
                        }
                    }
                }
            };
            last = c.id;
            if wait {
                held.get_or_insert(c.id);
            } else {
                self.settle(&id);
            }
            if failed.is_some() {
                break;
            }
        }
        // Nothing past a comment that still waits counts as done, nor past
        // what the read could vouch for.
        let mut through_now = held.map_or(last, |h| h - 1);
        if let Some(cap) = thread.through_cap {
            through_now = through_now.min(cap);
        }
        {
            let mut reads = self.reads.lock().expect("reads lock");
            let mut next = pending;
            next.cut = thread.cut;
            if strangers.held_max > 0 {
                next.unmapped = Some((strangers.held_max, seq));
            } else if next.unmapped.is_some_and(|(id, _)| through_now >= id) {
                next.unmapped = None;
            }
            if next == Pending::default() {
                reads.remove(&key);
            } else {
                reads.insert(key, next);
            }
        }
        self.mark_commands_read(f, through_now).await?;
        match failed {
            Some(e) => Err(e.into()),
            None => Ok(()),
        }
    }

    /// Remembers that the tracker settled a comment, so a poll that has to
    /// read past it again does not send it again. Only a cache.
    fn settle(&self, id: &str) {
        let mut seen = self.relayed.lock().expect("relayed lock");
        if seen.len() >= MAX_RELAYED {
            seen.clear();
        }
        seen.insert(id.to_owned());
    }

    /// Saves how far the thread is done, when it moved.
    async fn mark_commands_read(&self, f: &UpFeature, through: u64) -> Result<(), SourceError> {
        if through == 0 || f.commands_through.is_some_and(|t| through <= t) {
            return Ok(());
        }
        let record = WorkRecord::CommandsRead {
            item: f.item.clone(),
            through,
        };
        self.send(&record).await?;
        Ok(())
    }

    /// Tells the feature's issue about each queued ruling, at most `room`
    /// comments. Each is posted once: the comment ends with a mark naming the
    /// feature and ruling, the source looks for it before it posts, and the
    /// tracker takes the posted record once. Returns the tries made, which
    /// count toward the caps as soon as the post is attempted so a tracker
    /// that refuses appends cannot lift them, and what must stop the work.
    async fn post_decisions(
        &self,
        p: &mut Poll,
        f: &UpFeature,
        room: usize,
    ) -> (usize, Option<Halt>) {
        let Some(issue) = f.upstream.as_deref().and_then(IssueRef::parse) else {
            return (0, None);
        };
        // Only the issue named at creation, in the feature's own repo, which
        // the grant already covers. A feature naming another repo's issue is
        // not posted to.
        if issue.repo != f.repo {
            return (0, None);
        }
        let mut tried = 0;
        // Rulings in backoff are passed over before the per-feature cut, so
        // they cannot hold back one that is ready.
        let ready: Vec<&UpWriteBack> = f
            .writebacks
            .iter()
            .filter(|w| {
                let key = format!("{}/{}", f.item, w.ruling);
                p.state.decisions.get(&key).is_none_or(|t| t.wait == 0)
            })
            .take(WRITEBACKS_PER_FEATURE)
            .collect();
        for w in ready {
            if tried >= room {
                break;
            }
            let key = format!("{}/{}", f.item, w.ruling);
            tried += 1;
            let mark = crate::source::mark(f.item.as_str(), "decision", &w.ruling.to_string());
            let body = decision_comment(f, w, &mark);
            let outcome = self.source.post_decision(&issue, &body, &mark).await;
            let record = match outcome {
                Ok(Decided::Posted(url) | Decided::Found(url)) => {
                    Some(WorkRecord::WritebackPosted {
                        item: f.item.clone(),
                        ruling: w.ruling,
                        url,
                    })
                }
                Ok(Decided::Refused(why)) => Some(failed(f, w, &why)),
                // The wait applies to the whole poll; an unknown outcome is
                // not a failed try, and the next poll looks for the mark.
                Err(e @ SourceError::RateLimited { .. }) => return (tried, Some(Halt::Poll(e))),
                Err(e) if crate::lease::is_fenced(&e) => return (tried, Some(Halt::Poll(e))),
                Err(e) => {
                    eprintln!(
                        "kbl-ingest: feature {}: comment on D{}: {e}",
                        f.item, w.ruling
                    );
                    let t = p.state.decisions.entry(key.clone()).or_default();
                    t.tries += 1;
                    if t.tries >= MAX_DECISION_TRIES {
                        Some(failed(
                            f,
                            w,
                            &format!("gave up after {} tries: {e}", t.tries),
                        ))
                    } else {
                        t.wait = 1 << t.tries;
                        None
                    }
                }
            };
            if let Some(record) = record {
                // A refusal here is the fold's: another worker's posted record
                // got there first, or the feature closed. Nothing more to do.
                if let Err(e) = self.send(&record).await {
                    if crate::lease::is_fenced(&e) {
                        return (tried, Some(Halt::Poll(e)));
                    }
                    eprintln!("kbl-ingest: feature {}: {e}", f.item);
                    return (tried, Some(Halt::Writebacks));
                }
                p.state.decisions.remove(&key);
            }
        }
        (tried, None)
    }

    /// Records, once per change, that a proposal's comment was edited or deleted.
    async fn note_changes(&self, f: &UpFeature, thread: &Thread) -> Result<(), SourceError> {
        for q in f.proposals.iter().filter(|q| q.open) {
            let now = thread
                .comments
                .iter()
                .find(|c| c.id.to_string() == q.comment);
            let want = match now {
                Some(c) => {
                    let digest = digest_of(&c.body);
                    (digest != q.digest).then_some(SourceChange::Edited { digest })
                }
                // A cut listing may simply not have reached the comment.
                None if thread.cut => continue,
                None => Some(SourceChange::Removed),
            };
            if want == q.change {
                continue;
            }
            // Back to the text it was read with is an edit to the first digest.
            let change = want.unwrap_or(SourceChange::Edited {
                digest: q.digest.clone(),
            });
            let record = WorkRecord::ProposalSourceChanged {
                item: f.item.clone(),
                p: q.p,
                change,
            };
            self.send(&record).await?;
        }
        Ok(())
    }

    async fn send(&self, record: &WorkRecord) -> Result<Sent, SourceError> {
        Ok(match self.tracker.append(record).await? {
            Appended::Written => Sent::Written,
            Appended::Refused(why) if why == "limit_reached" => Sent::Full,
            Appended::Refused(why) => {
                eprintln!("kbl-ingest: a {} record was refused: {why}", record.kind());
                Sent::Refused
            }
        })
    }
}

/// The pull request a link names: `https://<host>/<owner>/<repo>/pull/<n>`.
fn pr_of(url: &str) -> Option<IssueRef> {
    let rest = url.strip_prefix("https://")?;
    let mut parts = rest.split('/').skip(1);
    let (owner, repo, pull, n) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if pull != "pull" || owner.is_empty() || repo.is_empty() || parts.next().is_some() {
        return None;
    }
    let n: u64 = n.parse().ok().filter(|n| *n > 0)?;
    Some(IssueRef::new(&format!("{owner}/{repo}"), n))
}

/// The `doc_read` for doc `a` read at `commit`.
fn doc_read(
    f: &UpFeature,
    a: u32,
    commit: &str,
    digest: Option<String>,
    bytes: u64,
    found: Result<kbl_core::doc_read::DocSummary, ReadCode>,
) -> WorkRecord {
    let (summary, error) = match found {
        Ok(s) => (Some(s), None),
        Err(code) => (None, Some(code)),
    };
    WorkRecord::DocRead {
        item: f.item.clone(),
        a,
        commit: commit.to_owned(),
        digest,
        bytes,
        summary,
        error,
    }
}

/// Whether the tracker's answer to a `/decide` is final: a ruling, a note
/// that says why not, a command it already handled, a feature that closed.
/// A full feature, a refusal about the request (source closed, no org log)
/// or a lost reply is not: the command is still owed an answer.
fn final_for_decide(r: &Relayed) -> bool {
    matches!(
        r.outcome.as_str(),
        "committed" | "seen" | "refused" | "closed"
    )
}

/// Whether the tracker's answer to a login proof is final: mapped, or a proof
/// that cannot hold now or later.
fn final_for_link(r: &Relayed) -> bool {
    r.outcome == "mapped" || (r.outcome == "error" && r.why.as_deref() == Some("not_proven"))
}

/// A command a comment's first line carries.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    /// `/decide <proposal> <digest>`. A line that is not that shape still counts as a
    /// command, with no proposal and no digest, so the person sees why it did nothing.
    Decide { proposal: u32, digest: String },
    /// `/kbl-link <code>`: the proof of an upstream login.
    Link { code: String },
}

/// The command a comment starts with. Only the first line is read, so quoted
/// text, code blocks and later lines never act.
pub(super) fn command_of(body: &str) -> Option<Command> {
    let line = body.trim_start().lines().next()?.trim();
    let mut words = line.split_whitespace();
    match words.next()? {
        "/decide" => {
            let args: Vec<&str> = words.collect();
            let parsed = match args.as_slice() {
                [p, d] if p.len() <= 6 && p.bytes().all(|b| b.is_ascii_digit()) => {
                    p.parse::<u32>().ok().map(|p| (p, d.to_ascii_lowercase()))
                }
                _ => None,
            }
            .filter(|(_, d)| d.len() <= 64 && d.bytes().all(|b| b.is_ascii_hexdigit()));
            let (proposal, digest) = parsed.unwrap_or((0, String::new()));
            Some(Command::Decide { proposal, digest })
        }
        "/kbl-link" => {
            let code = words.next()?;
            let plain = code.len() <= 64 && code.bytes().all(|b| b.is_ascii_alphanumeric());
            (plain && words.next().is_none()).then(|| Command::Link { code: code.into() })
        }
        _ => None,
    }
}

/// What ends the write-back work early.
enum Halt {
    /// A rate limit or closed fence: the whole poll stops.
    Poll(SourceError),
    /// The tracker would not take a record: no more comments this poll.
    Writebacks,
}

enum Step {
    Spec,
    Docs,
    Code,
    Proposals,
    Decisions,
}

fn failed(f: &UpFeature, w: &UpWriteBack, why: &str) -> WorkRecord {
    WorkRecord::WritebackFailed {
        item: f.item.clone(),
        ruling: w.ruling,
        why: cut_bytes(why, 512),
    }
}

/// The comment for a committed ruling. The title and text are copied as
/// committed, inside a code fence longer than any run of backticks in them,
/// so nothing in them renders as markup, links, a mention or a reference. A
/// control or direction character is dropped, and an `@`, a `#` before a
/// digit and an HTML comment opener are broken with an invisible space as
/// well, for a reader that ignores the fence. The mark is the last line.
fn decision_comment(f: &UpFeature, w: &UpWriteBack, mark: &str) -> String {
    let supersedes = w
        .supersedes
        .map(|n| format!(" (supersedes D{n})"))
        .unwrap_or_default();
    let title = neutral(&w.title);
    let text = neutral(&cut_bytes(&w.text, DECISION_TEXT_CUT));
    let longest = [&title, &text]
        .iter()
        .flat_map(|s| s.split(|c| c != '`').map(str::len))
        .max()
        .unwrap_or(0);
    let fence = "`".repeat((longest + 1).max(3));
    format!(
        "Decision committed by {}: D{}{supersedes}\n\n{fence}text\n{title}\n\n{text}\n{fence}\n\nFeature `{}`\n\n{mark}",
        w.committer, w.ruling, f.item
    )
}

fn neutral(s: &str) -> String {
    const ZW: char = '\u{200b}';
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\n' | '\t' => out.push(c),
            // Control, zero-width and direction characters.
            c if c.is_control()
                || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}') =>
                {}
            '@' => {
                out.push(c);
                out.push(ZW);
            }
            '#' if chars.peek().is_some_and(char::is_ascii_digit) => {
                out.push(c);
                out.push(ZW);
            }
            '<' if chars.peek() == Some(&'!') => {
                out.push(c);
                out.push(ZW);
            }
            _ => out.push(c),
        }
    }
    out
}

enum Sent {
    Written,
    Full,
    Refused,
}

fn digest_of(body: &str) -> String {
    ArtifactId::of(body.as_bytes()).as_str().to_owned()
}

/// The proposal for a marked comment: its first line as the title and the
/// body as the text, both as written. The tracker numbers it.
fn proposal(
    f: &UpFeature,
    issue: &IssueRef,
    c: &Comment,
    marked_by: &str,
    url: &str,
) -> WorkRecord {
    let body = c.body.trim();
    let title = body
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| cut_bytes(l, MAX_RULING_TITLE))
        .unwrap_or_default();
    let text = if body.len() > TEXT_CUT {
        format!("{}{CUT_NOTE}", cut_bytes(body, TEXT_CUT - CUT_NOTE.len()))
    } else {
        body.to_owned()
    };
    let author = if c.author.is_empty() {
        "ghost"
    } else {
        &c.author
    };
    WorkRecord::RulingProposed {
        edges: Vec::new(),
        section: None,
        item: f.item.clone(),
        p: 0,
        title,
        text,
        source: Some(Source::Upstream {
            source: f.source.clone(),
            repo: f.repo.clone(),
            issue: issue.to_string(),
            comment: c.id.to_string(),
            author: author.to_owned(),
            url: url.to_owned(),
            digest: digest_of(&c.body),
            marked_by: marked_by.to_owned(),
        }),
    }
}
