//! The tracker's claim, hand-back and fold metrics. The recorder is shared by
//! every test in the process, so each test reads only its own `team` label.

use super::*;

/// The value of the exposition line that starts with `name{...}` and holds every label in `has`.
fn value(text: &str, name: &str, has: &[&str]) -> Option<f64> {
    text.lines()
        .filter(|l| l.starts_with(&format!("{name}{{")) && has.iter().all(|h| l.contains(h)))
        .find_map(|l| l.rsplit_once(' ')?.1.parse().ok())
}

fn team_settings(team: &str) -> Settings {
    Settings {
        team: team.into(),
        ..settings()
    }
}

#[tokio::test]
async fn claims_releases_give_ups_and_completions_are_counted_per_team() {
    let exporter = kbl_metrics::install("kbl-tracker-test");
    let fake = Fake::default();
    let t = start_with(&fake, team_settings("t-claims")).await;
    seed(&t, "a1", 2).await;
    claim(&t, "w1").await;
    t.release(&agent("w1"), &item("a1"), None, None, None, Vec::new())
        .await
        .unwrap();
    claim(&t, "w1").await;
    t.give_up(&agent("w1"), &item("a1"), None, "stuck".into(), Vec::new())
        .await
        .unwrap();
    seed(&t, "a2", 2).await;
    let second = claim(&t, "w1").await;
    assert_eq!(second["claimed"], true);
    let held = item(second["item"]["id"].as_str().unwrap());
    t.complete(&agent("w1"), &held, None, Vec::new())
        .await
        .unwrap();
    assert_eq!(claim(&t, "w1").await["claimed"], false);

    let text = exporter.render();
    let team = "team=\"t-claims\"";
    let v = |name: &str, more: &[&str]| {
        let mut has = vec![team];
        has.extend_from_slice(more);
        value(&text, name, &has)
    };
    assert_eq!(
        v("kbl_tracker_claims_total", &["outcome=\"claimed\""]),
        Some(3.0),
        "{text}"
    );
    assert_eq!(
        v("kbl_tracker_claims_total", &["outcome=\"empty\""]),
        Some(1.0),
        "{text}"
    );
    assert_eq!(v("kbl_tracker_releases_total", &[]), Some(1.0), "{text}");
    assert_eq!(v("kbl_tracker_give_ups_total", &[]), Some(1.0), "{text}");
    assert_eq!(v("kbl_tracker_completions_total", &[]), Some(1.0), "{text}");
    assert_eq!(
        v("kbl_tracker_claim_seconds_count", &["outcome=\"claimed\""]),
        Some(3.0),
        "{text}"
    );
}

#[tokio::test]
async fn the_fold_gauges_follow_the_stream_and_a_rebuild_is_timed() {
    let exporter = kbl_metrics::install("kbl-tracker-test");
    let fake = Fake::default();
    let t = start_with(&fake, team_settings("t-fold")).await;
    seed(&t, "a1", 2).await;
    t.sample_fold().await;
    let text = exporter.render();
    let team = "team=\"t-fold\"";
    let applied = value(&text, "kbl_tracker_fold_applied_offset", &[team]).expect(&text);
    let tip = value(&text, "kbl_tracker_stream_tip_offset", &[team]).expect(&text);
    assert!(
        tip > applied,
        "the tip is the offset after the last record: {text}"
    );
    assert_eq!(
        value(&text, "kbl_tracker_fold_lag_records", &[team]),
        Some(0.0),
        "{text}"
    );

    t.lease().stale = true;
    t.begin().await.unwrap();
    let text = exporter.render();
    assert_eq!(
        value(&text, "kbl_tracker_fold_rebuilds_total", &[team]),
        Some(1.0),
        "{text}"
    );
    assert_eq!(
        value(&text, "kbl_tracker_fold_rebuild_seconds_count", &[team]),
        Some(1.0),
        "{text}"
    );
}

#[tokio::test]
async fn feature_writes_upstream_relays_and_lights_are_counted_without_naming_anyone() {
    use crate::tracker::features::{FeatureAct, NewFeature};
    use kbl_core::artifact::ArtifactId;
    use kbl_core::org::Role;
    use kbl_core::work::{FORMAT_V30, Source};

    let exporter = kbl_metrics::install("kbl-tracker-test");
    let fake = Fake::default();
    let t = start_with(&fake, team_settings("t-features")).await;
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
    let act = |role, a| t.feature_act(key("ana"), role, None, &f, a);
    let propose = || FeatureAct::Propose {
        edges: Vec::new(),
        title: "Windows".into(),
        text: "One per stream.".into(),
        section: None,
    };
    act(Role::Reviewer, propose()).await.unwrap();
    let reject = FeatureAct::Reject {
        proposal: 1,
        reason: "no".into(),
    };
    act(Role::Reviewer, reject).await.unwrap();
    let stale_commit = FeatureAct::Commit {
        edges: Vec::new(),
        title: "T".into(),
        text: "x".into(),
        expected_version: 99,
        supersedes: None,
        from_proposal: None,
        affects: vec![],
    };
    assert!(act(Role::Reviewer, stale_commit).await.is_err());
    let upstream = |source: Option<Source>| WorkRecord::RulingProposed {
        edges: Vec::new(),
        section: None,
        item: f.clone(),
        p: 0,
        title: "T".into(),
        text: "x".into(),
        source,
    };
    let good = Source::Upstream {
        source: "github".into(),
        repo: "o/r".into(),
        issue: "o/r#9".into(),
        comment: "7".into(),
        author: "lee".into(),
        url: "https://github.com/o/r/issues/9#issuecomment-7".into(),
        digest: ArtifactId::of(b"x").as_str().to_owned(),
        marked_by: "ana".into(),
    };
    t.ingest_record(key("ingest-gh"), upstream(Some(good)))
        .await
        .unwrap();
    assert!(
        t.ingest_record(key("ingest-gh"), upstream(None))
            .await
            .is_err()
    );
    t.sample_fold().await;

    let text = exporter.render();
    let n = |name: &str, more: &[&str]| {
        let mut has = vec!["team=\"t-features\""];
        has.extend_from_slice(more);
        value(&text, name, &has)
    };
    let acts = "kbl_tracker_feature_acts_total";
    assert_eq!(
        n(acts, &["act=\"create\"", "outcome=\"ok\""]),
        Some(1.0),
        "{text}"
    );
    assert_eq!(
        n(acts, &["act=\"propose\"", "outcome=\"ok\""]),
        Some(1.0),
        "{text}"
    );
    assert_eq!(
        n(acts, &["act=\"reject\"", "outcome=\"forbidden\""]),
        None,
        "{text}"
    );
    assert_eq!(
        n(acts, &["act=\"commit\"", "outcome=\"refused\""]),
        Some(1.0),
        "{text}"
    );
    let up = "kbl_tracker_feature_upstream_total";
    assert_eq!(n(up, &["outcome=\"relayed\""]), Some(1.0), "{text}");
    assert_eq!(n(up, &["outcome=\"refused\""]), Some(1.0), "{text}");
    // No spec yet, so the one feature is gray; the other lights read zero.
    let lights = "kbl_tracker_features";
    assert_eq!(n(lights, &["light=\"gray\""]), Some(1.0), "{text}");
    assert_eq!(n(lights, &["light=\"green\""]), Some(0.0), "{text}");
    for line in text.lines().filter(|l| l.contains("team=\"t-features\"")) {
        assert!(
            !line.contains(f.as_str()) && !line.contains("ana"),
            "{line}"
        );
    }
}

#[tokio::test]
async fn the_spec_editor_series_count_docs_edges_proposals_waits_and_saves_without_naming_anyone() {
    use crate::tracker::features::{EdgeAct, FeatureAct, NewFeature};
    use crate::tracker::saves::SaveAsk;
    use kbl_core::artifact::ArtifactId;
    use kbl_core::org::Role;
    use kbl_core::work::{
        DocKind, DocRole, FORMAT_V30, FORMAT_V31, LinkProposal, SaveCode, SaveMode, WorkKind,
    };

    const BASE: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";
    let exporter = kbl_metrics::install("kbl-tracker-test");
    let fake = Fake::default();
    let t = start_with(&fake, team_settings("t-docs")).await;
    for to in [FORMAT_V30, FORMAT_V31] {
        t.person_record(key("gab"), WorkRecord::FormatRaised { to })
            .await
            .unwrap();
    }
    let new = NewFeature {
        title: "Retention windows".into(),
        source: "github".into(),
        repo: "o/r".into(),
        owner: key("zed"),
        upstream: None,
        items: None,
        max_depth: None,
    };
    let made = t
        .feature_create(key("gab"), Role::Triager, new)
        .await
        .unwrap();
    let f = ItemId::new(made["item"].as_str().unwrap()).unwrap();
    let act = |a| t.feature_act(key("zed"), Role::OrgAdmin, None, &f, a);
    act(FeatureAct::AnalysisRequest).await.unwrap();
    let reply = claim(&t, "w1").await;
    let a = ItemId::new(claimed_id(&reply).expect("the analysis item is claimed")).unwrap();
    for (kind, path) in [
        (DocKind::Api, "api/orders.yaml"),
        (DocKind::Model, "models/order.json"),
        (DocKind::Flow, "docs/orders.mmd"),
    ] {
        let link = FeatureAct::DocLink {
            kind,
            repo: "o/r".into(),
            path: path.into(),
            title: path.into(),
        };
        act(link).await.unwrap();
    }
    for k in ["t1", "t2", "t3", "t4"] {
        let under = WorkRecord::Proposed {
            item: item(k),
            parent: Some(f.clone()),
            key: key(k),
            work: WorkKind::Test,
            title: format!("work on {k}"),
            review: None,
        };
        t.person_record(key("gab"), under).await.unwrap();
    }
    // t1 waits for t2 by hand, so t2 reading what t1 changes would close a loop.
    let hand = FeatureAct::Edge {
        item: item("t1"),
        on: item("t2"),
        how: EdgeAct::Add {
            why: "first".into(),
        },
    };
    act(hand).await.unwrap();
    for (k, role) in [
        ("t1", DocRole::Changes),
        ("t2", DocRole::Reads),
        ("t3", DocRole::Reads),
        ("t4", DocRole::Reads),
    ] {
        let wire = FeatureAct::ItemDoc {
            item: item(k),
            doc: 1,
            role,
            section: None,
        };
        act(wire).await.unwrap();
    }
    let dismiss = FeatureAct::Edge {
        item: item("t3"),
        on: item("t1"),
        how: EdgeAct::Dismiss,
    };
    act(dismiss).await.unwrap();
    // Three proposals: one accepted, one rejected, one left open.
    let w1 = agent("w1");
    let proposals = [
        LinkProposal::Edge {
            item: item("t3"),
            on: item("t2"),
        },
        LinkProposal::ItemDoc {
            item: item("t4"),
            a: 2,
            role: DocRole::Reads,
            section: None,
        },
        LinkProposal::ItemDoc {
            item: item("t2"),
            a: 2,
            role: DocRole::Reads,
            section: None,
        },
    ];
    for p in proposals {
        t.agent_propose_link(&w1, &a, p, "the docs say so".into(), vec![1])
            .await
            .unwrap();
    }
    act(FeatureAct::AnalysisAccept { q: 1 }).await.unwrap();
    let reject = FeatureAct::AnalysisReject {
        q: 2,
        reason: "not this one".into(),
    };
    act(reject).await.unwrap();
    // A decision refused by the fold waits on: no wait is recorded for it.
    assert!(act(FeatureAct::AnalysisAccept { q: 2 }).await.is_err());
    // Saves: a conflict, one that lands, and one a restart lost.
    let zed = key("zed");
    let ask = |mode| SaveAsk {
        person: &zed,
        role: Role::Triager,
        feature: &f,
        doc: 1,
        base: BASE,
        mode,
    };
    let digest = ArtifactId::of(b"openapi: 3.1.0").as_str().to_owned();
    let (request, _) = t
        .doc_save_begin(&ask(SaveMode::NewPr), &digest)
        .await
        .unwrap();
    let moved = Err((SaveCode::Conflict, "the branch moved".into()));
    t.doc_save_end(&f, request, moved).await.unwrap();
    let (request, _) = t
        .doc_save_begin(&ask(SaveMode::NewPr), &digest)
        .await
        .unwrap();
    let landed = Ok(("https://github.com/o/r/pull/7".into(), "a".repeat(40)));
    t.doc_save_end(&f, request, landed).await.unwrap();
    t.doc_save_begin(&ask(SaveMode::NewPr), &digest)
        .await
        .unwrap();
    t.doc_saves_sweep(&f, &|_| false).await.unwrap();
    t.sample_fold().await;

    let text = exporter.render();
    let n = |name: &str, more: &[&str]| {
        let mut has = vec!["team=\"t-docs\""];
        has.extend_from_slice(more);
        value(&text, name, &has)
    };
    let docs = "kbl_tracker_feature_docs";
    assert_eq!(n(docs, &["kind=\"api\""]), Some(1.0), "{text}");
    assert_eq!(n(docs, &["kind=\"flow\""]), Some(1.0), "{text}");
    assert_eq!(n(docs, &["kind=\"spec\""]), Some(0.0), "{text}");
    let edges = "kbl_tracker_derived_edges";
    for (state, want) in [
        ("applied", 1.0),
        ("skipped", 1.0),
        ("omitted", 0.0),
        ("dismissed", 1.0),
    ] {
        let label = format!("state=\"{state}\"");
        assert_eq!(n(edges, &[&label]), Some(want), "{state}: {text}");
    }
    let props = "kbl_tracker_link_proposals";
    assert_eq!(
        n(props, &["what=\"edge\"", "state=\"accepted\""]),
        Some(1.0),
        "{text}"
    );
    assert_eq!(
        n(props, &["what=\"item_doc\"", "state=\"rejected\""]),
        Some(1.0),
        "{text}"
    );
    assert_eq!(
        n(props, &["what=\"item_doc\"", "state=\"open\""]),
        Some(1.0),
        "{text}"
    );
    assert_eq!(
        n(props, &["what=\"doc\"", "state=\"open\""]),
        Some(0.0),
        "{text}"
    );
    let waits = "kbl_tracker_link_proposal_wait_seconds_count";
    assert_eq!(
        n(waits, &["what=\"edge\"", "outcome=\"accepted\""]),
        Some(1.0),
        "{text}"
    );
    assert_eq!(
        n(waits, &["what=\"item_doc\"", "outcome=\"rejected\""]),
        Some(1.0),
        "{text}"
    );
    let saves = "kbl_tracker_doc_saves_total";
    for outcome in ["saved", "conflict", "expired"] {
        let label = format!("outcome=\"{outcome}\"");
        assert_eq!(n(saves, &[&label]), Some(1.0), "{outcome}: {text}");
    }
    for line in text.lines().filter(|l| l.contains("team=\"t-docs\"")) {
        for named in [f.as_str(), "zed", "w1", "o/r", "t1", a.as_str()] {
            assert!(!line.contains(named), "{named} in {line}");
        }
    }
}

#[tokio::test]
async fn lane_metrics_carry_the_revert_and_rework_baselines() {
    let fake = Fake::default();
    let t = start(&fake).await;
    let m = t.lane_metrics(30, 14).await.unwrap();
    let b = &m["baselines"];
    assert_eq!(b["within_days"], 14);
    assert_eq!(b["lanes"].as_array().unwrap().len(), 3);
    assert_eq!(b["lanes"][0]["settled"], 0);
    assert_eq!(b["stations"], json!([]));
}
