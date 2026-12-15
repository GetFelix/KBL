//! Starting a project's agents from the dashboard (docs/design/kbl-builds-kbl.md, step 10).

use super::*;
use kbl_core::work::Target;

fn project(repo: &str) -> Target {
    Target {
        source: "github".into(),
        repo: repo.into(),
    }
}

async fn at_34(fake: &Fake) -> Tracker<Fake> {
    let t = start(fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: 34 })
        .await
        .unwrap();
    t
}

async fn poll(t: &Tracker<Fake>, sup: &str, repo: Option<&str>, live: u32) -> Value {
    t.pool_poll(
        &agent(sup),
        Poll {
            project: repo.map(project),
            live,
            target: live,
            paused: None,
        },
    )
    .await
    .unwrap()
}

async fn ask(t: &Tracker<Fake>, request: &str, sup: &str, count: u32) -> Result<Value, Error> {
    t.pool_request(key("gab"), key(request), key(sup), None, count)
        .await
}

fn refused(r: Result<Value, Error>) -> String {
    match r {
        Err(Error::Refused { why }) => why,
        other => panic!("not refused: {other:?}"),
    }
}

#[tokio::test]
async fn a_request_reaches_its_supervisor_once_and_a_replay_starts_nothing() {
    let fake = Fake::default();
    let t = at_34(&fake).await;
    assert_eq!(
        poll(&t, "kblsup", Some("GetFelix/KBL"), 0).await["request"],
        Value::Null
    );
    ask(&t, "r-1", "kblsup", 2).await.unwrap();
    let open = poll(&t, "kblsup", Some("GetFelix/KBL"), 0).await;
    assert_eq!(open["request"]["request"], "r-1");
    assert_eq!(open["request"]["count"], 2);
    // Polling again before the answer hands out the same request, not a second.
    assert_eq!(
        poll(&t, "kblsup", Some("GetFelix/KBL"), 0).await["request"]["request"],
        "r-1"
    );
    t.pool_ack(&agent("kblsup"), key("r-1"), true, None, 2)
        .await
        .unwrap();
    assert_eq!(
        poll(&t, "kblsup", Some("GetFelix/KBL"), 2).await["request"],
        Value::Null
    );
    // The same id again is refused and hands the supervisor nothing.
    assert_eq!(refused(ask(&t, "r-1", "kblsup", 2).await), "duplicate");
    assert_eq!(
        poll(&t, "kblsup", Some("GetFelix/KBL"), 2).await["request"],
        Value::Null
    );
    // A second answer to an answered request is refused.
    assert_eq!(
        refused(
            t.pool_ack(&agent("kblsup"), key("r-1"), true, None, 2)
                .await
        ),
        "bad_pool"
    );
    let pools = t.pools().await.unwrap();
    let row = &pools["supervisors"][0];
    assert_eq!(row["supervisor"], "kblsup");
    assert_eq!(row["online"], true);
    assert_eq!(row["live"], 2);
    assert_eq!(
        row["target"], 2,
        "the applied count, before the next poll says so"
    );
    assert_eq!(row["request"]["ack"]["applied"], true);
    assert_eq!(row["project"]["repo"], "GetFelix/KBL");
}

#[tokio::test]
async fn two_projects_supervisors_start_and_stop_independently() {
    let fake = Fake::default();
    let t = at_34(&fake).await;
    poll(&t, "kblsup", Some("GetFelix/KBL"), 0).await;
    poll(&t, "felixsup", Some("GetFelix/felix"), 0).await;
    ask(&t, "r-kbl", "kblsup", 2).await.unwrap();
    assert_eq!(
        poll(&t, "felixsup", Some("GetFelix/felix"), 0).await["request"],
        Value::Null
    );
    ask(&t, "r-felix", "felixsup", 1).await.unwrap();
    t.pool_ack(&agent("kblsup"), key("r-kbl"), true, None, 2)
        .await
        .unwrap();
    // Felix's answer does not settle KBL's request, nor KBL's Felix's.
    assert_eq!(
        refused(
            t.pool_ack(&agent("felixsup"), key("r-kbl"), true, None, 1)
                .await
        ),
        "bad_pool"
    );
    assert_eq!(
        poll(&t, "felixsup", Some("GetFelix/felix"), 0).await["request"]["request"],
        "r-felix"
    );
    // Stopping KBL's pool is a request for 0, to KBL's supervisor only.
    ask(&t, "r-kbl-stop", "kblsup", 0).await.unwrap();
    assert_eq!(
        poll(&t, "kblsup", Some("GetFelix/KBL"), 2).await["request"]["count"],
        0
    );
    assert_eq!(
        poll(&t, "felixsup", Some("GetFelix/felix"), 0).await["request"]["request"],
        "r-felix"
    );
}

#[tokio::test]
async fn a_request_goes_only_to_a_bound_supervisor_for_its_own_project() {
    let fake = Fake::default();
    let t = at_34(&fake).await;
    assert_eq!(
        refused(ask(&t, "r-1", "nobody", 1).await),
        "unknown_supervisor"
    );
    poll(&t, "loose", None, 0).await;
    assert_eq!(
        refused(ask(&t, "r-2", "loose", 1).await),
        "supervisor_not_bound"
    );
    poll(&t, "kblsup", Some("GetFelix/KBL"), 0).await;
    let wrong = t
        .pool_request(
            key("gab"),
            key("r-3"),
            key("kblsup"),
            Some(project("GetFelix/felix")),
            1,
        )
        .await;
    assert_eq!(refused(wrong), "wrong_project");
    // The binding's case does not matter, as with a filter's repo.
    t.pool_request(
        key("gab"),
        key("r-4"),
        key("kblsup"),
        Some(project("getfelix/kbl")),
        1,
    )
    .await
    .unwrap();
    assert!(matches!(
        ask(&t, "r-5", "kblsup", 65).await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn a_log_below_format_34_refuses_a_request_and_says_how_to_raise_it() {
    let fake = Fake::default();
    let t = at_15(&fake).await;
    poll(&t, "kblsup", Some("GetFelix/KBL"), 0).await;
    match ask(&t, "r-1", "kblsup", 1).await {
        Err(Error::Format(m)) => assert!(m.contains("needs log format 34"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn an_open_request_survives_a_tracker_restart() {
    let fake = Fake::default();
    let t = at_34(&fake).await;
    poll(&t, "kblsup", Some("GetFelix/KBL"), 0).await;
    ask(&t, "r-1", "kblsup", 2).await.unwrap();
    drop(t);
    let t = start(&fake).await;
    // Not yet polled since the restart: listed from the log, offline.
    let row = &t.pools().await.unwrap()["supervisors"][0];
    assert_eq!(
        (row["supervisor"].as_str(), row["online"].as_bool()),
        (Some("kblsup"), Some(false))
    );
    assert_eq!(
        poll(&t, "kblsup", Some("GetFelix/KBL"), 0).await["request"]["request"],
        "r-1"
    );
    // A replay after the restart is still refused.
    assert_eq!(refused(ask(&t, "r-1", "kblsup", 2).await), "duplicate");
}
