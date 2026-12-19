//! A repo's architecture files (docs/architecture.md): read at the default
//! branch's head, sent to the tracker whole, and not read or sent again
//! while the listing is the same.

use super::features::{featured_rig, raw};
use super::*;

const REPO: &str = "GetFelix/felix";
const H1: &str = "1111111111111111111111111111111111111111";
const H2: &str = "2222222222222222222222222222222222222222";
const H3: &str = "3333333333333333333333333333333333333333";
const H4: &str = "4444444444444444444444444444444444444444";
const H5: &str = "5555555555555555555555555555555555555555";
const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const C: &str = "cccccccccccccccccccccccccccccccccccccccc";
const T: &str = "dddddddddddddddddddddddddddddddddddddddd";

fn head_at(rig: &Rig, sha: &str) {
    rig.gh.on(
        "GET",
        &format!("/repos/{REPO}$"),
        ok(json!({ "default_branch": "main" })),
    );
    rig.gh.on(
        "GET",
        &format!("/repos/{REPO}/branches/main$"),
        ok(json!({ "commit": { "sha": sha } })),
    );
}

fn entry(name: &str, kind: &str, sha: &str) -> Value {
    json!({ "name": name, "path": format!("architecture/{name}"), "type": kind, "sha": sha })
}

/// `architecture/` at `head`: `kbl.yaml` with id `top`, and `lib/` holding
/// `parts.yml` and a note that is not YAML. A symlink is left out.
fn serve(rig: &Rig, head: &str, top: &str) {
    rig.gh.on(
        "GET",
        &format!("/contents/architecture?ref={head}"),
        ok(json!([
            entry("kbl.yaml", "file", top),
            entry("lib", "dir", T),
            entry("elsewhere.yaml", "symlink", C),
        ])),
    );
    rig.gh.on(
        "GET",
        &format!("/contents/architecture/lib?ref={head}"),
        ok(json!([
            entry("parts.yml", "file", B),
            entry("notes.md", "file", C)
        ])),
    );
    rig.gh.on(
        "GET",
        &format!("/contents/architecture/kbl.yaml?ref={head}"),
        raw(&format!("name: top {top}\n")),
    );
    rig.gh.on(
        "GET",
        &format!("/contents/architecture/lib/parts.yml?ref={head}"),
        raw("in: core\n"),
    );
}

fn listings(rig: &Rig) -> usize {
    rig.gh
        .sent()
        .iter()
        .filter(|r| {
            r.url.contains("/contents/architecture?")
                || r.url.contains("/contents/architecture/lib?")
        })
        .count()
}

fn file_reads(rig: &Rig) -> Vec<String> {
    rig.gh
        .sent()
        .iter()
        .filter(|r| r.url.contains("/contents/architecture/") && !r.url.contains("/lib?"))
        .map(|r| r.url.clone())
        .collect()
}

#[tokio::test]
async fn the_files_are_read_at_the_head_and_sent_only_when_they_change() {
    let rig = featured_rig();
    head_at(&rig, H1);
    serve(&rig, H1, A);
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    let sent = rig.tracker.architectures();
    assert_eq!(sent.len(), 1);
    let (repo, commit, files) = &sent[0];
    assert_eq!((repo.as_str(), commit.as_str()), (REPO, H1));
    assert_eq!(
        files,
        &vec![
            ("kbl.yaml".to_owned(), format!("name: top {A}\n")),
            ("lib/parts.yml".to_owned(), "in: core\n".to_owned()),
        ]
    );
    // Each file read is capped, at the head and nowhere else.
    let reads = rig.gh.sent();
    let read = reads
        .iter()
        .find(|r| r.url.contains("/contents/architecture/kbl.yaml"))
        .unwrap();
    assert!(read.url.ends_with(&format!("?ref={H1}")), "{}", read.url);
    assert_eq!(read.raw, Some(kbl_core::architecture::MAX_FILE_BYTES));
    assert_eq!(file_reads(&rig).len(), 2);

    // The same head: nothing is listed or sent again.
    ingest.poll(false).await.unwrap();
    assert_eq!(listings(&rig), 2);
    assert_eq!(rig.tracker.architectures().len(), 1);

    // A new head with the same files: listed, not read, not sent.
    head_at(&rig, H2);
    serve(&rig, H2, A);
    ingest.poll(false).await.unwrap();
    assert_eq!(listings(&rig), 4);
    assert_eq!(file_reads(&rig).len(), 2);
    assert_eq!(rig.tracker.architectures().len(), 1);

    // A file changed: all of them are read and sent, at the new head.
    head_at(&rig, H3);
    serve(&rig, H3, C);
    ingest.poll(false).await.unwrap();
    let sent = rig.tracker.architectures();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].1, H3);
    assert_eq!(sent[1].2[0].1, format!("name: top {C}\n"));

    // The directory went: the tracker hears it once.
    head_at(&rig, H4);
    ingest.poll(false).await.unwrap();
    head_at(&rig, H5);
    ingest.poll(false).await.unwrap();
    let sent = rig.tracker.architectures();
    assert_eq!(sent.len(), 3);
    assert_eq!((sent[2].1.as_str(), sent[2].2.len()), (H4, 0));
}

#[tokio::test]
async fn a_repo_with_no_architecture_is_said_once_and_not_listed_again_at_its_head() {
    let rig = featured_rig();
    head_at(&rig, H1);
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    assert_eq!(listings(&rig), 1);
    // Said once, in case an earlier run had sent files.
    assert_eq!(
        rig.tracker.architectures(),
        vec![(REPO.to_owned(), H1.to_owned(), vec![])]
    );
}

#[tokio::test]
async fn each_head_that_moved_asks_the_station_for_a_draft_or_a_sweep() {
    use kbl_core::work::{ArchitectureReason, FORMAT_V54};
    let rig = featured_rig();
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V54 });
    head_at(&rig, H1);
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    let asked: Vec<_> = rig
        .tracker
        .records()
        .into_iter()
        .filter_map(|r| match r {
            WorkRecord::ArchitectureRequested {
                target,
                reason,
                commit,
            } => Some((target.source, target.repo, reason, commit)),
            _ => None,
        })
        .collect();
    assert_eq!(
        asked,
        [(
            "github".to_owned(),
            REPO.to_owned(),
            ArchitectureReason::Missing,
            Some(H1.to_owned())
        )]
    );
    // The same head asks nothing; a new one asks for a sweep, which the
    // open draft holds back, and nothing more is written.
    ingest.poll(false).await.unwrap();
    let refused = rig.tracker.refused();
    head_at(&rig, H2);
    serve(&rig, H2, A);
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("architecture_requested"), 1);
    assert_eq!(rig.tracker.refused(), refused + 1);
}

fn index_reads(rig: &Rig) -> usize {
    rig.gh
        .sent()
        .iter()
        .filter(|r| r.url.contains("?ref=kbl-index"))
        .count()
}

/// A call graph with one call, at `commit`.
fn index_at(commit: &str) -> String {
    let node = |s: &str| kbl_core::callgraph::Node {
        symbol: s.into(),
        file: "src/lib.rs".into(),
        line: 1,
    };
    let g = kbl_core::callgraph::CallGraph::new(
        commit.into(),
        vec![node("a"), node("b")],
        vec![(0, 1)],
    )
    .unwrap();
    String::from_utf8(g.to_json()).unwrap()
}

#[tokio::test]
async fn a_repo_with_files_sends_its_call_graph_for_drift_once_a_head() {
    let rig = featured_rig();
    head_at(&rig, H1);
    serve(&rig, H1, A);
    // CI has not written the file yet.
    rig.gh.on(
        "GET",
        &format!("/contents/index/{H1}.json?ref=kbl-index"),
        status(404, &[]),
    );
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.architectures().len(), 1);
    assert_eq!(index_reads(&rig), 1);
    assert!(rig.tracker.graph_commits().is_empty());
    // Now it has: read at the same head and sent.
    rig.gh.on(
        "GET",
        &format!("/contents/index/{H1}.json?ref=kbl-index"),
        raw(&index_at(H1)),
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(index_reads(&rig), 2);
    assert_eq!(rig.tracker.graph_commits(), [H1]);
    // Read once a head.
    ingest.poll(false).await.unwrap();
    assert_eq!(index_reads(&rig), 2);
}

#[tokio::test]
async fn a_repo_without_files_reads_no_call_graph_for_drift() {
    let rig = featured_rig();
    head_at(&rig, H1);
    rig.gh.on(
        "GET",
        &format!("/contents/architecture?ref={H1}"),
        status(404, &[]),
    );
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    assert_eq!(index_reads(&rig), 0);
}
