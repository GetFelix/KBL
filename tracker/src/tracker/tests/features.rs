//! A person's writes to a feature space: who may make each, an accept that
//! lands with its ruling or not at all, and a commit on a set that moved.

use kbl_core::artifact::ArtifactId;
use kbl_core::org::Role;
use kbl_core::work::{FORMAT_V30, Source, ThreadKind};

use super::*;
use crate::tracker::features::{FeatureAct, NewFeature};
use kbl_core::work_fold::{BudgetLeft, PublishPreview, preview_publish};

/// A tracker on a format 30 log with one feature owned by `ana`, and its id.
async fn featured(fake: &Fake) -> (Tracker<Fake>, ItemId) {
    let t = start(fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V30 })
        .await
        .unwrap();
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
    let id = ItemId::new(made["item"].as_str().unwrap()).unwrap();
    (t, id)
}

async fn act(t: &Tracker<Fake>, role: Role, f: &ItemId, act: FeatureAct) -> Result<Value, Error> {
    t.feature_act(key("gab"), role, None, f, act).await
}

fn propose(title: &str) -> FeatureAct {
    FeatureAct::Propose {
        edges: Vec::new(),
        title: title.into(),
        text: format!("{title}, in full"),
        section: None,
    }
}

fn commit(title: &str, expected_version: u64) -> FeatureAct {
    FeatureAct::Commit {
        edges: Vec::new(),
        title: title.into(),
        text: format!("{title}, in full"),
        expected_version,
        supersedes: None,
        from_proposal: None,
        affects: vec![],
    }
}

fn accept(proposal: u32, expected_version: u64) -> FeatureAct {
    FeatureAct::Accept {
        edges: None,
        proposal,
        expected_version,
        text: None,
        affects: vec![],
    }
}

async fn version(t: &Tracker<Fake>, f: &ItemId) -> u64 {
    t.feature_get(f).await.unwrap()["version"].as_u64().unwrap()
}

fn why(e: Error) -> String {
    match e {
        Error::Refused { why } | Error::Forbidden { why } => why,
        e => panic!("unexpected {e}"),
    }
}

#[tokio::test]
async fn an_accept_writes_the_proposal_accepted_and_its_ruling_in_one_append() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    act(&t, Role::Reviewer, &f, propose("P1")).await.unwrap();
    let v = version(&t, &f).await;
    let done = act(&t, Role::OrgAdmin, &f, accept(1, v)).await.unwrap();
    assert_eq!(done["ruling"], 1);
    assert_eq!(done["kind"], "proposal_accepted");
    let kinds = fake.kinds();
    assert_eq!(
        kinds[kinds.len() - 2..],
        ["proposal_accepted", "ruling_committed"]
    );
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["rulings"][0]["from_proposal"], 1);
    assert_eq!(page["light"]["reserved"], Value::Null);
    assert_eq!(page["current"], json!([1]));
}

#[tokio::test]
async fn an_accept_whose_ruling_the_fold_refuses_writes_nothing() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    act(&t, Role::Reviewer, &f, propose("P1")).await.unwrap();
    let v = version(&t, &f).await;
    act(&t, Role::OrgAdmin, &f, commit("D1", v)).await.unwrap();
    let before = fake.kinds().len();
    // The proposal_accepted alone would fold; the ruling after it is on a set that moved.
    let err = act(&t, Role::OrgAdmin, &f, accept(1, v)).await.unwrap_err();
    assert_eq!(why(err), "rulings_moved");
    assert_eq!(fake.kinds().len(), before);
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["proposals"][0]["state"], json!("open"));
    assert_eq!(page["light"]["reserved"], Value::Null);
    // And after a rebuild from the log.
    let again = start(&fake).await;
    let page = again.feature_get(&f).await.unwrap();
    assert_eq!(page["proposals"][0]["state"], json!("open"));
}

#[tokio::test]
async fn an_accept_whose_reply_was_lost_after_its_first_record_gets_its_ruling() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    act(&t, Role::Reviewer, &f, propose("P1")).await.unwrap();
    let v = version(&t, &f).await;
    // Felix keeps the batch's first record and the answer is lost.
    fake.lose_next_publish_reply(WORK_EVENTS);
    let err = act(&t, Role::OrgAdmin, &f, accept(1, v)).await.unwrap_err();
    assert!(matches!(err, Error::Felix(_)), "{err}");
    assert_eq!(fake.kinds().last().unwrap(), "proposal_accepted");
    // The next call rebuilds and writes the ruling before anything else.
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["light"]["reserved"], Value::Null, "{page}");
    assert_eq!(page["rulings"][0]["from_proposal"], 1);
    let kinds = fake.kinds();
    assert_eq!(
        kinds[kinds.len() - 2..],
        ["proposal_accepted", "ruling_committed"]
    );
    // Other rulings can be committed again.
    let v = version(&t, &f).await;
    act(&t, Role::OrgAdmin, &f, commit("D2", v)).await.unwrap();
}

#[tokio::test]
async fn an_accept_passes_over_offsets_with_no_record_and_a_lost_reply_after_that() {
    let fake = Fake::default();
    fake.raft_blanks();
    let (t, f) = featured(&fake).await;
    act(&t, Role::Reviewer, &f, propose("P1")).await.unwrap();
    let v = version(&t, &f).await;
    // The blank refuses the first try; the second lands past the offset the
    // accept was parked at, and its reply is lost.
    fake.blank(WORK_EVENTS);
    fake.lose_next_publish_reply(WORK_EVENTS);
    let err = act(&t, Role::OrgAdmin, &f, accept(1, v)).await.unwrap_err();
    assert!(matches!(err, Error::Felix(_)), "{err}");
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["light"]["reserved"], Value::Null, "{page}");
    assert_eq!(page["rulings"][0]["from_proposal"], 1);
}

#[tokio::test]
async fn an_accept_sent_again_and_still_in_flight_at_the_rebuild_gets_its_ruling() {
    let fake = Fake::default();
    fake.raft_blanks();
    let (t, f) = featured(&fake).await;
    act(&t, Role::Reviewer, &f, propose("P1")).await.unwrap();
    let v = version(&t, &f).await;
    fake.blank(WORK_EVENTS);
    fake.strand_next_publish(WORK_EVENTS);
    let err = act(&t, Role::OrgAdmin, &f, accept(1, v)).await.unwrap_err();
    assert!(matches!(err, Error::Felix(_)), "{err}");
    // The rebuild's tip is past the first try's offset; the second has not committed.
    t.feature_get(&f).await.unwrap();
    fake.land_in_flight(WORK_EVENTS);
    // A refused write is how the tracker hears of it.
    t.person_record(key("gab"), imported("z1"))
        .await
        .unwrap_err();
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["light"]["reserved"], Value::Null, "{page}");
    assert_eq!(page["rulings"][0]["from_proposal"], 1);
}

#[tokio::test]
async fn an_accept_that_failed_before_anything_landed_leaves_the_proposal_open() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    act(&t, Role::Reviewer, &f, propose("P1")).await.unwrap();
    let v = version(&t, &f).await;
    let before = fake.kinds().len();
    fake.fail_publishes_to(Some(WORK_EVENTS));
    act(&t, Role::OrgAdmin, &f, accept(1, v)).await.unwrap_err();
    fake.fail_publishes_to(None);
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(fake.kinds().len(), before);
    assert_eq!(page["proposals"][0]["state"], json!("open"));
    // A retry lands whole.
    act(&t, Role::OrgAdmin, &f, accept(1, v)).await.unwrap();
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["current"], json!([1]));
}

#[tokio::test]
async fn a_commit_on_a_set_that_moved_is_refused_and_writes_nothing() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let v = version(&t, &f).await;
    act(&t, Role::OrgAdmin, &f, commit("D1", v)).await.unwrap();
    let before = fake.kinds().len();
    let err = act(&t, Role::OrgAdmin, &f, commit("D2", v))
        .await
        .unwrap_err();
    assert_eq!(why(err), "rulings_moved");
    assert_eq!(fake.kinds().len(), before);
    // A supersede of the current ruling at the new version lands.
    let v = version(&t, &f).await;
    let sup = FeatureAct::Commit {
        edges: Vec::new(),
        title: "D2".into(),
        text: "replaces D1".into(),
        expected_version: v,
        supersedes: Some(1),
        from_proposal: None,
        affects: vec![],
    };
    act(&t, Role::OrgAdmin, &f, sup).await.unwrap();
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["current"], json!([2]));
}

#[tokio::test]
async fn each_act_needs_its_role() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let v = version(&t, &f).await;
    let before = fake.kinds().len();
    let thread = || FeatureAct::Thread {
        kind: ThreadKind::Question,
        text: "per key?".into(),
        reply_to: None,
    };
    let refusals = [
        (Role::Viewer, thread(), "reviewer_required"),
        (Role::Viewer, propose("P1"), "reviewer_required"),
        (Role::Triager, commit("D1", v), "decider_required"),
        (Role::Triager, accept(1, v), "decider_required"),
        (
            Role::Triager,
            FeatureAct::Resolve { entry: 1 },
            "decider_required",
        ),
        (
            Role::Triager,
            FeatureAct::LinkSpec {
                repo: "o/r".into(),
                path: "docs/spec.md".into(),
            },
            "decider_required",
        ),
        (
            Role::Triager,
            FeatureAct::Owner { owner: key("lee") },
            "admin_required",
        ),
        (
            Role::Triager,
            FeatureAct::Close {
                reason: "done".into(),
            },
            "owner_or_admin_required",
        ),
    ];
    for (role, a, want) in refusals {
        let err = act(&t, role, &f, a).await.unwrap_err();
        assert!(matches!(&err, Error::Forbidden { .. }), "{err}");
        assert_eq!(why(err), want);
    }
    let new = NewFeature {
        title: "t".into(),
        source: "github".into(),
        repo: "o/r".into(),
        owner: key("gab"),
        upstream: None,
        items: None,
        max_depth: None,
    };
    let err = t
        .feature_create(key("gab"), Role::Reviewer, new)
        .await
        .unwrap_err();
    assert_eq!(why(err), "triager_required");
    assert_eq!(fake.kinds().len(), before);
    act(&t, Role::Reviewer, &f, thread()).await.unwrap();
    // The owner closes their own feature whatever their role.
    let close = FeatureAct::Close {
        reason: "shipped".into(),
    };
    t.feature_act(key("ana"), Role::Viewer, None, &f, close)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_closed_feature_refuses_writes_and_a_reopen_releases_nothing() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    act(&t, Role::Reviewer, &f, propose("P1")).await.unwrap();
    let close = FeatureAct::Close {
        reason: "on hold".into(),
    };
    act(&t, Role::Admin, &f, close).await.unwrap();
    let v = version(&t, &f).await;
    let before = fake.kinds().len();
    for a in [propose("P2"), commit("D1", v), accept(1, v)] {
        let err = act(&t, Role::OrgAdmin, &f, a).await.unwrap_err();
        assert_eq!(why(err), "feature_closed");
    }
    assert_eq!(fake.kinds().len(), before);
    // Reading still works.
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["light"]["light"], "closed");
    let reopen = FeatureAct::Reopen {
        reason: "back on".into(),
    };
    act(&t, Role::Admin, &f, reopen).await.unwrap();
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["proposals"].as_array().unwrap().len(), 1);
    assert_eq!(page["proposals"][0]["state"], json!("open"));
    act(&t, Role::OrgAdmin, &f, accept(1, v)).await.unwrap();
}

#[tokio::test]
async fn the_page_reads_thread_texts_and_secrets_are_redacted() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let q = FeatureAct::Thread {
        kind: ThreadKind::Question,
        text: "token ghp_abcdefghijklmnopqrstuvwxyz0123456789 works?".into(),
        reply_to: None,
    };
    let done = act(&t, Role::Reviewer, &f, q).await.unwrap();
    assert_eq!(done["n"], 1);
    // From a fresh tracker, whose cache has not seen the text.
    let again = start(&fake).await;
    let page = again.feature_get(&f).await.unwrap();
    let text = page["thread"][0]["text"].to_string();
    assert!(text.contains("[redacted]"), "{text}");
    assert!(!text.contains("ghp_"), "{text}");
    assert_eq!(page["light"]["open_questions"], json!([1]));
}

/// Appends `record` by `lee` straight to the log, as another writer would.
fn written_elsewhere(fake: &Fake, record: WorkRecord) {
    let logged = WorkLogged::new(now_ms(), key("lee"), Actor::Person, record);
    fake.publish_now(WORK_EVENTS, logged.encode()).unwrap();
}

fn rulings_logged(fake: &Fake) -> usize {
    fake.kinds()
        .iter()
        .filter(|k| *k == "ruling_committed")
        .count()
}

#[tokio::test]
async fn a_lost_accept_is_finished_by_a_later_call_after_one_failed_to_renew() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    act(&t, Role::Reviewer, &f, propose("P1")).await.unwrap();
    let v = version(&t, &f).await;
    fake.lose_next_publish_reply(WORK_EVENTS);
    act(&t, Role::OrgAdmin, &f, accept(1, v)).await.unwrap_err();
    // This call rebuilds, then cannot renew the lease, so it serves nothing.
    fake.fail_lease(true);
    t.feature_get(&f).await.unwrap_err();
    fake.fail_lease(false);
    // The next one has nothing to rebuild, and still finishes the accept.
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["light"]["reserved"], Value::Null, "{page}");
    assert_eq!(page["current"], json!([1]));
    // And it lands before the next write.
    let close = FeatureAct::Close {
        reason: "done".into(),
    };
    act(&t, Role::Admin, &f, close).await.unwrap();
    let kinds = fake.kinds();
    assert_eq!(
        kinds[kinds.len() - 3..],
        ["proposal_accepted", "ruling_committed", "feature_closed"]
    );
}

#[tokio::test]
async fn a_lost_accepts_ruling_the_fold_refuses_is_dropped_and_not_the_callers_error() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    act(&t, Role::Reviewer, &f, propose("P1")).await.unwrap();
    let v = version(&t, &f).await;
    fake.lose_next_publish_reply(WORK_EVENTS);
    act(&t, Role::OrgAdmin, &f, accept(1, v)).await.unwrap_err();
    written_elsewhere(
        &fake,
        WorkRecord::FeatureClosed {
            item: f.clone(),
            reason: "closed elsewhere".into(),
        },
    );
    // The read rebuilds, the ruling is refused on the closed feature, and the read still answers.
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["light"]["light"], "closed");
    let reopen = FeatureAct::Reopen {
        reason: "back".into(),
    };
    act(&t, Role::Admin, &f, reopen).await.unwrap();
    let thread = FeatureAct::Thread {
        kind: ThreadKind::Comment,
        text: "after the reopen".into(),
        reply_to: None,
    };
    act(&t, Role::Reviewer, &f, thread).await.unwrap();
    // Nothing refused while closed comes back after the reopen.
    assert_eq!(rulings_logged(&fake), 0, "{:?}", fake.kinds());
}

#[tokio::test]
async fn a_lost_accept_does_not_finish_someone_elses_accept_of_the_proposal() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    act(&t, Role::Reviewer, &f, propose("P1")).await.unwrap();
    let v = version(&t, &f).await;
    // Nothing lands, so the accept is kept while its proposal is open.
    fake.fail_publishes_to(Some(WORK_EVENTS));
    act(&t, Role::OrgAdmin, &f, accept(1, v)).await.unwrap_err();
    fake.fail_publishes_to(None);
    // Another writer logs a thread entry where the accept would have gone,
    // then accepts the proposal itself.
    written_elsewhere(
        &fake,
        WorkRecord::ThreadEntry {
            item: f.clone(),
            n: 1,
            entry_kind: ThreadKind::Comment,
            text: "meanwhile".into(),
            reply_to: None,
            source: None,
        },
    );
    written_elsewhere(
        &fake,
        WorkRecord::ProposalAccepted {
            item: f.clone(),
            p: 1,
            ruling: 1,
        },
    );
    let page = t.feature_get(&f).await.unwrap();
    // The reservation is the other writer's to finish.
    assert_eq!(page["light"]["reserved"], 1, "{page}");
    assert_eq!(rulings_logged(&fake), 0, "{:?}", fake.kinds());
}

#[tokio::test]
async fn a_lost_accept_survives_a_caller_dropped_while_finishing_it() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    act(&t, Role::Reviewer, &f, propose("P1")).await.unwrap();
    let v = version(&t, &f).await;
    fake.lose_next_publish_reply(WORK_EVENTS);
    act(&t, Role::OrgAdmin, &f, accept(1, v)).await.unwrap_err();
    // Rebuilt, but not finished: the renew after the rebuild fails.
    fake.fail_lease(true);
    t.feature_get(&f).await.unwrap_err();
    fake.fail_lease(false);
    // This read hangs reading the accept back, and its client hangs up.
    fake.hold_next_read();
    let hung = tokio::time::timeout(Duration::from_millis(200), t.feature_get(&f)).await;
    assert!(hung.is_err(), "the read was meant to hang");
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["light"]["reserved"], Value::Null, "{page}");
    assert_eq!(rulings_logged(&fake), 1, "{:?}", fake.kinds());
}

#[tokio::test]
async fn a_dropped_accept_is_finished_by_a_later_read() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    act(&t, Role::Reviewer, &f, propose("P1")).await.unwrap();
    let v = version(&t, &f).await;
    // The accept's first record lands and its caller hangs up before the reply.
    fake.hold_next_publish();
    let hung = tokio::time::timeout(
        Duration::from_millis(200),
        act(&t, Role::OrgAdmin, &f, accept(1, v)),
    )
    .await;
    assert!(hung.is_err(), "the accept was meant to hang");
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["light"]["reserved"], Value::Null, "{page}");
    assert_eq!(rulings_logged(&fake), 1, "{:?}", fake.kinds());
}

fn deciding_acts(v: u64) -> Vec<(&'static str, FeatureAct)> {
    vec![
        (
            "link",
            FeatureAct::LinkSpec {
                repo: "o/r".into(),
                path: "docs/spec.md".into(),
            },
        ),
        (
            "publish",
            FeatureAct::Publish {
                commit: COMMIT.into(),
                covers: vec![],
                resplit: false,
            },
        ),
        ("resolve", FeatureAct::Resolve { entry: 1 }),
        (
            "stale",
            FeatureAct::Stale {
                items: vec![],
                why: "w".into(),
            },
        ),
        ("commit", commit("D1", v)),
        (
            "supersede",
            FeatureAct::Commit {
                edges: Vec::new(),
                title: "D2".into(),
                text: "D2, in full".into(),
                expected_version: v,
                supersedes: Some(1),
                from_proposal: None,
                affects: vec![],
            },
        ),
        ("accept", accept(1, v)),
        (
            "reject",
            FeatureAct::Reject {
                proposal: 1,
                reason: "no".into(),
            },
        ),
    ]
}

#[tokio::test]
async fn every_deciding_act_needs_the_owner_a_covering_decider_or_an_admin() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let v = version(&t, &f).await;
    let before = fake.kinds().len();
    let narrowed = || Some(vec!["github:o/other".to_string()]);
    // Not the owner (ana), not an admin, and no grant that covers github:o/r.
    for role in [Role::Viewer, Role::Reviewer, Role::Triager] {
        for grant in [None, narrowed()] {
            for (name, a) in deciding_acts(v) {
                let err = t
                    .feature_act(key("gab"), role, grant.clone(), &f, a)
                    .await
                    .unwrap_err();
                assert!(matches!(&err, Error::Forbidden { .. }), "{name}: {err}");
                assert_eq!(why(err), "decider_required", "{name}");
            }
        }
    }
    assert_eq!(fake.kinds().len(), before, "a refused call writes nothing");
    // Anyone who may decide gets past the check; these acts then fail on a
    // missing entry, which is not a refusal of the person.
    let allowed = [
        (key("ana"), Role::Viewer, None),
        (key("gab"), Role::Admin, None),
        (key("gab"), Role::OrgAdmin, None),
        (key("gab"), Role::Viewer, Some(vec![])),
        (
            key("gab"),
            Role::Viewer,
            Some(vec!["github:o/r".to_string()]),
        ),
    ];
    for (person, role, grant) in allowed {
        for (name, a) in deciding_acts(v) {
            let res = t
                .feature_act(person.clone(), role, grant.clone(), &f, a)
                .await;
            assert!(!matches!(res, Err(Error::Forbidden { .. })), "{name}");
        }
    }
}

#[tokio::test]
async fn a_decider_who_is_a_viewer_still_cannot_write_to_the_thread() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let thread = FeatureAct::Thread {
        kind: ThreadKind::Question,
        text: "per key?".into(),
        reply_to: None,
    };
    let err = t
        .feature_act(key("gab"), Role::Viewer, Some(vec![]), &f, thread)
        .await
        .unwrap_err();
    assert_eq!(why(err), "reviewer_required");
}

#[tokio::test]
async fn a_grant_matches_the_source_and_repo_as_a_pair() {
    let fake = Fake::default();
    let t = start(&fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V30 })
        .await
        .unwrap();
    let new = NewFeature {
        title: "Odd".into(),
        source: "github:Org".into(),
        repo: "x".into(),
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
    let v = version(&t, &f).await;
    // "github:Org:x" is the grant for source "github", repo "Org:x", not this feature.
    let grant = Some(vec!["github:Org:x".to_string()]);
    let err = t
        .feature_act(key("lee"), Role::Viewer, grant, &f, commit("D1", v))
        .await
        .unwrap_err();
    assert_eq!(why(err), "decider_required");
}

/// A feature with one ruling and a ready item `t1` under it.
async fn built(fake: &Fake) -> (Tracker<Fake>, ItemId, ItemId) {
    let (t, f) = featured(fake).await;
    let v = version(&t, &f).await;
    act(&t, Role::OrgAdmin, &f, commit("D1", v)).await.unwrap();
    let t1 = item("t1");
    let under = WorkRecord::Proposed {
        item: t1.clone(),
        parent: Some(f.clone()),
        key: key("t1"),
        work: kbl_core::work::WorkKind::Test,
        title: "build it".into(),
        review: None,
    };
    t.person_record(key("gab"), under).await.unwrap();
    (t, f, t1)
}

#[tokio::test]
async fn a_claim_under_a_feature_carries_the_set_and_records_its_version() {
    let fake = Fake::default();
    let (t, f, t1) = built(&fake).await;
    let v = version(&t, &f).await;
    let reply = claim(&t, "w1").await;
    assert_eq!(reply["claimed"], true, "{reply}");
    let block = &reply["feature"];
    assert_eq!(block["id"], json!(f));
    assert_eq!(block["version"], v);
    assert_eq!(
        block["rulings"],
        json!([{"n": 1, "title": "D1", "text": "D1, in full"}])
    );
    assert_eq!(reply["rulings_version"], v);
    let built_on = t.0.core.lock().await.state.items[&t1].rulings_built_on;
    assert_eq!(built_on, Some(v));
}

#[tokio::test]
async fn an_item_under_no_feature_has_no_feature_block() {
    let fake = Fake::default();
    let t = start(&fake).await;
    seed_in_felix(&t, "a1").await;
    let reply = claim(&t, "w1").await;
    assert_eq!(reply["claimed"], true);
    assert!(reply.get("feature").is_none());
    assert!(reply.get("rulings_version").is_none());
}

#[tokio::test]
async fn extend_says_the_set_moved_and_an_ack_clears_it() {
    let fake = Fake::default();
    let (t, f, t1) = built(&fake).await;
    let claimed = claim(&t, "w1").await;
    let was = claimed["rulings_version"].as_u64().unwrap();
    let w1 = agent("w1");
    let calm = t.extend(&w1, &t1).await.unwrap();
    assert_eq!(calm["rulings_version"], was);
    assert!(calm.get("rulings_moved").is_none());
    // A decider commits another ruling while the agent works.
    act(&t, Role::OrgAdmin, &f, commit("D2", was))
        .await
        .unwrap();
    let now = version(&t, &f).await;
    let moved = t.extend(&w1, &t1).await.unwrap();
    assert_eq!(moved["rulings_moved"], true);
    assert_eq!(moved["rulings_version"], now);
    assert_eq!(moved["built_on"], was);
    // Reading without an ack changes nothing.
    let read = t.rulings_read(&w1, &t1, false).await.unwrap();
    assert_eq!(read["feature"]["version"], now);
    assert_eq!(read["feature"]["rulings"].as_array().unwrap().len(), 2);
    assert!(read.get("seen").is_none());
    assert_eq!(t.extend(&w1, &t1).await.unwrap()["rulings_moved"], true);
    let acked = t.rulings_read(&w1, &t1, true).await.unwrap();
    assert_eq!(acked["seen"]["version"], now);
    assert_eq!(acked["built_on"], now);
    assert!(
        t.extend(&w1, &t1)
            .await
            .unwrap()
            .get("rulings_moved")
            .is_none()
    );
}

#[tokio::test]
async fn progress_and_context_say_the_set_moved_and_a_proposal_does_not() {
    use kbl_core::content::Content;
    let fake = Fake::default();
    let (t, f, t1) = built(&fake).await;
    let was = claim(&t, "w1").await["rulings_version"].as_u64().unwrap();
    let w1 = agent("w1");
    let plan = || Content::Text("the plan".into());
    // Nothing moved: the answers carry no versions.
    let calm = t.progress(&w1, &t1, plan(), None, None).await.unwrap();
    assert!(calm.get("rulings_moved").is_none(), "{calm}");
    assert!(calm.get("rulings_version").is_none());
    assert!(
        t.context_read(&w1, &t1)
            .await
            .unwrap()
            .get("rulings_moved")
            .is_none()
    );
    // A proposal waits for a decider, so it moves nothing the holder builds on.
    act(&t, Role::OrgAdmin, &f, propose("A draft"))
        .await
        .unwrap();
    assert!(
        t.progress(&w1, &t1, plan(), None, None)
            .await
            .unwrap()
            .get("rulings_moved")
            .is_none()
    );
    // A committed ruling does: the next answer says so, with the versions.
    act(&t, Role::OrgAdmin, &f, commit("D2", was))
        .await
        .unwrap();
    let now = version(&t, &f).await;
    let moved = t.progress(&w1, &t1, plan(), None, None).await.unwrap();
    assert_eq!(moved["rulings_moved"], true);
    assert_eq!(
        (
            moved["rulings_version"].as_u64(),
            moved["built_on"].as_u64()
        ),
        (Some(now), Some(was))
    );
    let context = t.context_read(&w1, &t1).await.unwrap();
    assert_eq!(context["rulings_moved"], true);
    assert_eq!(context["rulings_version"], now);
    // The answer carries versions only, never the ruling's text.
    assert!(!moved.to_string().contains("D2"), "{moved}");
    // The holder's work is as it was: still held, still built on the old set.
    let state = t.0.core.lock().await.state.clone();
    assert_eq!(state.items[&t1].rulings_built_on, Some(was));
    assert!(state.items[&t1].hold.is_some());
    // Once it reads and acks the set, the answers go quiet again.
    t.rulings_read(&w1, &t1, true).await.unwrap();
    let after = t.progress(&w1, &t1, plan(), None, None).await.unwrap();
    assert!(after.get("rulings_moved").is_none());
}

#[tokio::test]
async fn only_the_holder_reads_rulings_and_only_under_a_feature() {
    let fake = Fake::default();
    let (t, _f, t1) = built(&fake).await;
    claim(&t, "w1").await;
    let err = t.rulings_read(&agent("w2"), &t1, true).await.unwrap_err();
    assert!(matches!(err, Error::NotHeld(_)), "{err}");
    // The record itself, written as another agent, is refused by the fold as not_holder.
    let seen = WorkRecord::RulingsSeen {
        item: t1.clone(),
        version: 1,
    };
    let mut core = t.0.core.lock().await;
    let err = t
        .append(&mut core, Actor::Agent, key("w2"), seen)
        .await
        .unwrap_err();
    drop(core);
    assert_eq!(why(err), "not_holder");
    let kinds = fake.kinds().len();
    seed_in_felix(&t, "a1").await;
    let free = claim(&t, "w3").await;
    assert_eq!(free["item"]["id"], "a1");
    let err = t
        .rulings_read(&agent("w3"), &item("a1"), true)
        .await
        .unwrap_err();
    assert_eq!(why(err), "not_under_a_feature");
    assert!(fake.kinds().len() >= kinds);
    assert!(!fake.kinds().iter().any(|k| k == "rulings_seen"));
}

const COMMIT: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";

fn link() -> FeatureAct {
    FeatureAct::LinkSpec {
        repo: "o/r".into(),
        path: "docs/spec.md".into(),
    }
}

fn publish(commit: &str, covers: Vec<u32>, resplit: bool) -> FeatureAct {
    FeatureAct::Publish {
        commit: commit.into(),
        covers,
        resplit,
    }
}

fn commit_affecting(title: &str, expected_version: u64, items: &[&ItemId]) -> FeatureAct {
    FeatureAct::Commit {
        edges: Vec::new(),
        title: title.into(),
        text: format!("{title}, in full"),
        expected_version,
        supersedes: None,
        from_proposal: None,
        affects: items.iter().map(|i| (*i).clone()).collect(),
    }
}

#[tokio::test]
async fn the_first_publish_answers_with_a_split_an_agent_claims_and_reads() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    act(&t, Role::OrgAdmin, &f, link()).await.unwrap();
    let first = act(&t, Role::OrgAdmin, &f, publish(COMMIT, vec![], false))
        .await
        .unwrap();
    assert_eq!(first["kind"], "spec_published");
    let split = first["split"].as_str().unwrap().to_owned();
    assert!(first.get("split_refused").is_none());
    let reply = claim(&t, "w1").await;
    assert_eq!(claimed_id(&reply).as_deref(), Some(split.as_str()));
    assert!(
        reply["item"]["purpose"]
            .as_str()
            .unwrap()
            .starts_with("Split the feature")
    );
    assert_eq!(reply["feature"]["spec"]["commit"], COMMIT);
    let ctx = t
        .context_read(&agent("w1"), &ItemId::new(split).unwrap())
        .await
        .unwrap()
        .to_string();
    assert!(ctx.contains("Spec file: docs/spec.md in o/r"), "{ctx}");
    assert!(ctx.contains(&format!("Spec commit: {COMMIT}")), "{ctx}");
}

#[tokio::test]
async fn a_later_publish_answers_without_a_split_unless_asked() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    act(&t, Role::OrgAdmin, &f, link()).await.unwrap();
    act(&t, Role::OrgAdmin, &f, publish(COMMIT, vec![], false))
        .await
        .unwrap();
    let next = "8d2f0b5c3e4a516273849506b7c8d9e0f1a2b3c4";
    let typo = act(&t, Role::OrgAdmin, &f, publish(next, vec![], false))
        .await
        .unwrap();
    assert!(typo.get("split").is_none() && typo.get("split_refused").is_none());
    let again = act(&t, Role::OrgAdmin, &f, publish(COMMIT, vec![], true))
        .await
        .unwrap();
    assert!(again["split"].is_string());
}

#[tokio::test]
async fn a_publish_the_budget_cannot_split_lands_and_says_so() {
    let fake = Fake::default();
    let t = start(&fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V30 })
        .await
        .unwrap();
    let new = NewFeature {
        title: "Tiny".into(),
        source: "github".into(),
        repo: "o/r".into(),
        owner: key("ana"),
        upstream: None,
        items: Some(1),
        max_depth: None,
    };
    let made = t
        .feature_create(key("gab"), Role::Triager, new)
        .await
        .unwrap();
    let f = ItemId::new(made["item"].as_str().unwrap()).unwrap();
    act(&t, Role::OrgAdmin, &f, link()).await.unwrap();
    let done = act(&t, Role::OrgAdmin, &f, publish(COMMIT, vec![], false))
        .await
        .unwrap();
    assert_eq!(done["split_refused"], "over_budget");
    assert!(done.get("split").is_none());
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["published"].as_array().unwrap().len(), 1);
}

/// What the page's split preview says of a publish, read off the state the publish then runs on.
async fn preview(
    t: &Tracker<Fake>,
    f: &ItemId,
    commit: &str,
    covers: &[u32],
    resplit: bool,
) -> PublishPreview {
    let core = t.0.core.lock().await;
    preview_publish(&core.state, f, key("gab"), commit, covers, resplit)
}

/// Publishes after asking the preview, and checks the two answer alike: the
/// same refusal, the same split (its id too, as nothing else lands between),
/// or the same `split_refused`.
async fn publish_as_previewed(
    t: &Tracker<Fake>,
    f: &ItemId,
    commit: &str,
    covers: Vec<u32>,
    resplit: bool,
) -> String {
    let p = preview(t, f, commit, &covers, resplit).await;
    match act(t, Role::OrgAdmin, f, publish(commit, covers, resplit)).await {
        Ok(answer) => {
            assert_eq!(p.refused, None, "{answer}");
            assert_eq!(
                answer["split"].as_str(),
                p.split.as_ref().map(ItemId::as_str)
            );
            assert_eq!(answer["split_refused"].as_str(), p.split_refused);
            if let Some(split) = &p.split {
                let core = t.0.core.lock().await;
                assert_eq!(Some(&core.state.items[split].title), p.title.as_ref());
                assert_eq!(p.depth, Some(1));
                let left = core.state.budgets.get(f).map(BudgetLeft::from);
                assert_eq!(left, p.after);
            }
            // The analysis item the first publish opens is the one the preview named.
            if let Some(a) = &p.analysis {
                let core = t.0.core.lock().await;
                assert_eq!(core.state.open_analysis(f), Some(a));
            }
            p.split
                .map(|_| "split".to_owned())
                .or(p.split_refused.map(str::to_owned))
                .unwrap_or_else(|| "published".into())
        }
        Err(e) => {
            let why = why(e);
            let said = serde_json::to_value(p.refused).unwrap();
            assert_eq!(said.as_str(), Some(why.as_str()));
            why
        }
    }
}

#[tokio::test]
async fn the_split_preview_refuses_what_publish_refuses() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let next = "8d2f0b5c3e4a516273849506b7c8d9e0f1a2b3c4";
    // No spec linked yet, then a commit that is no commit and a decision that does not exist.
    assert_eq!(
        publish_as_previewed(&t, &f, COMMIT, vec![], false).await,
        "missing_field"
    );
    act(&t, Role::OrgAdmin, &f, link()).await.unwrap();
    assert_eq!(
        publish_as_previewed(&t, &f, "7c1e9a4", vec![], false).await,
        "bad_spec"
    );
    assert_eq!(
        publish_as_previewed(&t, &f, COMMIT, vec![9], false).await,
        "bad_spec"
    );
    assert_eq!(
        publish_as_previewed(&t, &f, COMMIT, vec![], false).await,
        "split"
    );
    assert_eq!(
        publish_as_previewed(&t, &f, COMMIT, vec![], false).await,
        "no_change"
    );
    assert_eq!(
        publish_as_previewed(&t, &f, next, vec![], false).await,
        "published"
    );
    assert_eq!(
        publish_as_previewed(&t, &f, next, vec![], true).await,
        "split"
    );

    // A budget with no room: the publish lands and the split is refused, first and on a resplit.
    let new = NewFeature {
        title: "Tiny".into(),
        source: "github".into(),
        repo: "o/r".into(),
        owner: key("ana"),
        upstream: None,
        items: Some(1),
        max_depth: None,
    };
    let made = t
        .feature_create(key("gab"), Role::Triager, new)
        .await
        .unwrap();
    let tiny = ItemId::new(made["item"].as_str().unwrap()).unwrap();
    act(&t, Role::OrgAdmin, &tiny, link()).await.unwrap();
    assert_eq!(
        publish_as_previewed(&t, &tiny, COMMIT, vec![], false).await,
        "over_budget"
    );
    assert_eq!(
        publish_as_previewed(&t, &tiny, next, vec![], true).await,
        "over_budget"
    );
    act(
        &t,
        Role::OrgAdmin,
        &tiny,
        FeatureAct::Close {
            reason: "done".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        publish_as_previewed(&t, &tiny, next, vec![], true).await,
        "feature_closed"
    );
}

#[tokio::test]
async fn an_oversized_publish_is_refused_before_the_fold_and_writes_nothing() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    act(&t, Role::OrgAdmin, &f, link()).await.unwrap();
    let before = fake.kinds().len();
    let many = (1..=41).collect();
    for bad in [
        publish(COMMIT, many, false),
        publish(&"a".repeat(65), vec![], false),
    ] {
        let err = act(&t, Role::OrgAdmin, &f, bad).await.unwrap_err();
        assert!(matches!(err, Error::Invalid(_)), "{err}");
    }
    assert_eq!(fake.kinds().len(), before);
}

#[tokio::test]
async fn a_committed_ruling_opens_a_spec_update_that_reads_the_ruling() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    act(&t, Role::OrgAdmin, &f, link()).await.unwrap();
    let v = version(&t, &f).await;
    act(&t, Role::OrgAdmin, &f, commit("D1", v)).await.unwrap();
    let reply = claim(&t, "w1").await;
    let item = claimed_id(&reply).unwrap();
    assert_eq!(reply["item"]["work"], "spec_update");
    assert!(
        reply["item"]["purpose"]
            .as_str()
            .unwrap()
            .starts_with("Spec update")
    );
    let ctx = t
        .context_read(&agent("w1"), &ItemId::new(item).unwrap())
        .await
        .unwrap()
        .to_string();
    assert!(ctx.contains("D1: D1"), "{ctx}");
    assert!(ctx.contains("Spec file: docs/spec.md in o/r"), "{ctx}");
}

#[tokio::test]
async fn a_commit_that_names_a_built_item_makes_it_stale_and_opens_its_rework() {
    let fake = Fake::default();
    let (t, f, t1) = built(&fake).await;
    claim(&t, "w1").await;
    // An item nobody claimed has nothing built to redo, so the panel never lists it.
    let later = WorkRecord::Proposed {
        item: item("t2"),
        parent: Some(f.clone()),
        key: key("t2"),
        work: kbl_core::work::WorkKind::Test,
        title: "not yet".into(),
        review: None,
    };
    t.person_record(key("gab"), later).await.unwrap();
    let v = version(&t, &f).await;
    // The panel offers the item once the set has moved past what it was built on.
    act(&t, Role::OrgAdmin, &f, commit("D2", v)).await.unwrap();
    let v = version(&t, &f).await;
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["built"].as_array().unwrap().len(), 1);
    assert_eq!(page["built"][0]["id"], json!(t1));
    assert!(page["built"][0]["built_on"].as_u64().unwrap() < v);
    // None is ticked: a commit with no `affects` touches nothing.
    assert_eq!(page["light"].get("stale"), None);
    act(&t, Role::OrgAdmin, &f, commit_affecting("D3", v, &[&t1]))
        .await
        .unwrap();
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["light"]["stale"], json!([t1]));
    assert_eq!(
        page["built"],
        json!([]),
        "a stale item is not offered again"
    );
    let rework = {
        let core = t.0.core.lock().await;
        core.state.items[&t1].stale.as_ref().unwrap().rework.clone()
    };
    // The agent that takes the rework is told what it redoes.
    // Agents take ready items in turn; the unclaimed t2 may come first.
    let mut reply = claim(&t, "w2").await;
    if reply["item"]["id"] != json!(rework) {
        reply = claim(&t, "w3").await;
    }
    assert_eq!(reply["item"]["id"], json!(rework), "{reply}");
    assert_eq!(reply["item"]["work"], "rework");
    assert_eq!(reply["item"]["rework_of"], json!(t1));
    let purpose = reply["item"]["purpose"].as_str().unwrap();
    assert!(purpose.starts_with("Rework:"));
    let context = reply["item"]["context"].as_array().unwrap();
    assert!(context.contains(&json!("ruling")));
}

#[tokio::test]
async fn a_commit_naming_an_unbuilt_item_is_refused_and_writes_nothing() {
    let fake = Fake::default();
    let (t, f, t1) = built(&fake).await;
    // Never claimed.
    let v = version(&t, &f).await;
    let before = fake.kinds().len();
    let err = act(&t, Role::OrgAdmin, &f, commit_affecting("D2", v, &[&t1]))
        .await
        .unwrap_err();
    assert_eq!(why(err), "bad_affects");
    assert_eq!(fake.kinds().len(), before);
    assert_eq!(version(&t, &f).await, v);
}

#[tokio::test]
async fn marking_stale_by_hand_is_for_a_decider() {
    let fake = Fake::default();
    let (t, f, t1) = built(&fake).await;
    claim(&t, "w1").await;
    let mark = |items: Vec<ItemId>| FeatureAct::Stale {
        items,
        why: "the unit changed".into(),
    };
    for role in [Role::Viewer, Role::Reviewer, Role::Triager] {
        let err = act(&t, role, &f, mark(vec![t1.clone()])).await.unwrap_err();
        assert!(matches!(&err, Error::Forbidden { .. }), "{err}");
    }
    assert!(!fake.kinds().contains(&"item_marked_stale".to_string()));
    // The owner is a decider on their own feature.
    t.feature_act(key("ana"), Role::Viewer, None, &f, mark(vec![t1.clone()]))
        .await
        .unwrap();
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["light"]["stale"], json!([t1]));
}

#[tokio::test]
async fn the_owner_or_an_admin_raises_the_budget_and_nobody_lowers_it() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let raise = |items, max_depth| FeatureAct::Budget { items, max_depth };
    for role in [Role::Viewer, Role::Reviewer, Role::Triager] {
        let err = act(&t, role, &f, raise(Some(80), None)).await.unwrap_err();
        assert!(matches!(&err, Error::Forbidden { .. }), "{err}");
    }
    let done = act(&t, Role::Admin, &f, raise(Some(80), Some(5)))
        .await
        .unwrap();
    assert_eq!(done["kind"], "feature_budget_raised");
    {
        let core = t.0.core.lock().await;
        let b = &core.state.budgets[&f];
        // The feature root holds one slot of the 80.
        assert_eq!((b.items_left, b.max_depth), (79, 5));
    }
    // The owner may too, and the ceiling holds for everyone.
    t.feature_act(key("ana"), Role::Viewer, None, &f, raise(Some(90), None))
        .await
        .unwrap();
    for (a, want) in [
        (raise(Some(201), None), "over_ceiling"),
        (raise(None, Some(7)), "over_ceiling"),
        (raise(Some(89), None), "budget_not_raised"),
        (raise(None, Some(4)), "budget_not_raised"),
        (raise(Some(90), Some(5)), "no_change"),
    ] {
        assert_eq!(why(act(&t, Role::Admin, &f, a).await.unwrap_err()), want);
    }
    let err = act(&t, Role::Admin, &f, raise(None, None))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");
}

#[tokio::test]
async fn an_oversized_list_is_refused_before_the_fold_and_writes_nothing() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let v = version(&t, &f).await;
    let ids: Vec<ItemId> = (0..=100).map(|i| item(&format!("x{i}"))).collect();
    let refs: Vec<&ItemId> = ids.iter().collect();
    let before = fake.kinds().len();
    let err = act(&t, Role::OrgAdmin, &f, commit_affecting("D1", v, &refs))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");
    let stale = FeatureAct::Stale {
        items: ids.clone(),
        why: "w".into(),
    };
    let err = act(&t, Role::OrgAdmin, &f, stale).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");
    assert_eq!(fake.kinds().len(), before);
}

/// Feature `f` with a ruling and item `t1` under it, held by `w1`.
async fn held_by_w1(fake: &Fake) -> (Tracker<Fake>, ItemId, ItemId) {
    let (t, f, t1) = built(fake).await;
    assert_eq!(claim(&t, "w1").await["claimed"], true);
    (t, f, t1)
}

#[tokio::test]
async fn the_holder_proposes_as_itself_and_the_proposal_waits_for_a_decider() {
    let fake = Fake::default();
    let (t, f, t1) = held_by_w1(&fake).await;
    let before = version(&t, &f).await;
    let done = t
        .agent_propose(
            &agent("w1"),
            &t1,
            "Per segment".into(),
            "windows".into(),
            None,
            Vec::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        (done["proposal"].as_u64(), done["feature"].as_str()),
        (Some(1), Some(f.as_str()))
    );
    assert_eq!(fake.kinds().last().unwrap(), "ruling_proposed");
    let page = t.feature_get(&f).await.unwrap();
    let p = &page["proposals"][0];
    assert_eq!(p["by"], "w1");
    assert_eq!(
        p["source"],
        json!({"kind": "agent", "agent": "w1", "item": t1, "attempt": 1})
    );
    // Nothing is committed and the set did not move.
    assert_eq!(page["current"], json!([1]));
    assert_eq!(page["version"], before);
    assert_eq!(page["light"]["open_proposals"], json!([1]));
    // A decider accepts it as written, and the ruling names it.
    let v = version(&t, &f).await;
    act(&t, Role::OrgAdmin, &f, accept(1, v)).await.unwrap();
    assert_eq!(
        t.feature_get(&f).await.unwrap()["rulings"][1]["from_proposal"],
        1
    );
}

#[tokio::test]
async fn only_the_holder_of_an_item_under_a_feature_proposes() {
    let fake = Fake::default();
    let (t, _f, t1) = held_by_w1(&fake).await;
    let before = fake.kinds().len();
    let other = t
        .agent_propose(&agent("w2"), &t1, "T".into(), "x".into(), None, Vec::new())
        .await
        .unwrap_err();
    assert!(matches!(other, Error::NotHeld(_)), "{other}");
    seed_in_felix(&t, "a1").await;
    let free = claim(&t, "w3").await;
    assert_eq!(free["item"]["id"], "a1");
    let err = t
        .agent_propose(
            &agent("w3"),
            &item("a1"),
            "T".into(),
            "x".into(),
            None,
            Vec::new(),
        )
        .await
        .unwrap_err();
    assert_eq!(why(err), "not_under_a_feature");
    let err = t
        .agent_finding(&agent("w3"), &item("a1"), "x".into())
        .await
        .unwrap_err();
    assert_eq!(why(err), "not_under_a_feature");
    assert!(
        !fake.kinds()[before..]
            .iter()
            .any(|k| k == "ruling_proposed" || k == "thread_entry")
    );
}

#[tokio::test]
async fn an_agent_proposal_over_the_cap_or_the_size_writes_nothing() {
    let fake = Fake::default();
    let (t, f, t1) = held_by_w1(&fake).await;
    let w1 = agent("w1");
    for i in 1..=3 {
        t.agent_propose(&w1, &t1, format!("P{i}"), "x".into(), None, Vec::new())
            .await
            .unwrap();
    }
    let proposals = || {
        fake.kinds()
            .iter()
            .filter(|k| *k == "ruling_proposed")
            .count()
    };
    let err = t
        .agent_propose(&w1, &t1, "P4".into(), "x".into(), None, Vec::new())
        .await
        .unwrap_err();
    assert_eq!(why(err), "limit_reached");
    let long = "t".repeat(kbl_core::work::MAX_RULING_TITLE + 1);
    let err = t
        .agent_propose(&w1, &t1, long, "x".into(), None, Vec::new())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");
    let err = t
        .agent_propose(&w1, &t1, "T".into(), String::new(), None, Vec::new())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");
    assert_eq!(proposals(), 3);
    // A decider's reject frees a slot.
    let reject = FeatureAct::Reject {
        proposal: 1,
        reason: "no".into(),
    };
    act(&t, Role::OrgAdmin, &f, reject).await.unwrap();
    t.agent_propose(&w1, &t1, "P4".into(), "x".into(), None, Vec::new())
        .await
        .unwrap();
}

#[tokio::test]
async fn an_agent_proposal_has_secret_shapes_redacted() {
    let fake = Fake::default();
    let (t, f, t1) = held_by_w1(&fake).await;
    let secret = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
    let text = format!("use the token {secret} for it");
    t.agent_propose(&agent("w1"), &t1, "T".into(), text, None, Vec::new())
        .await
        .unwrap();
    let page = t.feature_get(&f).await.unwrap();
    let kept = page["proposals"][0]["text"].as_str().unwrap();
    assert!(
        !kept.contains(&secret) && kept.contains("[redacted]"),
        "{kept}"
    );
}

#[tokio::test]
async fn a_finding_is_left_by_the_holder_read_back_in_context_and_never_by_a_person() {
    let fake = Fake::default();
    let (t, f, t1) = held_by_w1(&fake).await;
    let w1 = agent("w1");
    let done = t
        .agent_finding(&w1, &t1, "D1 and the cache disagree".into())
        .await
        .unwrap();
    assert_eq!(done["n"], 1);
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["thread"][0]["kind"], "finding");
    assert_eq!(page["thread"][0]["by"], "w1");
    assert_eq!(
        page["thread"][0]["text"]["text"],
        "D1 and the cache disagree"
    );
    // It does not hold the light.
    assert_eq!(page["light"]["open_questions"], json!([]));
    // The holder reads it back with its context.
    let ctx = t.context_read(&w1, &t1).await.unwrap();
    assert_eq!(
        ctx["findings"][0]["text"]["text"],
        "D1 and the cache disagree"
    );
    // A person's token never writes one, whatever the role.
    let err = act(
        &t,
        Role::OrgAdmin,
        &f,
        FeatureAct::Thread {
            kind: ThreadKind::Finding,
            text: "x".into(),
            reply_to: None,
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(err, Error::Forbidden { .. }), "{err}");
    assert_eq!(page["thread"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn an_agent_cannot_commit_accept_or_reject_by_writing_the_records_itself() {
    let fake = Fake::default();
    let (t, f, t1) = held_by_w1(&fake).await;
    t.agent_propose(&agent("w1"), &t1, "T".into(), "x".into(), None, Vec::new())
        .await
        .unwrap();
    let v = version(&t, &f).await;
    let records = [
        WorkRecord::ProposalAccepted {
            item: f.clone(),
            p: 1,
            ruling: 2,
        },
        WorkRecord::ProposalRejected {
            item: f.clone(),
            p: 1,
            reason: "no".into(),
        },
        WorkRecord::RulingCommitted {
            edges: Vec::new(),
            item: f.clone(),
            n: 2,
            title: "D2".into(),
            text: "x".into(),
            supersedes: None,
            from_proposal: None,
            expected_version: v,
            affects: vec![],
        },
    ];
    let before = fake.kinds().len();
    for record in records {
        let mut core = t.0.core.lock().await;
        let err = t
            .append(&mut core, Actor::Agent, key("w1"), record)
            .await
            .unwrap_err();
        assert_eq!(why(err), "actor_not_allowed");
    }
    assert_eq!(fake.kinds().len(), before);
    assert_eq!(t.feature_get(&f).await.unwrap()["current"], json!([1]));
}

/// A feature on `github:o/r` with upstream issue `o/r#9`, one upstream
/// proposal (`P1`) and `leegh` mapped to `lee` by an admin.
async fn decidable(fake: &Fake) -> (Tracker<Fake>, ItemId) {
    let t = start(fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V30 })
        .await
        .unwrap();
    let new = NewFeature {
        title: "Retention windows".into(),
        source: "github".into(),
        repo: "o/r".into(),
        owner: key("ana"),
        upstream: Some("o/r#9".into()),
        items: None,
        max_depth: None,
    };
    let made = t
        .feature_create(key("gab"), Role::Triager, new)
        .await
        .unwrap();
    let f = ItemId::new(made["item"].as_str().unwrap()).unwrap();
    let source = Source::Upstream {
        source: "github".into(),
        repo: "o/r".into(),
        issue: "o/r#9".into(),
        comment: "7".into(),
        author: "lee".into(),
        url: "https://github.com/o/r/issues/9#issuecomment-7".into(),
        digest: ArtifactId::of(b"x").as_str().to_owned(),
        marked_by: "ana".into(),
    };
    let proposed = WorkRecord::RulingProposed {
        edges: Vec::new(),
        section: None,
        item: f.clone(),
        p: 0,
        title: "P1".into(),
        text: "from upstream".into(),
        source: Some(source),
    };
    t.ingest_record(key("ingest"), proposed).await.unwrap();
    let map = WorkRecord::LoginMapped {
        source: "github".into(),
        user_id: LEE_ID,
        login: "leegh".into(),
        person: key("lee"),
        proof: None,
    };
    t.person_record(key("ops"), map).await.unwrap();
    (t, f)
}

/// `leegh`'s numeric id upstream.
const LEE_ID: u64 = 4242;

fn command(f: &ItemId, comment: &str) -> kbl_core::work_fold::DecideCmd {
    kbl_core::work_fold::DecideCmd {
        item: f.clone(),
        comment: comment.into(),
        user_id: LEE_ID,
        login: "leegh".into(),
        p: 1,
        digest: kbl_core::work_fold::decide_digest("P1", "from upstream")[..16].into(),
        created_ms: now_ms() + 10_000,
        edited: false,
    }
}

#[tokio::test]
async fn a_decide_whose_reply_was_lost_still_ends_with_its_ruling_and_its_note() {
    let fake = Fake::default();
    let (t, f) = decidable(&fake).await;
    fake.lose_next_publish_reply(WORK_EVENTS);
    let err = t
        .ingest_decide(key("ingest"), None, None, command(&f, "900"), |_, _, _| {
            true
        })
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Felix(_)), "{err}");
    // The next call finishes the accept: the ruling, then the note with it.
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["rulings"][0]["by"], "lee", "{page}");
    assert_eq!(page["decides"][0]["comment"], "900");
    let kinds = fake.kinds();
    assert_eq!(
        kinds[kinds.len() - 3..],
        ["proposal_accepted", "ruling_committed", "decide_handled"]
    );
    // The retry of the same comment finds it handled.
    let again = t
        .ingest_decide(key("ingest"), None, None, command(&f, "900"), |_, _, _| {
            true
        })
        .await
        .unwrap();
    assert_eq!(again["outcome"], "seen");
    assert_eq!(fake.kinds().len(), kinds.len());
}

#[tokio::test]
async fn the_grant_is_asked_for_the_mapped_person_and_a_no_writes_only_a_note() {
    let fake = Fake::default();
    let (t, f) = decidable(&fake).await;
    let asked = std::sync::Mutex::new(Vec::new());
    let got = t
        .ingest_decide(key("ingest"), None, None, command(&f, "900"), |p, _, _| {
            asked.lock().unwrap().push(p.clone());
            false
        })
        .await
        .unwrap();
    assert_eq!(
        (got["outcome"].as_str(), got["why"].as_str()),
        (Some("refused"), Some("not_decider"))
    );
    assert_eq!(*asked.lock().unwrap(), [key("lee")]);
    assert_eq!(fake.kinds().last().unwrap(), "decide_handled");
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["rulings"], json!([]));
    assert_eq!(page["proposals"][0]["state"], json!("open"));
    // A worker tied to another source writes nothing about this feature.
    let err = t
        .ingest_decide(
            key("ingest"),
            Some("jira"),
            None,
            command(&f, "901"),
            |_, _, _| true,
        )
        .await
        .unwrap_err();
    assert_eq!(why(err), "wrong_source");
}

#[tokio::test]
async fn a_note_the_fold_refuses_cannot_take_the_ruling_with_it() {
    let fake = Fake::default();
    let (t, f) = decidable(&fake).await;
    fake.lose_next_publish_reply(WORK_EVENTS);
    let err = t
        .ingest_decide(key("ingest"), None, None, command(&f, "900"), |_, _, _| {
            true
        })
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Felix(_)), "{err}");
    // Only the accept is on the log. Before anyone finishes it, the person
    // maps the login away (another tracker's write), so the fold will not
    // take the note.
    fake.inject(&WorkLogged::new(
        now_ms(),
        key("lee"),
        Actor::Person,
        WorkRecord::LoginUnmapped {
            source: "github".into(),
            user_id: LEE_ID,
        },
    ));
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["rulings"][0]["by"], "lee", "{page}");
    assert_eq!(
        page["decides"],
        json!([]),
        "the note is lost, the ruling is not"
    );
    let core = t.0.core.lock().await;
    assert_eq!(core.state.features[&f].reserved(), None);
    assert!(core.unfinished.is_empty());
}

#[test]
fn a_proposal_with_a_section_is_bounded_like_one_without() {
    let proposal = |section: Option<String>| WorkRecord::RulingProposed {
        edges: Vec::new(),
        item: ItemId::new("f1").unwrap(),
        p: 1,
        title: "T".into(),
        text: "x".into(),
        source: None,
        section,
    };
    let max = kbl_core::work::MAX_SECTION;
    assert!(super::tools::check_sizes(&proposal(Some("a".repeat(max)))).is_ok());
    assert!(super::tools::check_sizes(&proposal(Some("a".repeat(max + 1)))).is_err());
    let mut long = proposal(None);
    if let WorkRecord::RulingProposed { title, .. } = &mut long {
        *title = "t".repeat(kbl_core::work::MAX_RULING_TITLE + 1);
    }
    assert!(super::tools::check_sizes(&long).is_err());
}

#[tokio::test]
async fn a_person_and_an_agent_propose_at_a_section_and_the_page_places_them() {
    let fake = Fake::default();
    let (t, f, t1) = held_by_w1(&fake).await;
    // A section is a format 31 field.
    t.person_record(
        key("gab"),
        WorkRecord::FormatRaised {
            to: kbl_core::work::FORMAT_V31,
        },
    )
    .await
    .unwrap();
    let at = |title: &str, section: Option<&str>| FeatureAct::Propose {
        edges: Vec::new(),
        title: title.into(),
        text: "x".into(),
        section: section.map(str::to_string),
    };
    act(&t, Role::Reviewer, &f, at("Windows", Some("retention")))
        .await
        .unwrap();
    act(&t, Role::Reviewer, &f, at("Nowhere", None))
        .await
        .unwrap();
    t.agent_propose(
        &agent("w1"),
        &t1,
        "Per segment".into(),
        "x".into(),
        Some("segments".into()),
        Vec::new(),
    )
    .await
    .unwrap();
    let page = t.feature_get(&f).await.unwrap();
    let sections: Vec<_> = page["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["section"].clone())
        .collect();
    assert_eq!(
        sections,
        [json!("retention"), json!(null), json!("segments")]
    );
    // An empty or oversized section is refused and writes nothing.
    let before = fake.kinds().len();
    assert!(
        act(&t, Role::Reviewer, &f, at("Empty", Some("")))
            .await
            .is_err()
    );
    let long = "a".repeat(kbl_core::work::MAX_SECTION + 1);
    assert!(
        act(&t, Role::Reviewer, &f, at("Long", Some(&long)))
            .await
            .is_err()
    );
    let agent_long = t
        .agent_propose(
            &agent("w1"),
            &t1,
            "Long".into(),
            "x".into(),
            Some(long),
            Vec::new(),
        )
        .await;
    assert!(agent_long.is_err());
    assert_eq!(fake.kinds().len(), before);
}

#[tokio::test]
async fn an_agents_proposed_links_carry_to_the_ruling_an_accept_commits() {
    let fake = Fake::default();
    let (t, f, t1) = held_by_w1(&fake).await;
    t.person_record(
        key("gab"),
        WorkRecord::FormatRaised {
            to: kbl_core::work::FORMAT_V61,
        },
    )
    .await
    .unwrap();
    let link = kbl_core::architecture::Edge {
        from: "app/ui".into(),
        to: "tracker/http".into(),
    };
    t.agent_propose(
        &agent("w1"),
        &t1,
        "The app reads the tracker".into(),
        "It shows the tracker's lines.".into(),
        None,
        vec![link.clone()],
    )
    .await
    .unwrap();
    let v = version(&t, &f).await;
    act(&t, Role::OrgAdmin, &f, accept(1, v)).await.unwrap();
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["proposals"][0]["edges"], json!([link]));
    assert_eq!(page["rulings"][1]["edges"], json!([link]));
    // An accept may commit other links than the proposal named.
    t.agent_propose(
        &agent("w1"),
        &t1,
        "Another".into(),
        "x".into(),
        None,
        vec![link.clone()],
    )
    .await
    .unwrap();
    let v = version(&t, &f).await;
    let mine = FeatureAct::Accept {
        edges: Some(Vec::new()),
        proposal: 2,
        expected_version: v,
        text: None,
        affects: vec![],
    };
    act(&t, Role::OrgAdmin, &f, mine).await.unwrap();
    let page = t.feature_get(&f).await.unwrap();
    assert!(page["rulings"][2].get("edges").is_none());
}
