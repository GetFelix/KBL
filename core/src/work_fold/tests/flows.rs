//! The live overlay of flow docs (format 31, docs/design/spec-editor.md#flowcharts):
//! each bound step shows the items that change its doc at the stage the fold
//! records for them, so the overlay never says anything the items do not.

use super::*;
use crate::doc_read::{DocSummary, FlowNode};
use crate::work::{DocKind, DocRole, FORMAT_V31};

fn feature() -> WorkRecord {
    WorkRecord::FeatureCreated {
        item: id("f1"),
        title: "Retention windows".into(),
        owner: key("ana"),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        upstream: None,
        items: 120,
        max_depth: 4,
    }
}

fn doc(a: u32, kind: DocKind, path: &str) -> WorkRecord {
    WorkRecord::DocLinked {
        item: id("f1"),
        a,
        doc_kind: kind,
        repo: "GetFelix/felix".into(),
        path: path.into(),
        title: path.into(),
    }
}

fn links(item: &str, a: u32, role: DocRole) -> WorkRecord {
    WorkRecord::ItemDocLinked {
        item: id(item),
        a,
        role,
        section: None,
    }
}

fn node(id: &str, doc: &str) -> FlowNode {
    FlowNode {
        id: id.into(),
        doc: doc.into(),
        section: None,
    }
}

const HEAD: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";

fn read(a: u32, nodes: Vec<FlowNode>) -> WorkRecord {
    WorkRecord::DocRead {
        item: id("f1"),
        a,
        commit: HEAD.into(),
        digest: Some(crate::artifact::ArtifactId::of(b"x").to_string()),
        bytes: 1,
        summary: Some(DocSummary {
            nodes,
            ..DocSummary::default()
        }),
        error: None,
    }
}

/// Feature f1 at format 31 with t1 to t4 under it, an API doc (1), a model
/// (2), and a flow doc (3) read with A bound to the API and B to the model.
fn base() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V31 });
    l.person(feature());
    for t in ["t1", "t2", "t3", "t4"] {
        l.person(proposed(t, Some("f1"), t, WorkKind::Test));
    }
    l.person(doc(1, DocKind::Api, "api/orders.yaml"));
    l.person(doc(2, DocKind::Model, "models/order.json"));
    l.person(doc(3, DocKind::Flow, "docs/order.mmd"));
    l.tracker(read(
        3,
        vec![
            node("A", "api/orders.yaml"),
            node("B", "models/order.json"),
            node("C", "docs/not-linked.md"),
        ],
    ));
    l
}

fn steps(s: &State) -> Vec<FlowStep> {
    let o = s.flow_overlays(&id("f1"));
    assert_eq!(o.len(), 1);
    o[0].steps.clone()
}

fn rejections(l: &Log) -> Vec<(u64, Reject)> {
    fold(&l.0)
        .rejections
        .iter()
        .map(|r| (r.offset, r.why))
        .collect()
}

#[test]
fn a_flow_doc_read_binds_steps_and_its_summary_must_be_a_flow_summary() {
    let l = base();
    assert!(rejections(&l).is_empty(), "{:?}", rejections(&l));
    let s = fold(&l.0);
    let o = s.flow_overlays(&id("f1"));
    assert_eq!(
        (o[0].a, o[0].path.as_str(), o[0].commit.as_deref()),
        (3, "docs/order.mmd", Some(HEAD))
    );
    let st = steps(&s);
    assert_eq!(
        st.iter().map(|x| (x.id.as_str(), x.a)).collect::<Vec<_>>(),
        [("A", Some(1)), ("B", Some(2)), ("C", None)]
    );
    // Nothing changes the docs yet.
    assert!(
        st.iter()
            .all(|x| x.items.is_empty() && x.status == StepStatus::NoItems)
    );
    // Bindings on another kind, or a flow read with ops, do not fit and are refused.
    let mut l = base();
    let bad = l.tracker(read(1, vec![node("A", "api/orders.yaml")]));
    assert_eq!(rejections(&l), [(bad, Reject::TooLong)]);
}

#[test]
fn a_step_shows_the_items_that_change_its_doc_at_their_recorded_stage() {
    let mut l = base();
    l.person(links("t1", 1, DocRole::Changes));
    l.person(links("t2", 1, DocRole::Reads));
    l.person(links("t3", 2, DocRole::Changes));
    let s = fold(&l.0);
    let st = steps(&s);
    // t2 only reads the API, so it is not on step A, and it waits for t1.
    assert_eq!(
        st[0]
            .items
            .iter()
            .map(|i| i.item.as_str())
            .collect::<Vec<_>>(),
        ["t1"]
    );
    assert_eq!(st[0].items[0].stage, Some(Stage::Ready));
    assert_eq!(st[0].status, StepStatus::NotStarted);
    assert_eq!(s.stage(&id("t2")), Some(Stage::Blocked));
    // The model's step moves with t3: held, in review, done.
    l.agent("w1", claimed("t3", 1));
    assert_eq!(steps(&fold(&l.0))[1].status, StepStatus::InProgress);
    assert_eq!(steps(&fold(&l.0))[1].items[0].stage, Some(Stage::Held));
    l.agent("w1", done("t3", 1, 0));
    let stage = fold(&l.0).stage(&id("t3"));
    assert_eq!(steps(&fold(&l.0))[1].items[0].stage, stage);
    l.person(WorkRecord::Closed {
        item: id("t3"),
        why: CloseWhy::Merged,
    });
    let st = steps(&fold(&l.0));
    assert_eq!(st[1].items[0].stage, Some(Stage::Done));
    assert_eq!(st[1].status, StepStatus::Done);
    // t4 also changes the API and waits for t2 by hand: step A is blocked.
    l.person(links("t4", 1, DocRole::Changes));
    l.person(WorkRecord::EdgeAdded {
        item: id("t4"),
        on: id("t2"),
        why: String::new(),
    });
    let s = fold(&l.0);
    let st = steps(&s);
    assert_eq!(s.stage(&id("t4")), Some(Stage::Blocked));
    assert_eq!(st[0].status, StepStatus::Blocked);
    // A closed item no longer changes the doc's step.
    l.person(WorkRecord::Closed {
        item: id("t4"),
        why: CloseWhy::Dismissed,
    });
    let st = steps(&fold(&l.0));
    assert_eq!(st[0].items.len(), 2);
    assert_eq!(st[0].status, StepStatus::NotStarted);
}

#[test]
fn a_step_status_is_read_from_the_stages_alone() {
    use Stage::*;
    use StepStatus as S;
    for (stages, want) in [
        (vec![], S::NoItems),
        (vec![Closed], S::NoItems),
        (vec![Ready], S::NotStarted),
        (vec![Triage, Proposed, Ready], S::NotStarted),
        (vec![Ready, Held], S::InProgress),
        (vec![InReview], S::InProgress),
        (vec![Done, Ready], S::InProgress),
        (vec![Done, Closed], S::Done),
        (vec![Done, Done], S::Done),
        (vec![Done, Blocked], S::Blocked),
        (vec![Held, NeedsYou], S::Blocked),
    ] {
        assert_eq!(StepStatus::of(stages.clone()), want, "{stages:?}");
    }
}

#[test]
fn the_overlay_equals_the_items_recorded_status_after_every_record() {
    // A fixed pseudo-random walk over links, claims, finishes, closes and hand
    // edges. After every record, folded or refused, each step lists exactly the
    // items that change its doc, each at `State::stage`, and its status is the
    // status of those stages.
    let items = ["t1", "t2", "t3", "t4", "t5", "t6", "t7", "t8"];
    let mut l = base();
    for t in &items[4..] {
        l.person(proposed(t, Some("f1"), t, WorkKind::Test));
    }
    let mut seed: u64 = 0x5eed_f10e;
    let mut next = |n: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((seed >> 33) as usize) % n
    };
    let mut attempts = [0u32; 8];
    let mut s = fold(&l.0);
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..600 {
        let i = next(items.len());
        let t = items[i];
        let agent = format!("w{i}");
        let rec = match next(100) {
            0..30 => Some(links(
                t,
                1 + next(2) as u32,
                if next(3) == 0 {
                    DocRole::Reads
                } else {
                    DocRole::Changes
                },
            )),
            30..35 => Some(WorkRecord::ItemDocUnlinked {
                item: id(t),
                a: 1 + next(2) as u32,
            }),
            35..55 => {
                attempts[i] += 1;
                l.agent(&agent, claimed(t, attempts[i]));
                None
            }
            55..68 => {
                l.agent(&agent, done(t, attempts[i], 0));
                None
            }
            68..71 => Some(WorkRecord::Closed {
                item: id(t),
                why: if next(2) == 0 {
                    CloseWhy::Merged
                } else {
                    CloseWhy::Dismissed
                },
            }),
            71..85 => Some(WorkRecord::EdgeAdded {
                item: id(t),
                on: id(items[next(items.len())]),
                why: String::new(),
            }),
            85..95 => Some(WorkRecord::EdgeRemoved {
                item: id(t),
                on: id(items[next(items.len())]),
            }),
            _ => Some(read(
                3,
                vec![
                    node("A", ["api/orders.yaml", "models/order.json"][next(2)]),
                    node("B", "models/order.json"),
                ],
            )),
        };
        if let Some(rec) = rec {
            l.person(rec);
        }
        let (offset, logged) = l.0.last().expect("a record");
        s.apply(*offset, logged);
        let d = &s.features[&id("f1")].docs;
        for step in steps(&s) {
            let want: Vec<&ItemId> = d
                .item_docs
                .iter()
                .filter(|(_, ls)| {
                    ls.iter()
                        .any(|x| Some(x.a) == step.a && x.role == DocRole::Changes)
                })
                .map(|(i, _)| i)
                .collect();
            assert_eq!(step.items.iter().map(|x| &x.item).collect::<Vec<_>>(), want);
            for x in &step.items {
                assert_eq!(x.stage, s.stage(&x.item), "{}", x.item);
                assert_eq!(x.needs, s.needs_you(&x.item));
            }
            assert_eq!(
                step.status,
                StepStatus::of(step.items.iter().filter_map(|x| x.stage))
            );
            seen.insert(format!("{:?}", step.status));
        }
    }
    // The walk went through every status a step can have, and a replay agrees.
    assert_eq!(seen.len(), 5, "{seen:?}");
    assert_eq!(
        s.flow_overlays(&id("f1")),
        fold(&l.0).flow_overlays(&id("f1"))
    );
}

#[test]
fn the_editor_preview_binds_unsaved_steps_by_the_same_function() {
    let mut l = base();
    l.person(links("t1", 2, DocRole::Changes));
    let s = fold(&l.0);
    // The text binds A to the model now: the preview shows t1 there before the file is merged.
    let preview = s.flow_steps(
        &id("f1"),
        "GetFelix/felix",
        &[node("A", "models/order.json")],
    );
    assert_eq!(preview[0].a, Some(2));
    assert_eq!(preview[0].items[0].item, id("t1"));
    // The same path in another repo is not the linked doc.
    let other = s.flow_steps(
        &id("f1"),
        "GetFelix/other",
        &[node("A", "models/order.json")],
    );
    assert_eq!(other[0].a, None);
    assert!(
        s.flow_steps(&id("nope"), "GetFelix/felix", &[node("A", "x")])
            .is_empty()
    );
}
