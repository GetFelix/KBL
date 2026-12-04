//! `/decide` and the login proof, read from a feature's issue thread. Ingest
//! only relays what a comment says about itself; each test pins one way a
//! comment could commit a ruling it should not, or commit it twice
//! (docs/design/feature-spaces.md#upstream).

use kbl_core::work::{DecideOutcome, DecideWhy, Source as Origin, WorkRecord};
use kbl_core::work_fold::{challenge_digest, decide_digest};

use super::features::{comment, f1, featured_rig, id, proposals, thread};
use super::*;
use crate::sync::features::{Command, command_of};

const POST: &str = "/repos/GetFelix/felix/issues/9/comments";
/// The Fake tracker's clock reads 08:00:00 at its first record.
const LINK_AT: &str = "2027-01-15T08:00:30Z";
const DECIDE_AT: &str = "2027-01-15T08:01:00Z";

/// A comment that was written at `at` and never edited.
fn said(id: u64, author: &str, body: &str, at: &str) -> Value {
    let mut c = comment(id, author, body, 0);
    c["created_at"] = json!(at);
    c["updated_at"] = json!(at);
    c
}

/// The thread: the comment proposal 1 was made from, unchanged, then `rest`.
fn talk(rig: &Rig, rest: Vec<Value>) {
    let mut all = vec![said(7, "ana", "body one", "2027-01-15T07:00:00Z")];
    all.extend(rest);
    thread(rig, all);
}

fn digest() -> String {
    decide_digest("P1", "body one")[..16].to_owned()
}

fn decide_line(p: u32) -> String {
    format!("/decide {p} {}", digest())
}

/// Feature f1 with upstream proposal 1 (title `P1`, text `body one`) and the
/// write-back post taken by GitHub.
fn proposed() -> Rig {
    let rig = featured_rig();
    f1(&rig);
    rig.tracker.tracker(WorkRecord::RulingProposed {
        item: id("f1"),
        p: 1,
        title: "P1".into(),
        text: "body one".into(),
        source: Some(Origin::Upstream {
            source: "github".into(),
            repo: "GetFelix/felix".into(),
            issue: "GetFelix/felix#9".into(),
            comment: "7".into(),
            author: "ana".into(),
            url: "https://github.com/GetFelix/felix/issues/9#issuecomment-7".into(),
            digest: kbl_core::artifact::ArtifactId::of(b"body one")
                .as_str()
                .to_owned(),
            marked_by: "ana".into(),
        }),
    });
    let mut created =
        ok(json!({ "html_url": "https://github.com/GetFelix/felix/issues/9#issuecomment-900" }));
    created.status = 201;
    rig.gh.on("POST", POST, created);
    rig
}

/// `lee` maps `leegh`: the challenge, then the comment from that login.
async fn mapped(rig: &Rig, ingest: &Ingest<Github<Script>, Fake>) {
    rig.tracker.person_as(
        "lee",
        WorkRecord::LoginChallenge {
            source: "github".into(),
            login: "leegh".into(),
            digest: challenge_digest("code1"),
        },
    );
    thread(rig, vec![said(50, "LeeGH", "/kbl-link code1", LINK_AT)]);
    ingest.poll(false).await.unwrap();
    let s = rig.tracker.state();
    assert_eq!(
        s.login_map("github", "leegh").unwrap().person.as_str(),
        "lee"
    );
}

fn rulings(rig: &Rig) -> usize {
    rig.tracker.state().features[&id("f1")].rulings.len()
}

fn notes(rig: &Rig) -> Vec<DecideOutcome> {
    (rig.tracker.state().features[&id("f1")].decides.iter())
        .map(|d| d.outcome.clone())
        .collect()
}

fn refused(why: DecideWhy) -> bool {
    matches!(why, _)
}

#[tokio::test]
async fn a_mapped_deciders_comment_commits_the_proposal_once() {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    mapped(&rig, &ingest).await;
    rig.tracker.grant("lee", true);
    talk(&rig, vec![said(900, "leegh", &decide_line(1), DECIDE_AT)]);
    ingest.poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 1);
    let s = rig.tracker.state();
    let r = &s.features[&id("f1")].rulings[0];
    assert_eq!(
        (r.by.as_str(), r.via.as_deref(), r.text.as_str()),
        ("lee", Some("900"), "body one")
    );
    // The outcome goes back upstream through the write-back path, on the next poll.
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("writeback_posted"), 1);
    // A restart that lost its saved state and a second worker.
    rig.tracker.forget_saved();
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 1);
    assert_eq!(rig.tracker.count("decide_handled"), 1);
}

#[tokio::test]
async fn a_login_nobody_mapped_leaves_a_refusal_and_no_ruling() {
    let rig = proposed();
    rig.tracker.grant("lee", true);
    talk(&rig, vec![said(900, "mallory", &decide_line(1), DECIDE_AT)]);
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 0);
    assert_eq!(
        notes(&rig),
        [DecideOutcome::Refused {
            why: DecideWhy::Unmapped,
            person: None
        }]
    );
    assert_eq!(
        proposals(&rig, "f1")[0].state,
        kbl_core::work_fold::ProposalState::Open
    );
}

#[tokio::test]
async fn a_mapped_person_without_the_grant_or_who_lost_it_commits_nothing() {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    mapped(&rig, &ingest).await;
    // Never granted, then granted and revoked: the grant is read per command.
    talk(&rig, vec![said(900, "leegh", &decide_line(1), DECIDE_AT)]);
    ingest.poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 0);
    rig.tracker.grant("lee", true);
    rig.tracker.grant("lee", false);
    talk(
        &rig,
        vec![
            said(900, "leegh", &decide_line(1), DECIDE_AT),
            said(901, "leegh", &decide_line(1), "2027-01-15T08:01:10Z"),
        ],
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 0);
    let why: Vec<_> = notes(&rig)
        .into_iter()
        .map(|o| {
            matches!(
                o,
                DecideOutcome::Refused {
                    why: DecideWhy::NotDecider,
                    ..
                }
            )
        })
        .collect();
    assert_eq!(why, [true, true]);
}

#[tokio::test]
async fn a_wrong_digest_a_wrong_number_or_an_edited_command_commits_nothing() {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    mapped(&rig, &ingest).await;
    rig.tracker.grant("lee", true);
    let other = decide_digest("P1", "other text")[..16].to_owned();
    let mut edited = said(903, "leegh", &decide_line(1), DECIDE_AT);
    edited["updated_at"] = json!("2027-01-15T08:05:00Z");
    talk(
        &rig,
        vec![
            said(900, "leegh", &format!("/decide 1 {other}"), DECIDE_AT),
            said(901, "leegh", &decide_line(4), DECIDE_AT),
            said(902, "leegh", "/decide one two three", DECIDE_AT),
            edited,
        ],
    );
    ingest.poll(false).await.unwrap();
    let whys: Vec<DecideWhy> = notes(&rig)
        .into_iter()
        .filter_map(|o| match o {
            DecideOutcome::Refused { why, .. } => Some(why),
            DecideOutcome::Committed { .. } => None,
        })
        .collect();
    assert_eq!(
        whys,
        [
            DecideWhy::DigestMismatch,
            DecideWhy::UnknownProposal,
            DecideWhy::BadCommand,
            DecideWhy::EditedCommand
        ]
    );
    assert_eq!(rulings(&rig), 0);
    // A command edited after it was first read does not count either: only
    // the version ingest first saw was handled, whatever it says now.
    talk(&rig, vec![said(904, "leegh", &decide_line(1), DECIDE_AT)]);
    ingest.poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 1);
    let mut later = said(904, "leegh", "/decide 1 0000000000000000", DECIDE_AT);
    later["updated_at"] = json!("2027-01-15T09:00:00Z");
    talk(&rig, vec![later]);
    ingest.poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 1);
    let _ = refused;
}

#[tokio::test]
async fn a_proposal_whose_comment_was_edited_cannot_be_decided() {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    mapped(&rig, &ingest).await;
    rig.tracker.grant("lee", true);
    // The proposal's own comment, edited since ingest read it.
    thread(
        &rig,
        vec![
            said(7, "ana", "something else now", "2027-01-15T07:00:00Z"),
            said(900, "leegh", &decide_line(1), DECIDE_AT),
        ],
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 0);
    assert!(notes(&rig).iter().any(|o| matches!(
        o,
        DecideOutcome::Refused {
            why: DecideWhy::SourceChanged,
            ..
        }
    )));
}

#[tokio::test]
async fn a_second_command_on_a_decided_proposal_is_a_noted_no_op() {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    mapped(&rig, &ingest).await;
    rig.tracker.grant("lee", true);
    talk(
        &rig,
        vec![
            said(900, "leegh", &decide_line(1), DECIDE_AT),
            said(901, "leegh", &decide_line(1), "2027-01-15T08:01:10Z"),
        ],
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 1);
    assert!(matches!(
        notes(&rig)[1],
        DecideOutcome::Refused {
            why: DecideWhy::AlreadyDecided,
            ..
        }
    ));
}

#[tokio::test]
async fn a_login_code_from_the_wrong_login_or_after_an_edit_maps_nothing() {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    rig.tracker.person_as(
        "lee",
        WorkRecord::LoginChallenge {
            source: "github".into(),
            login: "leegh".into(),
            digest: challenge_digest("code1"),
        },
    );
    let mut edited = said(50, "leegh", "/kbl-link code1", LINK_AT);
    edited["updated_at"] = json!("2027-01-15T08:09:00Z");
    thread(
        &rig,
        vec![
            // Not the login the challenge names, so it is never even relayed.
            said(49, "mallory", "/kbl-link code1", LINK_AT),
            edited,
            said(51, "leegh", "/kbl-link wrong", LINK_AT),
        ],
    );
    ingest.poll(false).await.unwrap();
    assert!(rig.tracker.state().logins.is_empty());
    assert_eq!(rig.tracker.relays(), 2);
}

#[tokio::test]
async fn a_comment_that_only_mentions_a_command_is_not_one() {
    for body in [
        "> /decide 1 abcdabcdabcdabcd",
        "see /decide 1 abcdabcdabcdabcd",
        "thanks\n/decide 1 abcdabcdabcdabcd",
        "    /decide1 abcdabcdabcdabcd",
        "/decider 1 abcdabcdabcdabcd",
        "/kbl-link",
        "/kbl-link a b",
    ] {
        assert_eq!(command_of(body), None, "{body:?}");
    }
    assert_eq!(
        command_of("  /decide 12 ABCDabcdabcdabcd  "),
        Some(Command::Decide {
            proposal: 12,
            digest: "abcdabcdabcdabcd".into()
        })
    );
    assert_eq!(
        command_of("/decide x y"),
        Some(Command::Decide {
            proposal: 0,
            digest: String::new()
        })
    );
    assert_eq!(
        command_of("/kbl-link c0de"),
        Some(Command::Link {
            code: "c0de".into()
        })
    );
}

#[tokio::test]
async fn commands_are_relayed_in_bounded_numbers_and_a_full_feature_is_not_asked_again() {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    let strangers: Vec<Value> = (0..40)
        .map(|i| said(1000 + i, &format!("s{i}"), &decide_line(1), DECIDE_AT))
        .collect();
    thread(&rig, strangers);
    ingest.poll(false).await.unwrap();
    // At most 5 for the feature in one poll.
    assert_eq!(rig.tracker.relays(), 5);
    for _ in 0..20 {
        ingest.poll(false).await.unwrap();
    }
    // The tracker keeps notes for 20 strangers and no more.
    assert_eq!(notes(&rig).len(), kbl_core::work::MAX_UNMAPPED_DECIDES);
    let sent = rig.tracker.relays();
    for _ in 0..3 {
        ingest.poll(false).await.unwrap();
    }
    // The comments past the cap were told "full" once and are left alone.
    assert!(
        rig.tracker.relays() <= sent + 5,
        "{} then {}",
        sent,
        rig.tracker.relays()
    );
    let after = rig.tracker.relays();
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.relays(), after);
}

#[tokio::test]
async fn a_command_is_never_a_proposal() {
    let rig = proposed();
    let mut c = said(900, "leegh", &decide_line(1), DECIDE_AT);
    c["reactions"] = json!({ "rocket": 1 });
    thread(&rig, vec![c]);
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(proposals(&rig, "f1").len(), 1);
}

#[tokio::test]
async fn nothing_but_the_write_back_is_written_upstream() {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    mapped(&rig, &ingest).await;
    rig.tracker.grant("lee", true);
    talk(&rig, vec![said(900, "leegh", &decide_line(1), DECIDE_AT)]);
    ingest.poll(false).await.unwrap();
    let writes = rig.gh.writes();
    assert!(
        writes
            .iter()
            .all(|w| w.starts_with("POST") && w.ends_with("/issues/9/comments")),
        "{writes:?}"
    );
}
