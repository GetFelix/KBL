//! Feature spaces upstream: the spec copy and the proposals read from a
//! feature's issue. Everything here is hostile input, so each test pins a
//! bound or a refusal (docs/design/feature-spaces.md#upstream).

use kbl_core::artifact::ArtifactId;
use kbl_core::names::{ItemId, Key};
use kbl_core::work::{FORMAT_V30, MAX_RULING_TEXT, MAX_RULING_TITLE, Source as Origin};
use kbl_core::work_fold::ProposalState;

use super::*;
use crate::sync::features::{CUT_NOTE, NEW_PER_FEATURE, NEW_PER_REPO, TEXT_CUT};

const SHA: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";
const SHA2: &str = "8d2f0b5c3e4a516273849506b7c8d9e0f1a2b3c4";
pub(super) const THREAD: &str = "/repos/GetFelix/felix/issues/9/comments?";
const SPEC: &str = "/contents/docs/spec.md?ref=";

pub(super) fn id(s: &str) -> ItemId {
    ItemId::new(s).unwrap()
}

fn digest(body: &str) -> String {
    ArtifactId::of(body.as_bytes()).as_str().to_owned()
}

/// A rig with an empty issue listing and format 30.
pub(super) fn featured_rig() -> Rig {
    let rig = rig();
    rig.list(vec![]);
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V30 });
    rig
}

pub(super) fn feature(rig: &Rig, item: &str, repo: &str, source: &str, upstream: Option<&str>) {
    rig.tracker.person(WorkRecord::FeatureCreated {
        item: id(item),
        title: "Retention windows".into(),
        owner: Key::new("ana").unwrap(),
        source: source.into(),
        repo: repo.into(),
        upstream: upstream.map(Into::into),
        items: 100,
        max_depth: 4,
    });
}

/// Feature `f1` of the rig's repo, seeded by issue 9.
pub(super) fn f1(rig: &Rig) {
    feature(
        rig,
        "f1",
        "GetFelix/felix",
        "github",
        Some("GetFelix/felix#9"),
    );
}

fn publish(rig: &Rig, item: &str, commit: &str) {
    rig.tracker.person(WorkRecord::SpecPublished {
        item: id(item),
        commit: commit.into(),
        covers: vec![],
        resplit: false,
    });
}

fn link(rig: &Rig, item: &str, repo: &str, path: &str) {
    rig.tracker.person(WorkRecord::SpecLinked {
        item: id(item),
        repo: repo.into(),
        path: path.into(),
    });
}

pub(super) fn comment(id: u64, author: &str, body: &str, rockets: u64) -> Value {
    let mut c = fixture("comment");
    c["id"] = json!(id);
    c["issue_url"] = json!("https://api.github.com/repos/GetFelix/felix/issues/9");
    c["html_url"] = json!(format!(
        "https://github.com/GetFelix/felix/issues/9#issuecomment-{id}"
    ));
    c["user"]["login"] = json!(author);
    c["body"] = json!(body);
    c["reactions"] = json!({ "rocket": rockets });
    c
}

/// Everyone who reacted is `ana`, who may write.
pub(super) fn thread(rig: &Rig, comments: Vec<Value>) {
    rig.gh.on_paged("GET", THREAD, comments.clone());
    for c in comments {
        let id = c["id"].as_u64().unwrap();
        rig.gh.on(
            "GET",
            &format!("/comments/{id}/reactions"),
            ok(json!([{ "content": "rocket", "created_at": "2099-01-01T00:00:00Z", "user": { "login": "ana" } }])),
        );
    }
    rig.gh.on(
        "GET",
        "/collaborators/ana/permission",
        ok(json!({ "permission": "write" })),
    );
}

pub(super) fn raw(text: &str) -> Res {
    let mut res = ok(json!(text));
    res.headers.insert(
        "content-type".into(),
        "application/vnd.github.raw+json".into(),
    );
    res
}

pub(super) fn proposals(rig: &Rig, item: &str) -> Vec<kbl_core::work_fold::RulingProposal> {
    rig.tracker.state().features[&id(item)].proposals.clone()
}

fn reads(rig: &Rig, needle: &str) -> usize {
    rig.gh
        .sent()
        .iter()
        .filter(|r| r.url.contains(needle))
        .count()
}

#[tokio::test]
async fn a_published_commit_is_copied_once_and_its_digest_recorded() {
    let rig = featured_rig();
    f1(&rig);
    link(&rig, "f1", "GetFelix/felix", "docs/spec.md");
    publish(&rig, "f1", SHA);
    rig.gh.on("GET", SPEC, raw("# Retention\nwindows"));
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    let f = &rig.tracker.state().features[&id("f1")];
    let want = digest("# Retention\nwindows");
    assert_eq!(f.published[0].digest.as_deref(), Some(want.as_str()));
    assert_eq!(
        rig.tracker.spec(&want).as_deref(),
        Some("# Retention\nwindows")
    );
    // The read is capped by the same limit the tracker holds.
    let sent = rig.gh.sent();
    let req = sent.iter().find(|r| r.url.contains(SPEC)).unwrap();
    assert_eq!(req.raw, Some(kbl_core::work::MAX_SPEC_BYTES));
    // Not read again once it has a copy.
    ingest.poll(false).await.unwrap();
    assert_eq!(reads(&rig, SPEC), 1);
    assert_eq!(rig.tracker.count("spec_fetched"), 1);
}

#[tokio::test]
async fn a_spec_that_is_missing_or_too_big_leaves_no_copy_and_wedges_nothing() {
    let rig = featured_rig();
    f1(&rig);
    link(&rig, "f1", "GetFelix/felix", "docs/spec.md");
    publish(&rig, "f1", SHA);
    thread(&rig, vec![comment(1, "lee", "Keep it per stream", 1)]);
    let ingest = rig.ingest(json!([admit_rule()]));
    // Renamed or deleted.
    rig.gh.on("GET", SPEC, status(404, &[]));
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("spec_fetched"), 0);
    // Past the cap: the transport answers 413.
    rig.gh.on("GET", SPEC, status(413, &[]));
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("spec_fetched"), 0);
    // The proposals beside it went on, and the file coming back is copied.
    assert_eq!(proposals(&rig, "f1").len(), 1);
    rig.gh.on("GET", SPEC, raw("back"));
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("spec_fetched"), 1);
}

#[tokio::test]
async fn each_unfetched_commit_is_copied_newest_first() {
    let rig = featured_rig();
    f1(&rig);
    link(&rig, "f1", "GetFelix/felix", "docs/spec.md");
    publish(&rig, "f1", SHA);
    rig.tracker.person(WorkRecord::SpecPublished {
        item: id("f1"),
        commit: SHA2.into(),
        covers: vec![],
        resplit: true,
    });
    rig.gh.on("GET", SPEC, raw("same bytes"));
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    let f = &rig.tracker.state().features[&id("f1")];
    assert!(f.published.iter().all(|c| c.digest.is_some()));
    let order: Vec<String> = rig
        .gh
        .sent()
        .iter()
        .filter(|r| r.url.contains(SPEC))
        .map(|r| r.url.rsplit('=').next().unwrap().to_owned())
        .collect();
    assert_eq!(order, [SHA2, SHA]);
}

#[tokio::test]
async fn a_spec_in_a_repo_the_source_does_not_serve_is_not_fetched() {
    let rig = featured_rig();
    f1(&rig);
    link(&rig, "f1", "GetFelix/private", "docs/spec.md");
    publish(&rig, "f1", SHA);
    rig.gh.on("GET", "/contents/", raw("secret"));
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(reads(&rig, "/contents/"), 0);
    assert_eq!(rig.tracker.count("spec_fetched"), 0);
}

#[tokio::test]
async fn a_path_that_climbs_out_of_the_repo_is_never_requested() {
    let rig = featured_rig();
    f1(&rig);
    link(&rig, "f1", "GetFelix/felix", "../../etc/passwd");
    publish(&rig, "f1", SHA);
    rig.gh.on("GET", "/contents/", raw("root:x"));
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(reads(&rig, "/contents/"), 0);
    assert_eq!(rig.tracker.count("spec_fetched"), 0);
}

#[tokio::test]
async fn a_marked_comment_becomes_a_proposal_that_names_its_source() {
    let rig = featured_rig();
    f1(&rig);
    thread(
        &rig,
        vec![
            comment(1, "lee", "Windows apply per stream.\nNot per segment.", 1),
            comment(2, "bo", "unmarked chatter", 0),
        ],
    );
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    let all = proposals(&rig, "f1");
    assert_eq!(all.len(), 1);
    let p = &all[0];
    assert_eq!(p.title, "Windows apply per stream.");
    assert_eq!(p.text, "Windows apply per stream.\nNot per segment.");
    assert_eq!(p.state, ProposalState::Open);
    let Some(Origin::Upstream {
        comment,
        author,
        marked_by,
        issue,
        url,
        digest: d,
        ..
    }) = &p.source
    else {
        panic!("{:?}", p.source)
    };
    assert_eq!(
        (comment.as_str(), author.as_str(), marked_by.as_str()),
        ("1", "lee", "ana")
    );
    assert_eq!(issue, "GetFelix/felix#9");
    assert!(url.ends_with("#issuecomment-1"));
    assert_eq!(*d, digest("Windows apply per stream.\nNot per segment."));
    // It only proposes: no ruling, no acceptance.
    let kinds = rig.tracker.kinds();
    assert!(kinds.contains(&"ruling_proposed"));
    assert!(!kinds.iter().any(|k| matches!(
        *k,
        "ruling_committed" | "proposal_accepted" | "proposal_rejected"
    )));
}

#[tokio::test]
async fn a_marker_from_someone_without_write_access_proposes_nothing() {
    let rig = featured_rig();
    f1(&rig);
    thread(
        &rig,
        vec![comment(1, "lee", "Windows apply per stream.", 1)],
    );
    rig.gh.on(
        "GET",
        "/collaborators/ana/permission",
        ok(json!({ "permission": "read" })),
    );
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    assert!(proposals(&rig, "f1").is_empty());
    // Access granted: the next poll picks it up.
    rig.gh.on(
        "GET",
        "/collaborators/ana/permission",
        ok(json!({ "permission": "write" })),
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(proposals(&rig, "f1").len(), 1);
}

#[tokio::test]
async fn our_own_comment_is_never_a_proposal() {
    let rig = featured_rig();
    f1(&rig);
    thread(
        &rig,
        vec![
            comment(1, "KBL[bot]", "Decision committed by ana: D1", 1),
            comment(2, "kbl[BOT]", "same, other case", 1),
            comment(3, "lee", "   \n  ", 1),
        ],
    );
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert!(proposals(&rig, "f1").is_empty());
}

#[tokio::test]
async fn a_re_sync_does_not_duplicate_and_a_decided_comment_is_not_proposed_again() {
    let rig = featured_rig();
    f1(&rig);
    thread(
        &rig,
        vec![comment(1, "lee", "Windows apply per stream.", 1)],
    );
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    // A restart that lost ingest's saved state.
    rig.tracker.forget_saved();
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(proposals(&rig, "f1").len(), 1);
    rig.tracker.person(WorkRecord::ProposalRejected {
        item: id("f1"),
        p: 1,
        reason: "not now".into(),
    });
    ingest.poll(false).await.unwrap();
    rig.tracker.forget_saved();
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(proposals(&rig, "f1").len(), 1);
    assert_eq!(rig.tracker.refused(), 0);
}

#[tokio::test]
async fn an_edited_comment_is_flagged_once_and_the_proposal_keeps_its_text() {
    let rig = featured_rig();
    f1(&rig);
    thread(&rig, vec![comment(1, "lee", "Per stream.", 1)]);
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    thread(
        &rig,
        vec![comment(1, "lee", "Per stream. Actually per key.", 1)],
    );
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("proposal_source_changed"), 1);
    let p = &proposals(&rig, "f1")[0];
    assert_eq!(p.text, "Per stream.");
    assert!(p.source_change.is_some());
    // Back to the original text clears the flag.
    thread(&rig, vec![comment(1, "lee", "Per stream.", 1)]);
    ingest.poll(false).await.unwrap();
    assert!(proposals(&rig, "f1")[0].source_change.is_none());
}

#[tokio::test]
async fn a_deleted_comment_is_marked_removed_but_a_cut_listing_says_nothing() {
    let rig = featured_rig();
    f1(&rig);
    thread(&rig, vec![comment(1, "lee", "Per stream.", 1)]);
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    // A listing that ran out of pages may simply not reach the comment.
    let long: Vec<Value> = (100..4100).map(|i| comment(i, "bo", "chat", 0)).collect();
    rig.gh.on_paged("GET", THREAD, long);
    ingest.poll(false).await.unwrap();
    assert!(proposals(&rig, "f1")[0].source_change.is_none());
    // Whole listing, comment gone.
    thread(&rig, vec![comment(2, "bo", "chat", 0)]);
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("proposal_source_changed"), 1);
    assert!(matches!(
        proposals(&rig, "f1")[0].source_change,
        Some(kbl_core::work::SourceChange::Removed)
    ));
    assert_eq!(proposals(&rig, "f1")[0].text, "Per stream.");
}

#[tokio::test]
async fn a_long_comment_is_cut_with_a_note_and_a_long_first_line_cut_to_a_title() {
    let rig = featured_rig();
    f1(&rig);
    let body = format!("{}\n{}", "t".repeat(400), "x".repeat(5000));
    thread(&rig, vec![comment(1, "lee", &body, 1)]);
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    let p = &proposals(&rig, "f1")[0];
    assert!(p.title.len() <= MAX_RULING_TITLE && p.title.starts_with("ttt"));
    assert!(p.text.len() <= TEXT_CUT && p.text.len() <= MAX_RULING_TEXT);
    assert!(p.text.ends_with(CUT_NOTE));
    // The digest is of the whole comment, so a later edit is told from this cut.
    let Some(Origin::Upstream { digest: d, .. }) = &p.source else {
        panic!()
    };
    assert_eq!(*d, digest(&body));
    // And the cut text does not look edited on the next poll.
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("proposal_source_changed"), 0);
}

#[tokio::test]
async fn a_poll_adds_only_a_few_proposals_per_feature_and_never_past_the_open_cap() {
    let rig = featured_rig();
    f1(&rig);
    let marked: Vec<Value> = (1..=14)
        .map(|i| comment(i, "lee", &format!("Rule {i}"), 1))
        .collect();
    thread(&rig, marked);
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    assert_eq!(proposals(&rig, "f1").len(), NEW_PER_FEATURE);
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    // The open cap holds at ten; the tracker refused none of what ingest sent.
    assert_eq!(proposals(&rig, "f1").len(), 10);
    assert_eq!(rig.tracker.refused(), 0);
    // A decider clears room and the next poll fills it, oldest first.
    rig.tracker.person(WorkRecord::ProposalRejected {
        item: id("f1"),
        p: 1,
        reason: "no".into(),
    });
    ingest.poll(false).await.unwrap();
    let all = proposals(&rig, "f1");
    assert_eq!(all.len(), 11);
    assert_eq!(all[10].title, "Rule 11");
}

#[tokio::test]
async fn one_noisy_repo_cannot_take_the_polls_room_from_another() {
    let rig = featured_rig();
    // Six features in one repo, each with five marked comments, and one in another.
    let two = json!([
        admit_rule(),
        { "name": "other", "repo": "GetFelix/other", "labels_all": ["agent-ok"],
          "labels_excluded": [], "mode": "admit" }
    ]);
    for n in 1..=6 {
        feature(
            &rig,
            &format!("fa{n}"),
            "GetFelix/felix",
            "github",
            Some(&format!("GetFelix/felix#{n}")),
        );
        let comments: Vec<Value> = (1..=5)
            .map(|i| {
                let mut c = comment(n * 100 + i, "lee", &format!("Rule {n}.{i}"), 1);
                c["issue_url"] = json!(format!(
                    "https://api.github.com/repos/GetFelix/felix/issues/{n}"
                ));
                c
            })
            .collect();
        rig.gh.on(
            "GET",
            &format!("/repos/GetFelix/felix/issues/{n}/comments?"),
            ok(Value::Array(comments.clone())),
        );
        for c in comments {
            rig.gh.on(
                "GET",
                &format!("/comments/{}/reactions", c["id"]),
                ok(json!([{ "content": "rocket", "created_at": "2099-01-01T00:00:00Z", "user": { "login": "ana" } }])),
            );
        }
    }
    feature(
        &rig,
        "fz",
        "GetFelix/other",
        "github",
        Some("GetFelix/other#1"),
    );
    let mut z = comment(9001, "lee", "Other repo rule", 1);
    z["issue_url"] = json!("https://api.github.com/repos/GetFelix/other/issues/1");
    rig.gh.on(
        "GET",
        "/repos/GetFelix/other/issues/1/comments?",
        ok(json!([z])),
    );
    rig.gh.on(
        "GET",
        "/comments/9001/reactions",
        ok(json!([{ "content": "rocket", "created_at": "2099-01-01T00:00:00Z", "user": { "login": "ana" } }])),
    );
    rig.gh.on(
        "GET",
        "/collaborators/ana/permission",
        ok(json!({ "permission": "write" })),
    );
    rig.ingest(two).poll(false).await.unwrap();
    let in_repo: usize = (1..=6)
        .map(|n| proposals(&rig, &format!("fa{n}")).len())
        .sum();
    assert_eq!(in_repo, NEW_PER_REPO);
    assert_eq!(proposals(&rig, "fz").len(), 1);
}

#[tokio::test]
async fn a_closed_feature_is_not_read_or_proposed_to() {
    let rig = featured_rig();
    f1(&rig);
    rig.tracker.person(WorkRecord::FeatureClosed {
        item: id("f1"),
        reason: "shipped".into(),
    });
    thread(&rig, vec![comment(1, "lee", "Too late.", 1)]);
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    assert_eq!(reads(&rig, "/issues/9/comments"), 0);
    // Reopening does not release what was said while it was closed? It does
    // not: nothing was queued, and the next poll reads the issue afresh.
    rig.tracker.person(WorkRecord::FeatureReopened {
        item: id("f1"),
        reason: "more".into(),
    });
    ingest.poll(false).await.unwrap();
    assert_eq!(proposals(&rig, "f1").len(), 1);
}

#[tokio::test]
async fn features_of_a_repo_or_source_the_worker_does_not_serve_are_left_alone() {
    let rig = featured_rig();
    feature(
        &rig,
        "fa",
        "GetFelix/private",
        "github",
        Some("GetFelix/private#9"),
    );
    feature(
        &rig,
        "fb",
        "GetFelix/felix",
        "jira",
        Some("GetFelix/felix#9"),
    );
    thread(&rig, vec![comment(1, "lee", "Per stream.", 1)]);
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(reads(&rig, "/issues/9/comments"), 0);
    assert_eq!(reads(&rig, "/private/"), 0);
    assert!(proposals(&rig, "fa").is_empty() && proposals(&rig, "fb").is_empty());
}

#[tokio::test]
async fn an_issue_in_another_repo_or_none_at_all_is_not_read() {
    let rig = featured_rig();
    // The feature's repo is granted, the named issue is in a repo that is not.
    feature(
        &rig,
        "fa",
        "GetFelix/felix",
        "github",
        Some("GetFelix/private#9"),
    );
    feature(&rig, "fb", "GetFelix/felix", "github", Some("not an issue"));
    feature(&rig, "fc", "GetFelix/felix", "github", None);
    rig.gh.on(
        "GET",
        "/private/issues/9/comments?",
        ok(json!([comment(1, "lee", "x", 1)])),
    );
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(reads(&rig, "/private/"), 0);
    assert_eq!(rig.tracker.count("ruling_proposed"), 0);
}

#[tokio::test]
async fn a_gone_issue_or_a_failed_read_wedges_nothing() {
    let rig = featured_rig();
    f1(&rig);
    feature(
        &rig,
        "f2",
        "GetFelix/felix",
        "github",
        Some("GetFelix/felix#10"),
    );
    // Issue 9 was transferred away; issue 10 is fine.
    rig.gh.on("GET", THREAD, status(404, &[]));
    let mut ok10 = comment(5, "lee", "Per stream.", 1);
    ok10["issue_url"] = json!("https://api.github.com/repos/GetFelix/felix/issues/10");
    rig.gh.on(
        "GET",
        "/repos/GetFelix/felix/issues/10/comments?",
        ok(json!([ok10])),
    );
    rig.gh.on(
        "GET",
        "/comments/5/reactions",
        ok(json!([{ "content": "rocket", "created_at": "2099-01-01T00:00:00Z", "user": { "login": "ana" } }])),
    );
    rig.gh.on(
        "GET",
        "/collaborators/ana/permission",
        ok(json!({ "permission": "write" })),
    );
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert!(proposals(&rig, "f1").is_empty());
    assert_eq!(proposals(&rig, "f2").len(), 1);
}

#[tokio::test]
async fn ingest_never_writes_anything_that_rules() {
    let rig = featured_rig();
    f1(&rig);
    link(&rig, "f1", "GetFelix/felix", "docs/spec.md");
    publish(&rig, "f1", SHA);
    rig.gh.on("GET", SPEC, raw("spec"));
    thread(
        &rig,
        vec![
            comment(1, "lee", "/decide Commit this now", 1),
            comment(2, "bo", "ruling_committed", 1),
        ],
    );
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    // The commands people type in comments are text, nothing more.
    let s = rig.tracker.state();
    let f = &s.features[&id("f1")];
    assert!(f.rulings.is_empty() && f.closed.is_none());
    // The `/decide` comment is a command, so it is not a proposal; from an
    // account nobody mapped it is dropped without a note.
    assert_eq!(f.proposals.len(), 1);
    assert!(f.decides.is_empty());
    assert!(
        f.proposals
            .iter()
            .all(|p| p.state == ProposalState::Open && p.by.as_str() == "ingest-gh")
    );
}

#[tokio::test]
async fn an_edit_after_a_decision_is_not_sent_at_all() {
    let rig = featured_rig();
    f1(&rig);
    thread(&rig, vec![comment(1, "lee", "Per stream.", 1)]);
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    rig.tracker.person(WorkRecord::ProposalRejected {
        item: id("f1"),
        p: 1,
        reason: "no".into(),
    });
    thread(&rig, vec![comment(1, "lee", "Per stream, edited.", 1)]);
    ingest.poll(false).await.unwrap();
    // After a decision an edit changes nothing, so nothing is even asked.
    assert_eq!(rig.tracker.count("proposal_source_changed"), 0);
    assert_eq!(rig.tracker.refused(), 0);
}

/// `n` features of `repo`, ids `{prefix}{000}`, each seeded by issue `n` of the rig's repo.
pub(super) fn many_features(rig: &Rig, prefix: &str, repo: &str, count: u64) {
    for n in 1..=count {
        feature(
            rig,
            &format!("{prefix}{n:03}"),
            repo,
            "github",
            Some(&format!("{repo}#{n}")),
        );
    }
}

#[tokio::test]
async fn every_open_feature_is_read_within_a_few_polls_however_many_there_are() {
    let rig = featured_rig();
    many_features(&rig, "fz", "GetFelix/felix", 120);
    rig.gh.on("GET", "/comments?", ok(json!([])));
    let ingest = rig.ingest(json!([admit_rule()]));
    let read = |n: u64| reads(&rig, &format!("/issues/{n}/comments"));
    ingest.poll(false).await.unwrap();
    assert_eq!((read(1), read(50), read(51)), (1, 1, 0));
    // The next poll goes on where the last stopped.
    ingest.poll(false).await.unwrap();
    assert_eq!((read(51), read(100), read(101)), (1, 1, 0));
    ingest.poll(false).await.unwrap();
    assert!((1..=120).all(|n| read(n) >= 1));
    // The end of the list wraps back to the start and the page stays full.
    assert_eq!((read(120), read(1), read(30), read(31)), (1, 2, 2, 1));
    ingest.poll(false).await.unwrap();
    assert_eq!((read(31), read(80), read(81)), (2, 2, 1));
}

#[tokio::test]
async fn another_workers_features_do_not_take_this_workers_places() {
    let rig = featured_rig();
    // 60 features in a repo this worker does not serve sort ahead of its own.
    many_features(&rig, "fa", "GetFelix/other", 60);
    feature(
        &rig,
        "fz1",
        "GetFelix/felix",
        "github",
        Some("GetFelix/felix#9"),
    );
    thread(&rig, vec![comment(1, "lee", "Per stream.", 1)]);
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(proposals(&rig, "fz1").len(), 1);
    assert_eq!(reads(&rig, "/GetFelix/other/"), 0);
}

#[tokio::test]
async fn one_markers_used_up_share_does_not_stop_another_markers_comment() {
    let rig = featured_rig();
    f1(&rig);
    // `ana` already has her whole lifetime share, all decided.
    for c in 1..=kbl_core::work::MAX_UPSTREAM_PROPOSALS_PER_MARKER as u32 {
        rig.tracker.tracker(WorkRecord::RulingProposed {
            edges: Vec::new(),
            section: None,
            item: id("f1"),
            p: c,
            title: format!("old {c}"),
            text: format!("old {c}"),
            source: Some(Origin::Upstream {
                source: "github".into(),
                repo: "GetFelix/felix".into(),
                issue: "GetFelix/felix#9".into(),
                comment: format!("{}", 1000 + c),
                author: "lee".into(),
                url: "https://github.com/GetFelix/felix/issues/9#issuecomment-1".into(),
                digest: digest(&format!("old {c}")),
                marked_by: "ana".into(),
            }),
        });
        rig.tracker.person(WorkRecord::ProposalRejected {
            item: id("f1"),
            p: c,
            reason: "no".into(),
        });
    }
    thread(
        &rig,
        vec![
            comment(1, "lee", "Marked by ana.", 1),
            comment(2, "lee", "Marked by bo.", 1),
        ],
    );
    rig.gh.on(
        "GET",
        "/comments/2/reactions",
        ok(json!([{ "content": "rocket", "created_at": "2099-01-01T00:00:00Z", "user": { "login": "bo" } }])),
    );
    rig.gh.on(
        "GET",
        "/collaborators/bo/permission",
        ok(json!({ "permission": "write" })),
    );
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    let comments: Vec<String> = proposals(&rig, "f1")
        .iter()
        .filter_map(|p| match &p.source {
            Some(Origin::Upstream { comment, .. }) if p.state == ProposalState::Open => {
                Some(comment.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(comments, ["2"]);
}

#[tokio::test]
async fn a_rocket_on_comment_1950_of_a_long_thread_is_proposed() {
    let rig = featured_rig();
    f1(&rig);
    let mut all: Vec<Value> = (1..=2000).map(|i| comment(i, "bo", "chat", 0)).collect();
    all[1949] = comment(1950, "lee", "Late idea", 1);
    rig.gh.on_paged("GET", THREAD, all);
    rig.gh.on(
        "GET",
        "/comments/1950/reactions",
        ok(json!([{ "content": "rocket", "created_at": "2099-01-01T00:00:00Z", "user": { "login": "ana" } }])),
    );
    rig.gh.on(
        "GET",
        "/collaborators/ana/permission",
        ok(json!({ "permission": "write" })),
    );
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(proposals(&rig, "f1").len(), 1);
}
