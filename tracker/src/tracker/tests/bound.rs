//! A supervised worker bound to a project takes work only there, whatever its
//! call asks for (docs/design/kbl-builds-kbl.md, step 5).

use kbl_core::org::TokenHash;
use kbl_core::work::{Assignee, Target, WorkRecord};

use super::*;
use crate::tracker::NewWorker;
use crate::tracker::selection::bind_to;
use crate::tracker::tools::pr_in;

fn kbl() -> Target {
    Target {
        source: "github".into(),
        repo: "GetFelix/KBL".into(),
    }
}

async fn at(fake: &Fake, to: u32) -> Tracker<Fake> {
    let t = start(fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to })
        .await
        .unwrap();
    t
}

async fn start_worker(
    t: &Tracker<Fake>,
    worker: &str,
    project: Option<Target>,
) -> Result<Value, Error> {
    t.start_worker(
        &agent("sup"),
        &TokenHash::of("tok-sup"),
        NewWorker {
            worker: agent(worker),
            vendor: None,
            profile: None,
            model: None,
            project,
            environment: None,
        },
    )
    .await
}

/// Imports and accepts `id` from `upstream` (`source`, `owner/name#n`) at `tier`.
async fn ready(t: &Tracker<Fake>, id: &str, source: &str, upstream: &str, tier: u8) {
    for record in [
        WorkRecord::Imported {
            item: item(id),
            source: source.into(),
            upstream_id: upstream.into(),
            title: format!("fix {id}"),
            labels: vec![],
            milestone: None,
            outside: false,
        },
        WorkRecord::Accepted {
            item: item(id),
            tier: Some(tier),
            triage_skipped: None,
            admitted_by: None,
        },
    ] {
        t.person_record(key("gab"), record).await.unwrap();
    }
}

async fn took(t: &Tracker<Fake>, who: &str, f: &Filter) -> Result<Option<String>, Error> {
    t.next_filtered(&agent(who), Duration::ZERO, &[], f)
        .await
        .map(|v| claimed_id(&v))
}

fn repo(r: &str) -> Filter {
    Filter::parse(&[], &[], Some(r), &[]).unwrap()
}

#[tokio::test]
async fn a_bound_worker_with_an_empty_queue_does_not_take_another_projects_work() {
    let fake = Fake::default();
    let t = at(&fake, 32).await;
    start_worker(&t, "sup-w1", Some(kbl())).await.unwrap();
    // Felix's item is the most urgent, and KBL has nothing ready.
    ready(&t, "felix1", "github", "GetFelix/felix#1", 0).await;
    assert_eq!(took(&t, "sup-w1", &Filter::default()).await.unwrap(), None);
    let peek = t
        .peek(&agent("sup-w1"), 10, &[], &Filter::default())
        .await
        .unwrap();
    assert_eq!(peek["next"].as_array().map(Vec::len), Some(0), "{peek}");
    // Its own project's work, at a lower priority, is what it takes.
    ready(&t, "kbl1", "github", "getfelix/kbl#2", 3).await;
    assert_eq!(
        took(&t, "sup-w1", &Filter::default())
            .await
            .unwrap()
            .as_deref(),
        Some("kbl1")
    );
    // An unbound worker still takes anything.
    start_worker(&t, "sup-w2", None).await.unwrap();
    assert_eq!(
        took(&t, "sup-w2", &Filter::default())
            .await
            .unwrap()
            .as_deref(),
        Some("felix1")
    );
}

#[tokio::test]
async fn the_same_repo_name_on_another_source_is_another_project() {
    let fake = Fake::default();
    let t = at(&fake, 32).await;
    start_worker(&t, "sup-w1", Some(kbl())).await.unwrap();
    ready(&t, "gl1", "gitlab", "GetFelix/KBL#1", 0).await;
    assert_eq!(took(&t, "sup-w1", &Filter::default()).await.unwrap(), None);
    // The repo filter alone compares names, so it is never the whole check.
    assert_eq!(
        took(&t, "sup-w1", &repo("GetFelix/KBL")).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn a_bound_worker_cannot_widen_or_move_its_scope_by_its_filter() {
    let fake = Fake::default();
    let t = at(&fake, 32).await;
    start_worker(&t, "sup-w1", Some(kbl())).await.unwrap();
    ready(&t, "felix1", "github", "GetFelix/felix#1", 0).await;
    let err = took(&t, "sup-w1", &repo("GetFelix/felix"))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("outside_project"), "{err}");
    let err = t
        .peek(&agent("sup-w1"), 10, &[], &repo("GetFelix/felix"))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("outside_project"), "{err}");
    // Its own repo, in any letter case, is allowed.
    assert_eq!(
        took(&t, "sup-w1", &repo("getfelix/kbl")).await.unwrap(),
        None
    );
    // And the binding cannot be dropped: an empty filter is not every project.
    let bound = bind_to(&Filter::default(), Some(&kbl())).unwrap();
    assert!(!bound.is_empty());
}

#[tokio::test]
async fn an_item_assigned_to_a_bound_worker_in_another_project_is_not_handed_to_it() {
    let fake = Fake::default();
    let t = at(&fake, 32).await;
    start_worker(&t, "sup-w1", Some(kbl())).await.unwrap();
    ready(&t, "felix1", "github", "GetFelix/felix#1", 2).await;
    t.person_record(
        key("gab"),
        WorkRecord::Reassigned {
            item: item("felix1"),
            to: Some(Assignee::Agent(key("sup-w1"))),
        },
    )
    .await
    .unwrap();
    assert_eq!(took(&t, "sup-w1", &Filter::default()).await.unwrap(), None);
}

#[tokio::test]
async fn a_held_item_resumes_for_its_bound_worker_after_a_restart() {
    let fake = Fake::default();
    let t = at(&fake, 32).await;
    start_worker(&t, "sup-w1", Some(kbl())).await.unwrap();
    ready(&t, "kbl1", "github", "GetFelix/KBL#1", 2).await;
    ready(&t, "felix1", "github", "GetFelix/felix#1", 0).await;
    assert_eq!(
        took(&t, "sup-w1", &Filter::default())
            .await
            .unwrap()
            .as_deref(),
        Some("kbl1")
    );
    // A new tracker on the same log: the binding comes back from worker_started.
    drop(t);
    let t = start(&fake).await;
    let reply = t
        .next_filtered(&agent("sup-w1"), Duration::ZERO, &[], &Filter::default())
        .await
        .unwrap();
    assert_ne!(claimed_id(&reply).as_deref(), Some("felix1"), "{reply}");
    let core = t.0.core.lock().await;
    assert_eq!(core.state.workers[&key("sup-w1")].project, Some(kbl()));
    assert!(core.state.items[&item("felix1")].hold.is_none());
}

#[tokio::test]
async fn a_project_needs_log_format_32_and_a_well_formed_target() {
    let fake = Fake::default();
    let t = at(&fake, 31).await;
    let err = start_worker(&t, "sup-w1", Some(kbl())).await.unwrap_err();
    assert!(err.to_string().contains("needs log format 32"), "{err}");
    // An unbound worker starts as before.
    start_worker(&t, "sup-w2", None).await.unwrap();
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: 32 })
        .await
        .unwrap();
    for bad in [
        ("jira", "GetFelix/KBL"),
        ("github", "KBL"),
        ("github", "GetFelix/ KBL"),
        ("github", "/KBL"),
    ] {
        let target = Target {
            source: bad.0.into(),
            repo: bad.1.into(),
        };
        let err = start_worker(&t, "sup-w3", Some(target)).await.unwrap_err();
        assert!(err.to_string().contains("project"), "{bad:?}: {err}");
    }
}

#[tokio::test]
async fn a_bound_worker_reports_only_a_pull_request_in_its_project() {
    let fake = Fake::default();
    let t = at(&fake, 32).await;
    start_worker(&t, "sup-w1", Some(kbl())).await.unwrap();
    ready(&t, "kbl1", "github", "GetFelix/KBL#1", 2).await;
    took(&t, "sup-w1", &Filter::default()).await.unwrap();
    let note = || Content::Text("the plan".into());
    let err = t
        .progress(
            &agent("sup-w1"),
            &item("kbl1"),
            note(),
            None,
            Some("GetFelix/felix#9".into()),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("pr_outside_project"), "{err}");
    t.progress(
        &agent("sup-w1"),
        &item("kbl1"),
        note(),
        None,
        Some("GetFelix/KBL#9".into()),
    )
    .await
    .unwrap();
}

#[test]
fn a_pull_request_names_its_repo_in_any_of_its_usual_forms() {
    let p = kbl();
    assert!(pr_in("GetFelix/KBL#12", &p));
    assert!(pr_in("getfelix/kbl#12", &p));
    assert!(pr_in("https://github.com/GetFelix/KBL/pull/12", &p));
    assert!(pr_in(
        "https://gitlab.example.com/GetFelix/KBL/-/merge_requests/12/",
        &p
    ));
    assert!(!pr_in("GetFelix/felix#12", &p));
    assert!(!pr_in("https://github.com/GetFelix/felix/pull/12", &p));
    assert!(!pr_in("GetFelix/KBL", &p));
    assert!(!pr_in("GetFelix/KBL#", &p));
    assert!(!pr_in("https://github.com/GetFelix/KBL/issues/12", &p));
}

#[tokio::test]
async fn a_bound_fix_completes_only_with_its_pull_request_and_the_refusal_is_logged_once() {
    let fake = Fake::default();
    let t = at(&fake, 32).await;
    start_worker(&t, "sup-w1", Some(kbl())).await.unwrap();
    ready(&t, "kbl1", "github", "GetFelix/KBL#1", 1).await;
    took(&t, "sup-w1", &Filter::default()).await.unwrap();
    for _ in 0..2 {
        let err = t
            .complete(&agent("sup-w1"), &item("kbl1"), None, Vec::new())
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("no_evidence") && err.to_string().contains("work_ask"),
            "{err}"
        );
    }
    let refusals: Vec<_> = fake
        .log()
        .into_iter()
        .filter(|l| matches!(&l.record, WorkRecord::Refused { op, .. } if op == "complete"))
        .collect();
    assert_eq!(
        refusals.len(),
        1,
        "a looping agent logs the refusal once per attempt"
    );
    assert_eq!(refusals[0].actor, kbl_core::work::Actor::Tracker);
    t.progress(
        &agent("sup-w1"),
        &item("kbl1"),
        Content::Text("the plan".into()),
        None,
        Some("GetFelix/KBL#9".into()),
    )
    .await
    .unwrap();
    t.complete(&agent("sup-w1"), &item("kbl1"), None, Vec::new())
        .await
        .unwrap();
}

#[tokio::test]
async fn evidence_is_asked_of_a_bound_fix_only() {
    let fake = Fake::default();
    let t = at(&fake, 32).await;
    // An unbound worker completes a fix as before.
    start_worker(&t, "sup-w2", None).await.unwrap();
    ready(&t, "kbl1", "github", "GetFelix/KBL#1", 1).await;
    took(&t, "sup-w2", &Filter::default()).await.unwrap();
    t.complete(&agent("sup-w2"), &item("kbl1"), None, Vec::new())
        .await
        .unwrap();
    // A bound worker's triage needs no pull request.
    start_worker(&t, "sup-w1", Some(kbl())).await.unwrap();
    ready(&t, "kbl2", "github", "GetFelix/KBL#2", 1).await;
    t.person_record(
        key("gab"),
        WorkRecord::Proposed {
            item: item("kbl2-t"),
            parent: Some(item("kbl2")),
            key: key("triage"),
            work: kbl_core::work::WorkKind::Triage,
            title: "Triage: fix kbl2".into(),
            review: None,
        },
    )
    .await
    .unwrap();
    let triage = Filter::parse(&["triage".into()], &[], None, &[]).unwrap();
    assert_eq!(
        took(&t, "sup-w1", &triage).await.unwrap().as_deref(),
        Some("kbl2-t")
    );
    t.complete(&agent("sup-w1"), &item("kbl2-t"), None, Vec::new())
        .await
        .unwrap();
}
