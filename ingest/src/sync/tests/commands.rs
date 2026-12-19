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
        edges: Vec::new(),
        section: None,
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
    // command pages (up to 60 when behind), the baseline and check reads and
    // the few probes that find the watermark's page.
    let comment_reads = rig
        .gh
        .sent()
        .iter()
        .filter(|r| r.url.contains("/issues/9/comments?"))
        .count();
    assert!(
        comment_reads <= polls * (24 + 60 + 12) + 8,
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

const THREAD_10: &str = "/repos/GetFelix/felix/issues/10/comments?";

fn rulings_of(rig: &Rig, feature: &str) -> usize {
    rig.tracker.state().features[&id(feature)].rulings.len()
}

fn through_of(rig: &Rig, feature: &str) -> Option<u64> {
    rig.tracker.state().features[&id(feature)].commands_through
}

/// Feature f2, seeded by issue 10, with proposal 1 made from comment 7 like f1's.
fn f2(rig: &Rig) {
    super::features::feature(
        rig,
        "f2",
        "GetFelix/felix",
        "github",
        Some("GetFelix/felix#10"),
    );
    rig.tracker.tracker(WorkRecord::RulingProposed {
        edges: Vec::new(),
        section: None,
        item: id("f2"),
        p: 1,
        title: "P1".into(),
        text: "body one".into(),
        source: Some(Origin::Upstream {
            source: "github".into(),
            repo: "GetFelix/felix".into(),
            issue: "GetFelix/felix#10".into(),
            comment: "7".into(),
            author: "ana".into(),
            url: "https://github.com/GetFelix/felix/issues/10#issuecomment-7".into(),
            digest: kbl_core::artifact::ArtifactId::of(b"body one")
                .as_str()
                .to_owned(),
            marked_by: "ana".into(),
        }),
    });
}

#[tokio::test]
async fn junk_on_two_features_never_keeps_either_from_a_real_command() {
    let rig = proposed();
    f2(&rig);
    let ingest = rig.ingest(json!([admit_rule()]));
    mapped(&rig, &ingest).await;
    rig.tracker.grant("lee", true);
    // 1000 strangers each: together past the 2000 a shared memory held.
    // Comment ids are unique across a source, so the second thread has its own.
    let mut first = junk(2000, 1000);
    first.push(said(900_000, "leegh", &decide_line(1), DECIDE_AT));
    talk(&rig, first);
    let mut second = vec![said(7, "ana", "body one", "2027-01-15T07:00:00Z")];
    second.extend(junk(5000, 1000));
    second.push(said(900_001, "leegh", &decide_line(1), DECIDE_AT));
    rig.gh.on_paged("GET", THREAD_10, second);
    for _ in 0..8 {
        ingest.poll(false).await.unwrap();
    }
    for (f, last) in [("f1", 900_000), ("f2", 900_001)] {
        assert_eq!(rulings_of(&rig, f), 1, "{f}");
        assert_eq!(through_of(&rig, f), Some(last), "{f}");
    }
    // A restart forgets what was held; it loses nothing and sends nothing twice.
    rig.tracker.forget_saved();
    let relays = rig.tracker.relays();
    let again = rig.ingest(json!([admit_rule()]));
    for _ in 0..4 {
        again.poll(false).await.unwrap();
    }
    assert_eq!(rig.tracker.relays(), relays);
    assert_eq!(rulings_of(&rig, "f1") + rulings_of(&rig, "f2"), 2);
}

/// `n` comments of chatter, ids from `first`, none a command.
fn chatter(first: u64, n: u64) -> Vec<Value> {
    (0..n)
        .map(|i| said_by(first + i, "chat", 8000, "just talking", JUNK_AT))
        .collect()
}

#[tokio::test]
async fn a_comment_deleted_between_page_fetches_cannot_hide_the_command_at_a_page_edge() {
    let (rig, ingest) = decider().await;
    // The command is the first comment of the third page.
    let mut all = vec![said(7, "ana", "body one", "2027-01-15T07:00:00Z")];
    all.extend(chatter(100, 199));
    all.push(said(2000, "leegh", &decide_line(1), DECIDE_AT));
    all.extend(chatter(3000, 250));
    assert_eq!(all[200]["id"], 2000);
    // Comment 101 is deleted once the second page has been served: the
    // command slides into the page already read.
    let mut after = all.clone();
    after.remove(1);
    rig.gh
        .on_paged_then("GET", super::features::THREAD, all, 2, after);
    ingest.poll(false).await.unwrap();
    assert_eq!(rulings(&rig), 1);
    assert_eq!(through(&rig), Some(3249));
}

#[tokio::test]
async fn a_held_decide_keeps_later_ones_on_its_proposal_behind_it() {
    let (rig, ingest) = decider().await;
    // A second proposal, and a second decider (`ana`, account 1).
    rig.tracker.person(WorkRecord::RulingProposed {
        edges: Vec::new(),
        section: None,
        item: id("f1"),
        p: 2,
        title: "P2".into(),
        text: "body two".into(),
        source: None,
    });
    rig.tracker.person_as(
        "ana",
        WorkRecord::LoginChallenge {
            source: "github".into(),
            login: "ana".into(),
            digest: challenge_digest("code2"),
        },
    );
    thread(&rig, vec![said(51, "ana", "/kbl-link code2", LINK_AT)]);
    ingest.poll(false).await.unwrap();
    rig.tracker.grant("ana", true);
    // Lee's share of refusals is spent, so his valid command waits for room.
    let mut all: Vec<Value> = (0..30)
        .map(|i| said(1000 + i, "leegh", "/decide 1 0000000000000000", &at(i)))
        .collect();
    all.push(said(2000, "leegh", &decide_line(1), &at(40)));
    let two = format!("/decide 2 {}", &decide_digest("P2", "body two")[..16]);
    all.push(said(2001, "ana", &decide_line(1), &at(41)));
    all.push(said(2002, "ana", &two, &at(42)));
    talk(&rig, all);
    for _ in 0..12 {
        ingest.poll(false).await.unwrap();
    }
    // Ana's command on proposal 2 is not held up; her later one on proposal
    // 1 waits behind Lee's, which has not landed.
    let by = |rig: &Rig| -> Vec<(u32, String)> {
        let s = rig.tracker.state();
        let f = &s.features[&id("f1")];
        f.rulings
            .iter()
            .map(|r| (r.from_proposal.unwrap(), r.by.to_string()))
            .collect()
    };
    assert_eq!(by(&rig), [(2, "ana".to_owned())]);
    assert_eq!(through(&rig), Some(1999));
    // Room frees up: Lee's ruling lands first, then Ana's is a noted no-op.
    rig.tracker.advance(25 * 60 * 60 * 1000);
    ingest.poll(false).await.unwrap();
    assert_eq!(by(&rig), [(2, "ana".to_owned()), (1, "lee".to_owned())]);
    assert_eq!(through(&rig), Some(2002));
    assert!(matches!(
        notes(&rig).last(),
        Some(DecideOutcome::Refused {
            why: DecideWhy::AlreadyDecided,
            ..
        })
    ));
}

#[tokio::test]
async fn a_flood_at_ten_comments_a_second_still_reaches_a_later_command() {
    let (rig, ingest) = decider().await;
    // 12000 comments already behind the watermark's page, the command after
    // them, and then 3000 more before every poll: ten a second at one poll in
    // five minutes.
    let mut all = vec![said(7, "ana", "body one", "2027-01-15T07:00:00Z")];
    all.extend(junk(10_000, 12_000));
    all.push(said(900_000, "leegh", &decide_line(1), DECIDE_AT));
    let mut next = 1_000_000;
    let mut polls = 0;
    while rulings(&rig) == 0 {
        polls += 1;
        assert!(polls <= 12, "no ruling after {polls} polls");
        all.extend(junk(next, 3000));
        next += 3000;
        rig.gh.on_paged("GET", super::features::THREAD, all.clone());
        ingest.poll(false).await.unwrap();
    }
    assert!(polls > 2, "{polls}");
    // The pages one poll reads stay inside the poll's budget.
    let reads = rig
        .gh
        .sent()
        .iter()
        .filter(|r| r.url.contains("/issues/9/comments?"))
        .count();
    assert!(reads <= polls * 330, "{reads} reads in {polls} polls");
}

#[tokio::test]
async fn a_poll_spends_a_fixed_number_of_comment_pages_and_every_flooded_feature_gets_its_turn() {
    let rig = featured_rig();
    super::features::many_features(&rig, "fz", "GetFelix/felix", 30);
    for n in 1..=30 {
        rig.gh.on_paged(
            "GET",
            &format!("/repos/GetFelix/felix/issues/{n}/comments?"),
            junk(10_000, 3000),
        );
    }
    let ingest = rig.ingest(json!([admit_rule()]));
    let reads = |rig: &Rig| {
        rig.gh
            .sent()
            .iter()
            .filter(|r| r.url.contains("/comments?per_page"))
            .count()
    };
    ingest.poll(false).await.unwrap();
    // The budget is 300 pages; the visit that crosses it may finish.
    assert!(reads(&rig) <= 300 + 100, "{}", reads(&rig));
    for _ in 0..12 {
        ingest.poll(false).await.unwrap();
    }
    for n in 1..=30 {
        let own = rig
            .gh
            .sent()
            .iter()
            .filter(|r| r.url.contains(&format!("/issues/{n}/comments?")))
            .count();
        assert!(own > 0, "feature {n} was never read");
    }
}

#[tokio::test]
async fn a_thread_of_three_pages_with_githubs_headers_is_read_whole() {
    let (rig, ingest) = decider().await;
    // Three pages: GitHub names no `last` on the third. Proposals are marked
    // on each page and the `/decide` is on the third.
    let mut all = vec![said(7, "ana", "body one", "2027-01-15T07:00:00Z")];
    all.extend(chatter(100, 249));
    all[10] = super::features::comment(109, "lee", "First idea", 1);
    all[120] = super::features::comment(219, "lee", "Second idea", 1);
    all[230] = super::features::comment(329, "lee", "Third idea", 1);
    all[225] = said(324, "leegh", &decide_line(1), DECIDE_AT);
    assert_eq!(all.len(), 250);
    thread(&rig, all);
    ingest.poll(false).await.unwrap();
    assert_eq!(super::features::proposals(&rig, "f1").len(), 4);
    assert_eq!(rulings(&rig), 1);
    assert!(through(&rig).is_some_and(|t| t >= 324));
}

/// A thread of 20000 comments with a `/decide` at the end, and a deleter
/// who removes a comment near the start once the walk is `offset` pages past
/// its start (or, with None, at page 150) in every poll. Returns the polls it
/// took for the command to commit.
async fn deleted_every_poll(offset: Option<usize>) -> usize {
    let (rig, ingest) = decider().await;
    let mut all = vec![said(7, "ana", "body one", "2027-01-15T07:00:00Z")];
    all.extend(junk(10_000, 20_000));
    all.push(said(900_000, "leegh", &decide_line(1), DECIDE_AT));
    let mut polls = 0;
    while rulings(&rig) == 0 {
        polls += 1;
        assert!(polls <= 60, "no ruling after {polls} polls");
        let at = through(&rig)
            .filter(|&t| t >= 10_000)
            .map_or(0, |t| t - 9_999);
        let trigger = offset.map_or(150, |o| (at as usize / 100 + 1 + o).max(25));
        let mut after = all.clone();
        after.remove(1);
        rig.gh
            .on_paged_then("GET", super::features::THREAD, all.clone(), trigger, after);
        ingest.poll(false).await.unwrap();
    }
    polls
}

#[tokio::test]
async fn a_deleter_who_deletes_every_poll_cannot_stop_a_command_far_past_the_watermark() {
    // Late in the walk: the pages before the deletion still count.
    assert!(deleted_every_poll(Some(18)).await > 3);
    // Early: before the first check, so the walk starts over after it.
    assert!(deleted_every_poll(Some(0)).await > 3);
    // At a fixed page, wherever the walk starts.
    assert!(deleted_every_poll(None).await > 3);
}

#[tokio::test]
async fn commands_are_not_read_unless_the_worker_is_set_to() {
    let rig = proposed();
    let ingest = rig.ingest_decide(false);
    rig.tracker.person_as(
        "lee",
        WorkRecord::LoginChallenge {
            source: "github".into(),
            login: "leegh".into(),
            digest: challenge_digest("code1"),
        },
    );
    rig.tracker.grant("lee", true);
    talk(
        &rig,
        vec![
            said(50, "LeeGH", "/kbl-link code1", LINK_AT),
            said(900, "leegh", &decide_line(1), DECIDE_AT),
        ],
    );
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.relays(), 0);
    assert!(rig.tracker.state().login_map("github", LEE_ID).is_none());
    assert_eq!(rulings(&rig), 0);
    assert!(through(&rig).is_none());
    // Proposals still sync, and the default config leaves commands off.
    assert!(!super::config(json!([admit_rule()])).decide_commands);
    // Set on, the same thread maps the login and commits.
    let on = rig.ingest_decide(true);
    for _ in 0..3 {
        on.poll(false).await.unwrap();
    }
    assert_eq!(rulings(&rig), 1);
}
