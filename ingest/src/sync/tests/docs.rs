//! Reading the files linked to a feature: each is read at the default branch's
//! head and summarised by the function the dashboard runs, and nothing but a
//! default-branch commit is ever requested (docs/design/spec-editor.md).

use kbl_core::artifact::ArtifactId;
use kbl_core::doc_read::{MAX_DOC_BYTES, ReadCode};
use kbl_core::work::{DocKind, FORMAT_V31};

use super::features::{f1, featured_rig, id, raw};
use super::*;

const HEAD: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";
const HEAD2: &str = "8d2f0b5c3e4a516273849506b7c8d9e0f1a2b3c4";
const API: &str = "openapi: 3.0.0\npaths:\n  /orders:\n    get:\n      responses:\n        '200':\n          $ref: ../models/order.json\n";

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

fn doc(rig: &Rig, a: u32, kind: DocKind, repo: &str, path: &str) {
    rig.tracker.person(WorkRecord::DocLinked {
        item: id("f1"),
        a,
        doc_kind: kind,
        repo: repo.into(),
        path: path.into(),
        title: path.into(),
    });
}

fn at_31(rig: &Rig) {
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V31 });
}

/// The doc file reads, apart from the call graph's own read of the index
/// branch, which tests/code.rs counts.
fn contents(rig: &Rig) -> Vec<String> {
    rig.gh
        .sent()
        .iter()
        .filter(|r| r.url.contains("/contents/") && !r.url.ends_with("?ref=kbl-index"))
        .map(|r| r.url.clone())
        .collect()
}

#[tokio::test]
async fn a_linked_file_is_read_at_the_default_branch_head_and_summarised_once_per_commit() {
    let rig = featured_rig();
    f1(&rig);
    at_31(&rig);
    doc(&rig, 1, DocKind::Api, "GetFelix/felix", "api/orders.yaml");
    head_at(&rig, HEAD);
    rig.gh.on("GET", "/contents/api/orders.yaml?ref=", raw(API));
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    let d = &rig.tracker.state().features[&id("f1")].docs.docs[&1];
    let read = d.read.as_ref().unwrap();
    assert_eq!(read.commit, HEAD);
    assert_eq!(read.summary.ops[0].key, "GET /orders");
    assert_eq!(read.summary.ops[0].returns, ["models/order.json"]);
    // The summary is the one the shared function gives for the same bytes.
    let want = kbl_core::doc_read::summarize(DocKind::Api, "api/orders.yaml", API.as_bytes());
    assert_eq!(Ok(read.summary.clone()), want);
    assert_eq!(read.bytes, API.len() as u64);
    // The request names the head commit and is capped at the doc limit.
    let sent = rig.gh.sent();
    let req = sent.iter().find(|r| r.url.contains("/contents/")).unwrap();
    assert!(req.url.ends_with(&format!("?ref={HEAD}")), "{}", req.url);
    assert_eq!(req.raw, Some(MAX_DOC_BYTES));
    // The same head is not read again; a moved head is.
    ingest.poll(false).await.unwrap();
    assert_eq!(contents(&rig).len(), 1);
    head_at(&rig, HEAD2);
    ingest.poll(false).await.unwrap();
    assert_eq!(contents(&rig).len(), 2);
    let after = &rig.tracker.state().features[&id("f1")].docs.docs[&1];
    assert_eq!(after.read.as_ref().unwrap().commit, HEAD2);
}

#[tokio::test]
async fn a_good_read_stores_a_copy_of_the_text_under_the_read_digest() {
    let rig = featured_rig();
    f1(&rig);
    at_31(&rig);
    doc(&rig, 1, DocKind::Api, "GetFelix/felix", "api/orders.yaml");
    head_at(&rig, HEAD);
    rig.gh.on("GET", "/contents/api/orders.yaml?ref=", raw(API));
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    let d = &rig.tracker.state().features[&id("f1")].docs.docs[&1];
    let digest = &d.read.as_ref().unwrap().digest;
    // The editor starts from this copy: the same bytes the read summarised.
    assert_eq!(rig.tracker.doc_copy(digest).as_deref(), Some(API));
}

#[tokio::test]
async fn the_pull_request_a_doc_was_saved_to_is_read_until_it_merges_or_closes() {
    use kbl_core::work::{FORMAT_V42, PrPhase, SaveMode};
    const PR: &str = "https://github.com/GetFelix/felix/pull/9";
    const MERGE: &str = "2222222222222222222222222222222222222222";
    let rig = featured_rig();
    f1(&rig);
    at_31(&rig);
    doc(&rig, 1, DocKind::Api, "GetFelix/felix", "api/orders.yaml");
    head_at(&rig, HEAD);
    rig.gh.on("GET", "/contents/api/orders.yaml?ref=", raw(API));
    rig.tracker.person(WorkRecord::DocSaveRequested {
        item: id("f1"),
        request: 1,
        a: 1,
        base: HEAD.into(),
        digest: ArtifactId::of(API.as_bytes()).to_string(),
        mode: SaveMode::NewPr,
    });
    rig.tracker.tracker(WorkRecord::DocSaved {
        item: id("f1"),
        request: 1,
        pr: PR.into(),
        head: HEAD2.into(),
    });
    let pulls = |rig: &Rig| {
        rig.gh
            .sent()
            .iter()
            .filter(|r| r.url.ends_with("/pulls/9"))
            .count()
    };
    let ingest = rig.ingest(json!([admit_rule()]));
    // Below format 42 the log takes no read, so none is made.
    ingest.poll(false).await.unwrap();
    assert_eq!(pulls(&rig), 0);
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V42 });
    rig.gh.on(
        "GET",
        "/repos/GetFelix/felix/pulls/9$",
        ok(json!({ "state": "open", "merged": false })),
    );
    ingest.poll(false).await.unwrap();
    let pr = |rig: &Rig| {
        rig.tracker.state().features[&id("f1")].docs.docs[&1]
            .pr
            .clone()
            .unwrap()
    };
    assert_eq!(pr(&rig).phase, Some(PrPhase::Open));
    // Open again writes nothing; the merge writes its commit, and then the
    // pull request is not read again.
    let at = pr(&rig).phase_at;
    ingest.poll(false).await.unwrap();
    assert_eq!(pr(&rig).phase_at, at);
    rig.gh.on(
        "GET",
        "/repos/GetFelix/felix/pulls/9$",
        ok(json!({ "state": "closed", "merged": true, "merge_commit_sha": MERGE })),
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(
        (pr(&rig).phase, pr(&rig).merged.as_deref()),
        (Some(PrPhase::Merged), Some(MERGE))
    );
    let read = pulls(&rig);
    ingest.poll(false).await.unwrap();
    assert_eq!(pulls(&rig), read);
}

#[tokio::test]
async fn a_flow_doc_is_read_for_its_step_bindings_alone() {
    let rig = featured_rig();
    f1(&rig);
    at_31(&rig);
    doc(&rig, 1, DocKind::Flow, "GetFelix/felix", "docs/order.mmd");
    head_at(&rig, HEAD);
    let flow = "flowchart LR\n%% kbl A -> api/orders.yaml#GET /orders\n%% kbl bad line\nA[\"<b>x</b>\"] --> B\nclick A \"javascript:alert(1)\"\n";
    rig.gh.on("GET", "/contents/docs/order.mmd?ref=", raw(flow));
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    let d = &rig.tracker.state().features[&id("f1")].docs.docs[&1];
    let read = d.read.as_ref().expect("the flow doc is read");
    assert_eq!(read.commit, HEAD);
    // Only the well-formed binding reaches the log; nothing of the diagram does.
    let want = kbl_core::doc_read::summarize(DocKind::Flow, "docs/order.mmd", flow.as_bytes());
    assert_eq!(Ok(read.summary.clone()), want);
    assert_eq!(read.summary.nodes.len(), 1);
    assert_eq!(read.summary.nodes[0].doc, "api/orders.yaml");
    assert!(read.summary.ops.is_empty() && read.summary.sections.is_empty());
}

#[tokio::test]
async fn only_a_commit_id_of_the_default_branch_is_ever_requested() {
    let rig = featured_rig();
    f1(&rig);
    at_31(&rig);
    doc(&rig, 1, DocKind::Api, "GetFelix/felix", "api/orders.yaml");
    rig.gh.on("GET", "/contents/", raw(API));
    rig.gh.on(
        "GET",
        "/repos/GetFelix/felix$",
        ok(json!({ "default_branch": "main" })),
    );
    // A branch that answers with a ref name or a pull request ref instead of a commit id.
    for sha in ["refs/pull/7/head", "feature/x", "main", &HEAD[..39]] {
        rig.gh.on(
            "GET",
            "/repos/GetFelix/felix/branches/main$",
            ok(json!({ "commit": { "sha": sha } })),
        );
        rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    }
    assert!(contents(&rig).is_empty());
    assert_eq!(rig.tracker.count("doc_read"), 0);
}

#[tokio::test]
async fn a_file_that_will_not_summarise_is_recorded_with_a_code_once_per_commit() {
    let rig = featured_rig();
    f1(&rig);
    at_31(&rig);
    doc(&rig, 1, DocKind::Api, "GetFelix/felix", "api/orders.yaml");
    doc(
        &rig,
        2,
        DocKind::Model,
        "GetFelix/felix",
        "models/gone.json",
    );
    head_at(&rig, HEAD);
    rig.gh.on(
        "GET",
        "/contents/api/orders.yaml?ref=",
        raw("swagger: '2.0'"),
    );
    rig.gh
        .on("GET", "/contents/models/gone.json?ref=", status(404, &[]));
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    let docs = &rig.tracker.state().features[&id("f1")].docs.docs;
    assert_eq!(
        docs[&1].read_error.as_ref().unwrap().code,
        "unsupported_version"
    );
    assert_eq!(
        docs[&2].read_error.as_ref().unwrap().code,
        ReadCode::NotFound.as_str()
    );
    assert!(docs[&1].read.is_none());
    // One record each, and no read of the same commit again.
    assert_eq!(rig.tracker.count("doc_read"), 2);
    assert_eq!(contents(&rig).len(), 2);
    // The branch moves and the file is fixed: the good read clears the error.
    head_at(&rig, HEAD2);
    rig.gh.on("GET", "/contents/api/orders.yaml?ref=", raw(API));
    ingest.poll(false).await.unwrap();
    assert!(!rig.tracker.state().features[&id("f1")].docs.docs[&1].read_failing());
}

#[tokio::test]
async fn a_file_in_a_repo_the_worker_does_not_serve_is_not_read() {
    let rig = featured_rig();
    f1(&rig);
    at_31(&rig);
    doc(&rig, 1, DocKind::Api, "GetFelix/private", "api/orders.yaml");
    head_at(&rig, HEAD);
    rig.gh.on("GET", "/contents/", raw(API));
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert!(contents(&rig).is_empty());
    assert!(
        !rig.gh
            .sent()
            .iter()
            .any(|r| r.url.contains("GetFelix/private"))
    );
}

#[tokio::test]
async fn a_poll_reads_at_most_a_fixed_number_of_files() {
    let rig = featured_rig();
    f1(&rig);
    at_31(&rig);
    for a in 1..=50u32 {
        rig.tracker.person(WorkRecord::DocLinked {
            item: id("f1"),
            a,
            doc_kind: DocKind::Spec,
            repo: "GetFelix/felix".into(),
            path: format!("docs/d{a}.md"),
            title: format!("d{a}"),
        });
    }
    head_at(&rig, HEAD);
    rig.gh.on("GET", "/contents/", raw("# Title\n"));
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    assert_eq!(contents(&rig).len(), 30);
    // The rest wait for the next poll.
    ingest.poll(false).await.unwrap();
    assert_eq!(contents(&rig).len(), 50);
}

#[tokio::test]
async fn a_failing_file_is_read_once_per_commit_and_does_not_starve_later_docs() {
    let rig = featured_rig();
    f1(&rig);
    at_31(&rig);
    for a in 1..=30u32 {
        doc(
            &rig,
            a,
            DocKind::Model,
            "GetFelix/felix",
            &format!("m/typo{a}.json"),
        );
    }
    doc(&rig, 31, DocKind::Spec, "GetFelix/felix", "docs/real.md");
    rig.gh.on("GET", "/contents/m/", status(404, &[]));
    rig.gh
        .on("GET", "/contents/docs/real.md?ref=", raw("# Real\n"));
    let ingest = rig.ingest(json!([admit_rule()]));
    // At the first head the 30 failures use the poll's reads; the next poll reaches doc 31.
    head_at(&rig, HEAD);
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    assert_eq!(contents(&rig).len(), 31);
    // The branch moves: each failure is read once more, so the commit it records is the new one.
    head_at(&rig, HEAD2);
    ingest.poll(false).await.unwrap();
    assert_eq!(contents(&rig).len(), 61);
    // The next poll skips them, since each already failed at this head, and reaches doc 31.
    ingest.poll(false).await.unwrap();
    assert_eq!(contents(&rig).len(), 62);
    ingest.poll(false).await.unwrap();
    assert_eq!(contents(&rig).len(), 62);
    let docs = &rig.tracker.state().features[&id("f1")].docs.docs;
    assert!(
        (1..=30).all(|a| docs[&a].read_error.as_ref().unwrap().commit.as_deref() == Some(HEAD2))
    );
    assert_eq!(docs[&31].read.as_ref().unwrap().commit, HEAD2);
}

#[tokio::test]
async fn a_file_over_the_limit_or_not_text_keeps_the_last_good_summary() {
    let rig = featured_rig();
    f1(&rig);
    at_31(&rig);
    doc(&rig, 1, DocKind::Api, "GetFelix/felix", "api/orders.yaml");
    head_at(&rig, HEAD);
    rig.gh.on("GET", "/contents/api/orders.yaml?ref=", raw(API));
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    for (sha, code, answer) in [
        (HEAD2, ReadCode::TooLarge, 413),
        (
            "9e3a1c6d4f5b627384950617c8d9e0f1a2b3c4d5",
            ReadCode::NotText,
            415,
        ),
    ] {
        head_at(&rig, sha);
        rig.gh
            .on("GET", "/contents/api/orders.yaml?ref=", status(answer, &[]));
        ingest.poll(false).await.unwrap();
        let d = &rig.tracker.state().features[&id("f1")].docs.docs[&1];
        assert_eq!(d.read_error.as_ref().unwrap().code, code.as_str());
        assert_eq!(
            d.read.as_ref().unwrap().commit,
            HEAD,
            "{code:?} keeps the summary"
        );
    }
}

#[tokio::test]
async fn a_spec_is_read_again_once_after_the_raise_to_43_so_its_proofs_count() {
    use kbl_core::work::FORMAT_V43;
    const SPEC: &str = "# Retention\n<!-- kbl: scenario:\"Old orders go\" -->\nOrders MUST go after 90 days.\n# Export\nIt MUST be quick.\n";
    let rig = featured_rig();
    f1(&rig);
    at_31(&rig);
    doc(&rig, 1, DocKind::Spec, "GetFelix/felix", "docs/orders.md");
    head_at(&rig, HEAD);
    rig.gh.on("GET", "/contents/docs/orders.md?ref=", raw(SPEC));
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    let read = |rig: &Rig| {
        rig.tracker.state().features[&id("f1")].docs.docs[&1]
            .read
            .clone()
            .unwrap()
    };
    // Below 43 the read goes in without its proofs.
    assert!(read(&rig).summary.proofs.is_empty() && !read(&rig).gated);
    ingest.poll(false).await.unwrap();
    assert_eq!(contents(&rig).len(), 1);
    // After the raise the same head is read once more, and that read counts.
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V43 });
    ingest.poll(false).await.unwrap();
    assert_eq!(contents(&rig).len(), 2);
    let r = read(&rig);
    assert!(r.gated);
    assert_eq!(r.summary.proofs[0].name, "Old orders go");
    assert_eq!(r.summary.unproven, ["export"]);
    ingest.poll(false).await.unwrap();
    assert_eq!(contents(&rig).len(), 2);
}
