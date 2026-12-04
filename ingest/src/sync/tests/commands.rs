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

/// `leegh`'s account id upstream. A login is only a name.
const LEE_ID: u64 = 4242;

fn uid(login: &str) -> u64 {
    match login.to_ascii_lowercase().as_str() {
        "leegh" => LEE_ID,
        "ana" => 1,
        "mallory" => 666,
        _ => 90_000,
    }
}

/// A comment that was written at `at` and never edited.
fn said(id: u64, author: &str, body: &str, at: &str) -> Value {
    said_by(id, author, uid(author), body, at)
}

fn said_by(id: u64, author: &str, user_id: u64, body: &str, at: &str) -> Value {
    let mut c = comment(id, author, body, 0);
    c["user"]["id"] = json!(user_id);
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
        s.login_map("github", LEE_ID).unwrap().person.as_str(),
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
async fn a_login_nobody_mapped_leaves_no_ruling_and_no_note() {
    let rig = proposed();
    rig.tracker.grant("lee", true);
    talk(&rig, vec![said(900, "mallory", &decide_line(1), DECIDE_AT)]);
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 0);
    // Dropped before it is relayed: no request, no note.
    assert_eq!(rig.tracker.relays(), 0);
    assert!(notes(&rig).is_empty());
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
    edited["updated_at"] = json!("2027-01-15T08:01:30Z");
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
    talk(
        &rig,
        vec![said(904, "leegh", &decide_line(1), "2027-01-15T08:01:35Z")],
    );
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

/// `n` seconds past 08:00:30, after the mapping and the proposal.
fn at(n: u64) -> String {
    let n = n + 30;
    format!("2027-01-15T08:{:02}:{:02}Z", n / 60 % 60, n % 60)
}

/// When the junk was posted: after the mapping, before the real command.
const JUNK_AT: &str = "2027-01-15T08:00:40Z";

#[tokio::test]
async fn commands_from_a_mapped_decider_are_relayed_in_bounded_numbers() {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    mapped(&rig, &ingest).await;
    rig.tracker.grant("lee", true);
    let before = rig.tracker.relays();
    let own: Vec<Value> = (0..40)
        .map(|i| said(1000 + i, "leegh", &decide_line(1), &at(i)))
        .collect();
    talk(&rig, own);
    ingest.poll(false).await.unwrap();
    // At most 5 for the feature in one poll, and the watermark waits for the sixth.
    assert_eq!(rig.tracker.relays() - before, 5);
    assert_eq!(through(&rig), Some(1004));
    for _ in 0..20 {
        ingest.poll(false).await.unwrap();
    }
    // One commit, then refusals up to the day's share, then notes saying so,
    // then nothing.
    let all = notes(&rig);
    assert!(matches!(all[0], DecideOutcome::Committed { .. }));
    let refused_notes = all
        .iter()
        .filter(|o| {
            matches!(
                o,
                DecideOutcome::Refused { why, .. } if *why != DecideWhy::RateLimited
            )
        })
        .count();
    let limited = all.len() - 1 - refused_notes;
    assert_eq!(refused_notes, kbl_core::work::MAX_REFUSED_PER_USER);
    assert_eq!(limited, kbl_core::work::MAX_LIMITED_NOTES);
    // The rest wait for the window, and each poll asks once for all of them:
    // an account a cap turned away is not asked about twice in a poll.
    let (sent, written) = (rig.tracker.relays(), all.len());
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.relays(), sent + 1);
    assert_eq!(notes(&rig).len(), written);
}

#[tokio::test]
async fn commands_from_unmapped_accounts_are_dropped_before_any_count_or_note() {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    let strangers: Vec<Value> = (0..40)
        .map(|i| {
            said_by(
                1000 + i,
                &format!("s{i}"),
                5000 + i,
                &decide_line(1),
                JUNK_AT,
            )
        })
        .collect();
    thread(&rig, strangers);
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.relays(), 0);
    assert!(notes(&rig).is_empty());
}

/// `n` comments from accounts nobody mapped, ids from `first`.
fn junk(first: u64, n: u64) -> Vec<Value> {
    (0..n)
        .map(|i| {
            said_by(
                first + i,
                &format!("j{i}"),
                7000 + i,
                &decide_line(1),
                JUNK_AT,
            )
        })
        .collect()
}

fn through(rig: &Rig) -> Option<u64> {
    rig.tracker.state().features[&id("f1")].commands_through
}

#[tokio::test]
async fn editing_two_thousand_old_comments_cannot_freeze_the_watermark() {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    mapped(&rig, &ingest).await;
    rig.tracker.grant("lee", true);
    let mut all = vec![said(7, "ana", "body one", "2027-01-15T07:00:00Z")];
    all.extend(junk(2000, 2000));
    thread(&rig, all.clone());
    let before = rig.tracker.relays();
    // Each poll reads a bounded number of pages, so passing 2000 takes a few.
    for _ in 0..12 {
        ingest.poll(false).await.unwrap();
        if through(&rig) == Some(3999) {
            break;
        }
    }
    assert_eq!(through(&rig), Some(3999));
    assert_eq!(rig.tracker.relays(), before);
    // The attacker edits every one of them, and the real command follows.
    for c in &mut all {
        c["updated_at"] = json!("2027-01-15T08:30:00Z");
    }
    all.push(said(900_000, "leegh", &decide_line(1), DECIDE_AT));
    thread(&rig, all);
    ingest.poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 1);
    assert_eq!(through(&rig), Some(900_000));
    // A restart loses the saved state and the in-memory cache and sends nothing again.
    rig.tracker.forget_saved();
    let relays = rig.tracker.relays();
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(rig.tracker.relays(), relays);
    assert_eq!(rulings(&rig), 1);
}

#[tokio::test]
async fn a_flood_longer_than_one_polls_pages_still_reaches_a_later_command() {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    mapped(&rig, &ingest).await;
    rig.tracker.grant("lee", true);
    let mut all = vec![said(7, "ana", "body one", "2027-01-15T07:00:00Z")];
    // 3500 comments are 35 pages: more than a poll reads after the watermark.
    all.extend(junk(2000, 3500));
    all.push(said(900_000, "leegh", &decide_line(1), DECIDE_AT));
    thread(&rig, all);
    let mut polls = 0;
    while rulings(&rig) == 0 {
        polls += 1;
        assert!(polls <= 12, "no ruling after {polls} polls");
        ingest.poll(false).await.unwrap();
    }
    assert!(polls > 1, "one poll cannot read that far");
    // No poll read more than the bound: the proposals' own listing, the
    // command pages and the few probes that find the watermark's page.
    let comment_reads = rig
        .gh
        .sent()
        .iter()
        .filter(|r| r.url.contains("/issues/9/comments?"))
        .count();
    assert!(
        comment_reads <= polls * (20 + 10 + 8) + 4,
        "{comment_reads}"
    );
}

#[tokio::test]
async fn a_restart_between_the_junk_and_the_real_command_loses_neither() {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    mapped(&rig, &ingest).await;
    rig.tracker.grant("lee", true);
    let junk: Vec<Value> = (0..30)
        .map(|i| {
            said_by(
                2000 + i,
                &format!("j{i}"),
                7000 + i,
                &decide_line(1),
                JUNK_AT,
            )
        })
        .collect();
    talk(&rig, junk.clone());
    ingest.poll(false).await.unwrap();
    let relays = rig.tracker.relays();
    drop(ingest);
    // The worker restarts; the real command arrives after.
    let mut now = junk;
    now.push(said(900_000, "leegh", &decide_line(1), DECIDE_AT));
    talk(&rig, now);
    rig.ingest(json!([admit_rule()])).poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 1);
    assert_eq!(rig.tracker.relays(), relays + 1);
}

#[tokio::test]
async fn a_new_account_with_a_mapped_accounts_old_login_is_not_that_person() {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    mapped(&rig, &ingest).await;
    rig.tracker.grant("lee", true);
    // Lee's account (4242) renamed; a new account (31337) now holds `leegh`.
    talk(
        &rig,
        vec![said_by(900, "leegh", 31_337, &decide_line(1), DECIDE_AT)],
    );
    let before = rig.tracker.relays();
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.relays(), before);
    assert_eq!(rulings(&rig), 0);
    // The renamed account still commits under its new login.
    talk(
        &rig,
        vec![said_by(
            901,
            "lee-renamed",
            LEE_ID,
            &decide_line(1),
            DECIDE_AT,
        )],
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 1);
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

/// Feature f1 where `leegh` is mapped and may decide, and the thread holds
/// only the comments given.
async fn decider() -> (Rig, Ingest<Github<Script>, Fake>) {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    mapped(&rig, &ingest).await;
    rig.tracker.grant("lee", true);
    (rig, ingest)
}

fn answer(outcome: &str, why: Option<&str>) -> Result<crate::tracker_api::Relayed, &'static str> {
    Ok(crate::tracker_api::Relayed {
        outcome: outcome.into(),
        why: why.map(str::to_owned),
    })
}

#[tokio::test]
async fn a_refusal_about_the_request_or_a_lost_reply_holds_the_command_until_it_lands() {
    for reply in [
        answer("error", Some("source_closed")),
        answer("error", Some("needs_org_log")),
        answer("error", Some("lost")),
        answer("error", Some("a_reason_nobody_knew")),
        answer("unsupported", None),
        Err("the tracker answered 502"),
    ] {
        let (rig, ingest) = decider().await;
        talk(&rig, vec![said(900, "leegh", &decide_line(1), DECIDE_AT)]);
        rig.tracker.reply_next(reply.clone());
        // The first try fails or is refused for a reason that says nothing
        // about the comment: it is neither noted nor passed.
        let _ = ingest.poll(false).await;
        assert_eq!(rulings(&rig), 0, "{reply:?}");
        assert!(notes(&rig).is_empty(), "{reply:?}");
        assert!(through(&rig).is_none_or(|t| t < 900), "{reply:?}");
        ingest.poll(false).await.unwrap();
        assert_eq!(rulings(&rig), 1, "{reply:?}");
        assert_eq!(through(&rig), Some(900));
    }
}

#[tokio::test]
async fn a_command_held_for_a_cap_commits_when_the_window_frees_room() {
    let (rig, ingest) = decider().await;
    // 10 refusals fill the account's share, 20 more get the note that says so.
    let mut bad: Vec<Value> = (0..30)
        .map(|i| said(1000 + i, "leegh", "/decide 1 0000000000000000", &at(i)))
        .collect();
    bad.push(said(2000, "leegh", &decide_line(1), &at(40)));
    talk(&rig, bad);
    for _ in 0..12 {
        ingest.poll(false).await.unwrap();
    }
    assert_eq!(rulings(&rig), 0);
    // The command is pending: no note, and the watermark waits at it.
    assert_eq!(notes(&rig).len(), 30);
    assert_eq!(through(&rig), Some(1999));
    // Retried every poll, and never counted as handled.
    ingest.poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 0);
    rig.tracker.advance(25 * 60 * 60 * 1000);
    ingest.poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 1);
    assert_eq!(through(&rig), Some(2000));
}

#[tokio::test]
async fn a_valid_command_during_a_cap_gets_a_note_when_the_cap_has_room_for_one() {
    let (rig, ingest) = decider().await;
    let mut bad: Vec<Value> = (0..10)
        .map(|i| said(1000 + i, "leegh", "/decide 1 0000000000000000", &at(i)))
        .collect();
    bad.push(said(2000, "leegh", &decide_line(1), &at(40)));
    talk(&rig, bad);
    for _ in 0..6 {
        ingest.poll(false).await.unwrap();
    }
    assert_eq!(rulings(&rig), 0);
    let all = notes(&rig);
    assert!(matches!(
        all.last(),
        Some(DecideOutcome::Refused {
            why: DecideWhy::RateLimited,
            ..
        })
    ));
    assert_eq!(through(&rig), Some(2000));
}

#[tokio::test]
async fn a_command_from_an_account_mapped_after_the_listing_still_commits() {
    let (rig, ingest) = decider().await;
    // The listing this poll starts from is older than the mapping.
    rig.tracker.hide_mappings(true);
    talk(&rig, vec![said(900, "leegh", &decide_line(1), DECIDE_AT)]);
    ingest.poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 0);
    assert!(through(&rig).is_none_or(|t| t < 900));
    // The next poll's listing has the mapping.
    rig.tracker.hide_mappings(false);
    ingest.poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 1);
    assert_eq!(through(&rig), Some(900));
    // A stranger is dropped for good on the second sight.
    rig.tracker.hide_mappings(false);
    talk(
        &rig,
        vec![
            said(900, "leegh", &decide_line(1), DECIDE_AT),
            said_by(901, "s", 5000, &decide_line(1), DECIDE_AT),
        ],
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(through(&rig), Some(900));
    ingest.poll(false).await.unwrap();
    assert_eq!(through(&rig), Some(901));
}

#[tokio::test]
async fn a_login_code_posted_after_the_listing_is_read_again() {
    let rig = proposed();
    let ingest = rig.ingest(json!([admit_rule()]));
    // The code comment is on the thread, but the challenge it answers is not
    // in this poll's listing.
    thread(&rig, vec![said(50, "LeeGH", "/kbl-link code1", LINK_AT)]);
    ingest.poll(false).await.unwrap();
    assert!(through(&rig).is_none_or(|t| t < 50));
    rig.tracker.person_as(
        "lee",
        WorkRecord::LoginChallenge {
            source: "github".into(),
            login: "leegh".into(),
            digest: challenge_digest("code1"),
        },
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(through(&rig), Some(50));
}
