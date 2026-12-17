//! Queue triage for issues already imported (docs/design/kbl-builds-kbl.md, step 11; #596).

use super::*;
use kbl_core::work::Target;
use kbl_core::work_fold::Stage;

fn kbl() -> Target {
    Target {
        source: "github".into(),
        repo: "GetFelix/KBL".into(),
    }
}

/// An issue imported under `propose`: a root in Triage with no children.
async fn imported(t: &Tracker<Fake>, id: &str, n: u32, repo: &str) {
    t.person_record(
        key("ingest"),
        WorkRecord::Imported {
            item: item(id),
            source: "github".into(),
            upstream_id: format!("{repo}#{n}"),
            title: format!("issue {id}"),
            labels: vec![],
            milestone: None,
            outside: false,
        },
    )
    .await
    .unwrap();
}

async fn state(t: &Tracker<Fake>) -> kbl_core::work_fold::State {
    t.0.core.lock().await.state.clone()
}

async fn ids(t: &Tracker<Fake>) -> Vec<ItemId> {
    let p = t.admission_preview(&kbl()).await.unwrap();
    p["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| item(v["item"].as_str().unwrap()))
        .collect()
}

#[tokio::test]
async fn waiting_roots_get_admits_items_and_a_retry_creates_nothing_twice() {
    let fake = Fake::default();
    let t = start(&fake).await;
    for n in 1..=3 {
        imported(&t, &format!("k{n}"), n, "GetFelix/KBL").await;
    }
    imported(&t, "f1", 1, "GetFelix/felix").await;
    let p = t.admission_preview(&kbl()).await.unwrap();
    assert_eq!(p["waiting"], 3, "only KBL's roots: {p}");
    // Nothing is ready: the #596 case.
    assert!(state(&t).await.items.values().all(|i| !i.accepted));
    let first = t
        .admission_backfill(key("gab"), &kbl(), ids(&t).await)
        .await
        .unwrap();
    assert_eq!(first["created"].as_array().unwrap().len(), 3, "{first}");
    let s = state(&t).await;
    for n in 1..=3 {
        for suffix in ["t", "a"] {
            let child = item(&format!("k{n}-{suffix}"));
            assert_eq!(s.items[&child].parent, Some(item(&format!("k{n}"))));
            assert_eq!(s.stage(&child), Some(Stage::Ready), "{child} is agent work");
        }
    }
    // The retry, with the same names: nothing twice.
    let again = t
        .admission_backfill(key("gab"), &kbl(), vec![item("k1"), item("k2"), item("k3")])
        .await
        .unwrap();
    assert_eq!(again["created"], json!([]));
    assert!(
        again["skipped"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["why"] == "already_queued"),
        "{again}"
    );
    let proposed = fake
        .log()
        .into_iter()
        .filter(|l| matches!(l.record, WorkRecord::Proposed { .. }))
        .count();
    assert_eq!(proposed, 6, "two items per root, once");
    assert_eq!(t.admission_preview(&kbl()).await.unwrap()["waiting"], 0);
}

#[tokio::test]
async fn a_decision_made_after_the_preview_stands() {
    let fake = Fake::default();
    let t = start(&fake).await;
    for n in 1..=3 {
        imported(&t, &format!("k{n}"), n, "GetFelix/KBL").await;
    }
    let previewed = ids(&t).await;
    // After the preview, a person accepts one, closes one.
    t.person_record(
        key("gab"),
        WorkRecord::Accepted {
            item: item("k1"),
            tier: Some(1),
            triage_skipped: None,
            admitted_by: None,
        },
    )
    .await
    .unwrap();
    t.person_record(
        key("gab"),
        WorkRecord::Closed {
            item: item("k2"),
            why: Default::default(),
        },
    )
    .await
    .unwrap();
    let r = t
        .admission_backfill(key("gab"), &kbl(), previewed)
        .await
        .unwrap();
    let created: Vec<_> = r["created"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["item"].clone())
        .collect();
    assert_eq!(created, [json!("k3")]);
    let skipped: Vec<_> = r["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["item"].as_str().unwrap().to_owned(),
                s["why"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        skipped,
        [
            ("k1".into(), "decided".into()),
            ("k2".into(), "closed".into())
        ]
    );
    let s = state(&t).await;
    assert!(
        !s.items.contains_key(&item("k1-t")),
        "the accepted root got no triage"
    );
    assert!(s.items[&item("k1")].accepted);
}

#[tokio::test]
async fn a_backfill_queues_only_the_named_projects_waiting_roots() {
    let fake = Fake::default();
    let t = start(&fake).await;
    imported(&t, "k1", 1, "GetFelix/KBL").await;
    imported(&t, "f1", 1, "GetFelix/felix").await;
    let r = t
        .admission_backfill(
            key("gab"),
            &kbl(),
            vec![item("k1"), item("f1"), item("nope")],
        )
        .await
        .unwrap();
    let skipped: Vec<_> = r["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["why"].clone())
        .collect();
    assert_eq!(skipped, [json!("other_project"), json!("unknown")]);
    assert!(!state(&t).await.items.contains_key(&item("f1-t")));
    assert!(matches!(
        t.admission_backfill(key("gab"), &kbl(), vec![]).await,
        Err(Error::Invalid(_))
    ));
    let bad = Target {
        source: "github".into(),
        repo: "no-slash".into(),
    };
    assert!(matches!(
        t.admission_preview(&bad).await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn an_outside_authors_issue_is_never_swept_into_the_queue() {
    let fake = Fake::default();
    let t = start(&fake).await;
    t.person_record(
        key("gab"),
        WorkRecord::FormatRaised {
            to: kbl_core::work::FORMAT_V49,
        },
    )
    .await
    .unwrap();
    imported(&t, "k1", 1, "GetFelix/KBL").await;
    t.person_record(
        key("ingest"),
        WorkRecord::Imported {
            item: item("k2"),
            source: "github".into(),
            upstream_id: "GetFelix/KBL#2".into(),
            title: "issue k2".into(),
            labels: vec![],
            milestone: None,
            outside: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&t).await, vec![item("k1")]);
    let out = t
        .admission_backfill(key("gab"), &kbl(), vec![item("k1"), item("k2")])
        .await
        .unwrap();
    assert_eq!(out["created"].as_array().unwrap().len(), 1, "{out}");
    assert_eq!(
        out["skipped"],
        json!([{ "item": "k2", "why": "outside_author" }])
    );
    assert!(state(&t).await.items[&item("k2")].children.is_empty());
}
