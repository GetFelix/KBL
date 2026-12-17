//! A feature's list row and page as the fold left them, for the dashboard.
//! Every number comes from `State`, so the light the page shows is the one the
//! tracker computes: nothing here decides it.

use std::collections::{BTreeMap, BTreeSet};

use kbl_core::graph::{self, Layout};
use kbl_core::names::ItemId;
use kbl_core::work::{Assignee, WorkLogged, WorkRecord};
use kbl_core::work_fold::{EdgeKind, Feature, FeatureGraph, GraphEdge, Item, Stage, State};
use serde_json::{Value, json};

/// The text of each thread entry the fold took, by its offset. The state keeps
/// only the offset, and the page has no log to read it from.
pub(crate) type ThreadTexts = BTreeMap<u64, String>;

/// Keeps the text of the thread entry at `offset` when the fold took it.
pub(crate) fn keep_thread(state: &State, texts: &mut ThreadTexts, offset: u64, rec: &WorkLogged) {
    let WorkRecord::ThreadEntry { item, text, .. } = &rec.record else {
        return;
    };
    let taken = state
        .features
        .get(item)
        .and_then(|f| f.thread.last())
        .is_some_and(|e| e.at == offset);
    if taken {
        texts.insert(offset, text.clone());
    }
}

/// When each spec publish and ingest's copy of it were logged, in milliseconds, by
/// the publish's offset. The state keeps neither, so the page keeps them here.
#[derive(Default)]
pub(crate) struct SpecTimes {
    published: BTreeMap<u64, u64>,
    fetched: BTreeMap<u64, u64>,
}

/// Keeps the time of the publish at `offset`, or of the copy the fold took.
pub(crate) fn keep_spec(state: &State, times: &mut SpecTimes, offset: u64, rec: &WorkLogged) {
    let (item, commit, digest) = match &rec.record {
        WorkRecord::SpecPublished { item, commit, .. } => (item, commit, None),
        WorkRecord::SpecFetched {
            item,
            commit,
            digest,
        } => (item, commit, Some(digest)),
        _ => return,
    };
    let Some(f) = state.features.get(item) else {
        return;
    };
    for c in f.published.iter().filter(|c| c.commit == *commit) {
        match digest {
            None if c.at == offset => {
                times.published.insert(offset, rec.at_ms);
            }
            // A refused copy leaves another digest or none, and a repeat finds the first time.
            Some(d) if c.digest.as_ref() == Some(d) => {
                times.fetched.entry(c.at).or_insert(rec.at_ms);
            }
            _ => {}
        }
    }
}

fn title<'a>(state: &'a State, id: &ItemId) -> Option<&'a str> {
    state.items.get(id).map(|i| i.title.as_str())
}

/// The spec link and its newest published commit, or null before a link. `copied`
/// is whether ingest has stored that commit's file, and `fetched_ms` is when it
/// last stored the file of any published commit.
fn spec(f: &Feature, times: &SpecTimes) -> Value {
    match &f.spec {
        Some(s) => json!({
            "repo": s.repo,
            "path": s.path,
            "commit": f.published.last().map(|c| &c.commit),
            "published_ms": f.published.last().and_then(|c| times.published.get(&c.at)),
            "copied": f.published.last().is_some_and(|c| c.digest.is_some()),
            "fetched_ms": f.published.iter().filter_map(|c| times.fetched.get(&c.at)).max(),
        }),
        None => Value::Null,
    }
}

/// The features whose row or page a record about `item` can change, read from
/// `state` as it stands: the item's own feature, and the feature of anything
/// whose light reads the item (what waits on it, and the stale or rework items
/// that name it). Asked before and after the record, since it can move an item.
pub(crate) fn touched(state: &State, item: &ItemId) -> BTreeSet<ItemId> {
    let mut out = BTreeSet::new();
    let mut add = |i: &ItemId| {
        if let Some(f) = state.feature_of(i) {
            out.insert(f.clone());
        }
    };
    add(item);
    for (from, to) in state.edges.iter().chain(&state.derived_edges) {
        if to == item {
            add(from);
        }
    }
    for i in state.items.values() {
        let names = i.rework_of.as_ref() == Some(item)
            || i.stale.as_ref().is_some_and(|s| s.rework == *item);
        if names {
            add(&i.id);
        }
    }
    out
}

/// The people holding unfinished work under the feature: the assignees of its
/// not-done items. Home uses it to find the features that need the signed-in person.
fn holders(state: &State, not_done: &[ItemId]) -> Vec<String> {
    let mut out: BTreeSet<String> = BTreeSet::new();
    for n in not_done {
        if let Some(Assignee::Person(p)) = state.items.get(n).and_then(|i| i.assignee.as_ref()) {
            out.insert(p.as_str().to_owned());
        }
    }
    out.into_iter().collect()
}

/// One feature's list row: what the list shows.
pub(crate) fn row(state: &State, times: &SpecTimes, id: &ItemId, f: &Feature) -> String {
    let target = state.items.get(id).and_then(|i| i.target.as_ref());
    let light = state.feature_light(id);
    let row = json!({
        "id": id,
        "title": title(state, id),
        "owner": f.owner,
        "source": target.map(|t| &t.source),
        "repo": target.map(|t| &t.repo),
        "upstream": f.upstream,
        "spec": spec(f, times),
        "version": f.version,
        "closed": f.closed.is_some(),
        "rulings": f.current().count(),
        "holders": holders(state, light.as_ref().map_or(&[], |l| l.not_done.as_slice())),
        "light": light,
    });
    serde_json::to_string(&row).expect("plain data serializes")
}

fn under(state: &State, id: &ItemId) -> Vec<Value> {
    let item = |i: &Item| {
        json!({
            "id": i.id,
            "title": i.title,
            "work": i.work,
            "stage": state.stage(&i.id),
            "holder": i.hold.as_ref().map(|h| &h.by),
            "needs": state.needs_you(&i.id),
            "stale": state.is_stale(i).then_some(i.stale.as_ref()).flatten(),
            "rework_of": i.rework_of,
            "built_on": i.rulings_built_on,
        })
    };
    state
        .items
        .values()
        .filter(|i| i.root == *id && i.id != *id)
        .map(item)
        .collect()
}

/// The newest good read of the linked spec doc that is the file the spec link
/// names: its commit and the rulings its `kbl` markers name, which the publish
/// dialog ticks for that commit, and its proofs, unproven and unshaped
/// sections, which the readiness gate goes by once `gated`. None until ingest has read it.
fn spec_read(f: &Feature) -> Value {
    let Some(link) = &f.spec else {
        return Value::Null;
    };
    f.docs
        .docs
        .values()
        .filter(|d| d.repo == link.repo && d.path == link.path)
        .find_map(|d| d.read.as_ref())
        .map_or(Value::Null, |r| {
            json!({
                "commit": r.commit,
                "covers": r.summary.covers,
                "proofs": r.summary.proofs,
                "unproven": r.summary.unproven,
                "unshaped": r.summary.unshaped,
                "gated": r.gated,
            })
        })
}

/// Everything the page reads of feature `id` that the log holds, or None.
pub(crate) fn page(
    state: &State,
    texts: &ThreadTexts,
    times: &SpecTimes,
    id: &ItemId,
) -> Option<String> {
    let f = state.features.get(id)?;
    let target = state.items.get(id).and_then(|i| i.target.as_ref());
    let thread: Vec<Value> = f
        .thread
        .iter()
        .map(|e| {
            let mut v = json!(e);
            v["text"] = json!(texts.get(&e.at));
            v
        })
        .collect();
    let published: Vec<Value> = f
        .published
        .iter()
        .map(|c| {
            let mut v = json!(c);
            v["fetched_ms"] = json!(times.fetched.get(&c.at));
            v
        })
        .collect();
    let page = json!({
        "id": id,
        "title": title(state, id),
        "owner": f.owner,
        "source": target.map(|t| &t.source),
        "repo": target.map(|t| &t.repo),
        "upstream": f.upstream,
        "spec": f.spec,
        "spec_read": spec_read(f),
        "published": published,
        "thread": thread,
        "rulings": f.rulings,
        "current": f.current().map(|r| r.n).collect::<Vec<_>>(),
        "proposals": f.proposals,
        // Link proposals from analysis, each open one with why an accept would be refused now.
        "links": state.link_queue(id),
        "analysis": state.open_analysis(id),
        // Each split's plan that waits for a person's approval (format 44).
        "plans": state.plans(id),
        // Each flow doc's bound steps with the items that change their docs, at their recorded stage.
        "flows": state.flow_overlays(id),
        "writebacks": f.writebacks,
        "reserved": f.reserved(),
        "version": f.version,
        "closed": f.closed,
        "light": state.feature_light(id),
        "items": under(state, id),
    });
    Some(serde_json::to_string(&page).expect("plain data serializes"))
}

/// Most edges one graph carries. Past it the rest are counted and the list form
/// still names every wait.
const MAX_GRAPH_EDGES: usize = 2000;

/// The dependency graph of feature `id` as the dashboard draws it, or None for an
/// id that is no feature. `layout` arranges its nodes and links, and the caller
/// keeps the result while they stay the same: status never moves a node.
pub(crate) fn graph(
    state: &State,
    id: &ItemId,
    layout: impl FnOnce(&FeatureGraph) -> Layout,
) -> Option<String> {
    let g = state.feature_graph(id)?;
    let placed = layout(&g);
    let open: BTreeSet<ItemId> = g
        .nodes
        .iter()
        .filter(|n| state.items.get(*n).is_some_and(|i| i.closed.is_none()))
        .cloned()
        .collect();
    let held: Vec<(ItemId, ItemId)> = g
        .edges
        .iter()
        .filter(|e| e.held)
        .map(|e| (e.prerequisite.clone(), e.dependent.clone()))
        .collect();
    let ready: BTreeSet<ItemId> = open
        .iter()
        .filter(|n| state.stage(n) == Some(Stage::Ready))
        .cloned()
        .collect();
    let read = graph::read(&open, &held, &ready);
    let on_path: BTreeSet<&ItemId> = read.critical.iter().collect();

    let nodes: Vec<Value> = g
        .nodes
        .iter()
        .filter_map(|n| {
            let i = state.items.get(n)?;
            let cell = placed.cells.get(n)?;
            let waits: Vec<&ItemId> = g
                .edges
                .iter()
                .filter(|e| e.held && e.dependent == *n)
                .map(|e| &e.prerequisite)
                .collect();
            Some(json!({
                "id": n,
                "title": i.title,
                "stage": state.stage(n),
                "stale": state.is_stale(i),
                "holder": i.hold.as_ref().map(|h| &h.by),
                "needs": state.needs_you(n),
                "cycle": placed.cyclic.contains(n),
                "behind_cycle": placed.behind_cycle.contains(n),
                "col": cell.col,
                "row": cell.row,
                "holds": read.holds.get(n).copied().unwrap_or(0),
                "critical": on_path.contains(n),
                "chain": read.chains.get(n),
                "waits": waits,
                "waits_derived": g.edges.iter().filter(|e| e.held && e.dependent == *n).filter_map(|e| match &e.kind {
                    EdgeKind::Derived { reason } => Some(json!({ "item": e.prerequisite, "reason": reason })),
                    EdgeKind::Hard { .. } => None,
                }).collect::<Vec<_>>(),
                "outside": g.outside.get(n),
            }))
        })
        .collect();
    // Held links are the ones that matter, so they are the last to be left out.
    let mut edges: Vec<&GraphEdge> = g.edges.iter().collect();
    edges.sort_by_key(|e| !e.held);
    let omitted = edges.len().saturating_sub(MAX_GRAPH_EDGES);
    edges.truncate(MAX_GRAPH_EDGES);
    let edges: Vec<Value> = edges
        .iter()
        .map(|e| {
            let (kind, reason, added) = match &e.kind {
                EdgeKind::Hard { added } => ("hard", None, added.as_ref()),
                EdgeKind::Derived { reason } => ("derived", Some(reason), None),
            };
            json!({
                "from": e.prerequisite,
                "to": e.dependent,
                "kind": kind,
                "reason": reason,
                "added_by": added.map(|(by, _)| by),
                "why": added.map(|(_, why)| why),
                "held": e.held,
                "release": e.release,
            })
        })
        .collect();
    let out = json!({
        "id": id,
        "columns": placed.columns,
        "rows": placed.rows,
        "cyclic": placed.cyclic,
        "behind_cycle": placed.behind_cycle,
        "critical": read.critical,
        "ready": read.ready,
        "nodes": nodes,
        "edges": edges,
        "edges_omitted": omitted,
        "not_applied": g.not_applied.iter().map(|n| json!({
            "from": n.prerequisite,
            "to": n.dependent,
            "cycle": n.cycle,
            "reason": n.reason,
        })).collect::<Vec<_>>(),
        "overlaps": g.overlaps.iter().map(|(a, b, doc)| json!({
            "a": a,
            "b": b,
            "doc": doc,
        })).collect::<Vec<_>>(),
    });
    Some(serde_json::to_string(&out).expect("plain data serializes"))
}
