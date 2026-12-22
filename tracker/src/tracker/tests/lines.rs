//! Stopping a repo's line: its new fixes wait, another repo's carry on, the
//! wait is named in eligibility and in an empty claim, and a restart lets
//! them go.

use kbl_core::work::{FORMAT_V56, Target};

use super::*;

fn repo(name: &str) -> Target {
    Target {
        source: "github".into(),
        repo: name.into(),
    }
}

async fn seed_in(t: &Tracker<Fake>, id: &str, name: &str) {
    t.person_record(
        key("gab"),
        WorkRecord::Imported {
            item: item(id),
            source: "github".into(),
            upstream_id: format!("{name}#{id}"),
            title: format!("fix {id}"),
            labels: vec![],
            milestone: None,
            outside: false,
        },
    )
    .await
    .unwrap();
    t.person_record(
        key("gab"),
        WorkRecord::Accepted {
            item: item(id),
            tier: Some(0),
            triage_skipped: None,
            admitted_by: None,
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn a_stopped_line_holds_its_repos_fixes_until_a_restart() {
    let fake = Fake::default();
    let t = start(&fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V56 })
        .await
        .unwrap();
    seed_in(&t, "a", "GetFelix/felix").await;
    t.person_record(
        key("gab"),
        WorkRecord::LineStopped {
            target: repo("GetFelix/felix"),
            reason: "main is broken".into(),
            fix: None,
        },
    )
    .await
    .unwrap();
    let empty = claim(&t, "w1").await;
    assert_eq!(claimed_id(&empty), None);
    assert_eq!(
        empty["lines_stopped"][0]["target"]["repo"],
        "GetFelix/felix"
    );
    assert_eq!(empty["lines_stopped"][0]["reason"], "main is broken");
    let e = t.eligibility().await.unwrap();
    let w1 = e["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["agent"] == "w1")
        .unwrap();
    assert_eq!(w1["first_unmet"], "line_stopped");
    let lines = t.lines().await.unwrap();
    assert_eq!(lines["lines"][0]["waiting"], 1);
    // Another repo's fix is handed out.
    seed_in(&t, "b", "GetFelix/kbl").await;
    assert_eq!(claimed_id(&claim(&t, "w2").await).as_deref(), Some("b"));
    // Work already held is kept, and its extend says the line stopped.
    let held = t.extend_with(&agent("w2"), &item("b"), None).await.unwrap();
    assert!(held["line_stopped"].is_null());
    t.person_record(
        key("gab"),
        WorkRecord::LineStopped {
            target: repo("GetFelix/kbl"),
            reason: "kbl is broken too".into(),
            fix: None,
        },
    )
    .await
    .unwrap();
    let held = t.extend_with(&agent("w2"), &item("b"), None).await.unwrap();
    assert_eq!(held["line_stopped"]["reason"], "kbl is broken too");
    assert_eq!(held["line_stopped"]["cause"], "person");
    let restarted = t
        .person_record(
            key("gab"),
            WorkRecord::LineRestarted {
                target: repo("GetFelix/felix"),
                why: "reverted the bad merge".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(restarted["waiting"], 1);
    assert_eq!(claimed_id(&claim(&t, "w3").await).as_deref(), Some("a"));
    let lines = t.lines().await.unwrap();
    assert!(lines["lines"][0]["stop"].is_null());
    assert_eq!(
        lines["lines"][0]["history"][0]["why"],
        "reverted the bad merge"
    );
}
