//! The work fold from `kbl-core` as WebAssembly, for the dashboard.
//!
//! The page feeds it the payloads it reads from `work.events` and renders what
//! it returns. It adds no rules of its own: the state is the same fold the
//! tracker runs, so the two cannot disagree about an item's stage.

// `items_json` builds one large `json!` object per item.
#![recursion_limit = "256"]

mod activity;
mod features;
mod intake;
mod metrics;

pub use activity::TAIL_LINES;
pub use intake::{check_source_rules, check_template_rules, source_id_problem};
/// Sealed secrets: the Sources page seals a pasted token to the worker keys in the browser.
pub use kbl_core::sealed;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

use kbl_core::content::Content;
use kbl_core::graph::{self, Layout};
use kbl_core::names::ItemId;
use kbl_core::overlap::{FILES_ENTRY, files_offset, overlaps};
use kbl_core::story::{Kept, accepted, has_story, story};
use kbl_core::work::{PrPhase, ReadError, WorkKind, WorkLogged, WorkRecord, read};
use kbl_core::work_fold::{Project, Stage, State};
use serde_json::json;
use wasm_bindgen::prelude::*;

const DAY_MS: u64 = 86_400_000;

/// The summary of a doc's text, by the same function ingest runs to write a
/// `doc_read`, so a preview of an unsaved edit agrees with the fold. `kind` is a
/// doc kind (`api`, `model`, `spec`, `design`, `component`, `flow`) and `path`
/// the file's repo path. Answers `{"summary": ...}`, or `{"error": "<code>"}`.
#[wasm_bindgen]
pub fn summarize_doc(kind: &str, path: &str, text: &str) -> String {
    use kbl_core::doc_read::summarize;
    use kbl_core::work::DocKind;
    let Ok(kind) = serde_json::from_value::<DocKind>(json!(kind)) else {
        return json!({ "error": "unsupported_kind" }).to_string();
    };
    match summarize(kind, path, text.as_bytes()) {
        Ok(summary) => json!({ "summary": summary }).to_string(),
        Err(code) => json!({ "error": code.as_str() }).to_string(),
    }
}

/// The model form of a `model` doc's text (docs/design/spec-editor.md#structured-forms):
/// `{"form": ...}`, or `{"error": "<code>"}` for a file the form cannot read.
#[wasm_bindgen]
pub fn model_form(path: &str, text: &str) -> String {
    match kbl_core::model_form::form(path, text) {
        Ok(form) => json!({ "form": form }).to_string(),
        Err(code) => json!({ "error": code.as_str() }).to_string(),
    }
}

/// What is wrong with a model's text for the keywords the form edits, as
/// `[{pointer, line, message, link?}]`. `linked` is `[{path, defs}]`, the linked
/// docs a `$ref` may name; anything else that does not parse counts as none.
/// `link` is the repo path of a file the text names that is not linked.
#[wasm_bindgen]
pub fn model_problems(path: &str, text: &str, linked: &str) -> String {
    let linked: Vec<kbl_core::model_form::Linked> =
        serde_json::from_str(linked).unwrap_or_default();
    problems_json(text, kbl_core::model_form::problems(path, text, &linked))
}

fn problems_json(text: &str, problems: Vec<kbl_core::model_form::Problem>) -> String {
    let out: Vec<serde_json::Value> = problems
        .into_iter()
        .map(|p| {
            let line = if p.pointer.is_empty() && p.at == 0 {
                0
            } else {
                text[..p.at.min(text.len())].matches('\n').count() + 1
            };
            let mut v = json!({ "pointer": p.pointer, "line": line, "message": p.message });
            if let Some(link) = p.link {
                v["link"] = json!(link);
            }
            v
        })
        .collect();
    serde_json::Value::Array(out).to_string()
}

/// A text edit as the page applies it: `{start, end, text}` with offsets in
/// UTF-16 code units, as a textarea counts them, or `{"error": why}`.
fn edit_json(text: &str, made: Result<kbl_core::model_form::TextEdit, String>) -> String {
    match made {
        Ok(e) => {
            let units = |b: usize| text[..b].encode_utf16().count();
            json!({ "start": units(e.start), "end": units(e.end), "text": e.text }).to_string()
        }
        Err(why) => json!({ "error": why }).to_string(),
    }
}

/// The text replacement one form change makes: `{start, end, text}`, with
/// offsets in UTF-16 code units as a textarea counts them, or `{"error": why}`.
/// `edit` is a [`kbl_core::model_form::Edit`] as JSON.
#[wasm_bindgen]
pub fn model_edit(path: &str, text: &str, edit: &str) -> String {
    let Ok(edit) = serde_json::from_str::<kbl_core::model_form::Edit>(edit) else {
        return json!({ "error": "The page sent a change this build does not read." }).to_string();
    };
    edit_json(text, kbl_core::model_form::edit(path, text, &edit))
}

/// The API form of an `api` doc's text: `{"form": ...}`, or `{"error": "<code>"}`
/// for a file the form cannot read.
#[wasm_bindgen]
pub fn api_form(path: &str, text: &str) -> String {
    match kbl_core::api_form::form(path, text) {
        Ok(form) => json!({ "form": form }).to_string(),
        Err(code) => json!({ "error": code.as_str() }).to_string(),
    }
}

/// What is wrong with an API's text for the parts the form edits, in the
/// shape [`model_problems`] answers.
#[wasm_bindgen]
pub fn api_problems(path: &str, text: &str, linked: &str) -> String {
    let linked: Vec<kbl_core::model_form::Linked> =
        serde_json::from_str(linked).unwrap_or_default();
    problems_json(text, kbl_core::api_form::problems(path, text, &linked))
}

/// The text replacement one API form change makes, as [`model_edit`] answers.
/// `edit` is a [`kbl_core::api_form::ApiEdit`] as JSON.
#[wasm_bindgen]
pub fn api_edit(path: &str, text: &str, edit: &str) -> String {
    let Ok(edit) = serde_json::from_str::<kbl_core::api_form::ApiEdit>(edit) else {
        return json!({ "error": "The page sent a change this build does not read." }).to_string();
    };
    edit_json(text, kbl_core::api_form::edit(path, text, &edit))
}

/// The endpoint preview of an unsaved API text and the rels the fold derives
/// once it is merged and read: `{ops, rels, unlinked}`, or `{"error": "<code>"}`.
/// `docs` is `{"own": a, "repo": ..., "docs": [{a, repo, path}]}`, the doc being
/// edited and the feature's linked docs.
#[wasm_bindgen]
pub fn api_preview(path: &str, text: &str, docs: &str) -> String {
    let d: serde_json::Value = serde_json::from_str(docs).unwrap_or_default();
    let (Some(own), Some(repo)) = (
        d["own"].as_u64().and_then(|a| u32::try_from(a).ok()),
        d["repo"].as_str(),
    ) else {
        return json!({ "error": "bad_syntax" }).to_string();
    };
    let linked: Vec<kbl_core::api_form::LinkedDoc> =
        serde_json::from_value(d["docs"].clone()).unwrap_or_default();
    match kbl_core::api_form::preview(path, text, own, repo, &linked) {
        Ok(p) => serde_json::to_string(&p).unwrap_or_default(),
        Err(code) => json!({ "error": code.as_str() }).to_string(),
    }
}

/// The model's reference graph, placed by the dependency graph's layout:
/// `{nodes, edges, columns, rows, omitted}`, or `{"error": "<code>"}`.
#[wasm_bindgen]
pub fn model_graph(path: &str, text: &str) -> String {
    match kbl_core::model_form::ref_graph(path, text) {
        Ok(g) => serde_json::to_string(&g).unwrap_or_default(),
        Err(code) => json!({ "error": code.as_str() }).to_string(),
    }
}

/// The sections of a Markdown doc's text and the rulings its `kbl` markers
/// name, by the walk the `doc_read` summary is built from, so the margin's
/// coverage is the fold's `covers`: `{sections: [{slug, title, level, line,
/// covers, marker}], before, covers}`.
#[wasm_bindgen]
pub fn spec_outline(text: &str) -> String {
    serde_json::to_string(&kbl_core::spec_marks::outline(text)).unwrap_or_default()
}

/// The text edit that names ruling `n` in the marker under heading `section`,
/// as [`model_edit`] answers.
#[wasm_bindgen]
pub fn spec_cover(text: &str, section: &str, n: u32) -> String {
    edit_json(text, kbl_core::spec_marks::cover(text, section, n))
}

/// The line diff of two versions of a Markdown doc with the rulings each change
/// brings in or drops: `{hunks: [{section?, brought, dropped, lines: [{change,
/// old?, new?, text}]}], brought, dropped, added, removed, omitted, too_large}`.
#[wasm_bindgen]
pub fn spec_diff(old: &str, new: &str) -> String {
    serde_json::to_string(&kbl_core::spec_marks::diff(old, new)).unwrap_or_default()
}

/// A flow doc's text as the list form reads it (docs/design/spec-editor.md#flowcharts):
/// `{diagram: {kind, keyword?, direction?, nodes, edges, notes, unsupported,
/// unread, too_large}, bindings, problems}`, with lines counted from 1. The
/// bindings are what `doc_read`'s summary holds once the text is merged and read.
#[wasm_bindgen]
pub fn flow_read(text: &str) -> String {
    serde_json::to_string(&kbl_core::flow::read(text)).unwrap_or_default()
}

/// A stored call-graph slice as the page draws it
/// (docs/design/spec-editor.md#call-graph): `{repo, commit, nodes: [{symbol,
/// label, file, line, items, col, row}], edges, columns, rows, paths,
/// not_in_index, left_out}`, or `{"error": "bad_slice"}` for a text the
/// tracker's own check would refuse.
#[wasm_bindgen]
pub fn slice_view(text: &str) -> String {
    match kbl_core::callgraph::parse_slice(text.as_bytes()) {
        Some(s) => serde_json::to_string(&kbl_core::callgraph::slice_view(&s)).unwrap_or_default(),
        None => json!({ "error": "bad_slice" }).to_string(),
    }
}

/// One level of a repo's architecture, as the architecture map draws it:
/// `tree` is the tree the tracker serves (as `kbl-tool arch show` prints it)
/// and `at` an element's full id, empty for the system. Answers
/// `kbl_core::architecture::Level` as JSON, or `{"error": "bad_tree"}` or
/// `{"error": "not_found"}`.
#[wasm_bindgen]
pub fn architecture_level(tree: &str, at: &str) -> String {
    let Ok(arch) = serde_json::from_str::<kbl_core::architecture::Architecture>(tree) else {
        return json!({ "error": "bad_tree" }).to_string();
    };
    match arch.level(at) {
        Some(level) => serde_json::to_string(&level).unwrap_or_default(),
        None => json!({ "error": "not_found" }).to_string(),
    }
}

/// A graph layout and what it was made from.
struct GraphLayout {
    nodes: Vec<ItemId>,
    links: Vec<(ItemId, ItemId)>,
    layout: Layout,
}

/// A fold in progress. Offsets are numbers, exact up to 2^53 like the gateway's.
#[wasm_bindgen]
#[derive(Default)]
pub struct Folder {
    state: State,
    /// The format of the first record that was newer than this build reads.
    newer: Option<u32>,
    /// The text of each item's current `files` entry, by its offset. The
    /// state keeps only the offset, and the page has no log to read it from.
    files: BTreeMap<u64, String>,
    /// The log excerpt of each `check_failed` the fold took, by offset. The
    /// state keeps only the offset, and the page has no log to read it from.
    check_logs: BTreeMap<u64, String>,
    /// `overlaps_json` as of the last applied record. The comparison is
    /// pairwise, so a redraw with no new record reuses it.
    overlaps: RefCell<Option<String>>,
    /// `work_map_json` as of the last applied record, for the same reason.
    work_map: RefCell<Option<String>>,
    /// What the story reads of each decision, step, edit and note the fold
    /// took, by offset. The state keeps only the offsets.
    kept: BTreeMap<u64, Kept>,
    /// How many records of each item the fold has taken. A story is rebuilt
    /// only when its item's count moved.
    revs: BTreeMap<ItemId, u64>,
    /// Each item's story as serialised JSON (with its `rev`), by the count it
    /// was built at. None is an item with no story yet.
    stories: RefCell<BTreeMap<ItemId, (u64, Option<String>)>>,
    /// What happened on each item, for the panel's timeline and history.
    activity: activity::Activity,
    /// The newest events across items, for Home.
    tail: activity::Tail,
    /// Flow, rework, cost and supervision, read from the accepted records.
    metrics: metrics::Metrics,
    /// When each root an `imported` record made arrived, in the tracker's clock.
    arrived: BTreeMap<ItemId, u64>,
    /// The vendor and place (`owner/name`, or a Jira project) each imported root came from.
    places: BTreeMap<ItemId, (String, String)>,
    /// The text of each thread entry the fold took, by offset.
    thread_texts: features::ThreadTexts,
    /// When each spec publish and copy was logged.
    spec_times: features::SpecTimes,
    /// Each feature's list row and page read so far. A light scans the items, so
    /// a record drops only the features it can change, and a redraw with no new
    /// record reuses them all.
    feature_rows: RefCell<BTreeMap<ItemId, String>>,
    feature_pages: RefCell<BTreeMap<ItemId, Option<String>>>,
    /// How many rows and pages were built, for the tests to count.
    feature_builds: Cell<u32>,
    /// Each feature's graph layout with the nodes and links it was made for. A
    /// status change leaves both alone, so it reuses the layout.
    graph_layouts: RefCell<BTreeMap<ItemId, GraphLayout>>,
    /// How many graph layouts were made, for the tests to count.
    graph_layout_builds: Cell<u32>,
}

/// Whether upstream says the request of `rec`'s item is merged.
fn merged(state: &State, rec: &WorkLogged) -> bool {
    rec.record
        .item()
        .and_then(|i| state.items.get(i))
        .and_then(|i| i.pr_status.as_ref())
        .is_some_and(|s| s.phase == PrPhase::Merged)
}

#[wasm_bindgen]
impl Folder {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Folder {
        Folder::default()
    }

    /// Applies the record at `offset`. Returns false when the payload is not a
    /// record this build reads, or `offset` is not past the last one applied;
    /// the state is then unchanged. After a record of a newer format nothing
    /// more is applied: see [`Folder::newer`].
    pub fn apply(&mut self, offset: f64, payload: &[u8]) -> bool {
        let offset = offset as u64;
        if self.newer.is_some() || self.state.at.is_some_and(|at| offset <= at) {
            return false;
        }
        match read(payload) {
            Ok(rec) => {
                let before = self.files_offset(&rec);
                let stale = self.touched_features(&rec);
                let format = self.state.format();
                let spent = |s: &State| {
                    rec.record
                        .item()
                        .and_then(|i| s.items.get(i))
                        .map_or(0, |i| i.cost_micros)
                };
                let cost_before = spent(&self.state);
                let was_merged = merged(&self.state, &rec);
                let new_import = match &rec.record {
                    WorkRecord::Imported {
                        item,
                        source,
                        upstream_id,
                        ..
                    } => (!self.state.items.contains_key(item))
                        .then(|| (item.clone(), source.clone(), place(upstream_id))),
                    _ => None,
                };
                self.state.apply(offset, &rec);
                if let Some((item, source, place)) =
                    new_import.filter(|(i, ..)| self.state.items.contains_key(i))
                {
                    self.arrived.insert(item.clone(), rec.at_ms);
                    if let Some(place) = place {
                        self.places.insert(item, (source, place));
                    }
                }
                let charged = spent(&self.state).saturating_sub(cost_before);
                // `apply` notes a refusal in `rejections` at this offset; the panel reads the same verdict.
                let refused = self
                    .state
                    .rejections
                    .last()
                    .filter(|r| r.offset == offset)
                    .map(|r| r.why);
                self.activity.note(offset, &rec, charged, refused);
                if refused.is_none() {
                    let just_merged = !was_merged && merged(&self.state, &rec);
                    self.tail.note(offset, &rec, just_merged);
                }
                self.metrics.note(&self.state, &rec, refused.is_some());
                self.keep_files(offset, &rec, before);
                self.keep_check_log(offset, &rec);
                if accepted(&self.state, offset, &rec)
                    && let Some(k) = Kept::of(&rec)
                {
                    self.kept.insert(offset, k);
                }
                self.overlaps.take();
                self.work_map.take();
                self.drop_features(stale, &rec, format);
                features::keep_thread(&self.state, &mut self.thread_texts, offset, &rec);
                features::keep_spec(&self.state, &mut self.spec_times, offset, &rec);
                if let Some(item) = rec.record.item() {
                    *self.revs.entry(item.clone()).or_default() += 1;
                }
                true
            }
            Err(ReadError::Newer { v }) => {
                self.newer = Some(v);
                false
            }
            Err(ReadError::Malformed(_)) => false,
        }
    }

    /// The format of the record that stopped the fold because this build is
    /// too old to read it, or 0. The page must stop and ask for a reload:
    /// the state no longer follows the log.
    pub fn newer(&self) -> u32 {
        self.newer.unwrap_or(0)
    }

    /// The log's format so far: the highest a record may have. The page hides
    /// the writes a log below that format would refuse.
    pub fn format(&self) -> u32 {
        self.state.format()
    }

    /// The last offset applied, or -1 before the first.
    pub fn at(&self) -> f64 {
        self.state.at.map_or(-1.0, |at| at as f64)
    }

    /// The last [`TAIL_LINES`] events across items, oldest first:
    /// `[{offset, at_ms, by, kind, item}]`.
    pub fn tail_json(&self) -> String {
        self.tail.json()
    }

    /// The whole state, as the tracker would serialize it.
    pub fn state_json(&self) -> String {
        serde_json::to_string(&self.state).expect("plain data serializes")
    }

    /// Every item as `{id, title, stage, tier, proposed_tier, source, repo, needs,
    /// question, options, default, unclear, root}`, in id order. `tier`, `source` and
    /// `repo` are null unless recorded: `tier` by acceptance or a tier change,
    /// `proposed_tier` by triage, `source` and `repo` by the item's target, or its
    /// root's target or import. `needs` says why the item waits on a person;
    /// `waiting_at` is the offset where it began waiting for that reason, or null;
    /// `waiting_ms` when it began waiting on a person, in the records' clock, or null.
    /// `question` is the offset of its open question, with that question's `options`
    /// and `default`, and `unclear` (`scope`, `repo` or `acceptance`) when it is
    /// triage's. `root` is true for an item with no parent. `merge_ready` is true
    /// only when a root's reported open PR has green checks, its final review
    /// recommends merging, and no review fixes remain open; a person still merges it.
    /// `verification_gaps` lists what CI has not confirmed of a root's tests,
    /// where its repo's `verification_set` asks for that in its lane.
    /// `accepted` and `flagged` say whether a person accepted it and whether one
    /// flagged it for a person.
    /// `triage` is the stage of a root's triage child, or null.
    /// `block` is what a person blocked it on (`until_ms`, `resource`, `reason`, `at_ms`),
    /// or null; one with an `until_ms` in the past no longer holds, which the page checks
    /// against its own clock. `wait` is `{why, reason}` of the release that parked a
    /// flagged item as a wait (`waits_on_person` or `waits_on_outside`), or null. `assignee` is who works it (`{"person": k}`), or null; `held_attempt` is
    /// the attempt an agent holds, or null; `holder` and `active_ms` name that
    /// agent and when it last wrote; `holder_alive_ms` is when its supervisor last recorded the
    /// holder's process as running, or null (no heartbeat, or the holder is not a live worker). `redos_left` is how many redos the item's budget still
    /// allows and `redo_pending` is true while a redo waits for an agent. `parent`, `work`, `upstream` (the root's
    /// `owner/repo#number`), `pr`, `pr_phase`, `pr_checks`, `pr_mergeable` (`clean`,
    /// `conflicting`, or null while unknown) and `failing_check` let a card nest and
    /// describe itself; `semantic_conflict` marks a `fix_check` whose head was green
    /// before the default branch moved. `hold_deadline_ms` is when the hold lapses
    /// unless the holder renews it. `check_tries` lists a root's failed checks, oldest first,
    /// as `{offset, check, head, url, fix, semantic_conflict, inherited, log}`: the fix item it opened, the `fix_main`
    /// it waits on when the default branch failed the same check (format 45), and the log excerpt.
    /// `pr_review` is upstream's review state of the open request (`unreviewed`, `requested`,
    /// `approved`, `changes_requested`), and `pr_waits` is `ci_green_no_reviewer` or
    /// `approved_not_merged` where the board words the request specially (`State::pr_waits`).
    /// `holds_up` is how many open items it holds back through links, directly or not
    /// (`State::holds_up`), and `root_blocker` is true when it holds some and waits on nothing.
    /// `stage_since_ms` is when it entered its present stage, in the tracker's clock, or null.
    /// `stale` is the mark on an item whose rework is not done (`State::is_stale`), as the feature
    /// page has it, and `rework_of` the item a `rework` item redoes; each is null otherwise.
    /// `retro` is a retro's `{repo, count, threshold, signals, group, proposal, decided}`:
    /// `proposal` is the change its holder proposed and `decided` whether a person accepted it,
    /// each null until then; null on any other item.
    pub fn items_json(&self) -> String {
        let imported = self.state.imported_sources();
        let mut upstreams = std::collections::BTreeMap::new();
        for (_, id, root) in self.state.imported() {
            upstreams.entry(root).or_insert(id);
        }
        let holds = self.state.holds_up();
        let rows = self.state.items.values().map(|i| {
            let target = self.state.target_of(&i.id);
            let source = target
                .map(|t| t.source.as_str())
                .or_else(|| imported.get(&i.root).copied());
            let upstream = upstreams.get(&i.root).copied();
            let pr = i.pr_status.as_ref();
            // The state of a root's triage child, so a card can show why a root is not fixable yet.
            let triage = i
                .children
                .iter()
                .filter_map(|c| self.state.items.get(c))
                .find(|c| c.work == WorkKind::Triage)
                .map(|c| self.state.stage(&c.id));
            let held = holds.get(&i.id).copied().unwrap_or(0);
            let stage = self.state.stage(&i.id);
            let mut row = json!({
                "id": i.id,
                "title": i.title,
                "parent": i.parent,
                "work": i.work,
                "upstream": upstream,
                "pr": i.pr,
                "pr_phase": pr.map(|p| p.phase),
                "pr_checks": pr.map(|p| p.checks),
                "pr_mergeable": pr.and_then(|p| p.mergeable),
                "semantic_conflict": i.fix_check.as_ref().is_some_and(|f| f.semantic_conflict),
                "failing_check": pr.and_then(|p| p.failing.as_ref()).map(|f| &f.name),
                "holder": i.hold.as_ref().map(|h| &h.by),
                "holder_alive_ms": i
                    .hold
                    .as_ref()
                    .and_then(|h| self.state.workers.get(&h.by))
                    .filter(|w| w.stopped_ms.is_none())
                    .and_then(|w| w.alive_ms),
                "active_ms": i.hold.as_ref().map(|h| h.active_ms),
                "stage": stage,
                "tier": i.tier,
                "proposed_tier": i.proposal.as_ref().map(|p| p.tier),
                "source": source,
                "repo": target.map(|t| &t.repo),
                "project": target.map(|t| Project::of(t).key),
                "needs": self.state.needs_you(&i.id),
                "question": i.open_question,
                "waiting_at": i.waiting_since.map(|w| w.at),
                "waiting_ms": self.state.waiting_since_ms(&i.id),
                "options": i.open_question.and(i.ask.as_ref()).map(|a| &a.options),
                "default": i.open_question.and(i.ask.as_ref()).and_then(|a| a.default.as_ref()),
                "unclear": i.open_question.and(i.ask.as_ref()).and_then(|a| a.unclear),
                "root": i.parent.is_none(),
                "merge_ready": self.state.merge_ready(&i.id),
                "accepted": i.accepted,
                "flagged": i.flagged,
                "block": i.block,
                "assignee": i.assignee,
                "held_attempt": i.hold.as_ref().map(|h| h.attempt),
                "redos_left": self.state.redos_left(&i.id),
                "redo_pending": i.pending_fork.is_some(),
                "hold_deadline_ms": i.hold.as_ref().map(|h| h.deadline_ms),
                "finding": i.finding,
                "proposal": i.proposal.as_ref().map(|p| json!({
                    "at": p.at,
                    "why": p.why,
                    "depends_on": p.depends_on,
                    "related": p.related,
                    "split": p.split,
                })),
                "related": self.state.related_to(&i.id).collect::<Vec<_>>(),
                "triage": triage,
                "triage_skipped": i.triage_skipped,
                "admitted_by": i.admitted_by,
                "runs": i.runs,
                "check_tries": self.check_tries(i),
            });
            // Set apart: one more field in the macro above overflows its recursion limit.
            row["pr_review"] = json!(pr.filter(|p| p.phase == PrPhase::Open).map(|p| p.review));
            row["pr_waits"] = json!(self.state.pr_waits(&i.id));
            row["wait"] = json!(
                self.activity
                    .wait(&i.id)
                    .filter(|_| i.flagged && i.hold.is_none())
            );
            row["verification_gaps"] = json!(self.state.verification_gaps(&i.id));
            row["holds_up"] = json!(held);
            row["root_blocker"] = json!(held > 0 && self.state.blockers(&i.id).is_empty());
            row["stage_since_ms"] = json!(stage.and_then(|st| self.metrics.since(&i.id, st)));
            row["stale"] = json!(self.state.is_stale(i).then_some(i.stale.as_ref()).flatten());
            row["rework_of"] = json!(i.rework_of);
            row["incidents"] = json!(i.incidents);
            // The open fix for the check the request fails now, and whether a
            // person may ask for one (format 64).
            row["open_fix"] = json!(self.state.open_check_fix(&i.id).map(|f| &f.id));
            let asks = i.closed.is_none()
                && (i.fix_check.is_none() || self.state.fix_stopped(&i.id))
                && self.state.may_ask_fix(self.state.fix_root(&i.id));
            row["fix_ask"] = json!(asks);
            row["structure"] = json!(self.state.structure_view(&i.id));
            // A retro's repo, what its signals counted, the review comments' concern
            // that opened it, and its proposal's kind and decision (format 40).
            row["retro"] = json!(i.retro.as_ref().map(|r| json!({
                "repo": r.target.repo,
                "count": r.count,
                "threshold": r.threshold,
                "signals": r.signals.len(),
                "group": r.group,
                "proposal": r.proposal.as_ref().map(|p| &p.change),
                "decided": r.proposal.as_ref().and_then(|p| p.decided.as_ref()).map(|d| d.accepted),
            })));
            row
        });
        json_array(rows)
    }

    /// How many features the log holds. Cheap: the sidebar asks on every record.
    pub fn feature_count(&self) -> u32 {
        u32::try_from(self.state.features.len()).unwrap_or(u32::MAX)
    }

    /// How many feature rows and pages were built since this folder was made. A
    /// read that reuses what it holds does not add to it.
    pub fn feature_builds(&self) -> u32 {
        self.feature_builds.get()
    }

    /// One row per feature, in id order: `{id, title, owner, source, repo, upstream,
    /// spec, version, closed, rulings, light}`. `light` is `State::feature_light`, the
    /// function the tracker answers its page with, so the two cannot differ.
    pub fn features_json(&self) -> String {
        let mut rows = self.feature_rows.borrow_mut();
        rows.retain(|id, _| self.state.features.contains_key(id));
        for (id, f) in &self.state.features {
            rows.entry(id.clone()).or_insert_with(|| {
                self.feature_builds.set(self.feature_builds.get() + 1);
                features::row(&self.state, &self.spec_times, id, f)
            });
        }
        let parts: Vec<&str> = rows.values().map(String::as_str).collect();
        format!("[{}]", parts.join(","))
    }

    /// Feature `id` as the log holds it (spec, published commits, thread with text,
    /// every ruling, proposals, write-backs, the light and the items under it), or
    /// the text `null` for an id that is no feature. The viewer's own permissions
    /// are not in the log: the tracker's page read says them.
    pub fn feature_json(&self, id: &str) -> String {
        let Ok(id) = ItemId::new(id) else {
            return "null".into();
        };
        self.feature_pages
            .borrow_mut()
            .entry(id.clone())
            .or_insert_with(|| {
                self.feature_builds.set(self.feature_builds.get() + 1);
                features::page(&self.state, &self.thread_texts, &self.spec_times, &id)
            })
            .clone()
            .unwrap_or_else(|| "null".into())
    }

    /// What publishing `commit` with `covers` (a JSON array of numbers) would
    /// do, by the tracker's publish run as a function of a copy of this fold:
    /// `{refused?, split_due, split?, title?, depth?, split_refused?, budget?,
    /// after?}`. `by` is the person who would publish. The split's id is the one
    /// it would get at the next offset; the real one follows where it lands.
    pub fn publish_preview(
        &self,
        feature: &str,
        by: &str,
        commit: &str,
        covers: &str,
        resplit: bool,
    ) -> String {
        let Ok(feature) = ItemId::new(feature) else {
            return json!({ "refused": "unknown_item", "split_due": false }).to_string();
        };
        let (Ok(by), Ok(covers)) = (
            kbl_core::names::Key::new(by),
            serde_json::from_str::<Vec<u32>>(covers),
        ) else {
            return json!({ "refused": "missing_field", "split_due": false }).to_string();
        };
        let p = kbl_core::work_fold::preview_publish(
            &self.state,
            &feature,
            by,
            commit,
            &covers,
            resplit,
        );
        serde_json::to_string(&p).unwrap_or_default()
    }

    /// The editor's flow preview of an unsaved text of doc `a` under `feature`:
    /// `{read, steps}`, where `read` is [`flow_read`] and `steps` are the steps its
    /// bindings make in this fold, by the function the overlay of the read file
    /// uses (`State::flow_steps`), with each item at its recorded stage. The text
    /// `null` for a doc that is not linked to the feature.
    pub fn flow_preview(&self, feature: &str, a: u32, text: &str) -> String {
        let Ok(feature) = ItemId::new(feature) else {
            return "null".into();
        };
        let Some(doc) = (self.state.features.get(&feature)).and_then(|f| f.docs.docs.get(&a))
        else {
            return "null".into();
        };
        let read = kbl_core::flow::read(text);
        let steps = self.state.flow_steps(&feature, &doc.repo, &read.bindings);
        json!({ "read": read, "steps": steps }).to_string()
    }

    /// How many graph layouts were made since this folder was made. A read of a
    /// graph whose nodes and links did not change does not add to it.
    pub fn graph_layout_builds(&self) -> u32 {
        self.graph_layout_builds.get()
    }

    /// The dependency graph of feature `id`, or the text `null` for an id that is no
    /// feature: `{id, columns, rows, cyclic, critical, ready, nodes, edges, edges_omitted}`.
    /// Each node carries its stage, its cell, how many open items it holds back, its
    /// chain of open prerequisites and what it waits on now. `ready` is the order to
    /// start the ready items in. The same function the tests and the budget run.
    pub fn feature_graph_json(&self, id: &str) -> String {
        let Ok(id) = ItemId::new(id) else {
            return "null".into();
        };
        let mut layouts = self.graph_layouts.borrow_mut();
        let out = features::graph(&self.state, &id, |g| {
            let links: Vec<(ItemId, ItemId)> = g
                .edges
                .iter()
                .map(|e| (e.prerequisite.clone(), e.dependent.clone()))
                .collect();
            if let Some(k) = layouts
                .get(&id)
                .filter(|k| k.nodes == g.nodes && k.links == links)
            {
                return k.layout.clone();
            }
            self.graph_layout_builds
                .set(self.graph_layout_builds.get() + 1);
            let layout = graph::layout(&g.nodes, &links);
            layouts.insert(
                id.clone(),
                GraphLayout {
                    nodes: g.nodes.clone(),
                    links,
                    layout: layout.clone(),
                },
            );
            layout
        });
        out.unwrap_or_else(|| "null".into())
    }

    /// What the review limit counts, as `{load, in_review}`: `load` is
    /// [`State::review_load`], the number the tracker's pause compares to the
    /// limit, and `in_review` the part of it that sits in In review. The rest of
    /// `load` is fixes agents hold.
    pub fn review_load_json(&self) -> String {
        json!({
            "load": self.state.review_load(),
            "in_review": self.state.in_review_count(),
        })
        .to_string()
    }

    /// Every item in the Blocked stage, as `{id, title, repo, source, waits_on}`, in
    /// id order. `waits_on` lists the items holding it, each with its own
    /// `repo`, stage, `source` and `awaiting_release` (merged, but the link
    /// waits for the release), so a blocker in another repo or source shows
    /// where it lives. `repo` is `{source, repo}`, or null when the fold knows none.
    pub fn blocked_json(&self) -> String {
        let s = &self.state;
        let source_of = |id: &ItemId| {
            let root = &s.items.get(id)?.root;
            s.imported()
                .find(|(_, _, r)| *r == root)
                .map(|(src, _, _)| src)
        };
        let blocker = |id: &ItemId| {
            json!({
                "id": id,
                "title": s.items.get(id).map(|i| i.title.as_str()),
                "repo": s.repo_of(id),
                "stage": s.stage(id),
                "source": source_of(id),
                "awaiting_release": s.items.get(id).is_some_and(|i| i.closed.is_some()),
            })
        };
        let blocked: Vec<_> = s
            .items
            .values()
            .filter(|i| i.closed.is_none() && s.stage(&i.id) == Some(Stage::Blocked))
            .filter_map(|i| {
                let by = s.blockers(&i.id);
                (!by.is_empty()).then(|| {
                    json!({
                        "id": i.id,
                        "title": i.title,
                        "repo": s.repo_of(&i.id),
                        "source": source_of(&i.id),
                        "waits_on": by.into_iter().map(blocker).collect::<Vec<_>>(),
                    })
                })
            })
            .collect();
        serde_json::to_string(&blocked).expect("plain data serializes")
    }

    /// Each project's open items, as `[{project, open, stages}]`: `project` is
    /// `{source, repo, key}`, or null for the items with no target (Unassigned, listed
    /// last and only when it has open items), and `stages` is `[[stage, count]]`.
    /// The same rule as each item row's `project` (`State::project_counts`).
    pub fn projects_json(&self) -> String {
        serde_json::to_string(&self.state.project_counts()).expect("plain data serializes")
    }

    /// Where the work comes from, for the header's sources chip, as `{sources, stalled}`.
    /// `sources` lists each source with an import as `{source, open, arrived}`: `open` is
    /// its roots not closed, `arrived` the roots it imported in the day before `now_ms`.
    /// `stalled` lists the repositories a source cannot read, as `{source, repo, status}`.
    pub fn sources_json(&self, now_ms: f64) -> String {
        let now = now_ms as u64;
        let from = now.saturating_sub(DAY_MS);
        let mut by: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
        for (root, source) in self.state.imported_sources() {
            let e = by.entry(source).or_default();
            if self
                .state
                .items
                .get(root)
                .is_some_and(|r| r.closed.is_none())
            {
                e.0 += 1;
            }
            if self
                .arrived
                .get(root)
                .is_some_and(|&t| t > from && t <= now)
            {
                e.1 += 1;
            }
        }
        let sources: Vec<_> = by
            .into_iter()
            .map(|(source, (open, arrived))| json!({ "source": source, "open": open, "arrived": arrived }))
            .collect();
        let stalled: Vec<_> = self
            .state
            .stalled_sources()
            .map(|(source, repo, status)| json!({ "source": source, "repo": repo, "status": status }))
            .collect();
        json!({ "sources": sources, "stalled": stalled }).to_string()
    }

    /// What each place work came from holds, for the Sources view, as
    /// `[{vendor, place, open, arrived, last_ms}]`: `place` is the repository
    /// (`owner/name`) or Jira project of the issue, `open` its roots not
    /// closed, `arrived` the roots imported in the day before `now_ms`, and
    /// `last_ms` when the latest arrived.
    pub fn places_json(&self, now_ms: f64) -> String {
        let now = now_ms as u64;
        let from = now.saturating_sub(DAY_MS);
        let mut by: BTreeMap<(&str, &str), (u64, u64, u64)> = BTreeMap::new();
        for (root, (vendor, place)) in &self.places {
            let e = by.entry((vendor, place)).or_default();
            if self
                .state
                .items
                .get(root)
                .is_some_and(|r| r.closed.is_none())
            {
                e.0 += 1;
            }
            let at = self.arrived.get(root).copied().unwrap_or(0);
            if at > from && at <= now {
                e.1 += 1;
            }
            e.2 = e.2.max(at);
        }
        let rows: Vec<_> = by
            .into_iter()
            .map(|((vendor, place), (open, arrived, last))| {
                json!({ "vendor": vendor, "place": place, "open": open, "arrived": arrived, "last_ms": last })
            })
            .collect();
        serde_json::Value::Array(rows).to_string()
    }

    /// Open items that expect to touch the same files, as
    /// `[{first, then, files}]`: `then` is suggested to wait on `first`.
    pub fn overlaps_json(&self) -> String {
        self.overlaps
            .borrow_mut()
            .get_or_insert_with(|| {
                let found = overlaps(&self.state, |o| self.files.get(&o).map(String::as_str));
                serde_json::to_string(&found).expect("plain data serializes")
            })
            .clone()
    }

    /// Every open item on one graph, as `{lanes, nodes, links, columns, rows, omitted}`:
    /// lanes by feature and repo, and the waits, splits, shared files and relations
    /// between items. See `kbl_core::work_fold::WorkMap`. Kept until the next record.
    pub fn work_map_json(&self) -> String {
        self.work_map
            .borrow_mut()
            .get_or_insert_with(|| {
                let found = overlaps(&self.state, |o| self.files.get(&o).map(String::as_str));
                serde_json::to_string(&self.state.work_map(&found)).expect("plain data serializes")
            })
            .clone()
    }

    /// Where the open work of `repo` sits on its architecture, as
    /// `{placed: [{item, title, stage, spots: [{element, by, from}]}],
    /// unplaced: [{item, title, stage, why, from}], omitted}`. `tree` is the
    /// tree the tracker serves for that repo. See
    /// `kbl_core::architecture::Places`. Answers `{"error": "bad_tree"}` for a
    /// tree that does not read.
    pub fn architecture_places_json(&self, repo: &str, tree: &str) -> String {
        let Ok(arch) = serde_json::from_str::<kbl_core::architecture::Architecture>(tree) else {
            return json!({ "error": "bad_tree" }).to_string();
        };
        let work = self
            .state
            .architecture_work(repo, |o| self.files.get(&o).map(String::as_str));
        serde_json::to_string(&arch.place(&work)).expect("plain data serializes")
    }

    /// Where the roots `repo` merged in `from_ms..to_ms` struggled, per
    /// element of its architecture: `{from_ms, to_ms, min_sample,
    /// followup_days, elements: [{element, merged, reverted, rolled_back,
    /// rework, fix_checks, failed_attempts, followups, examples}], moved,
    /// unplaced, omitted}`. See `kbl_core::architecture::Hotspots`. Answers
    /// `{"error": "bad_tree"}` for a tree that does not read.
    pub fn architecture_hotspots_json(
        &self,
        repo: &str,
        tree: &str,
        from_ms: f64,
        to_ms: f64,
    ) -> String {
        let Ok(arch) = serde_json::from_str::<kbl_core::architecture::Architecture>(tree) else {
            return json!({ "error": "bad_tree" }).to_string();
        };
        let ms = |v: f64| {
            if v.is_finite() && v > 0.0 {
                v as u64
            } else {
                0
            }
        };
        let (from, to) = (ms(from_ms), ms(to_ms));
        let (done, omitted) = self
            .state
            .architecture_done(repo, from, to, |o| self.files.get(&o).map(String::as_str));
        let mut h = arch.hotspots(&done, from, to);
        h.omitted = omitted;
        serde_json::to_string(&h).expect("plain data serializes")
    }

    /// The slice of `repo`'s architecture that `item`'s work touches, as the
    /// tracker gives it to the agent holding the item: `{spots, elements,
    /// unplaced?, cut}`. See `kbl_core::architecture::Slice`. `null` when the
    /// item is not in the repo or linked to code there; `{"error":
    /// "bad_tree"}` for a tree that does not read.
    pub fn architecture_slice_json(&self, repo: &str, tree: &str, item: &str) -> String {
        let Ok(arch) = serde_json::from_str::<kbl_core::architecture::Architecture>(tree) else {
            return json!({ "error": "bad_tree" }).to_string();
        };
        let Ok(id) = kbl_core::names::ItemId::new(item.to_owned()) else {
            return "null".into();
        };
        let Some(work) = self
            .state
            .architecture_work_of(repo, &id, |o| self.files.get(&o).map(String::as_str))
        else {
            return "null".into();
        };
        serde_json::to_string(&arch.slice(&work)).expect("plain data serializes")
    }

    /// The story of every item with a recorded decision, as `{item: story}`:
    /// `rev` (changes whenever the item takes a record), `groups` (decisions by
    /// phase, each with its `edits` and `evidence`), `people`, `attempts` and
    /// `flags`. See `kbl_core::story`. A story is rebuilt only after its item
    /// or its root takes a record.
    pub fn stories_json(&self) -> String {
        let mut cache = self.stories.borrow_mut();
        let mut out = String::from("{");
        for i in self.state.items.values().filter(|i| has_story(i)) {
            // The root's records carry CI's results, which its items' stories
            // show.
            let own = |id| self.revs.get(id).copied().unwrap_or(0);
            let rev = own(&i.id) + if i.root == i.id { 0 } else { own(&i.root) };
            let stale = cache.get(&i.id).is_none_or(|(at, _)| *at != rev);
            if stale {
                let built = story(&self.state, &i.id, |o| self.kept.get(&o)).map(|st| {
                    let mut v = serde_json::to_value(&st).expect("plain data serializes");
                    v["rev"] = json!(rev);
                    v.to_string()
                });
                cache.insert(i.id.clone(), (rev, built));
            }
            if let Some((_, Some(text))) = cache.get(&i.id) {
                if out.len() > 1 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(&i.id).expect("an id is a string"));
                out.push(':');
                out.push_str(text);
            }
        }
        out.push('}');
        out
    }

    /// What happened on one item, oldest first, as `[{offset, at_ms, by, kind, attempt?,
    /// cost_micros?, ...}]`. `kind` is one of `claimed`, `progress`, `step` (with `command`,
    /// `exit_code` and the tail of `output`), `edit`, `decision`, `question`, `answer`,
    /// `note`, `done`, `released`, `gave_up`, `attempt_closed`, `rated`, `accepted` (with `rule` when the triage policy accepted it), `admission_undone`, `tier`,
    /// `taken`, `reassigned`, `closed` and `reopened`. `cost_micros` is what the fold charged
    /// the item for that record. A record the fold refused carries `refused` (the reason, such
    /// as `bad_usage`): it did not take effect, so the page shows it as refused and counts it nowhere.
    /// Read from records already applied; nothing is added to the log.
    pub fn activity_json(&self, item: &str) -> String {
        match ItemId::new(item) {
            Ok(id) => self.activity.json(&id),
            Err(_) => "[]".to_owned(),
        }
    }

    /// The latest finished attempt of each item, as `{item: {attempt, done_at, summary,
    /// files, added, removed, partial, failed_steps, failed_total, accurate}}`: the
    /// last progress note, the files and diff lines its recorded edits touch (`partial`
    /// when a hunk is stored as an artifact), its failed steps, and the standing mark.
    /// Only records the fold accepted count.
    pub fn handoffs_json(&self) -> String {
        self.activity.handoffs_json()
    }

    /// The Metrics dialog's numbers over the `days` before `now_ms`: `stages` (`{stage, n,
    /// p50_ms, p85_ms}` by when each stay ended), `throughput`, `rework`, `cost` and
    /// `supervision`, over the items that are done now by when they last became done.
    /// `partial` says the log kept too few stage times to cover the window. Derived from
    /// accepted records only; see docs/metrics.md.
    pub fn metrics_json(&self, now_ms: f64, days: u32) -> String {
        self.metrics
            .report(&self.state, now_ms as u64, days)
            .to_string()
    }

    /// The factory scorecard over the `days` before `now_ms`: `{days, from_ms, to_ms,
    /// clock_behind, min_merged, overall, by_lane, by_model}`, over the fix roots merged in
    /// the window. Counts are always given and rates are null under `min_merged` merged
    /// fixes. See docs/flow-metrics.md#scorecard.
    pub fn scorecard_json(&self, now_ms: f64, days: u32) -> String {
        self.metrics
            .scorecard(&self.state, now_ms as u64, days)
            .to_string()
    }

    /// Items open in each stage at the end of each of the `days` days up to `now_ms`, oldest
    /// first: `{days, partial, clock_behind, per_day: [{end_ms, counts: {stage: n}}]}`.
    /// A day's counts sum to the items open then. Derived from accepted records only.
    pub fn flow_json(&self, now_ms: f64, days: u32) -> String {
        self.metrics
            .flow(&self.state, now_ms as u64, days)
            .to_string()
    }

    /// Claim costs summed per root, reviewer tier and repo: `Spend` from the core fold.
    pub fn spend_json(&self) -> String {
        serde_json::to_string(&self.state.spend()).expect("plain data serializes")
    }

    /// Every delegated worker, stopped ones included, as `{worker, supervisor, vendor,
    /// profile, model, started_ms, stopped_ms, finished, alive_ms, environment, holds}` in name
    /// order. `environment` is `{kind, image?, network?}` for a worker its supervisor ran in a
    /// container (format 39), else null. `holds` is `{item, attempt}` while the worker holds an
    /// item, else null. Token hashes are not included: the page has no use for them.
    pub fn workers_json(&self) -> String {
        let list: Vec<_> = self
            .state
            .workers
            .iter()
            .map(|(name, w)| {
                let holds = self.state.held_by(name.as_str());
                json!({
                    "worker": name,
                    "supervisor": w.supervisor,
                    "vendor": w.vendor,
                    "profile": w.profile,
                    "model": w.model,
                    "started_ms": w.started_ms,
                    "stopped_ms": w.stopped_ms,
                    "finished": w.finished,
                    "alive_ms": w.alive_ms,
                    "environment": w.environment,
                    "holds": holds.map(|(item, attempt)| json!({ "item": item, "attempt": attempt })),
                })
            })
            .collect();
        serde_json::to_string(&list).expect("plain data serializes")
    }

    /// Each followed repo's default branch as `{source, repo, state, head, check?, url?, since,
    /// merged, fix?}`, in the order ingest first reported them. `state` is `green` or `red`;
    /// `merged` lists `{item, pr, at, while_red?}` for the roots merged since it was last green,
    /// and `while_red` marks one merged while it was red. `fix` is the latest `fix_main` item,
    /// `open_fix` the same while it is open, and `fix_ask` whether a person may ask for one.
    pub fn mains_json(&self) -> String {
        let s = &self.state;
        json_array(s.mains.iter().map(|m| {
            let mut v = json!(m);
            v["open_fix"] = json!(s.open_fix_main(m).map(|f| &f.id));
            v["fix_ask"] = json!(s.may_ask_main_fix(m));
            v
        }))
    }

    /// The incidents the fold keeps, each with its suspects derived now (format 60).
    pub fn incidents_json(&self) -> String {
        let s = &self.state;
        let list: Vec<serde_json::Value> = s
            .incidents
            .iter()
            .map(|i| {
                let mut v = serde_json::json!(i);
                v["suspects"] = serde_json::json!(s.incident_suspects(i));
                v
            })
            .collect();
        serde_json::to_string(&list).expect("plain data serializes")
    }

    /// Each repo's line as `{target, on_main_red, stop?, waiting}`: `stop` is `{cause, reason,
    /// at, at_ms, fix?}` while the line is stopped, and `waiting` counts the items it holds back.
    pub fn lines_json(&self) -> String {
        let s = &self.state;
        let lines: Vec<serde_json::Value> = s
            .lines
            .iter()
            .map(|l| {
                serde_json::json!({
                    "target": l.target,
                    "on_main_red": l.on_main_red,
                    "stop": l.stop,
                    "waiting": s.line_waiting(&l.target),
                })
            })
            .collect();
        serde_json::to_string(&lines).expect("plain data serializes")
    }

    /// Whether no feature row or page has been built, as on a log nobody opened the features of.
    fn nothing_cached(&self) -> bool {
        self.feature_rows.borrow().is_empty() && self.feature_pages.borrow().is_empty()
    }

    /// The features a record can change, read before it applies. `None` when it
    /// names no item, so any feature might change.
    fn touched_features(&self, rec: &WorkLogged) -> Option<BTreeSet<ItemId>> {
        if self.nothing_cached() {
            return Some(BTreeSet::new());
        }
        Some(features::touched(&self.state, rec.record.item()?))
    }

    /// Drops the rows and pages of the features the applied record can have
    /// changed: those it touched before and after, or all of them when it names
    /// no item or raises the format.
    fn drop_features(&mut self, before: Option<BTreeSet<ItemId>>, rec: &WorkLogged, format: u32) {
        // Nothing read yet, so nothing to drop; the scans below grow with the log.
        if self.nothing_cached() {
            return;
        }
        let after = rec.record.item().map(|i| features::touched(&self.state, i));
        let (Some(before), Some(after), true) = (before, after, self.state.format() == format)
        else {
            self.feature_rows.take();
            self.feature_pages.take();
            return;
        };
        let rows = self.feature_rows.get_mut();
        let pages = self.feature_pages.get_mut();
        for id in before.union(&after) {
            rows.remove(id);
            pages.remove(id);
        }
    }

    /// The offset of the `files` entry `rec` would replace, if it writes one.
    fn files_offset(&self, rec: &WorkLogged) -> Option<u64> {
        match &rec.record {
            WorkRecord::Context { item, entry, .. } if entry.as_str() == FILES_ENTRY => {
                files_offset(self.state.items.get(item)?)
            }
            _ => None,
        }
    }

    /// A root's failed checks with each try's log excerpt.
    fn check_tries(&self, item: &kbl_core::work_fold::Item) -> Vec<serde_json::Value> {
        item.check_failures
            .iter()
            .map(|f| {
                json!({
                    "offset": f.offset,
                    "check": f.check,
                    "head": f.head,
                    "url": f.url,
                    "fix": f.fix,
                    "asked": f.asked,
                    "semantic_conflict": f.semantic_conflict,
                    "inherited": f.inherited,
                    "log": self.check_logs.get(&f.offset),
                })
            })
            .collect()
    }

    /// Keeps the log excerpt of a `check_failed` the fold took.
    fn keep_check_log(&mut self, offset: u64, rec: &WorkLogged) {
        let WorkRecord::CheckFailed { item, log, .. } = &rec.record else {
            return;
        };
        let taken = self
            .state
            .items
            .get(item)
            .is_some_and(|i| i.check_failures.iter().any(|f| f.offset == offset));
        if taken {
            self.check_logs.insert(offset, log.clone());
        }
    }

    /// Keeps the text of a `files` entry the fold took, and drops the one it replaced.
    fn keep_files(&mut self, offset: u64, rec: &WorkLogged, before: Option<u64>) {
        let WorkRecord::Context { item, entry, text } = &rec.record else {
            return;
        };
        let now = self.state.items.get(item).and_then(files_offset);
        if entry.as_str() != FILES_ENTRY || now != Some(offset) {
            return;
        }
        if let Some(old) = before {
            self.files.remove(&old);
        }
        if let Content::Text(t) = text {
            self.files.insert(offset, t.clone());
        }
    }
}

/// `rows` as one JSON array, the same bytes `serde_json::to_string` gives a
/// `Vec` of them. Each row is written and dropped in turn, so the wasm heap
/// never holds every row's tree at once; with 10,000 items that tree made
/// `items_json` cost more per item than with 1,000.
fn json_array(rows: impl Iterator<Item = serde_json::Value>) -> String {
    let mut out = vec![b'['];
    for (n, row) in rows.enumerate() {
        if n > 0 {
            out.push(b',');
        }
        serde_json::to_writer(&mut out, &row).expect("plain data serializes");
    }
    out.push(b']');
    String::from_utf8(out).expect("serde_json writes UTF-8")
}

/// Where an upstream issue lives: `owner/name` of `owner/name#12`, or the
/// project of a Jira key such as `PROJ-12`.
fn place(upstream_id: &str) -> Option<String> {
    match upstream_id.split_once('#') {
        Some((repo, _)) if repo.contains('/') => Some(repo.to_owned()),
        Some(_) => None,
        None => upstream_id
            .rsplit_once('-')
            .filter(|(p, n)| !p.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .map(|(p, _)| p.to_owned()),
    }
}
