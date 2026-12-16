//! The fold and what the page reads of it. `kbl-wasm`'s `Folder` is the same fold the
//! TypeScript page runs as WebAssembly; here it links in directly, on the web as part of the
//! page's own WebAssembly and on desktop and phones as native code.

use kbl_wasm::Folder;

use crate::logic::activity::ActivityEvent;
use crate::logic::charts::cumulative_flow;
use crate::logic::handoff::Handoffs;
use crate::logic::metrics::BASELINE_DAYS;
use crate::logic::overlap::{Overlaps, overlap_notes};
use crate::logic::story::Stories;
use crate::model::{
    BlockedRow, CumulativeFlow, FeatureSpecRow, ItemRow, MainRow, MetricsHead, ReviewLoad, Sources,
    StageTime, WaitOnPerson, WorkerRow,
};

/// Days the cumulative flow covers.
pub const FLOW_DAYS: u32 = 14;

/// The fold, with a count of the records it refused.
#[derive(Default)]
pub struct Board {
    folder: Folder,
    refused: u32,
}

/// Everything a view reads, built once per batch of records so every view sees one state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// The offset of the last record applied, or None before the first.
    pub head: Option<u64>,
    pub format: u32,
    pub items: Vec<ItemRow>,
    /// The Blocked items with what each waits on.
    pub blocked: Vec<BlockedRow>,
    /// File overlaps per item.
    pub overlaps: Overlaps,
    /// The story of each item with a recorded decision.
    pub stories: Stories,
    /// What each item's latest finished attempt handed off.
    pub handoffs: Handoffs,
    pub workers: Vec<WorkerRow>,
    pub mains: Vec<MainRow>,
    pub stage_times: Vec<StageTime>,
    pub wait_on_person: Option<WaitOnPerson>,
    pub review_load: ReviewLoad,
    pub sources: Sources,
    pub feature_count: u32,
    /// The features' spec rows, for System's spec freshness.
    pub features: Vec<FeatureSpecRow>,
    /// Open items per stage at the end of each of the last `FLOW_DAYS` days, or None when the
    /// fold cannot say.
    pub flow: Option<CumulativeFlow>,
    /// Records the fold did not read, counted and skipped.
    pub refused: u32,
}

/// The format of a refused record that is newer than this build reads.
#[derive(Debug, PartialEq, Eq)]
pub struct Newer(pub u32);

impl Board {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies one record. `Err` when the record's format is newer than this build reads: the
    /// fold then takes nothing more, because skipping it would show a state the log does not hold.
    pub fn apply(&mut self, offset: u64, payload: &[u8]) -> Result<bool, Newer> {
        // Offsets are below 2^53, so the f64 the wasm interface takes holds them exactly.
        if self.folder.apply(offset as f64, payload) {
            return Ok(true);
        }
        match self.folder.newer() {
            0 => {
                self.refused += 1;
                Ok(false)
            }
            n => Err(Newer(n)),
        }
    }

    /// What happened on one item, oldest first, refused records included and marked.
    pub fn activity(&self, item: &str) -> Vec<ActivityEvent> {
        parse(&self.folder.activity_json(item))
    }

    pub fn snapshot(&self, now_ms: f64) -> Snapshot {
        let format = self.folder.format();
        let mut items: Vec<ItemRow> = parse(&self.folder.items_json());
        for i in &mut items {
            i.format = format;
        }
        let metrics: Option<MetricsHead> =
            serde_json::from_str(&self.folder.metrics_json(now_ms, BASELINE_DAYS)).ok();
        let at = self.folder.at();
        Snapshot {
            head: (at >= 0.0).then_some(at as u64),
            format,
            items,
            blocked: parse(&self.folder.blocked_json()),
            overlaps: overlap_notes(&parse(&self.folder.overlaps_json())),
            stories: serde_json::from_str(&self.folder.stories_json()).unwrap_or_default(),
            handoffs: serde_json::from_str(&self.folder.handoffs_json()).unwrap_or_default(),
            workers: parse(&self.folder.workers_json()),
            mains: parse(&self.folder.mains_json()),
            stage_times: metrics
                .as_ref()
                .map(|m| m.stages.clone())
                .unwrap_or_default(),
            wait_on_person: metrics.map(|m| m.supervision.wait_on_person),
            review_load: serde_json::from_str(&self.folder.review_load_json()).unwrap_or_default(),
            sources: serde_json::from_str(&self.folder.sources_json(now_ms)).unwrap_or_default(),
            feature_count: self.folder.feature_count(),
            features: if self.folder.feature_count() > 0 {
                parse(&self.folder.features_json())
            } else {
                Vec::new()
            },
            flow: cumulative_flow(&self.folder.flow_json(now_ms, FLOW_DAYS)),
            refused: self.refused,
        }
    }
}

/// A list the fold answered with, or an empty one for an answer this build cannot read. The
/// fold and the page are built together, so an empty list here is a bug the tests catch.
fn parse<T: serde::de::DeserializeOwned>(json: &str) -> Vec<T> {
    serde_json::from_str(json).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(v: serde_json::Value) -> Vec<u8> {
        serde_json::to_vec(&v).unwrap()
    }

    #[test]
    fn a_record_becomes_an_item_row() {
        let mut b = Board::new();
        let r = rec(
            serde_json::json!({"actor":"person","by":"ana","at_ms":1000,"kind":"imported","item":"r1","source":"github","title":"first bug","upstream_id":"GetFelix/felix#1"}),
        );
        assert_eq!(b.apply(0, &r), Ok(true));
        let s = b.snapshot(2000.0);
        assert_eq!(s.items.len(), 1);
        assert_eq!(s.items[0].id, "r1");
        assert_eq!(s.items[0].upstream.as_deref(), Some("GetFelix/felix#1"));
        assert_eq!(s.refused, 0);
    }

    #[test]
    fn a_record_the_fold_does_not_read_is_counted() {
        let mut b = Board::new();
        assert_eq!(b.apply(0, b"not json"), Ok(false));
        assert_eq!(b.snapshot(0.0).refused, 1);
    }

    #[test]
    fn the_cumulative_flow_counts_open_items_per_stage_per_day() {
        const H: f64 = 3_600_000.0;
        const D: f64 = 24.0 * H;
        let mut b = Board::new();
        let mut at = 0;
        let mut put = |t: f64, r: serde_json::Value, by: &str, actor: &str| {
            let mut r = r;
            let o = r.as_object_mut().unwrap();
            o.insert("at_ms".into(), (t as u64).into());
            o.insert("by".into(), by.into());
            o.insert("actor".into(), actor.into());
            assert_eq!(b.apply(at, &rec(r)), Ok(true), "record {at}");
            at += 1;
        };
        // a: imported on day 0, closed on day 1. b: imported on day 1 and still open.
        put(
            2.0 * H,
            serde_json::json!({"kind":"imported","item":"a","source":"github","upstream_id":"o/r#1","title":"a"}),
            "ingest",
            "tracker",
        );
        put(
            D + 2.0 * H,
            serde_json::json!({"kind":"closed","item":"a","why":"wontfix"}),
            "gabriel",
            "person",
        );
        put(
            D + 3.0 * H,
            serde_json::json!({"kind":"imported","item":"b","source":"github","upstream_id":"o/r#2","title":"b"}),
            "ingest",
            "tracker",
        );
        let f = b.snapshot(30.0 * D).flow.unwrap();
        assert_eq!(f.days.len(), FLOW_DAYS as usize);
        assert!(
            f.days.iter().all(|d| d.total == 1),
            "a closed item leaves every band; the open one stays"
        );
        assert_eq!(f.days.last().unwrap().end_ms, 30.0 * D);
        assert!(!f.partial);
    }
}
