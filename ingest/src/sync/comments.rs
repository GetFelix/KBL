//! What people with write access say on an agent's request
//! (docs/work-tracker.md#retro). Each time an open request of ours changes,
//! its review bodies (from the read of it) and its newest inline comments
//! (one page of 100) go to the tracker as `review_comments`, only the ids not
//! written before and never who wrote them. A repo's retro counts them.

use kbl_core::work::{MAX_HEAD, MAX_REVIEW_COMMENTS, PrPhase, PrSnapshot, WorkRecord};

use super::*;
use crate::source::{Failure, IssueRef, Source as Upstream};

/// Comment ids a request remembers.
pub(crate) const MAX_COMMENTS_SEEN: usize = 500;

impl<S: Upstream, T: Tracker> Ingest<S, T> {
    /// Sends the new review comments on `status`'s request, once each time
    /// its head or upstream's change time moves. A listing the budget cuts
    /// or the source cannot read is tried again next poll.
    pub(super) async fn report_comments(
        &self,
        p: &mut Poll,
        key: &str,
        item: &ItemId,
        status: &PrSnapshot,
        failure: &Failure,
    ) -> Result<(), SourceError> {
        let (Some(said), Some(head)) = (failure.said.as_ref(), failure.changes.as_ref()) else {
            return Ok(());
        };
        if p.no_comments
            || status.phase != PrPhase::Open
            || head.head.is_empty()
            || head.head.len() > MAX_HEAD
            || p.roots
                .get(key)
                .is_none_or(|r| r.closed || r.pr.as_deref() != Some(&status.pr))
        {
            return Ok(());
        }
        let stamp = (status.pr.clone(), head.head.clone(), said.updated.clone());
        let Some(t) = p.state.items.get(key) else {
            return Ok(());
        };
        if t.comments_read.as_ref() == Some(&stamp) {
            return Ok(());
        }
        let Some(pr) = IssueRef::parse(&status.pr) else {
            return Ok(());
        };
        if p.comment_reads >= self.settings.review_comment_reads || self.pages_left() < 2 {
            return Ok(());
        }
        p.comment_reads += 1;
        self.spend_pages(1);
        let Some(inline) = self.source.review_comments(&pr, &said.author).await? else {
            return Ok(());
        };
        let seen = &t.comments_seen;
        let mut new: Vec<_> = said
            .bodies
            .iter()
            .chain(&inline)
            .filter(|c| !seen.contains(&c.id))
            .cloned()
            .collect();
        // Oldest first, so the log reads in the order they were said.
        new.sort_by(|a, b| a.at_ms.cmp(&b.at_ms).then_with(|| a.id.cmp(&b.id)));
        // A thread's replies share its id: the first one said counts.
        let mut ids = std::collections::HashSet::new();
        new.retain(|c| ids.insert(c.id.clone()));
        let mut written: Vec<String> = Vec::new();
        for chunk in new.chunks(MAX_REVIEW_COMMENTS) {
            let record = WorkRecord::ReviewComments {
                item: item.clone(),
                pr: status.pr.clone(),
                comments: chunk.to_vec(),
            };
            match self.tracker.append(&record).await? {
                Appended::Written => written.extend(chunk.iter().map(|c| c.id.clone())),
                Appended::Refused(why) if why == "format" => {
                    p.no_comments = true;
                    return Ok(());
                }
                Appended::Refused(why) => {
                    // Not sent again for this stamp; a new head or change tries the rest.
                    eprintln!("kbl-ingest: the review comments on {key} were refused: {why}");
                    written.extend(chunk.iter().map(|c| c.id.clone()));
                }
            }
        }
        if let Some(t) = p.state.items.get_mut(key) {
            t.comments_seen.extend(written);
            let over = t.comments_seen.len().saturating_sub(MAX_COMMENTS_SEEN);
            t.comments_seen.drain(..over);
            t.comments_read = Some(stamp);
        }
        Ok(())
    }
}
