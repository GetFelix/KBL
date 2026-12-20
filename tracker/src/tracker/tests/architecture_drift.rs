//! Architecture drift (docs/architecture.md#drift): once the tracker holds a
//! repo's tree and call graph for one commit, whichever came second writes
//! `architecture_drift`, once, and only when a count moved.

use kbl_core::callgraph::{CallGraph, Node};
use kbl_core::org::Role;
use kbl_core::work::{FORMAT_V30, FORMAT_V31, FORMAT_V62};

use super::*;
use crate::tracker::features::NewFeature;

const C1: &str = "1111111111111111111111111111111111111111";
const C2: &str = "2222222222222222222222222222222222222222";

/// A format 62 log with a feature in `github` `o/r`, so the tracker takes
/// both the repo's architecture files and its call graph.
async fn with_repo(fake: &Fake) -> Tracker<Fake> {
    let t = start(fake).await;
    for to in [FORMAT_V30, FORMAT_V31, FORMAT_V62] {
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
    t.feature_create(key("gab"), Role::Triager, new)
        .await
        .unwrap();
    t
}

/// `n` containers `c00..`, each with one component `p` over `cNN/`, and
/// `uses` from the first `linked` of them to the next.
fn tree(n: usize, linked: usize) -> Vec<(String, String)> {
    let mut yaml = String::from("format: kbl-architecture/1\nname: Demo\nelements:\n");
    for i in 0..n {
        yaml.push_str(&format!(
            "  - kind: container\n    id: c{i:02}\n    name: c{i:02}\n    path: c{i:02}/\n    elements:\n      - kind: component\n        name: p\n        path: c{i:02}/p/\n"
        ));
        if i < linked {
            yaml.push_str(&format!("        uses:\n          - to: c{:02}/p\n", i + 1));
        }
    }
    vec![("demo.yaml".into(), yaml)]
}

/// One call from each container's component into the next one's.
fn graph(commit: &str, n: usize) -> Vec<u8> {
    let nodes = (0..n)
        .map(|i| Node {
            symbol: format!("rust-analyzer cargo c{i:02} f()."),
            file: format!("c{i:02}/p/f.rs"),
            line: 1,
        })
        .collect();
    let edges = (1..n as u32).map(|i| (i - 1, i)).collect();
    CallGraph::new(commit.into(), nodes, edges)
        .unwrap()
        .to_json()
}

fn drifts(fake: &Fake) -> Vec<WorkRecord> {
    fake.log()
        .into_iter()
        .map(|l| l.record)
        .filter(|r| matches!(r, WorkRecord::ArchitectureDrift { .. }))
        .collect()
}

#[tokio::test]
async fn the_second_of_the_tree_and_the_index_writes_the_drift() {
    // The tree first.
    let fake = Fake::default();
    let t = with_repo(&fake).await;
    let put = t
        .ingest_architecture_put(Some("github"), None, "o/r", C1, tree(3, 0))
        .await
        .unwrap();
    assert_eq!(put["drift"], "no_index");
    let put = t
        .ingest_callgraph_put(None, None, "o/r", C1, graph(C1, 3))
        .await
        .unwrap();
    assert_eq!(put["drift"], "recorded");
    let got = drifts(&fake);
    assert_eq!(got.len(), 1);
    let WorkRecord::ArchitectureDrift {
        target,
        commit,
        calls,
        between,
        parts,
        other,
        ..
    } = &got[0]
    else {
        unreachable!()
    };
    assert_eq!(
        (target.source.as_str(), target.repo.as_str()),
        ("github", "o/r")
    );
    assert_eq!(
        (commit.as_str(), *calls, *between, other),
        (C1, 2, 2, &None)
    );
    let counts: Vec<(&str, u32)> = parts
        .iter()
        .map(|p| (p.part.as_str(), p.counts.unlinked))
        .collect();
    assert_eq!(counts, [("c00", 1), ("c01", 1)]);
    let totals =
        t.0.core
            .lock()
            .await
            .state
            .architecture_drift_of(target)
            .unwrap()
            .totals;
    assert_eq!(totals.unlinked, 2);

    // The index first.
    let fake = Fake::default();
    let t = with_repo(&fake).await;
    let put = t
        .ingest_callgraph_put(None, None, "o/r", C1, graph(C1, 3))
        .await
        .unwrap();
    assert_eq!(put["drift"], "no_tree");
    let put = t
        .ingest_architecture_put(Some("github"), None, "o/r", C1, tree(3, 1))
        .await
        .unwrap();
    assert_eq!(put["drift"], "recorded");
    assert_eq!(drifts(&fake).len(), 1);
}

#[tokio::test]
async fn nothing_is_written_for_two_commits_or_unchanged_counts() {
    let fake = Fake::default();
    let t = with_repo(&fake).await;
    t.ingest_architecture_put(Some("github"), None, "o/r", C1, tree(3, 0))
        .await
        .unwrap();
    let put = t
        .ingest_callgraph_put(None, None, "o/r", C2, graph(C2, 3))
        .await
        .unwrap();
    assert_eq!(put["drift"], "no_tree");
    assert!(drifts(&fake).is_empty());
    // Both at C2, then the same commit read again.
    let put = t
        .ingest_architecture_put(Some("github"), None, "o/r", C2, tree(3, 0))
        .await
        .unwrap();
    assert_eq!(put["drift"], "recorded");
    let put = t
        .ingest_callgraph_put(None, None, "o/r", C2, graph(C2, 3))
        .await
        .unwrap();
    assert_eq!(put["drift"], "unchanged");
    // A new commit whose counts are the same writes nothing.
    let c3 = "3".repeat(40);
    t.ingest_architecture_put(Some("github"), None, "o/r", &c3, tree(3, 0))
        .await
        .unwrap();
    let put = t
        .ingest_callgraph_put(None, None, "o/r", &c3, graph(&c3, 3))
        .await
        .unwrap();
    assert_eq!(put["drift"], "unchanged");
    assert_eq!(drifts(&fake).len(), 1);
}

#[tokio::test]
async fn parts_past_sixty_four_are_summed_into_other() {
    let fake = Fake::default();
    let t = with_repo(&fake).await;
    t.ingest_architecture_put(Some("github"), None, "o/r", C1, tree(70, 0))
        .await
        .unwrap();
    let put = t
        .ingest_callgraph_put(None, None, "o/r", C1, graph(C1, 70))
        .await
        .unwrap();
    assert_eq!(put["drift"], "recorded");
    let got = drifts(&fake);
    let WorkRecord::ArchitectureDrift { parts, other, .. } = &got[0] else {
        unreachable!()
    };
    assert_eq!(parts.len(), 64);
    assert_eq!(parts.last().unwrap().part, "c63");
    // c64..c68 start one unlinked call each; c69 calls nothing.
    assert_eq!(other.unwrap().unlinked, 5);
}

#[tokio::test]
async fn a_repo_with_architecture_files_takes_its_call_graph_without_a_feature() {
    let fake = Fake::default();
    let t = with_repo(&fake).await;
    // `o/s` has an issue but no feature, so no feature reads code in it.
    t.person_record(
        key("ingest"),
        WorkRecord::Imported {
            item: item("i1"),
            source: "github".into(),
            upstream_id: "o/s#1".into(),
            title: "an issue".into(),
            labels: vec![],
            milestone: None,
            outside: false,
        },
    )
    .await
    .unwrap();
    let before = t
        .ingest_callgraph_put(None, None, "o/s", C1, graph(C1, 3))
        .await;
    assert!(matches!(before, Err(Error::Refused { why }) if why == "not_wanted"));
    t.ingest_architecture_put(Some("github"), None, "o/s", C1, tree(3, 0))
        .await
        .unwrap();
    // A worker tied to another source still may not send it.
    let other = t
        .ingest_callgraph_put(Some("gitlab"), None, "o/s", C1, graph(C1, 3))
        .await;
    assert!(matches!(other, Err(Error::Refused { why }) if why == "not_wanted"));
    let put = t
        .ingest_callgraph_put(Some("github"), None, "o/s", C1, graph(C1, 3))
        .await
        .unwrap();
    assert_eq!(put["drift"], "recorded");
    // Files gone: the repo is no longer wanted.
    t.ingest_architecture_put(Some("github"), None, "o/s", C2, vec![])
        .await
        .unwrap();
    let after = t
        .ingest_callgraph_put(None, None, "o/s", C2, graph(C2, 3))
        .await;
    assert!(matches!(after, Err(Error::Refused { why }) if why == "not_wanted"));
}

#[tokio::test]
async fn the_architecture_read_carries_the_drift() {
    let fake = Fake::default();
    let t = with_repo(&fake).await;
    t.ingest_architecture_put(Some("github"), None, "o/r", C1, tree(3, 0))
        .await
        .unwrap();
    let before = t.architecture_read(Some("o/r")).await.unwrap();
    assert_eq!(before["drift"], Value::Null);
    t.ingest_callgraph_put(None, None, "o/r", C1, graph(C1, 3))
        .await
        .unwrap();
    let read = t.architecture_read(Some("o/r")).await.unwrap();
    let d = &read["drift"];
    assert_eq!(d["commit"], C1);
    assert_eq!(d["totals"]["unlinked"], 2);
    assert_eq!(d["parts"][0]["part"], "c00");
    assert_eq!(d["points"].as_array().unwrap().len(), 1);
    assert_eq!(d["swept"], Value::Null);
}
