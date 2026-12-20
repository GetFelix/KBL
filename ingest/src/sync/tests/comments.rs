//! What people with write access say on an agent's request reaches the
//! tracker as `review_comments`, once each, for the repo's retro
//! (docs/work-tracker.md#retro).

use kbl_core::work::{FORMAT_V63, ReviewComment};

use super::*;

const HEAD: &str = "cccccccccccccccccccccccccccccccccccccccc";

fn said(id: u64, user: &str, assoc: &str, body: &str, at: &str) -> Value {
    json!({
        "id": id,
        "user": { "login": user, "type": "User" },
        "author_association": assoc,
        "body": body,
        "submitted_at": at,
        "created_at": at,
        "state": "CHANGES_REQUESTED",
    })
}

fn inline(id: u64, user: &str, assoc: &str, path: &str, at: &str) -> Value {
    let mut v = said(id, user, assoc, "Name this after what it holds.", at);
    v["path"] = json!(path);
    v["line"] = json!(4);
    v
}

/// An open request of ours at [`HEAD`], changed upstream at `updated`, on a
/// log at format 63, with these reviews and inline comments.
async fn request(
    rig: &Rig,
    updated: &str,
    reviews: Vec<Value>,
    comments: Vec<Value>,
) -> Ingest<Github<Script>, Fake> {
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V63 });
    serve(rig, updated, reviews, comments);
    ingest
}

fn serve(rig: &Rig, updated: &str, reviews: Vec<Value>, comments: Vec<Value>) {
    rig.gh.on_paged(
        "GET",
        "/pulls/2210/files",
        vec![json!({ "filename": "src/lib.rs" })],
    );
    rig.pr(
        pull(|v| {
            v["head"]["sha"] = json!(HEAD);
            v["updated_at"] = json!(updated);
        }),
        reviews,
        vec![run("unit", Some("success"))],
    );
    rig.gh
        .on("GET", "/pulls/2210/comments", ok(Value::Array(comments)));
}

/// The comments sent, in order.
fn sent(rig: &Rig) -> Vec<ReviewComment> {
    rig.tracker
        .records()
        .into_iter()
        .filter_map(|r| match r {
            WorkRecord::ReviewComments { comments, .. } => Some(comments),
            _ => None,
        })
        .flatten()
        .collect()
}

fn listings(rig: &Rig) -> usize {
    rig.gh
        .sent()
        .iter()
        .filter(|r| r.url.contains("/pulls/2210/comments"))
        .count()
}

#[tokio::test]
async fn only_people_with_write_access_other_than_the_author_and_us_are_counted() {
    let rig = rig();
    let mut bot = inline(
        25,
        "dependabot[bot]",
        "MEMBER",
        "src/lib.rs",
        "2027-01-15T10:05:00Z",
    );
    bot["user"]["type"] = json!("Bot");
    let ingest = request(
        &rig,
        "2027-01-15T11:00:00Z",
        vec![
            said(
                11,
                "bob",
                "MEMBER",
                "Split this up.",
                "2027-01-15T10:00:00Z",
            ),
            said(
                12,
                "carol",
                "CONTRIBUTOR",
                "Looks off.",
                "2027-01-15T10:01:00Z",
            ),
            said(13, "kbl[bot]", "OWNER", "Done.", "2027-01-15T10:02:00Z"),
            said(14, "bob", "MEMBER", "  ", "2027-01-15T10:03:00Z"),
        ],
        vec![
            inline(21, "bob", "MEMBER", "src/lib.rs", "2027-01-15T10:04:00Z"),
            bot,
            inline(
                26,
                "KBL[bot]",
                "COLLABORATOR",
                "src/lib.rs",
                "2027-01-15T10:06:00Z",
            ),
            inline(
                27,
                "dave",
                "CONTRIBUTOR",
                "src/lib.rs",
                "2027-01-15T10:07:00Z",
            ),
            inline(
                28,
                "kbl[bot]",
                "OWNER",
                "src/lib.rs",
                "2027-01-15T10:08:00Z",
            ),
            inline(
                29,
                "erin",
                "COLLABORATOR",
                "../etc/passwd",
                "2027-01-15T10:09:00Z",
            ),
        ],
    )
    .await;
    ingest.poll(false).await.unwrap();
    let got = sent(&rig);
    assert_eq!(
        got.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        ["review-11", "comment-21", "comment-29"]
    );
    assert_eq!(got[1].path.as_deref(), Some("src/lib.rs"));
    assert_eq!(got[1].line, Some(4));
    // A file the record cannot take is dropped, not the comment.
    assert_eq!(got[2].path, None);
}

#[tokio::test]
async fn a_request_read_again_unchanged_lists_nothing_and_a_change_sends_only_what_is_new() {
    let rig = rig();
    let first = vec![inline(
        21,
        "bob",
        "MEMBER",
        "src/lib.rs",
        "2027-01-15T10:04:00Z",
    )];
    let ingest = request(&rig, "2027-01-15T11:00:00Z", vec![], first.clone()).await;
    ingest.poll(false).await.unwrap();
    assert_eq!(listings(&rig), 1);
    // Unchanged upstream: not listed again.
    ingest.poll(false).await.unwrap();
    assert_eq!(listings(&rig), 1);
    assert_eq!(rig.tracker.count("review_comments"), 1);
    // A new comment moves the request's change time.
    let mut both = first;
    both.push(inline(
        22,
        "bob",
        "MEMBER",
        "src/main.rs",
        "2027-01-15T11:30:00Z",
    ));
    serve(&rig, "2027-01-15T11:30:00Z", vec![], both);
    ingest.poll(false).await.unwrap();
    assert_eq!(listings(&rig), 2);
    assert_eq!(
        sent(&rig).iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        ["comment-21", "comment-22"]
    );
    // Nothing new since: a change with no comment writes nothing.
    serve(
        &rig,
        "2027-01-15T12:00:00Z",
        vec![],
        vec![inline(
            22,
            "bob",
            "MEMBER",
            "src/main.rs",
            "2027-01-15T11:30:00Z",
        )],
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("review_comments"), 2);
}

#[tokio::test]
async fn a_log_that_refuses_the_format_is_asked_again_next_poll() {
    let rig = rig();
    let ingest = request(
        &rig,
        "2027-01-15T11:00:00Z",
        vec![],
        vec![inline(
            21,
            "bob",
            "MEMBER",
            "src/lib.rs",
            "2027-01-15T10:04:00Z",
        )],
    )
    .await;
    rig.tracker.refuse_kind(Some("review_comments"));
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("review_comments"), 0);
    // The format is raised: the same request's comments go now.
    rig.tracker.refuse_kind(None);
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("review_comments"), 1);
}

#[tokio::test]
async fn a_listing_github_will_not_give_is_tried_again() {
    let rig = rig();
    let ingest = request(&rig, "2027-01-15T11:00:00Z", vec![], vec![]).await;
    rig.gh.on("GET", "/pulls/2210/comments", status(403, &[]));
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("review_comments"), 0);
    rig.gh.on(
        "GET",
        "/pulls/2210/comments",
        ok(json!([inline(
            21,
            "bob",
            "MEMBER",
            "src/lib.rs",
            "2027-01-15T10:04:00Z"
        )])),
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("review_comments"), 1);
}

#[tokio::test]
async fn a_thread_of_replies_counts_once() {
    let rig = rig();
    let mut reply = inline(22, "carol", "MEMBER", "src/lib.rs", "2027-01-15T10:05:00Z");
    reply["in_reply_to_id"] = json!(21);
    let ingest = request(
        &rig,
        "2027-01-15T11:00:00Z",
        vec![],
        vec![
            reply,
            inline(21, "bob", "MEMBER", "src/lib.rs", "2027-01-15T10:04:00Z"),
        ],
    )
    .await;
    ingest.poll(false).await.unwrap();
    let got = sent(&rig);
    assert_eq!(
        got.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        ["comment-21"]
    );
    // The first one said, bob's at 10:04.
    assert_eq!(got[0].at_ms, 1_800_007_440_000);
}

#[tokio::test]
async fn no_listing_is_read_past_the_polls_budget() {
    let rig = rig();
    let (_, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V63 });
    serve(
        &rig,
        "2027-01-15T11:00:00Z",
        vec![],
        vec![inline(
            21,
            "bob",
            "MEMBER",
            "src/lib.rs",
            "2027-01-15T10:04:00Z",
        )],
    );
    let mut cfg = config(json!([admit_rule()]));
    cfg.review_comment_reads_per_poll = 0;
    let repos = cfg.repos();
    let ingest = Ingest::new(
        Github::new(
            "https://api.github.com",
            rig.gh.clone(),
            vec!["KBL[bot]".into()],
        ),
        rig.tracker.clone(),
        Settings {
            rules: cfg.rules,
            repos,
            reconcile_period: None,
            release_compares: cfg.release_compares_per_poll,
            deploy_reads: cfg.deploy_reads_per_poll,
            review_comment_reads: cfg.review_comment_reads_per_poll,
            decide_commands: true,
            merge_due: false,
        },
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(listings(&rig), 0);
    assert_eq!(rig.tracker.count("review_comments"), 0);
}
