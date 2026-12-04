//! Feature spaces upstream: copy each published spec commit into the
//! tracker, and turn comments that someone with write access marked into
//! proposals for a decider. Ingest never writes a ruling, and everything it
//! reads is bounded before it is sent (docs/design/feature-spaces.md).

use std::collections::{BTreeSet, HashSet};

use kbl_core::artifact::ArtifactId;
use kbl_core::work::{MAX_OPEN_UPSTREAM_PROPOSALS, WorkRecord};
use kbl_core::work::{MAX_RULING_TEXT, MAX_RULING_TITLE, MAX_SPEC_BYTES, Source, SourceChange};

use super::Ingest;
use super::Poll;
use crate::github::cut_bytes;
use crate::source::{Comment, Decided, IssueRef, Source as Upstream, SourceError, Thread};
use crate::tracker_api::{
    Appended, DecideRelay, FeatureQuery, ProofRelay, Tracker, UpFeature, UpWriteBack,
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

impl<S: Upstream, T: Tracker> Ingest<S, T> {
    /// One pass over the open features of this source: spec copies, then
    /// proposals. A feature whose read fails is left for the next poll; only a
    /// rate limit or a closed fence ends the pass.
    pub(super) async fn features(&self, p: &mut Poll) -> Result<(), SourceError> {
        self.relays.store(0, std::sync::atomic::Ordering::Relaxed);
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
            .take(MAX_FEATURES_PER_POLL);
        for f in ours {
            for step in [Step::Spec, Step::Proposals, Step::Decisions] {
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
                    _ => self.propose_from_comments(&f, room).await,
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
        // A short page reached the end of the list: start over next poll.
        if page < MAX_FEATURES_PER_POLL {
            p.state.features_after = None;
        }
        Ok(())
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

    /// Reads the feature's upstream issue: new marked comments become
    /// proposals (at most `room`), and a proposal whose comment changed or
    /// went away says so. Returns how many proposals it made.
    async fn propose_from_comments(
        &self,
        f: &UpFeature,
        room: usize,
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
        let thread = self.source.proposal_thread(&issue, &seen).await?;
        self.note_changes(f, &thread).await?;
        let open = f.proposals.iter().filter(|q| q.open).count();
        let mut left = room
            .min(NEW_PER_FEATURE)
            .min(MAX_OPEN_UPSTREAM_PROPOSALS.saturating_sub(open));
        let mut made = 0;
        self.relay_commands(f, &thread, &issue).await?;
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
    /// Anyone can type `/decide`, so a command counts only when its author's
    /// account maps to a person: any other is dropped here, before it is
    /// counted or noted, and cannot crowd out a real one. At most
    /// [`COMMANDS_PER_FEATURE`] a feature, [`COMMANDS_PER_POLL`] in all. The
    /// comments read are saved as a watermark in the tracker's log, so the
    /// next poll starts there. `read` is the whole-thread listing the
    /// proposals were read from; only when it hit the listing's cap, and the
    /// comments past the cap are what the watermark is for, is the thread read
    /// again from the watermark.
    async fn relay_commands(
        &self,
        f: &UpFeature,
        read: &Thread,
        issue: &IssueRef,
    ) -> Result<(), SourceError> {
        use std::sync::atomic::Ordering::Relaxed;
        let newer;
        let thread = match &f.commands_through {
            Some(since) if read.cut => {
                newer = self.source.command_thread(issue, Some(since)).await?;
                &newer
            }
            _ => read,
        };
        let handled: HashSet<&str> = f.decided.iter().map(String::as_str).collect();
        let mapped: HashSet<u64> = f.mapped_users.iter().copied().collect();
        let mut left = COMMANDS_PER_FEATURE;
        // The first comment whose command waits for a later poll.
        let mut held = None;
        for (i, c) in thread.comments.iter().enumerate() {
            let id = c.id.to_string();
            let login = c.author.to_ascii_lowercase();
            // Our own comments are never commands, and a settled one is not
            // sent again, nor one the watermark says was read.
            if self.own.contains(&login)
                || handled.contains(id.as_str())
                || f.commands_through
                    .as_deref()
                    .is_some_and(|t| c.updated_at.as_str() < t)
            {
                continue;
            }
            let Some(command) = command_of(&c.body) else {
                continue;
            };
            // A source that does not say when a comment was written, or who
            // wrote it, relays none.
            let Some(created_at) = thread.created.get(&c.id) else {
                continue;
            };
            let Some(created_ms) = crate::github::parse_utc_ms(created_at) else {
                continue;
            };
            let Some(&user_id) = thread.authors.get(&c.id) else {
                continue;
            };
            let edited = c.updated_at != *created_at;
            match command {
                Command::Decide { proposal, digest } => {
                    if !mapped.contains(&user_id)
                        || self.relayed.lock().expect("relayed lock").contains(&id)
                    {
                        continue;
                    }
                    if left == 0 || self.relays.load(Relaxed) >= COMMANDS_PER_POLL {
                        held = Some(i);
                        break;
                    }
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
                    let done = self.tracker.decide(&relay).await?;
                    // Nothing was written for these: the room for notes is used
                    // up, the feature is closed, or the tracker would not take it.
                    // Only a cache: the watermark is what keeps them from coming back.
                    if matches!(
                        done.outcome.as_str(),
                        "full" | "closed" | "error" | "unsupported"
                    ) {
                        let mut seen = self.relayed.lock().expect("relayed lock");
                        if seen.len() >= MAX_RELAYED {
                            seen.clear();
                        }
                        seen.insert(id);
                    }
                }
                Command::Link { code } => {
                    // Only a login that started a challenge: any other comment
                    // would cost a request for nothing.
                    if !f.pending_logins.contains(&login) {
                        continue;
                    }
                    if left == 0 || self.relays.load(Relaxed) >= COMMANDS_PER_POLL {
                        held = Some(i);
                        break;
                    }
                    left -= 1;
                    self.relays.fetch_add(1, Relaxed);
                    let relay = ProofRelay {
                        source: f.source.clone(),
                        user_id,
                        login,
                        code,
                        comment: id,
                        created_ms,
                        edited,
                    };
                    self.tracker.prove_login(&relay).await?;
                }
            }
        }
        self.mark_commands_read(f, &thread, held).await
    }

    /// Saves how far the thread was handled. Comments are listed by the time
    /// they were last updated, so everything before the earliest one still
    /// waiting (or the newest one read) is done. A listing cut short is only
    /// known up to the creation time of its last comment: the ones past it
    /// were written after that.
    async fn mark_commands_read(
        &self,
        f: &UpFeature,
        thread: &Thread,
        held: Option<usize>,
    ) -> Result<(), SourceError> {
        let updated = |from: usize| {
            thread.comments[from..]
                .iter()
                .map(|c| c.updated_at.as_str())
        };
        let mut through = match held {
            Some(i) => updated(i).min(),
            None => updated(0).max(),
        };
        if thread.cut {
            let last = thread
                .comments
                .last()
                .and_then(|c| thread.created.get(&c.id))
                .map(String::as_str);
            let Some(last) = last else {
                return Ok(());
            };
            through = Some(through.map_or(last, |t| t.min(last)));
        }
        let Some(through) = through else {
            return Ok(());
        };
        if !is_utc_time(through) || f.commands_through.as_deref().is_some_and(|t| through <= t) {
            return Ok(());
        }
        let record = WorkRecord::CommandsRead {
            item: f.item.clone(),
            through: through.to_owned(),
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

/// `2026-01-02T03:04:05Z`, the one spelling the tracker's watermark takes.
fn is_utc_time(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() == 20
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'T',
            13 | 16 => *c == b':',
            19 => *c == b'Z',
            _ => c.is_ascii_digit(),
        })
}
