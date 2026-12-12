//! The `analysis` item and its link proposals (format 31,
//! docs/design/spec-editor.md#analysis-agent): an agent holding the item
//! proposes, a person accepts or rejects, and nothing binds until accepted.

use super::*;
use crate::work::{
    DocKind, DocRole, FORMAT_V30, FORMAT_V31, LinkProposal, MAX_LINK_REASON, MAX_LINKS_PER_AGENT,
    MAX_OPEN_AGENT_LINKS, MAX_OPEN_LINKS_PER_AGENT, RelKind, Source,
};

fn feature() -> WorkRecord {
    WorkRecord::FeatureCreated {
        item: id("f1"),
        title: "Retention windows".into(),
        owner: key("ana"),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        upstream: None,
        items: 200,
        max_depth: 4,
    }
}

/// Feature f1 at format 31 with t1, t2 and t3 under it and doc 1 linked.
fn base() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V31 });
    l.person(feature());
    for t in ["t1", "t2", "t3"] {
        l.person(proposed(t, Some("f1"), t, WorkKind::Test));
    }
    l.person(WorkRecord::DocLinked {
        item: id("f1"),
        a: 1,
        doc_kind: DocKind::Api,
        repo: "GetFelix/felix".into(),
        path: "api/orders.yaml".into(),
        title: "Orders API".into(),
    });
    l
}

/// `base` with an analysis item that agent `w1` holds on attempt 1, and its id.
fn held() -> (Log, ItemId) {
    let mut l = base();
    l.person(WorkRecord::AnalysisRequested { item: id("f1") });
    let a = analysis(&fold(&l.0));
    l.agent("w1", claimed(a.as_str(), 1));
    (l, a)
}

fn analysis(s: &State) -> ItemId {
    s.open_analysis(&id("f1"))
        .expect("an analysis item")
        .clone()
}

fn src(agent: &str, item: &ItemId, attempt: u32) -> Source {
    Source::Agent {
        agent: key(agent),
        item: item.clone(),
        attempt,
    }
}

fn edge(item: &str, on: &str) -> LinkProposal {
    LinkProposal::Edge {
        item: id(item),
        on: id(on),
    }
}

fn propose(q: u32, link: LinkProposal, source: Source) -> WorkRecord {
    WorkRecord::AnalysisProposed {
        item: id("f1"),
        q,
        link,
        reason: "t2 reads what t1 changes".into(),
        docs: vec![1],
        source,
    }
}

fn accept(q: u32) -> WorkRecord {
    WorkRecord::AnalysisAccepted { item: id("f1"), q }
}

fn reject(q: u32) -> WorkRecord {
    WorkRecord::AnalysisRejected {
        item: id("f1"),
        q,
        reason: "not in this order".into(),
    }
}

fn rejections(l: &Log) -> Vec<(u64, Reject)> {
    fold(&l.0)
        .rejections
        .iter()
        .map(|r| (r.offset, r.why))
        .collect()
}

fn links(s: &State) -> &[ProposedLink] {
    &s.features[&id("f1")].docs.proposals
}

#[test]
fn the_records_and_the_analysis_kind_need_format_31() {
    let a = id("fx-a");
    for r in [
        propose(1, edge("t2", "t1"), src("w1", &a, 1)),
        accept(1),
        reject(1),
        proposed("x", Some("f1"), "x", WorkKind::Analysis),
    ] {
        assert_eq!(r.format(), FORMAT_V31, "{}", r.kind());
    }
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V30 });
    l.person(feature());
    l.person(accept(1));
    assert_eq!(rejections(&l), [(2, Reject::Format)]);
}

#[test]
fn the_first_publish_at_format_31_opens_one_analysis_item_and_a_request_opens_one_when_none_is_open()
 {
    let mut l = base();
    l.person(WorkRecord::SpecLinked {
        item: id("f1"),
        repo: "GetFelix/felix".into(),
        path: "docs/a.md".into(),
    });
    let at = l.person(WorkRecord::SpecPublished {
        item: id("f1"),
        commit: "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3".into(),
        covers: vec![],
        resplit: false,
    });
    let s = fold(&l.0);
    let a = analysis(&s);
    let it = &s.items[&a];
    assert_eq!((it.depth, it.parent.as_ref()), (1, Some(&id("f1"))));
    assert_eq!(it.title, "Analyse the docs at 7c1e9a4");
    assert_eq!(it.context.get(&key("published")), Some(&at));
    // A second publish and a request while it is open open nothing more.
    l.person(WorkRecord::SpecPublished {
        item: id("f1"),
        commit: "8d2f0b5c3e4a516273849506b7c8d9e0f1a2b3c4".into(),
        covers: vec![],
        resplit: false,
    });
    l.person(WorkRecord::AnalysisRequested { item: id("f1") });
    let s = fold(&l.0);
    let open = |s: &State| {
        s.items
            .values()
            .filter(|i| i.work == WorkKind::Analysis)
            .count()
    };
    assert_eq!(open(&s), 1);
    assert_eq!(s.features[&id("f1")].docs.analysis_requests, 1);
    // Once it is done, a request opens a new one; the old one is never edited.
    l.agent("w1", claimed(a.as_str(), 1));
    l.agent("w1", done(a.as_str(), 1, 0));
    l.person(WorkRecord::AnalysisRequested { item: id("f1") });
    let s = fold(&l.0);
    assert_eq!(open(&s), 2);
    assert_ne!(analysis(&s), a);
    assert_eq!(s.items[&analysis(&s)].title, "Analyse the docs again");
}

#[test]
fn a_publish_at_format_30_opens_no_analysis_item_and_no_route_proposes_one() {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V30 });
    l.person(feature());
    l.person(WorkRecord::SpecLinked {
        item: id("f1"),
        repo: "GetFelix/felix".into(),
        path: "docs/a.md".into(),
    });
    l.person(WorkRecord::SpecPublished {
        item: id("f1"),
        commit: "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3".into(),
        covers: vec![],
        resplit: false,
    });
    assert!(fold(&l.0).open_analysis(&id("f1")).is_none());
    let mut l = base();
    l.person(proposed("x", Some("f1"), "x", WorkKind::Analysis));
    l.agent("w1", proposed("y", Some("t1"), "y", WorkKind::Analysis));
    let why: Vec<_> = rejections(&l).iter().map(|r| r.1).collect();
    assert_eq!(why, [Reject::FeatureItem; 2]);
}

#[test]
fn the_analysis_item_does_not_count_as_work_for_the_light() {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V31 });
    l.person(feature());
    l.person(WorkRecord::AnalysisRequested { item: id("f1") });
    let s = fold(&l.0);
    assert!(s.open_analysis(&id("f1")).is_some());
    let light = s.feature_light(&id("f1")).unwrap();
    assert_eq!((light.items, light.work_items), (1, 0));
}

#[test]
fn a_proposal_binds_nothing_until_a_person_accepts_it() {
    let (mut l, a) = held();
    l.agent("w1", propose(1, edge("t2", "t1"), src("w1", &a, 1)));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let p = &links(&s)[0];
    assert_eq!((p.q, &p.state, &p.by), (1, &LinkState::Open, &key("w1")));
    assert_eq!((&p.item, p.attempt, &p.docs[..]), (&a, 1, &[1][..]));
    assert!(s.edges.is_empty() && s.derived_edges.is_empty());
    assert_eq!(s.stage(&id("t2")), Some(Stage::Ready));
    // The accept adds a hard edge that names the proposal and the person.
    let at = l.person(accept(1));
    let s = fold(&l.0);
    assert!(s.edges.contains(&(id("t2"), id("t1"))));
    assert_ne!(s.stage(&id("t2")), Some(Stage::Ready));
    let hand = &s.features[&id("f1")].docs.hand_edges[0];
    assert_eq!((hand.proposal, &hand.by), (Some(1), &key("gabriel")));
    assert_eq!(hand.why, "t2 reads what t1 changes");
    assert_eq!(
        links(&s)[0].state,
        LinkState::Accepted {
            by: key("gabriel"),
            at
        }
    );
    // A decided proposal is decided once.
    l.person(accept(1));
    l.person(reject(1));
    assert_eq!(
        rejections(&l),
        [
            (at + 1, Reject::ProposalClosed),
            (at + 2, Reject::ProposalClosed)
        ]
    );
}

#[test]
fn a_rejected_proposal_adds_nothing_and_needs_a_reason() {
    let (mut l, a) = held();
    l.agent("w1", propose(1, edge("t2", "t1"), src("w1", &a, 1)));
    let empty = l.person(WorkRecord::AnalysisRejected {
        item: id("f1"),
        q: 1,
        reason: String::new(),
    });
    let at = l.person(reject(1));
    let s = fold(&l.0);
    assert_eq!(rejections(&l), [(empty, Reject::MissingField)]);
    assert!(matches!(links(&s)[0].state, LinkState::Rejected { at: a, .. } if a == at));
    assert!(s.edges.is_empty());
    let unknown = l.person(WorkRecord::AnalysisAccepted {
        item: id("f1"),
        q: 9,
    });
    assert_eq!(
        rejections(&l).last(),
        Some(&(unknown, Reject::UnknownEntry))
    );
}

#[test]
fn only_the_holder_of_an_analysis_item_proposes_and_only_a_person_decides() {
    let (mut l, a) = held();
    // A person's token, and an agent naming someone else's claim.
    l.person(propose(1, edge("t2", "t1"), src("gabriel", &a, 1)));
    l.agent("w2", propose(1, edge("t2", "t1"), src("w1", &a, 1)));
    l.agent("w1", propose(1, edge("t2", "t1"), src("w1", &a, 2)));
    // The holder of an ordinary item under the feature.
    l.agent("w3", claimed("t3", 1));
    l.agent("w3", propose(1, edge("t2", "t1"), src("w3", &id("t3"), 1)));
    l.agent("w1", propose(1, edge("t2", "t1"), src("w1", &a, 1)));
    l.agent("w1", accept(1));
    l.agent("w1", reject(1));
    l.tracker(accept(1));
    let why: Vec<_> = rejections(&l).iter().map(|r| r.1).collect();
    assert_eq!(
        why,
        [
            Reject::ActorNotAllowed,
            Reject::ActorNotAllowed,
            Reject::NotHolder,
            Reject::NotHolder,
            Reject::ActorNotAllowed,
            Reject::ActorNotAllowed,
            Reject::ActorNotAllowed,
        ]
    );
    assert_eq!(links(&fold(&l.0)).len(), 1);
}

#[test]
fn a_claim_that_ended_no_longer_proposes_and_leaves_its_proposals_open() {
    let (mut l, a) = held();
    l.agent("w1", propose(1, edge("t2", "t1"), src("w1", &a, 1)));
    l.agent(
        "w1",
        WorkRecord::Released {
            item: a.clone(),
            attempt: 1,
            reason: None,
            why: None,
            cost_micros: 0,
            usage: Vec::new(),
            floor_micros: 0,
        },
    );
    let late = l.agent("w1", propose(2, edge("t3", "t1"), src("w1", &a, 1)));
    let s = fold(&l.0);
    assert_eq!(rejections(&l), [(late, Reject::NotHolder)]);
    assert!(links(&s)[0].is_open());
    l.person(reject(1));
    assert!(rejections(&l).len() == 1);
}

#[test]
fn proposals_are_numbered_in_order_and_checked_as_the_record_an_accept_makes() {
    let (mut l, a) = held();
    let s = |agent: &str| src(agent, &a, 1);
    let bad = [
        l.agent("w1", propose(2, edge("t2", "t1"), s("w1"))),
        l.agent("w1", propose(1, edge("t2", "f1"), s("w1"))),
        l.agent("w1", propose(1, edge("t2", "t2"), s("w1"))),
        l.agent(
            "w1",
            propose(
                1,
                LinkProposal::ItemDoc {
                    item: id("t1"),
                    a: 7,
                    role: DocRole::Changes,
                    section: None,
                },
                s("w1"),
            ),
        ),
        l.agent(
            "w1",
            propose(
                1,
                LinkProposal::Doc {
                    doc_kind: DocKind::Model,
                    repo: "GetFelix/felix".into(),
                    path: "../secrets".into(),
                    title: "x".into(),
                },
                s("w1"),
            ),
        ),
        l.agent(
            "w1",
            propose(
                1,
                LinkProposal::DocRel {
                    from: 1,
                    to: 1,
                    rel: RelKind::Uses,
                },
                s("w1"),
            ),
        ),
        l.agent("w1", {
            let mut r = propose(1, edge("t2", "t1"), s("w1"));
            if let WorkRecord::AnalysisProposed { reason, .. } = &mut r {
                *reason = "x".repeat(MAX_LINK_REASON + 1);
            }
            r
        }),
        l.agent("w1", {
            let mut r = propose(1, edge("t2", "t1"), s("w1"));
            if let WorkRecord::AnalysisProposed { docs, .. } = &mut r {
                *docs = vec![1, 1];
            }
            r
        }),
        l.agent("w1", {
            let mut r = propose(1, edge("t2", "t1"), s("w1"));
            if let WorkRecord::AnalysisProposed { docs, .. } = &mut r {
                *docs = vec![9];
            }
            r
        }),
    ];
    let why: Vec<_> = rejections(&l).iter().map(|r| r.1).collect();
    assert_eq!(
        why,
        [
            Reject::BadNumber,
            Reject::OutsideFeature,
            Reject::Cycle,
            Reject::UnknownDoc,
            Reject::BadPath,
            Reject::NoChange,
            Reject::TooLong,
            Reject::Duplicate,
            Reject::UnknownDoc,
        ]
    );
    assert_eq!(rejections(&l).len(), bad.len());
    assert!(links(&fold(&l.0)).is_empty());
}

#[test]
fn a_cycle_is_refused_at_the_proposal_and_again_at_the_accept_writing_nothing() {
    let (mut l, a) = held();
    l.person(WorkRecord::EdgeAdded {
        item: id("t1"),
        on: id("t2"),
        why: "t2 first".into(),
    });
    let refused = l.agent("w1", propose(1, edge("t2", "t1"), src("w1", &a, 1)));
    assert_eq!(rejections(&l), [(refused, Reject::Cycle)]);
    // Fine when proposed, a cycle by the time a person accepts it.
    let (mut l, a) = held();
    l.agent("w1", propose(1, edge("t2", "t1"), src("w1", &a, 1)));
    l.person(WorkRecord::EdgeAdded {
        item: id("t1"),
        on: id("t2"),
        why: "t2 first".into(),
    });
    let before = fold(&l.0);
    let at = l.person(accept(1));
    let s = fold(&l.0);
    assert_eq!(rejections(&l), [(at, Reject::Cycle)]);
    assert!(links(&s)[0].is_open());
    assert_eq!(s.edges, before.edges);
    assert_eq!(s.features, before.features);
}

#[test]
fn caps_stop_one_agent_from_taking_the_queue() {
    let (mut l, a) = held();
    // Distinct links: item_code proposals over many symbols.
    let code = |n: usize| LinkProposal::ItemCode {
        item: id("t1"),
        repo: "GetFelix/felix".into(),
        symbol: format!("felix::orders::f{n}"),
    };
    for n in 1..=MAX_OPEN_LINKS_PER_AGENT {
        l.agent("w1", propose(n as u32, code(n), src("w1", &a, 1)));
    }
    let next = MAX_OPEN_LINKS_PER_AGENT as u32 + 1;
    let over = l.agent("w1", propose(next, code(0), src("w1", &a, 1)));
    assert_eq!(rejections(&l), [(over, Reject::LimitReached)]);
    // A decision frees one.
    l.person(reject(1));
    l.agent("w1", propose(next, code(0), src("w1", &a, 1)));
    assert_eq!(rejections(&l).len(), 1);
    assert_eq!(
        links(&fold(&l.0)).iter().filter(|p| p.is_open()).count(),
        40
    );
    const { assert!(MAX_OPEN_LINKS_PER_AGENT < MAX_OPEN_AGENT_LINKS) };
    const { assert!(MAX_OPEN_AGENT_LINKS < MAX_LINKS_PER_AGENT) };
}

#[test]
fn an_agent_makes_at_most_two_hundred_proposals_on_a_feature_decided_or_not() {
    let (mut l, a) = held();
    let code = |n: usize| LinkProposal::ItemCode {
        item: id("t1"),
        repo: "GetFelix/felix".into(),
        symbol: format!("felix::f{n}"),
    };
    for n in 1..=MAX_LINKS_PER_AGENT {
        l.agent("w1", propose(n as u32, code(n), src("w1", &a, 1)));
        l.person(reject(n as u32));
    }
    let n = MAX_LINKS_PER_AGENT as u32 + 1;
    let over = l.agent("w1", propose(n, code(0), src("w1", &a, 1)));
    assert_eq!(rejections(&l), [(over, Reject::LimitReached)]);
}

#[test]
fn a_duplicate_is_refused_only_against_an_open_proposal() {
    let (mut l, a) = held();
    l.agent("w1", propose(1, edge("t2", "t1"), src("w1", &a, 1)));
    let dup = l.agent("w1", propose(2, edge("t2", "t1"), src("w1", &a, 1)));
    l.person(reject(1));
    l.agent("w1", propose(2, edge("t2", "t1"), src("w1", &a, 1)));
    assert_eq!(rejections(&l), [(dup, Reject::Duplicate)]);
    assert_eq!(links(&fold(&l.0)).len(), 2);
}

#[test]
fn an_edge_the_docs_already_derive_is_confirmed_and_adds_no_hard_edge() {
    let (mut l, a) = held();
    l.person(WorkRecord::ItemDocLinked {
        item: id("t1"),
        a: 1,
        role: DocRole::Changes,
        section: None,
    });
    // Proposed before the docs derive it: it waits, then the derivation confirms it.
    l.agent("w1", propose(1, edge("t2", "t1"), src("w1", &a, 1)));
    assert!(links(&fold(&l.0))[0].is_open());
    let at = l.person(WorkRecord::ItemDocLinked {
        item: id("t2"),
        a: 1,
        role: DocRole::Reads,
        section: None,
    });
    let s = fold(&l.0);
    assert_eq!(links(&s)[0].state, LinkState::Confirmed { at });
    assert!(s.edges.is_empty());
    assert!(s.derived_edges.contains(&(id("t2"), id("t1"))));
    // Confirmed is final: an accept is refused, and so is a duplicate of a hard edge.
    let late = l.person(accept(1));
    assert_eq!(rejections(&l), [(late, Reject::ProposalClosed)]);
    // Confirmed stays when the derived edge goes.
    l.person(WorkRecord::ItemDocUnlinked {
        item: id("t2"),
        a: 1,
    });
    assert_eq!(links(&fold(&l.0))[0].state, LinkState::Confirmed { at });
}

#[test]
fn an_accept_adds_what_each_kind_proposes_naming_the_proposal() {
    let (mut l, a) = held();
    let s = || src("w1", &a, 1);
    l.agent(
        "w1",
        propose(
            1,
            LinkProposal::Doc {
                doc_kind: DocKind::Model,
                repo: "GetFelix/felix".into(),
                path: "models/order.schema.json".into(),
                title: "Order".into(),
            },
            s(),
        ),
    );
    l.agent(
        "w1",
        propose(
            2,
            LinkProposal::ItemDoc {
                item: id("t1"),
                a: 1,
                role: DocRole::Changes,
                section: Some("/paths/~1orders".into()),
            },
            s(),
        ),
    );
    l.person(accept(1));
    l.agent(
        "w1",
        propose(
            3,
            LinkProposal::DocRel {
                from: 1,
                to: 2,
                rel: RelKind::Returns,
            },
            s(),
        ),
    );
    l.person(accept(2));
    l.person(accept(3));
    let st = fold(&l.0);
    assert!(st.rejections.is_empty(), "{:?}", st.rejections);
    let d = &st.features[&id("f1")].docs;
    assert_eq!(
        (d.docs[&2].path.as_str(), d.docs[&2].proposal),
        ("models/order.schema.json", Some(1))
    );
    assert_eq!(d.docs_issued, 2);
    assert_eq!(d.item_docs[&id("t1")][0].proposal, Some(2));
    let rel = d.rels.values().next().unwrap();
    assert_eq!((rel.from, rel.to, rel.proposal), (1, 2, Some(3)));
    assert!(
        links(&st)
            .iter()
            .all(|p| matches!(p.state, LinkState::Accepted { .. }))
    );
}

#[test]
fn an_accepted_item_code_proposal_links_the_symbol_and_names_the_proposal() {
    let (mut l, a) = held();
    let code = |symbol: &str| LinkProposal::ItemCode {
        item: id("t1"),
        repo: "GetFelix/felix".into(),
        symbol: symbol.into(),
    };
    l.agent(
        "w1",
        propose(1, code("felix::orders::retain"), src("w1", &a, 1)),
    );
    l.agent(
        "w1",
        propose(2, code("felix::orders::purge"), src("w1", &a, 1)),
    );
    l.person(accept(1));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let d = &s.features[&id("f1")].docs;
    let linked = &d.item_code[&id("t1")][0];
    assert_eq!(
        (linked.symbol.as_str(), linked.proposal, &linked.by),
        ("felix::orders::retain", Some(1), &key("gabriel"))
    );
    assert_eq!(d.code_version, 1);
    assert!(matches!(links(&s)[0].state, LinkState::Accepted { .. }));
    // A person links the second symbol meanwhile, so its accept is a duplicate.
    l.person(WorkRecord::ItemCodeLinked {
        item: id("t1"),
        repo: "GetFelix/felix".into(),
        symbol: "felix::orders::purge".into(),
    });
    let at = l.person(accept(2));
    assert_eq!(rejections(&l), [(at, Reject::Duplicate)]);
    assert!(links(&fold(&l.0))[1].is_open());
    l.person(reject(2));
    assert_eq!(rejections(&l).len(), 1);
}

#[test]
fn a_closed_feature_refuses_proposals_and_decisions() {
    let (mut l, a) = held();
    l.agent("w1", propose(1, edge("t2", "t1"), src("w1", &a, 1)));
    l.person(WorkRecord::FeatureClosed {
        item: id("f1"),
        reason: "done".into(),
    });
    l.agent("w1", propose(2, edge("t3", "t1"), src("w1", &a, 1)));
    l.person(accept(1));
    l.person(reject(1));
    let why: Vec<_> = rejections(&l).iter().map(|r| r.1).collect();
    assert_eq!(why, [Reject::FeatureClosed; 3]);
}

#[test]
fn a_replay_gives_the_same_proposals_however_it_is_cut() {
    let (mut l, a) = held();
    l.agent("w1", propose(1, edge("t2", "t1"), src("w1", &a, 1)));
    l.agent("w1", propose(2, edge("t3", "t2"), src("w1", &a, 1)));
    l.person(accept(1));
    l.person(reject(2));
    let whole = fold(&l.0);
    for cut in 1..l.0.len() {
        let mut s = fold(&l.0[..cut]);
        for (o, r) in &l.0[cut..] {
            s.apply(*o, r);
        }
        assert_eq!(s.features, whole.features, "cut at {cut}");
        assert_eq!(s.edges, whole.edges, "cut at {cut}");
    }
}

#[test]
fn a_proposal_reason_and_a_proposed_title_are_redacted() {
    let mut r = WorkRecord::AnalysisProposed {
        item: id("f1"),
        q: 1,
        link: LinkProposal::Doc {
            doc_kind: DocKind::Spec,
            repo: "GetFelix/felix".into(),
            path: "docs/a.md".into(),
            title: "ghp_0123456789abcdefghijABCDEFGHIJ012345".into(),
        },
        reason: "token ghp_0123456789abcdefghijABCDEFGHIJ012345".into(),
        docs: vec![],
        source: src("w1", &id("a"), 1),
    };
    crate::redact::redact_record(&mut r);
    let text = serde_json::to_string(&r).unwrap();
    assert!(!text.contains("ghp_0123"), "{text}");
}

#[test]
fn the_queue_says_why_an_accept_would_be_refused_as_the_fold_does() {
    let (mut l, a) = held();
    l.agent("w1", propose(1, edge("t2", "t1"), src("w1", &a, 1)));
    l.agent("w1", propose(2, edge("t3", "t1"), src("w1", &a, 1)));
    l.agent(
        "w1",
        propose(
            3,
            LinkProposal::ItemCode {
                item: id("t1"),
                repo: "GetFelix/felix".into(),
                symbol: "felix::retain".into(),
            },
            src("w1", &a, 1),
        ),
    );
    l.person(WorkRecord::EdgeAdded {
        item: id("t1"),
        on: id("t2"),
        why: "t2 first".into(),
    });
    l.person(reject(2));
    // t1 already links the symbol the third proposes.
    l.person(WorkRecord::ItemCodeLinked {
        item: id("t1"),
        repo: "GetFelix/felix".into(),
        symbol: "felix::retain".into(),
    });
    let s = fold(&l.0);
    let queue = s.link_queue(&id("f1"));
    let got: Vec<_> = queue.iter().map(|e| (e.link.q, e.refused)).collect();
    assert_eq!(
        got,
        [
            (1, Some(Reject::Cycle)),
            (2, None),
            (3, Some(Reject::Duplicate))
        ]
    );
    // The fold refuses each accept the queue marks, for the same reason.
    for (q, why) in [(1, Reject::Cycle), (3, Reject::Duplicate)] {
        let mut t = s.clone();
        let rec = WorkLogged::new(0, key("gabriel"), Actor::Person, accept(q));
        assert_eq!(t.try_apply(l.0.len() as u64, &rec), Err(why));
    }
    let json = serde_json::to_value(&queue).unwrap();
    assert_eq!(json[0]["refused"], "cycle");
    assert_eq!(json[0]["link"]["what"], "edge");
    assert!(json[1].get("refused").is_none());
    assert!(s.link_queue(&id("t1")).is_empty());
}
