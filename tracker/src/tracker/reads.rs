//! What a person reads through the tracker: the items as the fold sees them,
//! and the records about one item.

use std::collections::HashMap;

use kbl_core::names::{ItemId, Key};
use kbl_core::work::{Target, WORK_EVENTS, WorkRecord, read};
use kbl_core::work_fold::Stage;
use serde_json::{Value, json};

use super::{Error, Tracker};
use crate::felix::Broker;

/// Most records one history answer carries. `next` names where to go on.
pub(crate) const HISTORY_PAGE: usize = 500;

/// The widest window the metrics reads take, in days.
pub(crate) const MAX_WINDOW_DAYS: u64 = 366;

const DAY_MS: u64 = 86_400_000;

/// The most incidents one read lists; `count` says how many matched.
pub(crate) const MAX_INCIDENTS_READ: usize = 100;

/// Most records one history answer reads, matching or not.
pub(crate) const HISTORY_SCAN: usize = 20_000;

impl<B: Broker> Tracker<B> {
    /// Every item, or those in `stage`, in id order.
    pub(crate) async fn items(&self, stage: Option<Stage>) -> Result<Value, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let s = &core.state;
        let now = super::now_ms();
        let items: Vec<Value> = s
            .items
            .values()
            .filter(|i| stage.is_none() || s.stage(&i.id) == stage)
            .map(|i| {
                json!({
                    "block": i.block.as_ref().filter(|b| b.holds_at(now)),
                    "item": i.id,
                    "title": i.title,
                    "work": i.work,
                    "stage": s.stage(&i.id),
                    "needs": s.needs_you(&i.id),
                    "tier": i.tier,
                    "parent": i.parent,
                    "root": i.root,
                    "held_by": i.hold.as_ref().map(|h| &h.by),
                    "flagged": i.flagged,
                    "assignee": i.assignee,
                    "closed": i.closed,
                })
            })
            .collect();
        Ok(json!({ "items": items, "at": s.at }))
    }

    /// What waits on a person, in the order My queue shows it: unknown start
    /// first (it began before this tracker's snapshot), then longest wait,
    /// then lower tier. `viewer`'s list: an item assigned to another person
    /// is left out. `count` is the whole queue; `queue` holds its first
    /// `limit` entries.
    pub(crate) async fn queue(&self, viewer: &Key, limit: usize) -> Result<Value, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let s = &core.state;
        let all = s.queue_for(super::now_ms(), Some(viewer));
        let count = all.len();
        let entries: Vec<Value> = all
            .into_iter()
            .take(limit)
            .map(|e| {
                let it = &s.items[&e.item];
                json!({
                    "item": e.item,
                    "title": it.title,
                    "work": it.work,
                    "stage": s.stage(&e.item),
                    "needs": s.needs_you(&e.item),
                    "wait": e.kind,
                    "tier": e.tier,
                    "since_ms": e.since_ms,
                    "root": it.root,
                    "assignee": e.assignee,
                })
            })
            .collect();
        let at = s.at;
        drop(core);
        Ok(json!({ "queue": entries, "count": count, "at": at }))
    }

    /// Time to first human action over the last `days` days, team level:
    /// count, p50 and p90 of the waits a person ended, and the waits still open.
    pub(crate) async fn time_to_human_action(&self, days: u64) -> Result<Value, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let to = super::now_ms();
        let from = to.saturating_sub(days.saturating_mul(DAY_MS));
        let stats = core.state.time_to_human_action(from, to);
        Ok(json!({ "days": days, "stats": stats, "at": core.state.at }))
    }

    /// How many of the summaries a person marked in the last `days` days were
    /// marked accurate, and how many finished attempts have no mark. Team level.
    pub(crate) async fn summary_trust(&self, days: u64) -> Result<Value, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        // The window is half open, so a mark written this millisecond needs the +1.
        let to = super::now_ms() + 1;
        let from = to.saturating_sub(days.saturating_mul(DAY_MS));
        let stats = core.state.summary_trust(from, to);
        Ok(json!({ "days": days, "stats": stats, "at": core.state.at }))
    }

    /// Merges per risk lane whose merge was seen in the last `days` days,
    /// and how many open requests sit in each lane now, with each open
    /// request's lane and the repos' lane rules. Shadow only: nothing merges
    /// by a lane.
    pub(crate) async fn lane_metrics(&self, days: u64, within: u64) -> Result<Value, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let s = &core.state;
        let to = super::now_ms() + 1;
        let from = to.saturating_sub(days.saturating_mul(DAY_MS));
        let open: Vec<Value> = s
            .items
            .values()
            .filter(|it| it.closed.is_none())
            .filter_map(|it| Some(json!({ "item": it.id, "lane": s.lane(&it.id)? })))
            .collect();
        let due: Vec<Value> = s
            .auto_merges_due()
            .into_iter()
            .map(|(item, pr, head)| json!({ "item": item, "pr": pr, "head": head }))
            .collect();
        Ok(json!({
            "days": days,
            "stats": s.lane_stats(from, to),
            // Revert and rework within `within` days of each merge in the window.
            "baselines": s.baselines(from, to, within),
            "open": open,
            "rules": s.lanes,
            "auto_merge": s.auto_merges,
            "due": due,
            "at": s.at,
        }))
    }

    /// Incidents that started in the last `days` days, newest first, at most
    /// [`MAX_INCIDENTS_READ`]: in `env` only when given, unresolved only
    /// when `open`. Each carries its suspects, which the fold derives on
    /// this read, and a person's attribution if there is one.
    pub(crate) async fn incidents(
        &self,
        days: u64,
        env: Option<&str>,
        open: bool,
    ) -> Result<Value, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let s = &core.state;
        let to = super::now_ms() + 1;
        let from = to.saturating_sub(days.saturating_mul(DAY_MS));
        let mut picked: Vec<&kbl_core::work_fold::Incident> = s
            .incidents
            .iter()
            .filter(|i| (from..to).contains(&i.started_ms))
            .filter(|i| env.is_none_or(|e| i.env == e))
            .filter(|i| !open || i.resolved_ms.is_none())
            .collect();
        picked.sort_by_key(|i| std::cmp::Reverse((i.started_ms, i.at)));
        let count = picked.len();
        let incidents: Vec<Value> = picked
            .into_iter()
            .take(MAX_INCIDENTS_READ)
            .map(|i| {
                let mut v = json!(i);
                v["suspects"] = json!(s.incident_suspects(i));
                v
            })
            .collect();
        Ok(json!({
            "days": days,
            "count": count,
            "incidents": incidents,
            "at": s.at,
        }))
    }

    /// Each repo's line: whether a red default branch stops it, its stop if
    /// it is stopped, the items the stop holds back now and its last stops.
    pub(crate) async fn lines(&self) -> Result<Value, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let s = &core.state;
        let lines: Vec<Value> = s
            .lines
            .iter()
            .map(|l| {
                json!({
                    "target": l.target,
                    "on_main_red": l.on_main_red,
                    "stop": l.stop,
                    "waiting": s.line_waiting(&l.target),
                    "history": l.history,
                })
            })
            .collect();
        Ok(json!({ "lines": lines, "at": s.at }))
    }

    /// The repo each item's work is in; none for one with no target in its
    /// ancestry, or no such item.
    pub(crate) async fn targets_of(&self, items: &[ItemId]) -> Result<Vec<Option<Target>>, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        Ok(items
            .iter()
            .map(|id| core.state.target_of(id).cloned())
            .collect())
    }

    /// One item as the fold holds it, with its stage and why it needs a person.
    pub(crate) async fn item(&self, id: &ItemId) -> Result<Value, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let s = &core.state;
        let it = s.items.get(id).ok_or_else(unknown_item)?;
        let waits_on: Vec<&ItemId> = s
            .edges
            .iter()
            .filter(|(a, _)| a == id)
            .map(|(_, b)| b)
            .collect();
        Ok(json!({
            "item": it,
            "stage": s.stage(id),
            "needs": s.needs_you(id),
            "waits_on": waits_on,
            "related": s.related_to(id).collect::<Vec<_>>(),
            // The root's risk lane, shadow only; null for a child or a root
            // with no request.
            "lane": s.lane(id),
            // What the root's request does to the structure, from format 61.
            "structure": s.structure_view(id),
            "at": s.at,
        }))
    }

    /// A retro as a person decides it: its note (repo, signals, count,
    /// threshold, group and proposal) and what its signals said, read back
    /// from the log: `said` has one entry per signal record, oldest first,
    /// with its `text`, and for a `review_comments` record its `pr` and
    /// `comments`. A record retention trimmed has neither. `not_retro` for
    /// any other item.
    pub(crate) async fn retro_read(&self, id: &ItemId) -> Result<Value, Error> {
        self.begin().await?;
        let (note, offsets) = {
            let core = self.0.core.lock().await;
            let it = core.state.items.get(id).ok_or_else(unknown_item)?;
            let note = it.retro.clone().ok_or_else(|| Error::Refused {
                why: "not_retro".into(),
            })?;
            let mut offsets: Vec<u64> = note.signals.iter().map(|s| s.at).collect();
            offsets.sort_unstable();
            offsets.dedup();
            (note, offsets)
        };
        let records = self.read_records(&offsets).await?;
        let said: Vec<Value> = offsets
            .iter()
            .map(|o| match records.get(o).and_then(Option::as_ref) {
                None => json!({ "at": o }),
                Some(WorkRecord::ReviewComments { pr, comments, .. }) => json!({
                    "at": o,
                    "text": super::texts::review_comments_text(pr, comments),
                    "pr": pr,
                    "comments": comments,
                }),
                Some(rec) => json!({
                    "at": o,
                    "text": super::texts::text_of(rec)
                        .or_else(|| super::texts::signal_text(rec))
                        .and_then(|c| match c {
                            kbl_core::content::Content::Text(t) => Some(t),
                            kbl_core::content::Content::Artifact(_) => None,
                        }),
                }),
            })
            .collect();
        Ok(json!({ "item": id, "retro": note, "said": said }))
    }

    /// A merged root's provenance: an in-toto statement for the commit its
    /// request merged as, built from the fold (docs/work-tracker.md#provenance).
    pub(crate) async fn provenance(&self, id: &ItemId) -> Result<Value, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        kbl_core::provenance::statement(&core.state, id).map_err(|e| Error::Refused {
            why: e.as_str().into(),
        })
    }

    /// The records on `work.events` about `id`, oldest first, from offset
    /// `from`: those that name it, and records that point at it (links,
    /// prerequisites, a triage answer that calls it a duplicate). A record
    /// the fold refused on replay carries `rejected`. `next` is where to go
    /// on: after [`HISTORY_PAGE`] records, or after [`HISTORY_SCAN`] scanned.
    pub(crate) async fn history(&self, id: &ItemId, from: u64) -> Result<Value, Error> {
        self.history_capped(id, from, HISTORY_PAGE, HISTORY_SCAN)
            .await
    }

    async fn history_capped(
        &self,
        id: &ItemId,
        from: u64,
        most: usize,
        scan: usize,
    ) -> Result<Value, Error> {
        self.begin().await?;
        let (rejected, at): (HashMap<u64, _>, _) = {
            let core = self.0.core.lock().await;
            if !core.state.items.contains_key(id) {
                return Err(unknown_item());
            }
            let rejected = core.state.rejections.iter().map(|r| (r.offset, r.why));
            (rejected.collect(), core.state.at)
        };
        let mut records = Vec::new();
        let mut scanned = 0;
        let mut cursor = Some(from);
        let mut next = None;
        // Read page by page, so a long log costs one bounded answer at a time.
        'pages: while let Some(at_offset) = cursor {
            let (page, after) = self
                .io(None, self.0.broker.read_page(WORK_EVENTS, at_offset))
                .await
                .map_err(Error::Felix)?;
            for (offset, payload) in page.into_iter().filter(|(o, _)| *o >= from) {
                if records.len() == most || scanned == scan {
                    next = Some(offset);
                    break 'pages;
                }
                scanned += 1;
                // Malformed and newer records are both left out; the state
                // the other calls serve stopped at a newer one already.
                let Ok(rec) = read(&payload) else { continue };
                if !about(&rec.record, id) {
                    continue;
                }
                let mut v = json!({ "offset": offset, "record": rec });
                if let Some(why) = rejected.get(&offset) {
                    v["rejected"] = json!(why);
                }
                records.push(v);
            }
            cursor = after;
        }
        Ok(json!({ "records": records, "next": next, "at": at }))
    }
}

/// Whether `record` is about `id`: it names it, or points at it.
fn about(record: &WorkRecord, id: &ItemId) -> bool {
    record.item() == Some(id)
        || match record {
            WorkRecord::Linked { to, .. }
            | WorkRecord::Unlinked { to, .. }
            | WorkRecord::Related { to, .. }
            | WorkRecord::Unrelated { to, .. } => to == id,
            WorkRecord::Prerequisite {
                prerequisite,
                triage,
                ..
            } => prerequisite == id || triage.as_ref() == Some(id),
            WorkRecord::Triaged { duplicate_of, .. } => duplicate_of.as_ref() == Some(id),
            _ => false,
        }
}

fn unknown_item() -> Error {
    Error::Refused {
        why: "unknown_item".into(),
    }
}

#[cfg(test)]
mod tests;
