//! Code links, the call graphs ingest stores and the analyses it writes
//! (docs/design/spec-editor.md#call-graph): the tracker checks a file again,
//! a record must name what is stored, and a person searches the index.

use kbl_core::callgraph::{self, CallGraph, CodeLink, CodeLinks, Node};
use kbl_core::org::Role;
use kbl_core::work::{FORMAT_V30, FORMAT_V31, WorkKind};

use super::*;
use crate::tracker::features::{FeatureAct, NewFeature};

const C1: &str = "1111111111111111111111111111111111111111";

/// A format 31 log with feature `f` in `github` `o/r` and items t1 and t2
/// under it.
async fn featured(fake: &Fake) -> (Tracker<Fake>, ItemId) {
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
    (t, f)
}

async fn act(t: &Tracker<Fake>, role: Role, f: &ItemId, act: FeatureAct) -> Result<Value, Error> {
    t.feature_act(key("gab"), role, None, f, act).await
}

fn link(item_: &str, symbol: &str) -> FeatureAct {
    FeatureAct::ItemCode {
        item: item(item_),
        repo: "o/r".into(),
        symbol: symbol.into(),
    }
}

fn why(e: Error) -> String {
    match e {
        Error::Refused { why } | Error::Forbidden { why } => why,
        e => panic!("unexpected {e}"),
    }
}

/// `b` calls `x`, `x` calls `a`; plus `n` more functions `f0000..` that
/// make the file as big as a test needs.
fn graph(n: usize) -> CallGraph {
    let node = |s: &str| Node {
        symbol: s.into(),
        file: "src/lib.rs".into(),
        line: 1,
    };
    let mut nodes = vec![node("a"), node("b"), node("x")];
    nodes.extend((0..n).map(|i| node(&format!("felix::f{i:05}().{}", "p".repeat(200)))));
    CallGraph::new(C1.into(), nodes, vec![(1, 2), (2, 0)]).unwrap()
}

fn index_read(put: &Value) -> WorkRecord {
    WorkRecord::CodeIndexRead {
        repo: "o/r".into(),
        commit: C1.into(),
        digest: Some(put["digest"].as_str().unwrap().into()),
        symbols: put["symbols"].as_u64().unwrap(),
        edges: put["edges"].as_u64().unwrap(),
        error: None,
    }
}

async fn docs(t: &Tracker<Fake>, f: &ItemId) -> Value {
    t.feature_docs_get(f, &key("gab"), Role::Triager, None, false)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_person_links_code_in_a_known_repo_as_a_triager() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let got = act(&t, Role::Reviewer, &f, link("t1", "a")).await;
    assert_eq!(why(got.unwrap_err()), "triager_required");
    let elsewhere = FeatureAct::ItemCode {
        item: item("t1"),
        repo: "someone/else".into(),
        symbol: "a".into(),
    };
    assert_eq!(
        why(act(&t, Role::Triager, &f, elsewhere).await.unwrap_err()),
        "unknown_repo"
    );
    act(&t, Role::Triager, &f, link("t1", "a")).await.unwrap();
    assert_eq!(fake.kinds().last().unwrap(), "item_code_linked");
    let dup = act(&t, Role::Triager, &f, link("t1", "a")).await;
    assert_eq!(why(dup.unwrap_err()), "duplicate");
    let page = docs(&t, &f).await;
    assert_eq!(page["code"]["links"][0]["symbol"], "a");
    assert_eq!(page["code"]["version"], 1);
    assert_eq!(page["viewer"]["code_link"], true);
    let remove = FeatureAct::ItemCodeRemove {
        item: item("t1"),
        repo: "o/r".into(),
        symbol: "a".into(),
    };
    act(&t, Role::Triager, &f, remove).await.unwrap();
    assert_eq!(docs(&t, &f).await["code"]["links"], json!([]));
}

#[tokio::test]
async fn ingest_stores_a_checked_call_graph_and_its_read_must_name_it() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let ingest = key("ingest");
    let good = graph(0).to_json();
    // A repo no open feature reads code in.
    let other = t
        .ingest_callgraph_put(None, None, "someone/else", C1, good.clone())
        .await;
    assert_eq!(why(other.unwrap_err()), "not_wanted");
    // A forged file is refused with the code the check gives.
    let forged = br#"{"format":"kbl-callgraph/1","commit":"1111111111111111111111111111111111111111","nodes":[],"edges":[[0,1]]}"#;
    let got = t
        .ingest_callgraph_put(None, None, "o/r", C1, forged.to_vec())
        .await;
    assert_eq!(why(got.unwrap_err()), "dangling_edge");
    let got = t
        .ingest_callgraph_put(None, None, "o/r", &"2".repeat(40), good.clone())
        .await;
    assert_eq!(why(got.unwrap_err()), "wrong_commit");
    let big = vec![b' '; callgraph::MAX_INDEX_BYTES + 1];
    let got = t.ingest_callgraph_put(None, None, "o/r", C1, big).await;
    assert_eq!(why(got.unwrap_err()), "too_large");
    // A tied worker of another source stores nothing.
    let got = t
        .ingest_callgraph_put(Some("gitlab"), None, "o/r", C1, good.clone())
        .await;
    assert_eq!(why(got.unwrap_err()), "not_wanted");
    let put = t
        .ingest_callgraph_put(None, None, "o/r", C1, good.clone())
        .await
        .unwrap();
    assert_eq!(
        (put["symbols"].as_u64(), put["edges"].as_u64()),
        (Some(3), Some(2))
    );
    // A read with other counts, or of a file never stored, is refused.
    let mut wrong = index_read(&put);
    if let WorkRecord::CodeIndexRead { symbols, .. } = &mut wrong {
        *symbols = 4;
    }
    let got = t.ingest_record(ingest.clone(), wrong).await;
    assert_eq!(why(got.unwrap_err()), "no_such_index");
    let mut unknown = index_read(&put);
    if let WorkRecord::CodeIndexRead { digest, .. } = &mut unknown {
        *digest = Some(kbl_core::artifact::ArtifactId::of(b"x").as_str().into());
    }
    let got = t.ingest_record(ingest.clone(), unknown).await;
    assert_eq!(why(got.unwrap_err()), "no_such_index");
    t.ingest_record(ingest.clone(), index_read(&put))
        .await
        .unwrap();
    let page = docs(&t, &f).await;
    let repo = &page["code"]["repos"][0];
    assert_eq!(
        (&repo["repo"], &repo["index"]["symbols"]),
        (&json!("o/r"), &json!(3))
    );
    // A failed read says why and leaves the good index in force.
    let failed = WorkRecord::CodeIndexRead {
        repo: "o/r".into(),
        commit: "2".repeat(40),
        digest: None,
        symbols: 0,
        edges: 0,
        error: Some(callgraph::IndexCode::BadSyntax),
    };
    t.ingest_record(ingest, failed).await.unwrap();
    let repo = &docs(&t, &f).await["code"]["repos"][0];
    assert_eq!(repo["error"]["code"], "bad_syntax");
    assert_eq!(repo["index"]["symbols"], 3);
}

#[tokio::test]
async fn an_analysis_must_name_a_stored_slice_that_agrees_and_derives_its_edges() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let ingest = key("ingest");
    act(&t, Role::Triager, &f, link("t1", "a")).await.unwrap();
    act(&t, Role::Triager, &f, link("t2", "b")).await.unwrap();
    let g = graph(0);
    let put = t
        .ingest_callgraph_put(None, None, "o/r", C1, g.to_json())
        .await
        .unwrap();
    t.ingest_record(ingest.clone(), index_read(&put))
        .await
        .unwrap();
    // What ingest lists is what the analysis runs on.
    let listed = t
        .ingest_features(None, None, &Default::default())
        .await
        .unwrap();
    let code = &listed["features"][0]["code"][0];
    assert_eq!(code["repo"], "o/r");
    assert_eq!(code["analysed"], false);
    let links: CodeLinks = serde_json::from_value(code["links"].clone()).unwrap();
    assert_eq!(links.links_version, 2);
    let out = callgraph::code_edges(&g.to_json(), &links).unwrap();
    // The record before its slice is stored is refused.
    let got = t.ingest_record(ingest.clone(), out.record.clone()).await;
    assert_eq!(why(got.unwrap_err()), "no_such_slice");
    let stored = t
        .ingest_slice_put(None, None, out.slice_bytes.clone())
        .await
        .unwrap();
    let WorkRecord::CodeAnalysisRead { slice, .. } = &out.record else {
        unreachable!()
    };
    assert_eq!(stored["digest"], json!(slice));
    // A record whose edges are not the slice's reasons is refused.
    let mut forged = out.record.clone();
    if let WorkRecord::CodeAnalysisRead { edges, .. } = &mut forged {
        edges.clear();
    }
    let got = t.ingest_record(ingest.clone(), forged).await;
    assert_eq!(why(got.unwrap_err()), "slice_mismatch");
    t.ingest_record(ingest.clone(), out.record.clone())
        .await
        .unwrap();
    let page = docs(&t, &f).await;
    let edge = &page["edges"][0];
    assert_eq!(
        (&edge["item"], &edge["on"], &edge["kind"]),
        (&json!("t2"), &json!("t1"), &json!("derived"))
    );
    assert!(edge["reason"].as_str().unwrap().contains("call graph"));
    assert_eq!(page["code"]["repos"][0]["analysed"], true);
    // The page's call-graph view reads the slice back.
    let read = t.feature_code_slice(&f, "o/r").await.unwrap();
    assert_eq!(read["slice"]["paths"][0]["path"], json!(["b", "x", "a"]));
    // A slice that is not one is refused, and so is one for a missing index.
    let got = t.ingest_slice_put(None, None, b"{}".to_vec()).await;
    assert_eq!(why(got.unwrap_err()), "bad_slice");
    let other = CodeLinks {
        links: vec![CodeLink {
            item: item("t1"),
            symbol: "a".into(),
        }],
        ..links
    };
    let lone = callgraph::analyse(
        &g,
        kbl_core::artifact::ArtifactId::of(b"no").as_str(),
        &other,
    );
    let got = t.ingest_slice_put(None, None, lone.slice_bytes).await;
    assert_eq!(why(got.unwrap_err()), "no_such_index");
}

#[tokio::test]
async fn a_person_searches_the_index_in_parts_and_is_rate_limited() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    // Over 1 MiB, so it is stored in parts and joined when read back.
    let g = graph(6000);
    let bytes = g.to_json();
    assert!(bytes.len() > kbl_core::artifact::PART_SIZE);
    let put = t
        .ingest_callgraph_put(None, None, "o/r", C1, bytes)
        .await
        .unwrap();
    // Before the read is on the log there is no index to search.
    let none = t
        .feature_code_symbols(&key("gab"), &f, "o/r", "a")
        .await
        .unwrap();
    assert!(none["index"].is_null());
    t.ingest_record(key("ingest"), index_read(&put))
        .await
        .unwrap();
    let found = t
        .feature_code_symbols(&key("gab"), &f, "o/r", "felix::f0")
        .await
        .unwrap();
    assert_eq!(
        found["symbols"].as_array().unwrap().len(),
        callgraph::MAX_SEARCH
    );
    assert_eq!(found["index"]["commit"], C1);
    let got = t.feature_code_symbols(&key("gab"), &f, "a/b", "x").await;
    assert_eq!(why(got.unwrap_err()), "unknown_repo");
    let got = t.feature_code_symbols(&key("gab"), &f, "o/r", "a\nb").await;
    assert!(matches!(got, Err(Error::Invalid(_))));
    for _ in 0..super::super::code::SEARCHES_PER_WINDOW {
        let _ = t.feature_code_symbols(&key("ana"), &f, "o/r", "b").await;
    }
    let got = t.feature_code_symbols(&key("ana"), &f, "o/r", "b").await;
    assert_eq!(why(got.unwrap_err()), "rate_limited");
    // Another person's searches are their own.
    t.feature_code_symbols(&key("bo"), &f, "o/r", "b")
        .await
        .unwrap();
}
