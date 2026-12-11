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
        title: "T".into(),
        text: "x".into(),
        expected_version: 99,
        supersedes: None,
        from_proposal: None,
        affects: vec![],
    };
    assert!(act(Role::Reviewer, stale_commit).await.is_err());
    let upstream = |source: Option<Source>| WorkRecord::RulingProposed {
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
