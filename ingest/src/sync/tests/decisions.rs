//! The comment that tells a feature's upstream issue about a committed ruling.
//! It is ingest's first write to an upstream issue that a person did not ask
//! for in the issue itself, so each test pins one way it could repeat, go to
//! the wrong place or carry markup (docs/design/feature-spaces.md#upstream).

use kbl_core::work::WorkRecord;
use kbl_core::work_fold::WriteBackState;

use super::features::{comment, f1, feature, featured_rig, id, thread};
use super::*;

const POST: &str = "/repos/GetFelix/felix/issues/9/comments";
const URL: &str = "https://github.com/GetFelix/felix/issues/9#issuecomment-777";

fn created(url: &str) -> Res {
    let mut res = ok(json!({ "html_url": url }));
    res.status = 201;
    res
}

fn commit_as(rig: &Rig, item: &str, n: u32, title: &str, text: &str, supersedes: Option<u32>) {
    let version = rig.tracker.state().features[&id(item)].version;
    rig.tracker.person(WorkRecord::RulingCommitted {
        edges: Vec::new(),
        item: id(item),
        n,
        title: title.into(),
        text: text.into(),
        supersedes,
        from_proposal: None,
        expected_version: version,
        affects: vec![],
    });
}

fn commit(rig: &Rig, n: u32) {
    commit_as(
        rig,
        "f1",
        n,
        &format!("D{n} title"),
        &format!("D{n} text"),
        None,
    );
}

/// The issue threads are empty until a test shows comments.
fn quiet(rig: &Rig) {
    rig.gh.on("GET", "/issues/9/comments?", ok(json!([])));
}

/// A rig with feature f1 and one committed ruling, and GitHub taking the post.
fn committed() -> Rig {
    let rig = featured_rig();
    quiet(&rig);
    f1(&rig);
    commit(&rig, 1);
    rig.gh.on("POST", POST, created(URL));
    rig
}

fn posts(rig: &Rig) -> Vec<String> {
    rig.gh
        .sent()
        .iter()
        .filter(|r| r.method == "POST")
        .map(|r| {
            r.body.as_ref().unwrap()["body"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

fn state_of(rig: &Rig, item: &str, n: u32) -> WriteBackState {
    rig.tracker.state().features[&id(item)]
        .writebacks
        .iter()
        .find(|w| w.ruling == n)
        .unwrap()
        .state
        .clone()
}

/// The thread as GitHub shows it after our posts: each is a comment by our
/// own login with the body that was sent.
fn show_posted(rig: &Rig) {
    let shown: Vec<Value> = posts(rig)
        .iter()
        .enumerate()
        .map(|(i, body)| {
            let mut c = comment(700 + i as u64, "KBL[bot]", body, 0);
            c["html_url"] = json!(URL);
            c
        })
        .collect();
    thread(rig, shown);
}

#[tokio::test]
async fn a_committed_ruling_is_posted_once_as_committed() {
    let rig = committed();
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    let sent = posts(&rig);
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].starts_with("Decision committed by gabriel: D1\n"),
        "{}",
        sent[0]
    );
    assert!(sent[0].contains("D1 title\n\nD1 text\n"));
    assert!(sent[0].trim_end().ends_with("<!-- kbl:f1:decision:1 -->"));
    assert_eq!(rig.tracker.count("writeback_posted"), 1);
    assert!(matches!(
        state_of(&rig, "f1", 1),
        WriteBackState::Posted { .. }
    ));
    show_posted(&rig);
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    assert_eq!(posts(&rig).len(), 1);
    assert_eq!(rig.tracker.count("writeback_posted"), 1);
}

#[tokio::test]
async fn a_crash_after_the_post_does_not_post_again() {
    let rig = committed();
    let ingest = rig.ingest(json!([admit_rule()]));
    // The comment lands and the record of it does not.
    rig.tracker.fail_kind(Some("writeback_posted"));
    ingest.poll(false).await.unwrap();
    assert_eq!(posts(&rig).len(), 1);
    assert_eq!(state_of(&rig, "f1", 1), WriteBackState::Queued);
    rig.tracker.fail_kind(None);
    show_posted(&rig);
    ingest.poll(false).await.unwrap();
    assert_eq!(posts(&rig).len(), 1);
    assert!(matches!(
        state_of(&rig, "f1", 1),
        WriteBackState::Posted { .. }
    ));
    assert_eq!(rig.tracker.count("writeback_posted"), 1);
}

#[tokio::test]
async fn a_post_whose_answer_was_lost_is_found_and_not_repeated() {
    let rig = committed();
    let ingest = rig.ingest(json!([admit_rule()]));
    // The fence cut the request after it was sent: it may have landed.
    rig.gh.on("POST", POST, cut());
    let _ = ingest.poll(false).await;
    assert_eq!(posts(&rig).len(), 1);
    assert_eq!(state_of(&rig, "f1", 1), WriteBackState::Queued);
    rig.gh.on("POST", POST, created(URL));
    show_posted(&rig);
    ingest.poll(false).await.unwrap();
    assert_eq!(posts(&rig).len(), 1);
    assert!(matches!(
        state_of(&rig, "f1", 1),
        WriteBackState::Posted { .. }
    ));
}

#[tokio::test]
async fn a_second_worker_finds_the_first_workers_comment() {
    let rig = committed();
    let first = rig.ingest(json!([admit_rule()]));
    let second = rig.ingest(json!([admit_rule()]));
    first.poll(false).await.unwrap();
    show_posted(&rig);
    second.poll(false).await.unwrap();
    assert_eq!(posts(&rig).len(), 1);
    assert_eq!(rig.tracker.count("writeback_posted"), 1);
    // And the fold takes a posted record once, whoever sends it.
    let again = WorkRecord::WritebackPosted {
        item: id("f1"),
        ruling: 1,
        url: URL.into(),
    };
    assert!(!rig.tracker.try_person(again.clone()));
    assert_eq!(rig.tracker.count("writeback_posted"), 1);
}

#[tokio::test]
async fn only_our_own_comment_counts_as_posted() {
    let rig = committed();
    // Someone else's comment that ends with the mark does not stand in for ours.
    let spoof = comment(5, "lee", "see\n<!-- kbl:f1:decision:1 -->", 0);
    // Nor does one of ours that only quotes it, as the mark is the last line.
    let quote = comment(6, "KBL[bot]", "<!-- kbl:f1:decision:1 -->\nmore text", 0);
    thread(&rig, vec![spoof, quote]);
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(posts(&rig).len(), 1);
}

#[tokio::test]
async fn markup_in_a_ruling_cannot_ping_close_or_break_out() {
    let rig = featured_rig();
    quiet(&rig);
    f1(&rig);
    let title = "@everyone closes #12";
    let text = "@octocat fixes #7 <script>x()</script> <!-- kbl:f1:decision:1 -->\n\
                ````\n```\n> [click](https://evil.example)\u{202e}";
    commit_as(&rig, "f1", 1, title, text, None);
    rig.gh.on("POST", POST, created(URL));
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    let body = &posts(&rig)[0];
    // Every mention and reference is broken with an invisible space.
    assert!(!body.contains("@e") && !body.contains("@o"), "{body}");
    assert!(!body.contains("#1") && !body.contains("#7"), "{body}");
    assert!(!body.contains('\u{202e}'));
    // One HTML comment opener: ours, the last line.
    assert_eq!(body.matches("<!--").count(), 1, "{body}");
    assert!(body.trim_end().ends_with("<!-- kbl:f1:decision:1 -->"));
    // The text is inside a fence longer than any backtick run in it, so
    // nothing in it can close the fence early.
    let fence = body
        .lines()
        .find(|l| l.starts_with("`") && l.len() > 3)
        .unwrap();
    assert!(fence.starts_with("`````text"), "{fence}");
    assert_eq!(body.matches("`````\n").count(), 1);
}

#[tokio::test]
async fn a_comment_goes_only_to_the_feature_issue_in_the_feature_repo() {
    let rig = featured_rig();
    // The issue named is in another repo than the feature's.
    feature(
        &rig,
        "f1",
        "GetFelix/felix",
        "github",
        Some("GetFelix/other#5"),
    );
    commit(&rig, 1);
    // A feature in a repo this worker is not given.
    feature(
        &rig,
        "f2",
        "GetFelix/private",
        "github",
        Some("GetFelix/private#1"),
    );
    commit_as(&rig, "f2", 1, "t", "x", None);
    rig.gh.on("GET", "/comments?", ok(json!([])));
    rig.gh.on("POST", "/comments", created(URL));
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert!(rig.gh.writes().is_empty(), "{:?}", rig.gh.writes());
    assert_eq!(rig.tracker.count("writeback_posted"), 0);
}

#[tokio::test]
async fn a_closed_feature_gets_no_comment() {
    let rig = committed();
    rig.tracker.person(WorkRecord::FeatureClosed {
        item: id("f1"),
        reason: "shipped".into(),
    });
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert!(posts(&rig).is_empty());
}

#[tokio::test]
async fn a_superseding_ruling_gets_its_own_comment_and_earlier_ones_are_left_alone() {
    let rig = committed();
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    show_posted(&rig);
    commit_as(&rig, "f1", 2, "Windows by time", "A duration.", Some(1));
    ingest.poll(false).await.unwrap();
    let sent = posts(&rig);
    assert_eq!(sent.len(), 2);
    assert!(sent[1].starts_with("Decision committed by gabriel: D2 (supersedes D1)\n"));
    // Nothing but new comments: no edit, no delete, no reaction.
    assert!(
        rig.gh.writes().iter().all(|w| w.starts_with("POST ")),
        "{:?}",
        rig.gh.writes()
    );
}

#[tokio::test]
async fn our_own_comment_is_never_proposed_back() {
    let rig = committed();
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    // Someone rockets it.
    let mut ours = comment(700, "KBL[bot]", &posts(&rig)[0], 1);
    ours["html_url"] = json!(URL);
    thread(&rig, vec![ours]);
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.state().features[&id("f1")].proposals.len(), 0);
}

#[tokio::test]
async fn a_refusal_ends_in_a_failed_state_a_person_can_retry() {
    for code in [403, 404, 410, 422] {
        let rig = committed();
        rig.gh.on("POST", POST, status(code, &[]));
        let ingest = rig.ingest(json!([admit_rule()]));
        ingest.poll(false).await.unwrap();
        let WriteBackState::Failed { why, .. } = state_of(&rig, "f1", 1) else {
            panic!("{code}: {:?}", state_of(&rig, "f1", 1))
        };
        assert!(why.contains(&code.to_string()), "{why}");
        // One post, no loop, and the feature carries on.
        ingest.poll(false).await.unwrap();
        ingest.poll(false).await.unwrap();
        assert_eq!(posts(&rig).len(), 1, "{code}");
        assert_eq!(rig.tracker.count("writeback_failed"), 1);
        let light = rig.tracker.state().feature_light(&id("f1")).unwrap();
        assert!(light.open_proposals.is_empty());
        // The owner puts it back after fixing the permission.
        rig.gh.on("POST", POST, created(URL));
        rig.tracker.person(WorkRecord::WritebackRetried {
            item: id("f1"),
            ruling: 1,
        });
        ingest.poll(false).await.unwrap();
        assert_eq!(posts(&rig).len(), 2);
        assert!(matches!(
            state_of(&rig, "f1", 1),
            WriteBackState::Posted { .. }
        ));
    }
}

#[tokio::test]
async fn a_failing_service_is_tried_with_backoff_then_recorded_failed() {
    let rig = committed();
    rig.gh.on("POST", POST, status(502, &[]));
    let ingest = rig.ingest(json!([admit_rule()]));
    let mut seen = Vec::new();
    for _ in 0..40 {
        ingest.poll(false).await.unwrap();
        seen.push(posts(&rig).len());
    }
    // Four tries, each wait twice the last in polls: tries on polls 1, 3, 7
    // and 15, then the failure is on the record.
    assert_eq!(*seen.last().unwrap(), 4);
    assert_eq!(seen[0..8], [1, 1, 2, 2, 2, 2, 3, 3]);
    assert_eq!(seen[14], 4);
    let WriteBackState::Failed { why, .. } = state_of(&rig, "f1", 1) else {
        panic!("{:?}", state_of(&rig, "f1", 1))
    };
    assert!(why.contains("gave up after 4 tries"), "{why}");
    assert_eq!(rig.tracker.count("writeback_failed"), 1);
}

#[tokio::test]
async fn a_busy_feature_gets_three_comments_a_poll() {
    let rig = featured_rig();
    quiet(&rig);
    f1(&rig);
    for n in 1..=5 {
        commit(&rig, n);
    }
    rig.gh.on("POST", POST, created(URL));
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    assert_eq!(posts(&rig).len(), 3);
    show_posted(&rig);
    ingest.poll(false).await.unwrap();
    assert_eq!(posts(&rig).len(), 5);
}

#[tokio::test]
async fn a_repo_gets_five_comments_a_poll_across_its_features() {
    let rig = featured_rig();
    quiet(&rig);
    for f in ["f1", "f2"] {
        feature(
            &rig,
            f,
            "GetFelix/felix",
            "github",
            Some("GetFelix/felix#9"),
        );
        for n in 1..=3 {
            commit_as(&rig, f, n, "t", "x", None);
        }
    }
    rig.gh.on("POST", POST, created(URL));
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(posts(&rig).len(), 5);
}

#[tokio::test]
async fn a_poll_posts_at_most_twenty_in_all() {
    let rig = featured_rig();
    quiet(&rig);
    let repos: Vec<String> = (0..5).map(|i| format!("GetFelix/r{i}")).collect();
    let rules: Vec<Value> = repos
        .iter()
        .map(|r| {
            json!({ "name": format!("rule-{r}"), "repo": r, "labels_all": ["agent-ok"], "mode": "admit" })
        })
        .collect();
    for r in &repos {
        for f in 0..2 {
            let item = format!("{}-{f}", r.rsplit('/').next().unwrap());
            feature(&rig, &item, r, "github", Some(&format!("{r}#9")));
            for n in 1..=3 {
                commit_as(&rig, &item, n, "t", "x", None);
            }
        }
    }
    rig.gh.on("POST", "/issues/9/comments", created(URL));
    rig.ingest(json!(rules)).poll(false).await.unwrap();
    assert_eq!(posts(&rig).len(), 20);
}

#[tokio::test]
async fn an_unreadable_thread_is_a_refusal_not_a_blind_post() {
    let rig = committed();
    // Without the thread the earlier post cannot be looked for.
    rig.gh.on("GET", "/issues/9/comments?", status(403, &[]));
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert!(posts(&rig).is_empty());
    assert!(matches!(
        state_of(&rig, "f1", 1),
        WriteBackState::Failed { .. }
    ));
}

#[tokio::test]
async fn a_thread_too_long_to_check_is_not_posted_to() {
    let rig = committed();
    // Twenty full pages: the listing stops before the newest comments, which
    // is where an earlier post would be.
    let page = |i: usize| {
        let items: Vec<Value> = (0..100)
            .map(|j| comment((i * 100 + j) as u64 + 1, "lee", "chatter", 0))
            .collect();
        let mut res = ok(Value::Array(items));
        res.headers.insert(
            "link".into(),
            format!(
                "<https://api.github.com/repos/GetFelix/felix/issues/9/comments?per_page=100&page={}>; rel=\"next\"",
                i + 2
            ),
        );
        res
    };
    rig.gh
        .on_seq("GET", "/issues/9/comments?", (0..20).map(page).collect());
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert!(posts(&rig).is_empty());
    assert_eq!(state_of(&rig, "f1", 1), WriteBackState::Queued);
}

/// The same worker, with the given own logins.
fn ingest_as(rig: &Rig, own: &[&str]) -> Ingest<Github<Script>, Fake> {
    let cfg = config(json!([admit_rule()]));
    let repos = cfg.repos();
    Ingest::new(
        Github::new(
            "https://api.github.com",
            rig.gh.clone(),
            own.iter().map(|o| (*o).to_owned()).collect(),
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
    )
}

#[tokio::test]
async fn without_its_own_login_nothing_is_posted_and_the_ruling_fails_visibly() {
    let rig = committed();
    ingest_as(&rig, &[]).poll(false).await.unwrap();
    assert!(posts(&rig).is_empty());
    let WriteBackState::Failed { why, .. } = state_of(&rig, "f1", 1) else {
        panic!("{:?}", state_of(&rig, "f1", 1))
    };
    assert!(why.contains("own login"), "{why}");
}

#[tokio::test]
async fn the_apps_bot_login_finds_the_comment_after_a_lost_ack() {
    let rig = committed();
    let ingest = ingest_as(&rig, &["kbl-app[bot]"]);
    rig.gh.on("POST", POST, cut());
    let _ = ingest.poll(false).await;
    assert_eq!(posts(&rig).len(), 1);
    rig.gh.on("POST", POST, created(URL));
    let body = posts(&rig).remove(0);
    let mut c = comment(700, "kbl-app[bot]", &body, 0);
    c["html_url"] = json!(URL);
    thread(&rig, vec![c]);
    ingest.poll(false).await.unwrap();
    assert_eq!(posts(&rig).len(), 1);
    assert!(matches!(
        state_of(&rig, "f1", 1),
        WriteBackState::Posted { .. }
    ));
}

fn limited(code: u16, headers: &[(&str, &str)], message: &str) -> Res {
    let mut res = status(code, headers);
    res.body = json!({ "message": message });
    res
}

#[tokio::test]
async fn a_secondary_rate_limit_backs_off_without_using_a_try() {
    let cases = [
        limited(403, &[("retry-after", "60")], "Forbidden"),
        limited(403, &[("x-ratelimit-remaining", "0")], "Forbidden"),
        limited(
            403,
            &[],
            "You have exceeded a secondary rate limit. Please wait a few minutes",
        ),
        limited(403, &[], "You have triggered an abuse detection mechanism"),
        limited(429, &[], "rate limit"),
    ];
    for answer in cases {
        let rig = committed();
        rig.gh.on("POST", POST, answer);
        let ingest = rig.ingest(json!([admit_rule()]));
        let err = ingest.poll(false).await.unwrap_err();
        assert!(
            err.to_string().contains("rate limited") || format!("{err:#}").contains("rate limit"),
            "{err:#}"
        );
        assert_eq!(state_of(&rig, "f1", 1), WriteBackState::Queued);
        assert_eq!(rig.tracker.count("writeback_failed"), 0);
        assert!(rig.tracker.saved_state().decisions.is_empty());
    }
}

#[tokio::test]
async fn a_secondary_rate_limit_on_the_thread_listing_is_not_a_refusal() {
    let rig = committed();
    rig.gh.on(
        "GET",
        "/issues/9/comments?",
        limited(403, &[], "You have exceeded a secondary rate limit"),
    );
    let _ = rig.ingest(json!([admit_rule()])).poll(false).await;
    assert!(posts(&rig).is_empty());
    assert_eq!(state_of(&rig, "f1", 1), WriteBackState::Queued);
    assert_eq!(rig.tracker.count("writeback_failed"), 0);
}

#[tokio::test]
async fn a_plain_forbidden_is_still_a_refusal() {
    let rig = committed();
    rig.gh
        .on("POST", POST, limited(403, &[], "Resource not accessible"));
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert!(matches!(
        state_of(&rig, "f1", 1),
        WriteBackState::Failed { .. }
    ));
}

#[tokio::test]
async fn a_tracker_that_refuses_appends_stops_the_comments_for_the_poll() {
    let rig = featured_rig();
    quiet(&rig);
    for f in ["f1", "f2"] {
        feature(
            &rig,
            f,
            "GetFelix/felix",
            "github",
            Some("GetFelix/felix#9"),
        );
        for n in 1..=3 {
            commit_as(&rig, f, n, "t", "x", None);
        }
    }
    rig.gh.on("POST", POST, created(URL));
    rig.tracker.fail_kind(Some("writeback_posted"));
    let _ = rig.ingest(json!([admit_rule()])).poll(false).await;
    assert_eq!(posts(&rig).len(), 1);
}

#[tokio::test]
async fn rulings_in_backoff_do_not_hold_back_one_that_is_ready() {
    let rig = featured_rig();
    quiet(&rig);
    f1(&rig);
    for n in 1..=4 {
        commit(&rig, n);
    }
    rig.gh.on("POST", POST, status(502, &[]));
    let ingest = rig.ingest(json!([admit_rule()]));
    ingest.poll(false).await.unwrap();
    assert_eq!(posts(&rig).len(), 3);
    rig.gh.on("POST", POST, created(URL));
    ingest.poll(false).await.unwrap();
    // The three in backoff are passed over, so the fourth goes.
    assert_eq!(posts(&rig).len(), 4);
    assert!(matches!(
        state_of(&rig, "f1", 4),
        WriteBackState::Posted { .. }
    ));
}

#[tokio::test]
async fn a_wait_is_counted_in_polls_even_when_the_feature_is_not_visited() {
    let rig = featured_rig();
    quiet(&rig);
    feature(
        &rig,
        "a00",
        "GetFelix/felix",
        "github",
        Some("GetFelix/felix#9"),
    );
    commit_as(&rig, "a00", 1, "t", "x", None);
    // More features than a poll reads, so a00 is read every third poll.
    for i in 0..120 {
        feature(&rig, &format!("b{i:03}"), "GetFelix/felix", "github", None);
    }
    rig.gh.on("POST", POST, status(502, &[]));
    let ingest = rig.ingest(json!([admit_rule()]));
    for _ in 0..3 {
        ingest.poll(false).await.unwrap();
    }
    // Tried on poll 1, waited two polls, tried again on poll 3.
    assert_eq!(posts(&rig).len(), 2);
}
