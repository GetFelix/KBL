//! Each repo's architecture files (docs/architecture.md), read at the
//! default branch's head and sent to the tracker, which parses them and keeps
//! the tree for the architecture map.
//!
//! A few repos a poll, in turn, and only when the head moved. The directory
//! listing names each file's git id, so a head whose files did not change is
//! not read again. The files themselves never go on `work.events`.
//!
//! Each head that moved also tells the architecture station (format 54): a
//! repo with no files asks for a first draft, any other for a sweep. The fold
//! decides whether it is due, so most of these are refused and forgotten.

use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::atomic::Ordering;

use kbl_core::architecture;
use kbl_core::work::{ArchitectureReason, Target};

use super::*;
use crate::source::{FileRead, Source as Upstream};

/// Repos looked at a poll.
const REPOS_PER_POLL: usize = 2;
/// Directory listings and file reads a poll, across those repos.
const READS_PER_POLL: usize = 40;
/// Directories listed under `architecture/` for one repo.
const MAX_DIRS: usize = 16;

/// What one repo's read found.
enum Read {
    /// The budget ran out first: try again next poll.
    Spent,
    /// No `architecture/` at the head.
    Missing,
    /// The listing, unchanged since the last read.
    Same(u64),
    /// The listing and the files.
    Files(u64, Vec<(String, String)>),
}

impl<S: Upstream, T: Tracker> Ingest<S, T> {
    /// Reads the architecture files of up to [`REPOS_PER_POLL`] repos whose
    /// head moved since this run last read them, and sends what changed.
    pub(super) async fn architecture(
        &self,
        heads: &mut HashMap<String, Option<String>>,
    ) -> Result<(), SourceError> {
        let repos = &self.settings.repos;
        if repos.is_empty() {
            return Ok(());
        }
        let mut reads = READS_PER_POLL;
        for _ in 0..REPOS_PER_POLL.min(repos.len()) {
            if self.pages_left() < 3 {
                break;
            }
            let at = self.arch_next.fetch_add(1, Ordering::Relaxed) % repos.len();
            let repo = &repos[at];
            let Some(head) = self.head_of(repo, heads).await? else {
                continue;
            };
            let last = self.arch_read.lock().unwrap().get(repo).cloned();
            if last.as_ref().is_some_and(|(h, _)| *h == head) {
                continue;
            }
            let was = last.and_then(|(_, l)| l);
            let (listing, files) =
                match self.read_architecture(repo, &head, was, &mut reads).await? {
                    Read::Spent => {
                        // This repo goes first next poll.
                        self.arch_next.store(at, Ordering::Relaxed);
                        break;
                    }
                    Read::Same(l) => (Some(l), None),
                    Read::Missing => (None, Some(Vec::new())),
                    Read::Files(l, f) => (Some(l), Some(f)),
                };
            // A repo with no files that had none at its last read is not
            // sent again; one never read this run is, once, in case it had.
            let unchanged = files.as_ref().is_some_and(Vec::is_empty)
                && self
                    .arch_read
                    .lock()
                    .unwrap()
                    .get(repo)
                    .is_some_and(|(_, l)| l.is_none());
            let missing = files.as_ref().is_some_and(Vec::is_empty);
            if let Some(files) = files.filter(|_| !unchanged)
                && let Err(e) = self.tracker.put_architecture(repo, &head, &files).await
            {
                eprintln!("kbl-ingest: repo {repo}: {e:#}");
                continue;
            }
            self.ask_station(repo, &head, missing).await?;
            self.arch_read
                .lock()
                .unwrap()
                .insert(repo.clone(), (head, listing));
        }
        Ok(())
    }

    /// Sends the call graph CI wrote for the head of one repo whose
    /// architecture files this run read, so the tracker can count the repo's
    /// drift (docs/architecture.md#drift). One read a poll. The same tries
    /// as a feature's index: a file still missing is asked for at the same
    /// head a few polls, and a head already read, by this step or for a
    /// feature, is not read again until it moves.
    pub(super) async fn drift_index(&self) -> Result<(), SourceError> {
        let mut with_files: Vec<(String, String)> = self
            .arch_read
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, (_, listing))| listing.is_some())
            .map(|(r, (h, _))| (r.clone(), h.clone()))
            .collect();
        with_files.sort();
        for (repo, head) in with_files {
            if !self.settings.repos.contains(&repo) {
                continue;
            }
            if self.pages_left() < 3 {
                break;
            }
            let tries_left = match self.code_tried.lock().unwrap().get(&repo) {
                Some((h, left)) if *h == head => *left,
                _ => super::features::MISSING_INDEX_TRIES,
            };
            if tries_left == 0 {
                continue;
            }
            self.spend_pages(1);
            self.code_tried
                .lock()
                .unwrap()
                .insert(repo.clone(), (head.clone(), 0));
            match self
                .source
                .read_index(&repo, &head, kbl_core::callgraph::MAX_INDEX_BYTES)
                .await?
            {
                FileRead::Missing => {
                    self.code_tried
                        .lock()
                        .unwrap()
                        .insert(repo.clone(), (head, tries_left - 1));
                }
                // The tracker checks the file and counts the drift.
                FileRead::Text(text) => {
                    if let Err(e) = self
                        .tracker
                        .put_callgraph(&repo, &head, text.as_bytes())
                        .await
                    {
                        eprintln!("kbl-ingest: repo {repo}: call graph: {e:#}");
                    }
                }
                FileRead::TooLarge | FileRead::NotText => {
                    eprintln!("kbl-ingest: repo {repo}: the call graph at {head} is not usable");
                }
            }
            break;
        }
        Ok(())
    }

    /// Sends the architecture files of a request's head, and of its merge
    /// base when the tracker asks for them, so the tracker records what the
    /// request does to the structure (docs/work-tracker.md#structural-changes).
    /// Only for a request whose changes touch `architecture/` or were cut,
    /// once per request and head. A merge base the source cannot name, or a
    /// read the budget cuts short, is tried again next poll.
    pub(super) async fn report_structure(
        &self,
        p: &mut Poll,
        key: &str,
        status: &PrSnapshot,
    ) -> Result<(), SourceError> {
        if p.no_structure || status.phase != PrPhase::Open {
            return Ok(());
        }
        let Some(t) = p.state.items.get(key) else {
            return Ok(());
        };
        let Some(wanted) = t.structure_wanted.clone() else {
            return Ok(());
        };
        // A head that moved on since, to changes that leave `architecture/`
        // alone, needs no read.
        let current = t
            .changes_reported
            .as_ref()
            .is_some_and(|(pr, head, _)| (pr, head) == (&wanted.0, &wanted.1));
        if !current || wanted.0 != status.pr || t.structure_reported.as_ref() == Some(&wanted) {
            return Ok(());
        }
        let Some(pr) = IssueRef::parse(&wanted.0) else {
            return Ok(());
        };
        let head = &wanted.1;
        // Only a commit id can be listed; anything else would read as no files.
        if !(head.len() == 40 && head.bytes().all(|b| b.is_ascii_hexdigit())) {
            return Ok(());
        }
        if self.pages_left() < 4 {
            return Ok(());
        }
        self.spend_pages(2);
        let Some(base) = self.source.merge_base(&pr, head).await? else {
            return Ok(());
        };
        let Some(files) = self.request_files(&pr.repo, head).await? else {
            return Ok(());
        };
        let mut answer = self
            .tracker
            .put_pr_architecture(&pr.repo, &wanted.0, head, &base, &files, None)
            .await?;
        if matches!(&answer, Appended::Refused(why) if why == "need_base") {
            let Some(base_files) = self.request_files(&pr.repo, &base).await? else {
                return Ok(());
            };
            answer = self
                .tracker
                .put_pr_architecture(&pr.repo, &wanted.0, head, &base, &files, Some(&base_files))
                .await?;
        }
        match answer {
            Appended::Written => {}
            Appended::Refused(why) if why == "format" => {
                p.no_structure = true;
                return Ok(());
            }
            // Not a root's request any more, or files the tracker will not
            // take: the same head would be refused again.
            Appended::Refused(why) => {
                eprintln!("kbl-ingest: the structure of {key} was refused: {why}");
            }
        }
        if let Some(t) = p.state.items.get_mut(key) {
            t.structure_reported = Some(wanted);
        }
        Ok(())
    }

    /// The architecture files of `repo` at `commit`, none when it has no
    /// `architecture/`, or None when the budget ran out first.
    async fn request_files(
        &self,
        repo: &str,
        commit: &str,
    ) -> Result<Option<Vec<(String, String)>>, SourceError> {
        let mut reads = READS_PER_POLL;
        Ok(
            match self
                .read_architecture(repo, commit, None, &mut reads)
                .await?
            {
                Read::Spent | Read::Same(_) => None,
                Read::Missing => Some(Vec::new()),
                Read::Files(_, f) => Some(f),
            },
        )
    }

    /// Asks the architecture station for a pass on `repo` at `head`: a first
    /// draft when it has no files, else a sweep. The fold decides whether
    /// one is due; on a log below format 54 it refuses them all, and the
    /// next head that moves after the raise asks again.
    async fn ask_station(&self, repo: &str, head: &str, missing: bool) -> Result<(), SourceError> {
        let record = WorkRecord::ArchitectureRequested {
            target: Target {
                source: self.source.name().to_owned(),
                repo: repo.to_owned(),
            },
            reason: if missing {
                ArchitectureReason::Missing
            } else {
                ArchitectureReason::Sweep
            },
            commit: Some(head.to_owned()),
        };
        match self.tracker.append(&record).await? {
            Appended::Written => {}
            // Open already, drafted once, not due, turned off, at the cap,
            // before the raise, a repo no item of the team's is in, or one
            // of another source: the station's own answers.
            Appended::Refused(why)
                if matches!(
                    why.as_str(),
                    "duplicate"
                        | "not_due"
                        | "station_off"
                        | "limit_reached"
                        | "format"
                        | "not_wanted"
                        | "wrong_source"
                ) => {}
            Appended::Refused(why) => {
                eprintln!("kbl-ingest: repo {repo}: the architecture station refused: {why}");
            }
        }
        Ok(())
    }

    /// Lists `architecture/` of `repo` at `head`, and reads its `.yaml`
    /// files unless the listing is `was`.
    async fn read_architecture(
        &self,
        repo: &str,
        head: &str,
        was: Option<u64>,
        reads: &mut usize,
    ) -> Result<Read, SourceError> {
        // Breadth first, so a listing cut short keeps the shallow files.
        let mut dirs = VecDeque::from([String::new()]);
        let mut listed = 0;
        let mut found: Vec<(String, String)> = Vec::new();
        while let Some(dir) = dirs.pop_front() {
            if listed == MAX_DIRS {
                eprintln!(
                    "kbl-ingest: repo {repo}: {} holds more than {MAX_DIRS} directories; the rest are not read",
                    architecture::DIR
                );
                break;
            }
            if *reads == 0 || self.pages_left() == 0 {
                return Ok(Read::Spent);
            }
            *reads -= 1;
            self.spend_pages(1);
            listed += 1;
            let path = if dir.is_empty() {
                architecture::DIR.to_owned()
            } else {
                format!("{}/{dir}", architecture::DIR)
            };
            let Some(entries) = self.source.list_dir(repo, &path, head).await? else {
                if dir.is_empty() {
                    return Ok(Read::Missing);
                }
                continue;
            };
            for e in entries {
                let under = if dir.is_empty() {
                    e.name.clone()
                } else {
                    format!("{dir}/{}", e.name)
                };
                if e.dir {
                    if under.split('/').count() < architecture::MAX_PATH_SEGMENTS {
                        dirs.push_back(under);
                    }
                } else if architecture::file_path_ok(&under) {
                    found.push((under, e.id));
                }
            }
        }
        found.sort();
        found.truncate(architecture::MAX_FILES);
        let listing = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            found.hash(&mut h);
            h.finish()
        };
        if was == Some(listing) {
            return Ok(Read::Same(listing));
        }
        if *reads < found.len() || self.pages_left() < found.len() {
            return Ok(Read::Spent);
        }
        let mut files = Vec::with_capacity(found.len());
        let mut bytes = 0;
        for (under, _) in found {
            *reads -= 1;
            self.spend_pages(1);
            let path = format!("{}/{under}", architecture::DIR);
            match self
                .source
                .read_file(repo, &path, head, architecture::MAX_FILE_BYTES)
                .await?
            {
                FileRead::Text(text) if bytes + text.len() <= architecture::MAX_TOTAL_BYTES => {
                    bytes += text.len();
                    files.push((under, text));
                }
                FileRead::Text(_) => eprintln!(
                    "kbl-ingest: repo {repo}: {path} is past the {} bytes all files may hold; not sent",
                    architecture::MAX_TOTAL_BYTES
                ),
                other => eprintln!("kbl-ingest: repo {repo}: {path} not read: {other:?}"),
            }
        }
        Ok(Read::Files(listing, files))
    }
}
