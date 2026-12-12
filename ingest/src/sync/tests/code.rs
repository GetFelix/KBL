//! Reading a repo's call graph and analysing a feature's code links
//! (docs/design/spec-editor.md#call-graph): the file is read only from the
//! index branch, for a default-branch commit, once per commit (a missing
//! file a few polls, as CI writes it after the push), and the
//! record ingest writes is the one `kbl-tool code-edges` prints for the same
//! files (core/tests/callgraph, which the tool's tests read too).

use kbl_core::callgraph::{CodeLinks, IndexCode, MAX_INDEX_BYTES};
use kbl_core::names::Key;
use kbl_core::work::{FORMAT_V31, WorkKind};

use super::features::{f1, featured_rig, id, raw};
use super::*;
use crate::sync::features::MISSING_INDEX_TRIES;

const LINKS: &str = include_str!("../../../../core/tests/callgraph/links.json");
const INDEX: &str = include_str!("../../../../core/tests/callgraph/index.json");
const RECORD: &str = include_str!("../../../../core/tests/callgraph/record.json");
/// The commit the fixture's call graph is of.
const COMMIT: &str = "5d2c0a7e9f1b3c4d5e6f708192a3b4c5d6e7f809";
const HEAD2: &str = "8d2f0b5c3e4a516273849506b7c8d9e0f1a2b3c4";
const REPO: &str = "GetFelix/felix";

fn head_at(rig: &Rig, sha: &str) {
    rig.gh.on(
        "GET",
        "/repos/GetFelix/felix$",
        ok(json!({ "default_branch": "main" })),
    );
    rig.gh.on(
        "GET",
        "/repos/GetFelix/felix/branches/main$",
        ok(json!({ "commit": { "sha": sha } })),
    );
}

fn serve(rig: &Rig, commit: &str, answer: Res) {
    rig.gh.on(
        "GET",
        &format!("/contents/index/{commit}.json?ref=kbl-index"),
        answer,
    );
}

/// Feature f1 at format 31 with the fixture's items and code links, linked
/// in the fixture's order so the links version is the fixture's.
fn linked_rig() -> Rig {
    let rig = featured_rig();
    f1(&rig);
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V31 });
    let links: CodeLinks = serde_json::from_str(LINKS).unwrap();
    for t in ["t1", "t2", "t3", "t4", "t5"] {
        rig.tracker.person(WorkRecord::Proposed {
            item: id(t),
            parent: Some(id("f1")),
            key: Key::new(t).unwrap(),
            work: WorkKind::Test,
            title: t.into(),
            review: None,
        });
    }
    for l in &links.links {
        rig.tracker.person(WorkRecord::ItemCodeLinked {
            item: l.item.clone(),
            repo: links.repo.clone(),
            symbol: l.symbol.clone(),
        });
    }
    rig
}

fn index_reads(rig: &Rig) -> Vec<String> {
    rig.gh
        .sent()
        .iter()
        .filter(|r| r.url.contains("/contents/"))
        .map(|r| r.url.clone())
        .collect()
}

fn analyses(rig: &Rig) -> Vec<WorkRecord> {
    rig.tracker
        .records()
        .into_iter()
        .filter(|r| matches!(r, WorkRecord::CodeAnalysisRead { .. }))
        .collect()
}

#[tokio::test]
async fn ingest_writes_the_very_record_kbl_tool_code_edges_prints_for_the_same_files() {
    let rig = linked_rig();
    // What the tracker lists to ingest is what the tool reads as `--links`.
    let want_links: CodeLinks = serde_json::from_str(LINKS).unwrap();
    let work = rig.tracker.state().code_work(&id("f1"));
    assert_eq!(work.len(), 1);
    assert_eq!(work[0].links, want_links);
    head_at(&rig, COMMIT);
    serve(&rig, COMMIT, raw(INDEX));
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    // The read names the stored file, with the counts the file has.
    let state = rig.tracker.state();
    let read = state.code_indexes[REPO].read.as_ref().unwrap();
    assert_eq!(read.commit, COMMIT);
    assert_eq!((read.symbols, read.edges), (4, 3));
    // The analysis is byte for byte the tool's: the tool's own test compares
    // its output with the same record file.
    let want: WorkRecord = serde_json::from_str(RECORD).unwrap();
    assert_eq!(analyses(&rig), vec![want.clone()]);
    if let WorkRecord::CodeAnalysisRead { index, .. } = &want {
        assert_eq!(&read.digest, index);
    }
    // The edges are in force as derived edges.
    assert!(state.code_work(&id("f1"))[0].analysed);
    // The one file request is for the head's file on the index branch, capped.
    let sent = rig.gh.sent();
    let req = sent.iter().find(|r| r.url.contains("/contents/")).unwrap();
    assert!(
        req.url.ends_with(&format!(
            "/repos/{REPO}/contents/index/{COMMIT}.json?ref=kbl-index"
        )),
        "{}",
        req.url
    );
    assert_eq!(req.raw, Some(MAX_INDEX_BYTES));
    // The same head is not read or analysed again.
    ingest.poll(false).await.unwrap();
    assert_eq!(index_reads(&rig).len(), 1);
    assert_eq!(rig.tracker.count("code_index_read"), 1);
    assert_eq!(analyses(&rig).len(), 1);
}

#[tokio::test]
async fn a_changed_link_is_analysed_again_from_the_graph_the_run_kept_or_read_again() {
    let rig = linked_rig();
    head_at(&rig, COMMIT);
    serve(&rig, COMMIT, raw(INDEX));
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    rig.tracker.person(WorkRecord::ItemCodeUnlinked {
        item: id("t4"),
        repo: REPO.into(),
        symbol: "rust-analyzer cargo felix 0.4.0 orders/retain().".into(),
    });
    // The run kept the graph: no new file read.
    ingest.poll(false).await.unwrap();
    assert_eq!(index_reads(&rig).len(), 1);
    let all = analyses(&rig);
    assert_eq!(all.len(), 2);
    let WorkRecord::CodeAnalysisRead {
        links_version,
        edges,
        overlaps,
        ..
    } = &all[1]
    else {
        unreachable!()
    };
    assert_eq!(*links_version, 6);
    assert_eq!(edges.len(), 2);
    assert!(overlaps.is_empty());
    // A new run reads the file again, checks it is the one the log names and
    // analyses the next change.
    rig.tracker.person(WorkRecord::ItemCodeUnlinked {
        item: id("t3"),
        repo: REPO.into(),
        symbol: "rust-analyzer cargo felix 0.4.0 users/get().".into(),
    });
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(index_reads(&rig).len(), 2);
    assert_eq!(analyses(&rig).len(), 3);
    assert!(rig.tracker.state().code_work(&id("f1"))[0].analysed);
}

#[tokio::test]
async fn a_file_that_is_not_there_or_is_forged_is_recorded_with_a_code_once_per_commit() {
    let rig = linked_rig();
    head_at(&rig, COMMIT);
    serve(&rig, COMMIT, status(404, &[]));
    let ingest = rig.ingest(json!([admit_rule()]));
    // CI may write the file after the push, so a missing one is asked for
    // again at the same head, a bounded number of polls, and said once.
    for _ in 0..MISSING_INDEX_TRIES + 2 {
        ingest.poll(false).await.unwrap();
    }
    let ix = rig.tracker.state().code_indexes[REPO].clone();
    assert_eq!(ix.error.as_ref().unwrap().code, IndexCode::NotFound);
    assert!(ix.read.is_none());
    assert_eq!(index_reads(&rig).len(), MISSING_INDEX_TRIES as usize);
    assert_eq!(rig.tracker.count("code_index_read"), 1);
    assert!(analyses(&rig).is_empty());
    // The head moves to a commit whose file names another commit: refused
    // as forged, and nothing is stored or analysed.
    head_at(&rig, HEAD2);
    serve(&rig, HEAD2, raw(INDEX));
    ingest.poll(false).await.unwrap();
    let ix = rig.tracker.state().code_indexes[REPO].clone();
    let err = ix.error.as_ref().unwrap();
    assert_eq!(
        (err.code, err.commit.as_str()),
        (IndexCode::WrongCommit, HEAD2)
    );
    assert!(analyses(&rig).is_empty());
    // A file that is not raw text (a directory, say) and one that is not a
    // call graph at all.
    let third = "9e3f1c6d4f5b627384950617c8d9e0f1a2b3c4d5";
    head_at(&rig, third);
    serve(&rig, third, ok(json!([{ "name": "x" }])));
    ingest.poll(false).await.unwrap();
    assert_eq!(
        rig.tracker.state().code_indexes[REPO]
            .error
            .as_ref()
            .unwrap()
            .code,
        IndexCode::NotText
    );
    let fourth = "0a4f2d7e5a6c738495a6b7c8d9e0f1a2b3c4d5e6";
    head_at(&rig, fourth);
    serve(
        &rig,
        fourth,
        raw("{\"format\":\"kbl-callgraph/1\",\"nodes\":[}"),
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(
        rig.tracker.state().code_indexes[REPO]
            .error
            .as_ref()
            .unwrap()
            .code,
        IndexCode::BadSyntax
    );
    // The good file at a later head clears the error and is analysed.
    head_at(&rig, COMMIT);
    serve(&rig, COMMIT, raw(INDEX));
    ingest.poll(false).await.unwrap();
    let ix = rig.tracker.state().code_indexes[REPO].clone();
    assert!(!ix.failing());
    assert_eq!(analyses(&rig).len(), 1);
}

#[tokio::test]
async fn only_a_default_branch_commit_of_a_granted_repo_is_ever_requested() {
    let rig = linked_rig();
    rig.gh.on("GET", "/contents/", raw(INDEX));
    rig.gh.on(
        "GET",
        "/repos/GetFelix/felix$",
        ok(json!({ "default_branch": "main" })),
    );
    for sha in ["refs/pull/7/head", "feature/x", "main", &COMMIT[..39]] {
        rig.gh.on(
            "GET",
            "/repos/GetFelix/felix/branches/main$",
            ok(json!({ "commit": { "sha": sha } })),
        );
        rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    }
    assert!(index_reads(&rig).is_empty());
    assert_eq!(rig.tracker.count("code_index_read"), 0);
    // Code linked in a repo the worker holds no grant for is not read.
    let rig = featured_rig();
    f1(&rig);
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V31 });
    rig.tracker.person(WorkRecord::Proposed {
        item: id("t1"),
        parent: Some(id("f1")),
        key: Key::new("t1").unwrap(),
        work: WorkKind::Test,
        title: "t1".into(),
        review: None,
    });
    rig.tracker.person(WorkRecord::ItemCodeLinked {
        item: id("t1"),
        repo: "someone/else".into(),
        symbol: "x().".into(),
    });
    rig.gh.on("GET", "/contents/", raw(INDEX));
    rig.gh.on(
        "GET",
        "/repos/someone/else",
        ok(json!({ "default_branch": "main" })),
    );
    head_at(&rig, COMMIT);
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    let urls = index_reads(&rig);
    assert!(
        urls.iter().all(|u| u.contains("/repos/GetFelix/felix/")),
        "{urls:?}"
    );
    assert!(
        rig.gh
            .sent()
            .iter()
            .all(|r| !r.url.contains("someone/else"))
    );
}

#[tokio::test]
async fn a_file_ci_writes_after_the_first_poll_at_its_head_is_still_read() {
    let rig = linked_rig();
    head_at(&rig, COMMIT);
    serve(&rig, COMMIT, status(404, &[]));
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    assert!(rig.tracker.state().code_indexes[REPO].failing());
    // CI pushes the file; the head has not moved.
    serve(&rig, COMMIT, raw(INDEX));
    ingest.poll(false).await.unwrap();
    let ix = rig.tracker.state().code_indexes[REPO].clone();
    assert!(!ix.failing());
    assert_eq!(ix.read.as_ref().unwrap().commit, COMMIT);
    assert_eq!(analyses(&rig).len(), 1);
    assert_eq!(index_reads(&rig).len(), 2);
    // Read, it is not asked for again.
    ingest.poll(false).await.unwrap();
    assert_eq!(index_reads(&rig).len(), 2);
}
