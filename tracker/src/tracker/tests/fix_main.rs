//! A red default branch, reported by ingest, becomes one `fix_main` item an
//! agent claims with the log.

use kbl_core::work::{FORMAT, FORMAT_V28, MainState, WorkKind};

use super::*;

fn main_status(head: &str, state: MainState) -> WorkRecord {
    let red = state == MainState::Red;
    WorkRecord::MainStatus {
        jobs: Vec::new(),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        head: head.into(),
        state,
        check: red.then(|| "ci".into()),
        url: red.then(|| "https://github.com/GetFelix/felix/actions/runs/8/job/81".into()),
        log: red.then(|| "error: ci.yml does not parse".into()),
    }
}

#[tokio::test]
async fn a_red_main_opens_one_fix_an_agent_claims_with_the_log() {
    let fake = Fake::default();
    let t = start(&fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V28 })
        .await
        .unwrap();
    // A worker tied to another source may not speak for GitHub's branches.
    let e = t
        .ingest_record_in(
            key("ingest"),
            Some("jira"),
            main_status("a1", MainState::Red),
        )
        .await;
    assert!(matches!(e, Err(Error::Refused { why }) if why == "wrong_source"));
    let ingest = key("ingest-gh");
    t.ingest_record(ingest.clone(), main_status("a1", MainState::Red))
        .await
        .unwrap();
    let again = t
        .ingest_record(ingest.clone(), main_status("b2", MainState::Red))
        .await;
    assert!(matches!(again, Err(Error::Refused { why }) if why == "no_change"));
    let got = claim(&t, "w2").await;
    assert_eq!(got["item"]["work"], "fix_main", "{got}");
    assert_eq!(got["item"]["fix_main"]["repo"], "GetFelix/felix", "{got}");
    assert!(
        got["item"]["purpose"]
            .as_str()
            .unwrap()
            .contains("main_log")
    );
    let fix = ItemId::new(got["item"]["id"].as_str().unwrap()).unwrap();
    let ctx = t.context_read(&agent("w2"), &fix).await.unwrap();
    assert!(ctx.to_string().contains("ci.yml does not parse"), "{ctx}");
    // Green while the agent holds it: it closes once the agent finishes.
    t.ingest_record(ingest, main_status("c3", MainState::Green))
        .await
        .unwrap();
    t.complete(&agent("w2"), &fix, None, Vec::new())
        .await
        .unwrap();
    let core = t.0.core.lock().await;
    let it = &core.state.items[&fix];
    assert_eq!(it.work, WorkKind::FixMain);
    assert!(it.closed.is_some());
}

#[tokio::test]
async fn a_person_has_an_agent_fix_a_main_left_red() {
    let fake = Fake::default();
    let t = start(&fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT })
        .await
        .unwrap();
    let felix = || kbl_core::work::Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    };
    let ask = |n| t.person_fix(key("gab"), FixOf::Main(felix()), n);
    let e = ask(None).await;
    assert!(matches!(e, Err(Error::Refused { why }) if why == "not_failing"));
    t.ingest_record(key("ingest-gh"), main_status("a1", MainState::Red))
        .await
        .unwrap();
    let first = claim(&t, "w2").await;
    let first = ItemId::new(first["item"]["id"].as_str().unwrap()).unwrap();
    let got = ask(None).await.unwrap();
    assert_eq!(got, json!({ "fix": first, "opened": false }));
    t.complete(&agent("w2"), &first, None, Vec::new())
        .await
        .unwrap();
    let got = ask(Some(Content::Text("the yaml is tabbed".into())))
        .await
        .unwrap();
    assert_eq!(got["opened"], true, "{got}");
    let held = claim(&t, "w3").await;
    assert_eq!(held["item"]["id"], got["fix"], "{held}");
    let fix = ItemId::new(got["fix"].as_str().unwrap()).unwrap();
    let ctx = t.context_read(&agent("w3"), &fix).await.unwrap();
    let ctx = ctx.to_string();
    assert!(ctx.contains("the yaml is tabbed"), "{ctx}");
    assert!(ctx.contains("ci.yml does not parse"), "{ctx}");
}
