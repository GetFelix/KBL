//! The text of the records a read shows, kept in memory up to a size cap.

use std::collections::{BTreeMap, HashMap};

use kbl_core::content::Content;
use kbl_core::work::WorkRecord;

/// Bytes of text kept before the least recently used go. A miss reads the
/// record back from the log, so the cap only trades memory for a read.
pub(super) const TEXT_CACHE_BYTES: usize = 8 * 1024 * 1024;

/// Least-recently-used texts by record offset, bounded by their size.
pub(super) struct Texts {
    entries: HashMap<u64, (Content, u64)>,
    /// Use order: the tick of each entry's last use, oldest first.
    order: BTreeMap<u64, u64>,
    tick: u64,
    bytes: usize,
    cap: usize,
}

impl Default for Texts {
    fn default() -> Self {
        Self::with_cap(TEXT_CACHE_BYTES)
    }
}

impl Texts {
    pub(super) fn with_cap(cap: usize) -> Self {
        Texts {
            entries: HashMap::new(),
            order: BTreeMap::new(),
            tick: 0,
            bytes: 0,
            cap,
        }
    }

    pub(super) fn insert(&mut self, offset: u64, text: Content) {
        self.remove(offset);
        self.tick += 1;
        self.bytes += size(&text);
        self.order.insert(self.tick, offset);
        self.entries.insert(offset, (text, self.tick));
        // The newest entry stays even when it alone passes the cap.
        while self.bytes > self.cap && self.entries.len() > 1 {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            if let Some((text, _)) = self.entries.remove(&oldest) {
                self.bytes -= size(&text);
            }
        }
    }

    /// The text at `offset`, marking it as just used.
    pub(super) fn get(&mut self, offset: u64) -> Option<&Content> {
        let (_, used) = self.entries.get_mut(&offset)?;
        self.order.remove(used);
        self.tick += 1;
        *used = self.tick;
        self.order.insert(self.tick, offset);
        self.entries.get(&offset).map(|(text, _)| text)
    }

    /// The text at `offset` without marking it used.
    #[cfg(test)]
    pub(super) fn peek(&self, offset: u64) -> Option<&Content> {
        self.entries.get(&offset).map(|(text, _)| text)
    }

    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }

    #[cfg(test)]
    pub(super) fn set_cap(&mut self, cap: usize) {
        self.cap = cap;
    }

    fn remove(&mut self, offset: u64) {
        if let Some((text, used)) = self.entries.remove(&offset) {
            self.order.remove(&used);
            self.bytes -= size(&text);
        }
    }
}

fn size(text: &Content) -> usize {
    match text {
        Content::Text(t) => t.len(),
        Content::Artifact(_) => 64,
    }
}

/// The text a read shows for `record`, if it has one.
pub(super) fn text_of(record: &WorkRecord) -> Option<Content> {
    match record {
        WorkRecord::Context { text, .. }
        | WorkRecord::HumanInput { text, .. }
        | WorkRecord::Steered { text, .. }
        | WorkRecord::Question { text, .. } => Some(text.clone()),
        // What a fix a person asked for with a note reads as context `asked`.
        WorkRecord::FixAsked { note, .. } | WorkRecord::MainFixAsked { note, .. } => note.clone(),
        WorkRecord::ThreadEntry { text, .. } => Some(Content::Text(text.clone())),
        // What a `split`, `spec_update` or `rework` item reads as context `spec`, `published`, `ruling` and `replaced`.
        WorkRecord::SpecLinked { repo, path, .. } => {
            Some(Content::Text(format!("Spec file: {path} in {repo}")))
        }
        WorkRecord::SpecPublished { commit, .. } => {
            Some(Content::Text(format!("Spec commit: {commit}")))
        }
        WorkRecord::RulingCommitted { n, title, text, .. } => {
            Some(Content::Text(format!("D{n}: {title}\n\n{text}")))
        }
        WorkRecord::ItemMarkedStale { why, .. } => Some(Content::Text(why.clone())),
        // An answer picks an option or says something, never both, so one entry reads back either.
        WorkRecord::Answer { text, chosen, .. } => Some(match chosen {
            Some(c) => Content::Text(c.clone()),
            None => text.clone(),
        }),
        // What the asker knew, which resume work reads as `so_far`.
        WorkRecord::Decision { so_far, .. } => Some(Content::Text(so_far.clone())),
        WorkRecord::Triaged { why, .. } => Some(Content::Text(why.clone())),
        WorkRecord::Prerequisite { new: Some(n), .. } => Some(n.why.clone()),
        WorkRecord::RunEnded {
            url,
            conclusion,
            head,
            failed,
            ..
        } => Some(Content::Text(format!(
            "The run {url} ended with {conclusion} on {head}.\n\n{failed}"
        ))),
        WorkRecord::CheckFailed {
            check,
            url,
            head,
            log,
            semantic_conflict,
            ..
        } => {
            let semantic = if *semantic_conflict {
                "\n\nThis head was green before the default branch moved: look first at what the default branch changed since."
            } else {
                ""
            };
            Some(Content::Text(format!(
                "{check} failed on {head}: {url}{semantic}\n\n{log}"
            )))
        }
        // The state an `update_branch` reads as context `branch_conflict`.
        WorkRecord::PrStatus { status, .. }
            if status.mergeable == Some(kbl_core::work::Mergeable::Conflicting) =>
        {
            let failing = status
                .failing
                .as_ref()
                .map(|f| format!(" {} fails: {}", f.name, f.url))
                .unwrap_or_default();
            Some(Content::Text(format!(
                "{} conflicts with its base branch.{failing}",
                status.pr
            )))
        }
        WorkRecord::MainStatus {
            repo,
            head,
            check: Some(check),
            url,
            log,
            ..
        } => Some(Content::Text(format!(
            "{check} failed on {head} of {repo}: {}\n\n{}",
            url.as_deref().unwrap_or_default(),
            log.as_deref().unwrap_or_default()
        ))),
        // What an `update_branch` the green opened reads as context `main_green`.
        WorkRecord::MainStatus {
            repo,
            head,
            check: None,
            ..
        } => Some(Content::Text(format!(
            "The default branch of {repo} is green again at {head}."
        ))),
        _ => None,
    }
}

/// The text of a record a `retro` points at as a `signal_*` entry, which a
/// fix a finding opened also reads as `finding`. Only a read renders it:
/// these records are common, so caching each as it is logged would push out
/// the context texts the cache is for. A verify review's records are never a
/// signal, so no holdout text is reached this way.
pub(super) fn signal_text(record: &WorkRecord) -> Option<Content> {
    match record {
        WorkRecord::Released {
            attempt, reason, ..
        } => Some(Content::Text(format!(
            "Attempt {attempt} was released: {}",
            reason.as_deref().unwrap_or("no reason given")
        ))),
        WorkRecord::GaveUp {
            attempt, reason, ..
        } => Some(Content::Text(format!(
            "Attempt {attempt} gave up: {reason}"
        ))),
        WorkRecord::AttemptClosed { attempt, .. } => {
            Some(Content::Text(format!("A person closed attempt {attempt}.")))
        }
        WorkRecord::ChangesRequested { .. } => Some(Content::Text(
            "A person sent the pull request back for changes.".into(),
        )),
        WorkRecord::SummaryRated {
            attempt,
            accurate: false,
            ..
        } => Some(Content::Text(format!(
            "A person marked the summary of attempt {attempt} not accurate."
        ))),
        WorkRecord::Finding {
            severity,
            file,
            line,
            title,
            scenario,
            verdict,
            ..
        } => Some(Content::Text(format!(
            "{} finding ({}) at {file}:{line}: {title}\n\n{scenario}",
            json_word(severity),
            json_word(verdict),
        ))),
        WorkRecord::CheckEvidence { head, checks, .. } => {
            let failed: Vec<&str> = checks
                .iter()
                .filter(|c| c.result == kbl_core::work::CheckResult::Failed)
                .map(|c| c.name.as_str())
                .collect();
            Some(Content::Text(format!(
                "Checks on {head} failed: {}",
                failed.join(", ")
            )))
        }
        WorkRecord::Refused { op, reason, .. } => Some(Content::Text(format!(
            "The tracker refused {op}: {}",
            json_word(reason)
        ))),
        WorkRecord::ReviewComments { pr, comments, .. } => {
            Some(Content::Text(review_comments_text(pr, comments)))
        }
        _ => None,
    }
}

/// What people said on `pr`, one comment to a paragraph, each after its file
/// and line where it has them. Who said it is not on the log.
pub(super) fn review_comments_text(pr: &str, comments: &[kbl_core::work::ReviewComment]) -> String {
    let mut out = format!("Review comments on {pr}:");
    for c in comments {
        out.push_str("\n\n");
        match (&c.path, c.line) {
            (Some(p), Some(l)) => out.push_str(&format!("{p}:{l}: ")),
            (Some(p), None) => out.push_str(&format!("{p}: ")),
            (None, _) => out.push_str("On the request: "),
        }
        out.push_str(&c.body);
    }
    out
}

/// A unit enum value as its wire name, such as `high` or `limit`.
fn json_word<T: serde::Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(serde_json::Value::String(s)) => s,
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests;
