//! The fold and what the page reads of it. `kbl-wasm`'s `Folder` is the same fold the
//! TypeScript page runs as WebAssembly; here it links in directly, on the web as part of the
//! page's own WebAssembly and on desktop and phones as native code.

use std::collections::BTreeMap;

use kbl_wasm::Folder;

use crate::logic::activity::ActivityEvent;
use crate::logic::charts::cumulative_flow;
use crate::logic::handoff::Handoffs;
use crate::logic::metrics::BASELINE_DAYS;
use crate::logic::overlap::{Overlaps, overlap_notes};
use crate::logic::story::Stories;
use crate::logic::writes::Answered;
use crate::model::{
    BlockedRow, CumulativeFlow, FeatureSpecRow, ItemRow, LineRow, MainRow, MetricsHead, ReviewLoad,
    Sources, StageTime, TailRow, WaitOnPerson, WorkerRow,
};

/// Days the cumulative flow covers.
pub const FLOW_DAYS: u32 = 14;

/// The fold, with a count of the records it refused.
#[derive(Default)]
pub struct Board {
    folder: Folder,
    refused: u32,
    /// Each question's text by its offset, which the fold does not keep.
    questions: BTreeMap<u64, String>,
    /// The latest answer on each item, until a new question on it.
    answered: BTreeMap<String, Answered>,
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
    /// The newest events across items, oldest first, every project's.
    pub tail: Vec<TailRow>,
    pub mains: Vec<MainRow>,
    /// Each repo's line, stopped or running.
    pub lines: Vec<LineRow>,
    /// The incidents the fold keeps, with their suspects (format 60).
    pub incidents: Vec<crate::logic::incidents::IncidentRow>,
    pub stage_times: Vec<StageTime>,
    pub wait_on_person: Option<WaitOnPerson>,
    pub review_load: ReviewLoad,
    pub sources: Sources,
    /// Open and newly arrived roots by upstream place, for the Sources page's status.
    pub places: Vec<crate::logic::sources::Place>,
    pub feature_count: u32,
    /// The features' rows: the Features list, Home's lights and System's spec freshness.
    pub features: Vec<FeatureSpecRow>,
    /// Open items per stage at the end of each of the last `FLOW_DAYS` days, or None when the
    /// fold cannot say.
    pub flow: Option<CumulativeFlow>,
    /// Records the fold did not read, counted and skipped.
    pub refused: u32,
    /// Each question's text by its offset, for the answer form.
    pub questions: BTreeMap<u64, String>,
    /// The latest answer on each item, so a second answer to the same question is not sent.
    pub answered: BTreeMap<String, Answered>,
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
            self.note(offset, payload);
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

    /// Keeps what the page reads of a question or an answer that the fold does not: the
    /// question's words, and who answered which question with what.
    fn note(&mut self, offset: u64, payload: &[u8]) {
        // Most records are neither; only these carry the word. A claim matters only while an
        // answer waits for a worker to take it up.
        let has = |word: &[u8]| payload.windows(word.len()).any(|w| w == word);
        if !has(b"question") && (self.answered.is_empty() || !has(b"claimed")) {
            return;
        }
        let Ok(r) = serde_json::from_slice::<serde_json::Value>(payload) else {
            return;
        };
        let text = |r: &serde_json::Value| {
            r.get("text")
                .and_then(|t| t.get("text"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        };
        let Some(item) = r.get("item").and_then(serde_json::Value::as_str) else {
            return;
        };
        match r.get("kind").and_then(serde_json::Value::as_str) {
            Some("question") => {
                if let Some(t) = text(&r) {
                    self.questions.insert(offset, t);
                }
                self.answered.remove(item);
            }
            Some("answer") => {
                if let Some(q) = r.get("question").and_then(serde_json::Value::as_u64) {
                    self.answered.insert(
                        item.to_string(),
                        Answered {
                            question: q,
                            at: offset,
                            by: r
                                .get("by")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or_default()
                                .to_string(),
                            text: text(&r).unwrap_or_default(),
                            chosen: r
                                .get("chosen")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_string),
                            picked_up: None,
                        },
                    );
                }
            }
            // The first claim after an answer names the worker that took it up.
            Some("claimed") => {
                if let Some(a) = self.answered.get_mut(item)
                    && a.picked_up.is_none()
                    && let Some(by) = r.get("by").and_then(serde_json::Value::as_str)
                {
                    let attempt = r
                        .get("attempt")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0);
                    a.picked_up = Some((by.to_string(), attempt as u32));
                }
            }
            _ => {}
        }
    }

    /// The team numbers over the last `days`, or None when the fold's answer does not read.
    pub fn metrics(&self, now_ms: f64, days: u32) -> Option<crate::logic::numbers::MetricsReport> {
        crate::logic::numbers::parse_report(&self.folder.metrics_json(now_ms, days))
    }

    /// The factory scorecard over the last `days`, or None when the fold's answer does not read.
    pub fn scorecard(&self, now_ms: f64, days: u32) -> Option<crate::logic::scorecard::Scorecard> {
        crate::logic::scorecard::parse(&self.folder.scorecard_json(now_ms, days))
    }

    /// What claims cost and every price set, from the fold.
    pub fn spend(&self) -> Option<crate::logic::spend::Spend> {
        crate::logic::spend::parse_spend(&self.folder.spend_json())
    }

    /// What happened on one item, oldest first, refused records included and marked.
    pub fn activity(&self, item: &str) -> Vec<ActivityEvent> {
        parse(&self.folder.activity_json(item))
    }

    /// Feature `id` as the log holds it, or None for an id that is no feature.
    pub fn feature_page(&self, id: &str) -> Option<crate::logic::features::FeaturePage> {
        serde_json::from_str(&self.folder.feature_json(id))
            .ok()
            .flatten()
    }

    /// The dependency graph of feature `id`, laid out by the fold, or None for an id that is no
    /// feature.
    pub fn feature_graph(&self, id: &str) -> Option<crate::logic::feature_graph::FeatureGraph> {
        crate::logic::feature_graph::parse_graph(&self.folder.feature_graph_json(id))
    }

    /// Every open item on one graph, laid out by the fold.
    pub fn work_map(&self) -> Option<crate::logic::work_map::WorkMap> {
        crate::logic::work_map::parse_map(&self.folder.work_map_json())
    }

    /// Where `repo`'s open work sits on its architecture `tree`, as the tracker serves it.
    pub fn architecture_places(
        &self,
        repo: &str,
        tree: &str,
    ) -> Result<crate::logic::arch::Places, String> {
        crate::logic::arch::parse_places(&self.folder.architecture_places_json(repo, tree))
    }

    /// Where the roots `repo` merged in `from_ms..to_ms` struggled, per element of `tree`.
    pub fn architecture_hotspots(
        &self,
        repo: &str,
        tree: &str,
        from_ms: f64,
        to_ms: f64,
    ) -> Result<crate::logic::arch::heat::Hot, String> {
        crate::logic::arch::heat::parse_hot(
            &self
                .folder
                .architecture_hotspots_json(repo, tree, from_ms, to_ms),
        )
    }

    /// The slice of `repo`'s architecture `tree` that `item`'s work touches, as its agent is
    /// given it. None when the item is not in the repo.
    pub fn architecture_slice(
        &self,
        repo: &str,
        tree: &str,
        item: &str,
    ) -> Result<Option<crate::logic::arch::AgentSlice>, String> {
        crate::logic::arch::parse_slice(&self.folder.architecture_slice_json(repo, tree, item))
    }

    /// How many times the fold has laid a graph out, so a test can see a status change lays out
    /// nothing.
    #[cfg(test)]
    pub fn graph_layout_builds(&self) -> u32 {
        self.folder.graph_layout_builds()
    }

    /// The editor's flow preview of an unsaved text of doc `a`, or None for a doc the fold does
    /// not know.
    pub fn flow_preview(
        &self,
        feature: &str,
        a: u32,
        text: &str,
    ) -> Option<crate::logic::flow::FlowPreview> {
        crate::logic::flow::parse_flow_preview(&self.folder.flow_preview(feature, a, text))
    }

    /// What publishing `commit` would do on this fold, or None for an answer it cannot read.
    pub fn publish_preview(
        &self,
        feature: &str,
        by: &str,
        commit: &str,
        covers: &[u32],
        resplit: bool,
    ) -> Option<crate::logic::features::PublishPreview> {
        let covers = serde_json::to_string(covers).ok()?;
        crate::logic::features::parse_preview(
            &self
                .folder
                .publish_preview(feature, by, commit, &covers, resplit),
        )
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
            tail: parse(&self.folder.tail_json()),
            mains: parse(&self.folder.mains_json()),
            lines: parse(&self.folder.lines_json()),
            incidents: parse(&self.folder.incidents_json()),
            stage_times: metrics
                .as_ref()
                .map(|m| m.stages.clone())
                .unwrap_or_default(),
            wait_on_person: metrics.map(|m| m.supervision.wait_on_person),
            review_load: serde_json::from_str(&self.folder.review_load_json()).unwrap_or_default(),
            sources: serde_json::from_str(&self.folder.sources_json(now_ms)).unwrap_or_default(),
            places: parse(&self.folder.places_json(now_ms)),
            feature_count: self.folder.feature_count(),
            features: if self.folder.feature_count() > 0 {
                parse(&self.folder.features_json())
            } else {
                Vec::new()
            },
            flow: cumulative_flow(&self.folder.flow_json(now_ms, FLOW_DAYS)),
            refused: self.refused,
            questions: self.questions.clone(),
            answered: self.answered.clone(),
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
    fn a_question_keeps_its_text_and_an_answer_is_kept_until_the_next_question() {
        let mut b = Board::new();
        let q = |t: &str| {
            serde_json::to_vec(
                &serde_json::json!({"kind":"question","item":"q1","attempt":1,"text":{"text":t}}),
            )
            .unwrap()
        };
        b.note(7, &q("Once or per attempt?"));
        assert_eq!(
            b.questions.get(&7).map(String::as_str),
            Some("Once or per attempt?")
        );
        let a = serde_json::json!({"kind":"answer","item":"q1","question":7,"by":"ana","text":{"text":""},"chosen":"Once"});
        b.note(8, &serde_json::to_vec(&a).unwrap());
        let got = b.answered.get("q1").expect("the answer is kept");
        assert_eq!(
            (got.question, got.by.as_str(), got.chosen.as_deref()),
            (7, "ana", Some("Once"))
        );
        assert_eq!(got.at, 8);
        // The first claim after the answer names the worker that took it up; a later one does not.
        let claim = |by: &str, n: u64| {
            serde_json::to_vec(
                &serde_json::json!({"kind":"claimed","item":"q1","by":by,"attempt":n}),
            )
            .unwrap()
        };
        b.note(9, &claim("sup-a", 2));
        b.note(10, &claim("sup-b", 3));
        assert_eq!(b.answered["q1"].picked_up, Some(("sup-a".to_string(), 2)));
        // A new question on the item clears what answered the old one.
        b.note(11, &q("Which client?"));
        assert!(!b.answered.contains_key("q1"));
        // A record that is neither is not parsed at all.
        b.note(12, b"{not json but no such word}");
        assert_eq!(b.questions.len(), 2);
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

    fn graph_log() -> Board {
        let mut b = Board::new();
        let mut at = 0;
        let mut send = |b: &mut Board, v: serde_json::Value| {
            let mut v = v;
            v["v"] = 30.into();
            v["at_ms"] = (1000 + at).into();
            v["by"] = "ana".into();
            v["actor"] = "person".into();
            assert_eq!(b.apply(at as u64, &rec(v.clone())), Ok(true), "{v}");
            at += 1;
        };
        send(&mut b, serde_json::json!({"kind":"format_raised","to":30}));
        send(
            &mut b,
            serde_json::json!({"kind":"feature_created","item":"f1","title":"Retention","owner":"ana","source":"github","repo":"GetFelix/felix","items":60,"max_depth":4}),
        );
        for t in ["t1", "t2", "t3", "t4", "t5", "t6"] {
            send(
                &mut b,
                serde_json::json!({"kind":"proposed","item":t,"parent":"f1","key":t,"work":"test","title":format!("Item {t}")}),
            );
        }
        for (a, z) in [("t2", "t1"), ("t3", "t2"), ("t4", "t2"), ("t5", "t1")] {
            send(&mut b, serde_json::json!({"kind":"linked","item":a,"to":z}));
        }
        b
    }

    #[test]
    fn the_fold_lays_a_feature_graph_out_and_only_a_feature_has_one() {
        use crate::logic::feature_graph::{GraphStatus, status_of};
        let b = graph_log();
        assert!(b.feature_graph("t1").is_none());
        assert!(b.feature_graph("nope").is_none());
        let g = b.feature_graph("f1").unwrap();
        let cols: Vec<(&str, u32)> = g.nodes.iter().map(|n| (n.id.as_str(), n.col)).collect();
        assert_eq!(
            cols,
            [
                ("t1", 0),
                ("t2", 1),
                ("t3", 2),
                ("t4", 2),
                ("t5", 1),
                ("t6", 0)
            ]
        );
        assert_eq!(g.critical, ["t1", "t2", "t3"]);
        assert_eq!(g.ready, ["t1", "t6"]);
        let t1 = &g.nodes[0];
        assert_eq!(t1.holds, 4);
        assert_eq!(
            g.nodes[3].chain.as_deref(),
            Some(&["t1".to_string(), "t2".to_string()][..])
        );
        let st: Vec<GraphStatus> = g.nodes.iter().map(status_of).collect();
        assert_eq!(st[0], GraphStatus::Ready);
        assert_eq!(st[1], GraphStatus::Blocked);
        assert_eq!(b.graph_layout_builds(), 1);
    }
}
