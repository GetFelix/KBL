//! The analysis item and its link proposals (docs/design/spec-editor.md#analysis-agent):
//! only its holder reads the docs and proposes, a triager decides, and a refusal
//! writes nothing.

use kbl_core::org::Role;
use kbl_core::work::{DocKind, DocRole, FORMAT_V30, FORMAT_V31, LinkProposal, WorkKind};

use super::*;
use crate::tracker::features::{FeatureAct, NewFeature};

/// A format 31 log with feature `f` in `o/r`, doc 1 linked, an analysis item
/// that `w1` holds, and items `t1` and `t2` under the feature. Returns the
/// tracker, the feature and the analysis item.
async fn analysing(fake: &Fake) -> (Tracker<Fake>, ItemId, ItemId) {
    let t = start(fake).await;
    for to in [FORMAT_V30, FORMAT_V31] {
        t.person_record(key("gab"), WorkRecord::FormatRaised { to })
            .await
            .unwrap();
    }
    let new = NewFeature {
        title: "Retention windows".into(),
        source: "github".into(),
        repo: "o/r".into(),
        owner: key("ana"),
        upstream: None,
        items: None,
        max_depth: None,
    };
    let made = t
        .feature_create(key("gab"), Role::Triager, new)
        .await
        .unwrap();
    let f = ItemId::new(made["item"].as_str().unwrap()).unwrap();
    act(&t, Role::OrgAdmin, &f, FeatureAct::AnalysisRequest)
        .await
        .unwrap();
    let reply = claim(&t, "w1").await;
    let a = ItemId::new(claimed_id(&reply).expect("the analysis item is claimed")).unwrap();
    assert_eq!(reply["item"]["work"], "analysis");
    assert!(
        reply["item"]["purpose"]
            .as_str()
            .unwrap()
            .starts_with("Analysis:")
    );
    let link = FeatureAct::DocLink {
        kind: DocKind::Api,
        repo: "o/r".into(),
        path: "api/orders.yaml".into(),
        title: "Orders API".into(),
    };
    act(&t, Role::OrgAdmin, &f, link).await.unwrap();
    for k in ["t1", "t2"] {
        let under = WorkRecord::Proposed {
            item: item(k),
            parent: Some(f.clone()),
            key: key(k),
            work: WorkKind::Test,
            title: format!("work on {k}"),
            review: None,
        };
        t.person_record(key("gab"), under).await.unwrap();
    }
    (t, f, a)
}

async fn act(t: &Tracker<Fake>, role: Role, f: &ItemId, act: FeatureAct) -> Result<Value, Error> {
    t.feature_act(key("gab"), role, None, f, act).await
}

fn edge(waiter: &str, on: &str) -> LinkProposal {
    LinkProposal::Edge {
        item: item(waiter),
        on: item(on),
    }
}

fn why(e: Error) -> String {
    match e {
        Error::Refused { why } | Error::Forbidden { why } => why,
        e => panic!("unexpected {e}"),
    }
}

async fn docs_page(t: &Tracker<Fake>, f: &ItemId, role: Role) -> Value {
    t.feature_docs_get(f, &key("gab"), role, None, false)
        .await
        .unwrap()
}

#[tokio::test]
async fn the_holder_reads_the_docs_and_proposes_as_itself_and_nothing_binds() {
    let fake = Fake::default();
    let (t, f, a) = analysing(&fake).await;
    let w1 = agent("w1");
    let read = t.agent_docs(&w1, &a).await.unwrap();
    assert_eq!(read["feature"], json!(f));
    assert_eq!(read["docs"][0]["path"], "api/orders.yaml");
    assert_eq!(read["items"].as_array().unwrap().len(), 3);
    // The feature's own repo, with no call graph read yet and no code linked.
    assert_eq!(read["code_index"]["repos"][0]["repo"], "o/r");
    assert!(read["code_index"]["repos"][0]["commit"].is_null());
    assert_eq!(read["code_index"]["links"], json!([]));
    let done = t
        .agent_propose_link(
            &w1,
            &a,
            edge("t2", "t1"),
            "t2 reads the orders API t1 changes".into(),
            vec![1],
        )
        .await
        .unwrap();
    assert_eq!(done["proposal"], 1);
    assert_eq!(fake.kinds().last().unwrap(), "analysis_proposed");
    // Nothing holds t2 back until a person accepts.
    let page = docs_page(&t, &f, Role::Triager).await;
    assert!(page["edges"].as_array().unwrap().is_empty());
    let p = &page["proposals"][0];
    assert_eq!(
        (&p["q"], &p["by"], &p["state"]["state"]),
        (&json!(1), &json!("w1"), &json!("open"))
    );
    assert_eq!(
        p["source"],
        json!(null),
        "the claim is the fold's, not a field of the page"
    );
    assert_eq!(page["viewer"]["decide_links"], true);
    assert_eq!(page["analysis"], json!(a));
    // The agent sees its own proposal in its next read.
    let read = t.agent_docs(&w1, &a).await.unwrap();
    assert_eq!(read["proposals"][0]["mine"], true);
    // A triager accepts, and the edge names the proposal.
    let ok = act(&t, Role::Triager, &f, FeatureAct::AnalysisAccept { q: 1 })
        .await
        .unwrap();
    assert_eq!(ok["kind"], "analysis_accepted");
    let page = docs_page(&t, &f, Role::Triager).await;
    assert_eq!(page["edges"][0]["item"], "t2");
    assert_eq!(
        page["edges"][0]["why"],
        "t2 reads the orders API t1 changes"
    );
    assert_eq!(page["proposals"][0]["state"]["state"], "accepted");
}

#[tokio::test]
async fn only_the_holder_of_an_analysis_item_reads_or_proposes() {
    let fake = Fake::default();
    let (t, f, a) = analysing(&fake).await;
    let before = fake.kinds().len();
    // Another agent, and the holder of an ordinary item under the feature.
    assert!(matches!(
        t.agent_docs(&agent("w2"), &a).await,
        Err(Error::NotHeld(_))
    ));
    assert!(matches!(
        t.agent_propose_link(&agent("w2"), &a, edge("t2", "t1"), "x".into(), vec![])
            .await,
        Err(Error::NotHeld(_))
    ));
    let reply = claim(&t, "w3").await;
    let t_item = ItemId::new(claimed_id(&reply).unwrap()).unwrap();
    assert_eq!(
        why(t.agent_docs(&agent("w3"), &t_item).await.unwrap_err()),
        "not_analysis"
    );
    let refused = t
        .agent_propose_link(&agent("w3"), &t_item, edge("t2", "t1"), "x".into(), vec![])
        .await
        .unwrap_err();
    assert_eq!(why(refused), "not_analysis");
    assert_eq!(
        fake.kinds().len(),
        before + 1,
        "only w3's claim was written"
    );
    let _ = f;
}

#[tokio::test]
async fn a_proposal_the_fold_refuses_writes_nothing_and_says_why() {
    let fake = Fake::default();
    let (t, f, a) = analysing(&fake).await;
    let w1 = agent("w1");
    let before = fake.kinds().len();
    for (link, reason, docs, want) in [
        (edge("t2", "t2"), "x", vec![], "cycle"),
        (edge("t2", "t1"), "", vec![], "missing_field"),
        (edge("t2", "t1"), "x", vec![9], "unknown_doc"),
        (
            LinkProposal::ItemDoc {
                item: f.clone(),
                a: 1,
                role: DocRole::Changes,
                section: None,
            },
            "x",
            vec![],
            "feature_item",
        ),
        (
            LinkProposal::Doc {
                doc_kind: DocKind::Model,
                repo: "evil/other".into(),
                path: "m.json".into(),
                title: "M".into(),
            },
            "x",
            vec![],
            "unknown_repo",
        ),
    ] {
        let got = t
            .agent_propose_link(&w1, &a, link, reason.into(), docs)
            .await
            .unwrap_err();
        assert_eq!(why(got), want);
    }
    assert_eq!(fake.kinds().len(), before);
}

#[tokio::test]
async fn a_triager_decides_and_an_accept_that_would_make_a_cycle_writes_nothing() {
    let fake = Fake::default();
    let (t, f, a) = analysing(&fake).await;
    let w1 = agent("w1");
    for (waiter, on) in [("t2", "t1"), ("t1", "t2")] {
        t.agent_propose_link(&w1, &a, edge(waiter, on), "order".into(), vec![])
            .await
            .unwrap();
    }
    // Below triager is refused before the fold.
    for role in [Role::Viewer, Role::Reviewer] {
        let got = act(&t, role, &f, FeatureAct::AnalysisAccept { q: 1 }).await;
        assert_eq!(why(got.unwrap_err()), "triager_required");
    }
    act(&t, Role::Triager, &f, FeatureAct::AnalysisAccept { q: 1 })
        .await
        .unwrap();
    // The second now closes a loop: the page says so, and the accept is refused.
    let page = docs_page(&t, &f, Role::Triager).await;
    assert_eq!(page["proposals"][1]["refused"], "cycle");
    let before = fake.kinds().len();
    let got = act(&t, Role::Triager, &f, FeatureAct::AnalysisAccept { q: 2 }).await;
    assert_eq!(why(got.unwrap_err()), "cycle");
    assert_eq!(fake.kinds().len(), before);
    // A reject needs a reason, and then decides it.
    let empty = FeatureAct::AnalysisReject {
        q: 2,
        reason: String::new(),
    };
    assert_eq!(
        why(act(&t, Role::Triager, &f, empty).await.unwrap_err()),
        "missing_field"
    );
    let no = FeatureAct::AnalysisReject {
        q: 2,
        reason: "t1 goes first".into(),
    };
    act(&t, Role::Triager, &f, no).await.unwrap();
    let page = docs_page(&t, &f, Role::Viewer).await;
    assert_eq!(page["proposals"][1]["state"]["state"], "rejected");
    assert_eq!(page["viewer"]["decide_links"], false);
}

#[tokio::test]
async fn an_item_code_accept_links_the_symbol_and_a_proposed_reason_is_redacted() {
    let fake = Fake::default();
    let (t, f, a) = analysing(&fake).await;
    let code = LinkProposal::ItemCode {
        item: item("t1"),
        repo: "o/r".into(),
        symbol: "orders::retain".into(),
    };
    let secret = "ghp_0123456789abcdefghijABCDEFGHIJ012345";
    t.agent_propose_link(&agent("w1"), &a, code, format!("token {secret}"), vec![])
        .await
        .unwrap();
    let page = docs_page(&t, &f, Role::Triager).await;
    assert!(!page.to_string().contains(secret));
    assert!(page["proposals"][0].get("refused").is_none());
    act(&t, Role::Triager, &f, FeatureAct::AnalysisAccept { q: 1 })
        .await
        .unwrap();
    let page = docs_page(&t, &f, Role::Triager).await;
    let link = &page["code"]["links"][0];
    assert_eq!(
        (&link["item"], &link["symbol"], &link["proposal"]),
        (&json!("t1"), &json!("orders::retain"), &json!(1))
    );
    let read = t.agent_docs(&agent("w1"), &a).await.unwrap();
    assert_eq!(read["code_index"]["links"][0]["symbol"], "orders::retain");
}

#[tokio::test]
async fn an_item_code_accept_needs_a_repo_the_teams_work_names() {
    let fake = Fake::default();
    let (t, f, a) = analysing(&fake).await;
    let code = LinkProposal::ItemCode {
        item: item("t1"),
        repo: "stranger/elsewhere".into(),
        symbol: "orders::retain".into(),
    };
    t.agent_propose_link(&agent("w1"), &a, code, "it calls out".into(), vec![])
        .await
        .unwrap();
    let got = act(&t, Role::Triager, &f, FeatureAct::AnalysisAccept { q: 1 }).await;
    assert!(
        matches!(&got, Err(Error::Refused { why }) if why == "unknown_repo"),
        "{got:?}"
    );
    let page = docs_page(&t, &f, Role::Triager).await;
    assert_eq!(page["proposals"][0]["state"]["state"], "open");
    assert!(page["code"]["links"].as_array().is_none_or(Vec::is_empty));
}

#[tokio::test]
async fn a_restart_on_a_log_with_docs_reads_links_edges_proposals_saves_and_code_serves_the_same_pages()
 {
    use crate::tracker::features::EdgeAct;
    use crate::tracker::saves::SaveAsk;
    use kbl_core::callgraph::{CallGraph, CodeLinks, Node};
    use kbl_core::work::{RelKind, SaveCode, SaveMode};

    const C1: &str = "1111111111111111111111111111111111111111";
    let fake = Fake::default();
    let (t, f, a) = analysing(&fake).await;
    let admin = |act_| t.feature_act(key("gab"), Role::OrgAdmin, None, &f, act_);
    for (kind, path) in [
        (DocKind::Model, "models/order.json"),
        (DocKind::Flow, "docs/orders.mmd"),
        (DocKind::Spec, "docs/spec.md"),
    ] {
        let link = FeatureAct::DocLink {
            kind,
            repo: "o/r".into(),
            path: path.into(),
            title: path.into(),
        };
        admin(link).await.unwrap();
    }
    // What ingest read: the API returns the model, the model was a parse bomb,
    // the flow binds a step to the API, and the spec has one section.
    let read = |a_: u32, rest: Value| {
        let mut r = json!({"kind": "doc_read", "item": f, "a": a_, "commit": C1});
        r.as_object_mut()
            .unwrap()
            .extend(rest.as_object().unwrap().clone());
        serde_json::from_value::<WorkRecord>(r).unwrap()
    };
    let digest = kbl_core::artifact::ArtifactId::of(b"x").as_str().to_owned();
    let reads = [
        read(
            1,
            json!({"digest": digest, "bytes": 1, "summary": {"ops": [{"key": "GET /orders", "returns": ["models/order.json"]}]}}),
        ),
        read(2, json!({"error": "too_deep"})),
        read(
            3,
            json!({"digest": digest, "bytes": 1, "summary": {"nodes": [{"id": "A", "doc": "api/orders.yaml"}]}}),
        ),
        read(
            4,
            json!({"digest": digest, "bytes": 1, "summary": {"sections": ["retention"]}}),
        ),
    ];
    for r in reads {
        t.ingest_record(key("ingest"), r).await.unwrap();
    }
    // t1 changes the API, which returns the model t2 changes, so t1 waits
    // for t2; a hand edge the other way leaves that derived edge skipped.
    for (k, doc) in [("t1", 1), ("t2", 2)] {
        let wire = FeatureAct::ItemDoc {
            item: item(k),
            doc,
            role: DocRole::Changes,
            section: None,
        };
        admin(wire).await.unwrap();
    }
    let hand = FeatureAct::Edge {
        item: item("t2"),
        on: item("t1"),
        how: EdgeAct::Add {
            why: "by hand".into(),
        },
    };
    admin(hand).await.unwrap();
    let covers = FeatureAct::DocRel {
        from: 4,
        to: 1,
        rel: RelKind::Covers,
    };
    admin(covers).await.unwrap();
    // One proposal accepted and one rejected.
    let w1 = agent("w1");
    let reads_spec = LinkProposal::ItemDoc {
        item: item("t1"),
        a: 4,
        role: DocRole::Reads,
        section: None,
    };
    let t2_reads_spec = LinkProposal::ItemDoc {
        item: item("t2"),
        a: 4,
        role: DocRole::Reads,
        section: None,
    };
    for p in [reads_spec, t2_reads_spec] {
        t.agent_propose_link(&w1, &a, p, "the docs say so".into(), vec![1])
            .await
            .unwrap();
    }
    admin(FeatureAct::AnalysisAccept { q: 1 }).await.unwrap();
    let reject = FeatureAct::AnalysisReject {
        q: 2,
        reason: "not this one".into(),
    };
    admin(reject).await.unwrap();
    // Code: t1 links `a`, t2 links `b`, and `b` calls `a` through `x`.
    for (k, symbol) in [("t1", "a"), ("t2", "b")] {
        let link = FeatureAct::ItemCode {
            item: item(k),
            repo: "o/r".into(),
            symbol: symbol.into(),
        };
        admin(link).await.unwrap();
    }
    let node = |s: &str| Node {
        symbol: s.into(),
        file: "src/lib.rs".into(),
        line: 1,
    };
    let g = CallGraph::new(
        C1.into(),
        vec![node("a"), node("b"), node("x")],
        vec![(1, 2), (2, 0)],
    )
    .unwrap();
    let put = t
        .ingest_callgraph_put(None, None, "o/r", C1, g.to_json())
        .await
        .unwrap();
    let index = WorkRecord::CodeIndexRead {
        repo: "o/r".into(),
        commit: C1.into(),
        digest: Some(put["digest"].as_str().unwrap().into()),
        symbols: put["symbols"].as_u64().unwrap(),
        edges: put["edges"].as_u64().unwrap(),
        error: None,
    };
    t.ingest_record(key("ingest"), index).await.unwrap();
    let listed = t
        .ingest_features(None, None, &Default::default())
        .await
        .unwrap();
    let links: CodeLinks =
        serde_json::from_value(listed["features"][0]["code"][0]["links"].clone()).unwrap();
    let out = kbl_core::callgraph::code_edges(&g.to_json(), &links).unwrap();
    t.ingest_slice_put(None, None, out.slice_bytes.clone())
        .await
        .unwrap();
    t.ingest_record(key("ingest"), out.record).await.unwrap();
    // Two saves: one conflict, one that lands.
    let ana = key("ana");
    let ask = SaveAsk {
        person: &ana,
        role: Role::Triager,
        feature: &f,
        doc: 1,
        base: C1,
        mode: SaveMode::NewPr,
    };
    let (request, _) = t.doc_save_begin(&ask, &digest).await.unwrap();
    let moved = Err((SaveCode::Conflict, "the branch moved".into()));
    t.doc_save_end(&f, request, moved).await.unwrap();
    let (request, _) = t.doc_save_begin(&ask, &digest).await.unwrap();
    let landed = Ok(("https://github.com/o/r/pull/7".into(), "a".repeat(40)));
    t.doc_save_end(&f, request, landed).await.unwrap();

    let pages = |t: &Tracker<Fake>| {
        let (t, f, a, w1) = (t.clone(), f.clone(), a.clone(), w1.clone());
        async move {
            (
                t.feature_docs_get(&f, &key("gab"), Role::Triager, None, false)
                    .await
                    .unwrap(),
                t.agent_docs(&w1, &a).await.unwrap(),
                t.ingest_features(None, None, &Default::default())
                    .await
                    .unwrap(),
                t.feature_code_slice(&f, "o/r").await.unwrap(),
                t.feature_get(&f).await.unwrap(),
            )
        }
    };
    let before = pages(&t).await;
    let docs = &before.0;
    assert_eq!(docs["docs"].as_array().unwrap().len(), 4);
    assert_eq!(docs["docs"][1]["error"]["code"], "too_deep", "{docs}");
    assert_eq!(docs["derived_rels"][0]["rel"], "returns", "{docs}");
    assert!(
        !docs["not_applied"].as_array().unwrap().is_empty(),
        "{docs}"
    );
    assert_eq!(docs["proposals"][0]["state"]["state"], "accepted");
    assert_eq!(docs["proposals"][1]["state"]["state"], "rejected");
    assert_eq!(docs["flows"][0]["steps"][0]["items"][0]["item"], "t1");
    assert_eq!(docs["docs"][0]["save"]["state"], "saved", "{docs}");
    assert_eq!(docs["code"]["repos"][0]["analysed"], true, "{docs}");
    // No spec is published, which the light says before the skipped edge.
    assert_eq!(before.4["light"]["light"], "gray");
    let again = start(&fake).await;
    assert_eq!(pages(&again).await, before);
    // A second restart on the same log still folds to the same pages.
    assert_eq!(pages(&start(&fake).await).await, before);
}

/// The editor starts from the text ingest read: the tracker stores a copy only
/// of text a recorded read names, and the page reads only the copy the doc's
/// newest good read names.
#[tokio::test]
async fn a_doc_copy_is_stored_for_a_recorded_read_and_read_back_by_its_doc() {
    let fake = Fake::default();
    let (t, f, _) = analysing(&fake).await;
    const TEXT: &str = "openapi: 3.0.0\npaths: {}\n";
    const HEAD: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";
    // No read names the text yet, so nothing is stored.
    assert_eq!(
        why(t.ingest_doc_put(TEXT, None).await.unwrap_err()),
        "not_wanted"
    );
    assert_eq!(
        why(t.feature_doc_text(&f, 1).await.unwrap_err()),
        "not_read"
    );
    let summary =
        kbl_core::doc_read::summarize(DocKind::Api, "api/orders.yaml", TEXT.as_bytes()).unwrap();
    let digest = kbl_core::artifact::ArtifactId::of(TEXT.as_bytes()).to_string();
    let read = WorkRecord::DocRead {
        item: f.clone(),
        a: 1,
        commit: HEAD.into(),
        digest: Some(digest.clone()),
        bytes: TEXT.len() as u64,
        summary: Some(summary),
        error: None,
    };
    t.ingest_record(key("ingest-gh"), read).await.unwrap();
    // Read, not yet copied.
    assert_eq!(why(t.feature_doc_text(&f, 1).await.unwrap_err()), "no_copy");
    // Other text than the read's is still not wanted.
    assert_eq!(
        why(t.ingest_doc_put("something else", None).await.unwrap_err()),
        "not_wanted"
    );
    let stored = t.ingest_doc_put(TEXT, None).await.unwrap();
    assert_eq!(stored["digest"], json!(digest));
    // Twice stores once.
    t.ingest_doc_put(TEXT, None).await.unwrap();
    let got = t.feature_doc_text(&f, 1).await.unwrap();
    assert_eq!(got["text"], TEXT);
    assert_eq!(got["commit"], HEAD);
    assert_eq!(got["digest"], json!(digest));
    // A doc number the feature does not have, and a feature that is not one.
    assert_eq!(
        why(t.feature_doc_text(&f, 9).await.unwrap_err()),
        "not_a_doc"
    );
    assert_eq!(
        why(t.feature_doc_text(&item("nope"), 1).await.unwrap_err()),
        "not_a_feature"
    );
    // Over the editor's bound, refused before the gate.
    let big = "x".repeat(kbl_core::doc_read::MAX_DOC_BYTES + 1);
    assert_eq!(
        why(t.ingest_doc_put(&big, None).await.unwrap_err()),
        "too_big"
    );
}
