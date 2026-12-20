//! A retro through the tracker: repeated failures on a repo open one retro
//! item, its holder reads the signals by reference but never a holdout's
//! text, and a person's accept of its rules proposal is the rules the next
//! claim carries.

use kbl_core::content::Content;
use kbl_core::work::{
    CheckResult, CheckRun, Holdout, PrChecks, PrPhase, PrReview, PrSnapshot, RetroChange, Target,
};

use super::*;
use crate::tracker::selection::Filter;

const PR: &str = "GetFelix/felix#a1";
const SECRET: &str = "Kill the broker mid-append; the offset is never reused";

fn felix() -> Target {
    Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    }
}

/// w1 opens a request for a1 with one holdout scenario on the root, CI settles
/// green, w1 finishes, and w3 claims the verify item a1 opens.
async fn verifying(t: &Tracker<Fake>) -> ItemId {
    seed_in_felix(t, "a1").await;
    claim(t, "w1").await;
    t.progress(
        &agent("w1"),
        &item("a1"),
        Content::Text("fixed".into()),
        None,
        Some(PR.into()),
    )
    .await
    .unwrap();
    t.person_record(
        key("gab"),
        WorkRecord::ScenariosSet {
            item: item("a1"),
            scenarios: vec![Holdout {
                name: "broker".into(),
                text: SECRET.into(),
            }],
        },
    )
    .await
    .unwrap();
    t.ingest_record(
        key("ingest-gh"),
        WorkRecord::CheckEvidence {
            item: item("a1"),
            pr: PR.into(),
            head: "abc123".into(),
            checks: vec![CheckRun {
                name: "test".into(),
                result: CheckResult::Passed,
                url: String::new(),
            }],
        },
    )
    .await
    .unwrap();
    t.ingest_record(
        key("ingest-gh"),
        WorkRecord::PrStatus {
            item: item("a1"),
            status: PrSnapshot {
                pr: PR.into(),
                phase: PrPhase::Open,
                review: PrReview::Unreviewed,
                checks: PrChecks::Green,
                failing: None,
                mergeable: None,
                merged_as: None,
            },
        },
    )
    .await
    .unwrap();
    t.complete(&agent("w1"), &item("a1"), None, Vec::new())
        .await
        .unwrap();
    let got = t
        .next_for(&agent("w3"), Duration::ZERO, &["deep".to_owned()])
        .await
        .unwrap();
    assert_eq!(got["item"]["review"]["pass"], "verify", "{got}");
    ItemId::new(got["item"]["id"].as_str().unwrap()).unwrap()
}

async fn signals(t: &Tracker<Fake>) -> usize {
    let core = t.0.core.lock().await;
    core.state
        .retro_scope(&felix())
        .map_or(0, |s| s.signals.len())
}

#[tokio::test]
async fn a_retro_reads_its_signals_but_no_holdout_and_its_accept_is_the_next_rules() {
    let fake = Fake::default();
    let t = start(&fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: 40 })
        .await
        .unwrap();
    // Only a person tunes the threshold.
    let set = WorkRecord::RetroSet {
        comments: None,
        target: felix(),
        threshold: Some(2),
        off: false,
    };
    assert!(
        t.ingest_record(key("ingest-gh"), set.clone())
            .await
            .is_err()
    );
    t.person_record(key("gab"), set).await.unwrap();

    // A verify agent that quotes the scenario as it gives up leaves no signal,
    // so its words never reach a retro.
    let v = verifying(&t).await;
    t.give_up(
        &agent("w3"),
        &v,
        None,
        format!("scenario failed: {SECRET}"),
        Vec::new(),
    )
    .await
    .unwrap();
    assert_eq!(signals(&t).await, 0);

    // Two failed attempts on the repo's own work reach the threshold.
    seed_in_felix(&t, "b1").await;
    seed_in_felix(&t, "b2").await;
    for (who, why) in [("w2", "clippy fails in CI"), ("w5", "clippy fails again")] {
        let got = claim(&t, who).await;
        let id = ItemId::new(got["item"]["id"].as_str().unwrap()).unwrap();
        assert!(id == item("b1") || id == item("b2"), "{got}");
        t.give_up(&agent(who), &id, None, why.into(), Vec::new())
            .await
            .unwrap();
    }
    let retro = {
        let core = t.0.core.lock().await;
        let open: Vec<_> = core.state.open_retros().map(|i| i.id.clone()).collect();
        assert_eq!(open.len(), 1);
        open[0].clone()
    };

    let only_retro = Filter {
        kinds: vec![WorkKind::Retro],
        ..Filter::default()
    };
    let got = t
        .next_filtered(&agent("w6"), Duration::ZERO, &[], &only_retro)
        .await
        .unwrap();
    assert_eq!(got["item"]["id"], retro.as_str(), "{got}");
    assert_eq!(got["item"]["work"], "retro", "{got}");
    assert_eq!(got["item"]["retro"]["count"], 2, "{got}");
    assert_eq!(got["item"]["retro"]["threshold"], 2, "{got}");
    assert!(
        got["item"]["purpose"]
            .as_str()
            .unwrap()
            .contains("work_retro_propose")
    );
    assert!(!got.to_string().contains(SECRET), "{got}");
    // The signals' texts are read back from the log, not kept as each is logged.
    {
        let core = t.0.core.lock().await;
        let note = core.state.items[&retro].retro.as_ref().unwrap();
        assert!(
            note.signals
                .iter()
                .all(|s| core.recall.texts.peek(s.at).is_none())
        );
    }
    let ctx = t.context_read(&agent("w6"), &retro).await.unwrap();
    let text = ctx.to_string();
    assert!(text.contains("clippy fails in CI"), "{ctx}");
    assert!(text.contains("clippy fails again"), "{ctx}");
    assert!(!text.contains(SECRET), "{ctx}");
    // The scenarios stay with the verify item's holder.
    assert!(t.scenarios_read(&agent("w6"), &retro).await.is_err());
    assert!(t.scenarios_read(&agent("w6"), &v).await.is_err());
    assert!(t.context_read(&agent("w6"), &v).await.is_err());
    assert!(t.context_read(&agent("w6"), &item("a1")).await.is_err());

    // The holder proposes one rules text; the work it does not hold is refused.
    let at: Vec<u64> = {
        let core = t.0.core.lock().await;
        let note = core.state.items[&retro].retro.as_ref().unwrap();
        note.signals.iter().map(|s| s.at).collect()
    };
    let change = RetroChange::Rules {
        text: "Run cargo clippy -- -D warnings before pushing.".into(),
    };
    let not_retro = t
        .retro_propose(
            &agent("w6"),
            &item("b1"),
            change.clone(),
            "x".into(),
            at.clone(),
        )
        .await;
    assert!(matches!(not_retro, Err(Error::Refused { why }) if why == "not_retro"));
    t.retro_propose(
        &agent("w6"),
        &retro,
        change,
        "Both give-ups were clippy failures in CI.".into(),
        at,
    )
    .await
    .unwrap();
    t.complete(&agent("w6"), &retro, None, Vec::new())
        .await
        .unwrap();
    {
        let core = t.0.core.lock().await;
        assert!(
            core.state.items[&retro].closed.is_none(),
            "waits for a person"
        );
    }
    let accepted = t
        .person_record(
            key("gab"),
            WorkRecord::RetroAccepted {
                item: retro.clone(),
            },
        )
        .await
        .unwrap();

    // The next claim on the repo carries the accepted text at its version.
    seed_in_felix(&t, "c1").await;
    let got = claim(&t, "w7").await;
    assert_eq!(got["rules"]["version"], accepted["offset"], "{got}");
    assert!(
        got["rules"]["text"]
            .as_str()
            .unwrap()
            .contains("clippy -- -D warnings"),
        "{got}"
    );
}

/// A retro the review comments on one part of the code opened gives its
/// holder their words, with each comment's file and line.
#[tokio::test]
async fn a_retro_review_comments_opened_reads_what_was_said() {
    let fake = Fake::default();
    let t = start(&fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: 63 })
        .await
        .unwrap();
    t.person_record(
        key("gab"),
        WorkRecord::RetroSet {
            comments: Some(2),
            target: felix(),
            threshold: None,
            off: false,
        },
    )
    .await
    .unwrap();
    seed_in_felix(&t, "c1").await;
    let got = claim(&t, "w1").await;
    assert_eq!(claimed_id(&got).as_deref(), Some("c1"), "{got}");
    t.progress(
        &agent("w1"),
        &item("c1"),
        Content::Text("fixed".into()),
        None,
        Some(PR.into()),
    )
    .await
    .unwrap();
    let said = |id: &str, line: u32, body: &str| kbl_core::work::ReviewComment {
        id: id.into(),
        path: Some("src/db/pool.rs".into()),
        line: Some(line),
        body: body.into(),
        at_ms: 1,
    };
    t.ingest_record(
        key("ingest-gh"),
        WorkRecord::ReviewComments {
            item: item("c1"),
            pr: PR.into(),
            comments: vec![
                said("comment-1", 4, "Use the shared client here."),
                said("comment-2", 9, "Again: the shared client."),
            ],
        },
    )
    .await
    .unwrap();
    let retro = {
        let core = t.0.core.lock().await;
        let open: Vec<_> = core.state.open_retros().map(|i| i.id.clone()).collect();
        assert_eq!(open.len(), 1);
        let note = core.state.items[&open[0]].retro.clone().unwrap();
        assert_eq!(note.group.as_deref(), Some("path:src/db"));
        open[0].clone()
    };
    let only_retro = Filter {
        kinds: vec![WorkKind::Retro],
        ..Filter::default()
    };
    let got = t
        .next_filtered(&agent("w6"), Duration::ZERO, &[], &only_retro)
        .await
        .unwrap();
    assert_eq!(got["item"]["id"], retro.as_str(), "{got}");
    let ctx = t.context_read(&agent("w6"), &retro).await.unwrap();
    let text = ctx.to_string();
    assert!(
        text.contains("src/db/pool.rs:4: Use the shared client here."),
        "{ctx}"
    );
    assert!(
        text.contains("src/db/pool.rs:9: Again: the shared client."),
        "{ctx}"
    );
    // A person reads the same, with each comment's id and file for a link.
    let read = t.retro_read(&retro).await.unwrap();
    assert_eq!(read["retro"]["group"], "path:src/db", "{read}");
    let said = read["said"].as_array().unwrap();
    assert_eq!(said.len(), 1, "{read}");
    assert_eq!(said[0]["pr"], PR, "{read}");
    assert_eq!(said[0]["comments"][1]["id"], "comment-2", "{read}");
    assert_eq!(said[0]["comments"][1]["line"], 9, "{read}");
    // Any other item is not a retro.
    assert!(matches!(
        t.retro_read(&item("c1")).await,
        Err(Error::Refused { why }) if why == "not_retro"
    ));
}
