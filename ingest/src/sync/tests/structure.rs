//! A request whose changes touch `architecture/`, or were cut, has its
//! architecture read at its head and sent with its merge base, so the
//! tracker records what it does to the structure
//! (docs/work-tracker.md#structural-changes).

use kbl_core::work::FORMAT_V61;

use super::features::raw;
use super::*;

const BASE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const HEAD: &str = "cccccccccccccccccccccccccccccccccccccccc";

fn files(paths: &[&str]) -> Vec<Value> {
    paths.iter().map(|p| json!({ "filename": p })).collect()
}

/// `architecture/kbl.yaml` at `commit`, with `text`.
fn serve(rig: &Rig, commit: &str, text: &str) {
    rig.gh.on(
        "GET",
        &format!("/contents/architecture?ref={commit}"),
        ok(json!([{
            "name": "kbl.yaml",
            "path": "architecture/kbl.yaml",
            "type": "file",
            "sha": format!("{:0>40}", text.len()),
        }])),
    );
    rig.gh.on(
        "GET",
        &format!("/contents/architecture/kbl.yaml?ref={commit}"),
        raw(text),
    );
}

/// `app` with components `ui` and `net`; `uses` goes under `ui`'s `draw`.
fn tree(uses: &str) -> String {
    format!(
        r#"format: kbl-architecture/1
name: KBL
elements:
  - kind: container
    id: app
    name: app
    path: app/
    elements:
      - kind: component
        id: ui
        name: UI
        path: app/src/ui.rs
        elements:
          - kind: function
            name: draw
            signature: "pub fn draw()"
            uses: [{uses}]
      - kind: component
        id: net
        name: Net
        path: app/src/net.rs
        elements:
          - kind: function
            name: fetch
            signature: "pub fn fetch()"
"#
    )
}

/// A root's request at head [`HEAD`], open, on a log at format 61.
async fn request(rig: &Rig, paths: &[&str]) -> (Ingest<Github<Script>, Fake>, ItemId) {
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V61 });
    rig.gh.on_paged("GET", "/pulls/2210/files", files(paths));
    rig.gh.on(
        "GET",
        &format!("/compare/main...{HEAD}"),
        ok(json!({ "merge_base_commit": { "sha": BASE } })),
    );
    rig.pr(
        pull(|v| v["head"]["sha"] = json!(HEAD)),
        vec![],
        vec![run("unit", Some("success"))],
    );
    (ingest, item)
}

#[tokio::test]
async fn a_request_that_touches_architecture_is_read_at_its_head_and_merge_base() {
    let rig = rig();
    let (ingest, item) = request(&rig, &["architecture/kbl.yaml", "src/lib.rs"]).await;
    serve(&rig, HEAD, &tree("app/net/fetch"));
    serve(&rig, BASE, &tree(""));
    ingest.poll(false).await.unwrap();
    // The head first; the tracker asks for the base, which comes next.
    let sent = rig.tracker.structures();
    let pr = sent[0].0.clone();
    assert_eq!(
        sent,
        [
            (pr.clone(), HEAD.into(), BASE.into(), false),
            (pr, HEAD.into(), BASE.into(), true),
        ]
    );
    let s = rig.tracker.state();
    let note = s.items[&item].structure.clone().unwrap();
    assert_eq!(note.base, BASE);
    assert_eq!(
        note.structure
            .edges_added
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["app/ui -> app/net"]
    );
    // The same head again: nothing read or sent.
    let reads = rig.gh.sent().len();
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.structures().len(), 2);
    assert!(
        rig.gh.sent()[reads..]
            .iter()
            .all(|r| !r.url.contains("/contents/architecture") && !r.url.contains("/compare/"))
    );
}

#[tokio::test]
async fn a_base_the_tracker_holds_is_not_read() {
    let rig = rig();
    let (ingest, item) = request(&rig, &["architecture/kbl.yaml"]).await;
    rig.tracker.know_base(BASE);
    serve(&rig, HEAD, &tree("app/net/fetch"));
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.structures().len(), 1);
    assert!(
        rig.gh
            .sent()
            .iter()
            .all(|r| !r.url.contains(&format!("ref={BASE}")))
    );
    assert!(rig.tracker.state().items[&item].structure.is_some());
}

#[tokio::test]
async fn a_request_that_leaves_architecture_alone_is_not_read() {
    let rig = rig();
    let (ingest, item) = request(&rig, &["src/lib.rs"]).await;
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("pr_changes"), 1);
    assert!(rig.tracker.structures().is_empty());
    assert!(
        rig.gh
            .sent()
            .iter()
            .all(|r| !r.url.contains("/contents/architecture") && !r.url.contains("/compare/"))
    );
    assert!(rig.tracker.state().items[&item].structure.is_none());
}

#[tokio::test]
async fn a_head_with_no_architecture_sends_none() {
    let rig = rig();
    let (ingest, item) = request(&rig, &["architecture/kbl.yaml"]).await;
    // The request deletes the files: none at its head.
    rig.gh.on(
        "GET",
        &format!("/contents/architecture?ref={HEAD}"),
        status(404, &[]),
    );
    serve(&rig, BASE, &tree("app/net/fetch"));
    ingest.poll(false).await.unwrap();
    let s = rig.tracker.state();
    let note = s.items[&item].structure.clone().unwrap();
    assert_eq!(note.structure.edges_removed.len(), 1);
}

#[tokio::test]
async fn a_merge_base_the_source_cannot_name_is_asked_again_next_poll() {
    let rig = rig();
    let (ingest, _) = request(&rig, &["architecture/kbl.yaml"]).await;
    rig.gh
        .on("GET", &format!("/compare/main...{HEAD}"), status(404, &[]));
    serve(&rig, HEAD, &tree("app/net/fetch"));
    serve(&rig, BASE, &tree(""));
    ingest.poll(false).await.unwrap();
    assert!(rig.tracker.structures().is_empty());
    rig.gh.on(
        "GET",
        &format!("/compare/main...{HEAD}"),
        ok(json!({ "merge_base_commit": { "sha": BASE } })),
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.structures().len(), 2);
}
