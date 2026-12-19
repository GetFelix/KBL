//! Incidents from PagerDuty, written beside the source's own records.

use super::*;
use crate::pagerduty::{Pagerduty, PagerdutyConfig, PdTransport};
use crate::testing::status;
use kbl_core::work::{FORMAT_V59, FORMAT_V60, IncidentSource};

fn pd(script: &Script) -> Pagerduty<PdTransport> {
    let cfg: PagerdutyConfig = serde_json::from_value(json!({
        "token_env": "PD_TOKEN",
        "services": [
            { "service_id": "PSVC1", "env": "production", "repos": ["github:GetFelix/felix"] }
        ]
    }))
    .unwrap();
    Pagerduty::new(&cfg, PdTransport::Script(script.clone())).unwrap()
}

fn listing(script: &Script, status: &str) {
    script.on(
        "GET",
        "/incidents?",
        ok(json!({ "more": false, "incidents": [{
            "id": "Q1", "status": status, "title": "checkout down",
            "created_at": "2027-01-15T11:00:00Z",
            "last_status_change_at": "2027-01-15T12:00:00Z",
            "service": { "id": "PSVC1" },
            "html_url": "https://acme.pagerduty.com/incidents/Q1"
        }] })),
    );
}

fn incidents(rig: &Rig) -> Vec<WorkRecord> {
    rig.tracker
        .records()
        .into_iter()
        .filter(|r| matches!(r, WorkRecord::Incident { .. }))
        .collect()
}

#[tokio::test]
async fn a_listed_incident_is_written_once_and_again_when_it_resolves() {
    let rig = rig_at(FORMAT_V60);
    rig.list(vec![]);
    let script = Script::default();
    listing(&script, "triggered");
    let ingest = rig
        .ingest(json!([admit_rule()]))
        .with_incidents(Some(pd(&script)));
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    assert_eq!(incidents(&rig).len(), 1);
    let s = rig.tracker.state();
    let inc = s.incident(IncidentSource::Pagerduty, "Q1").unwrap();
    assert_eq!(
        (inc.env.as_str(), inc.title.as_deref()),
        ("production", None)
    );
    listing(&script, "resolved");
    ingest.poll(false).await.unwrap();
    let s = rig.tracker.state();
    let inc = s.incident(IncidentSource::Pagerduty, "Q1").unwrap();
    assert!(inc.resolved_ms.is_some());
    assert_eq!(incidents(&rig).len(), 2);
}

#[tokio::test]
async fn pagerduty_s_failure_holds_up_nothing_else() {
    let rig = rig_at(FORMAT_V60);
    rig.list(vec![issue(41, |_| {})]);
    let script = Script::default();
    script.on("GET", "/incidents?", status(429, &[]));
    let ingest = rig
        .ingest(json!([admit_rule()]))
        .with_incidents(Some(pd(&script)));
    ingest.poll(false).await.unwrap();
    assert!(incidents(&rig).is_empty());
    assert_eq!(rig.tracker.count("imported"), 1);
}

#[tokio::test]
async fn a_log_below_the_format_writes_none_and_reads_again() {
    let rig = rig_at(FORMAT_V59);
    rig.list(vec![]);
    let script = Script::default();
    listing(&script, "triggered");
    let ingest = rig
        .ingest(json!([admit_rule()]))
        .with_incidents(Some(pd(&script)));
    ingest.poll(false).await.unwrap();
    assert!(rig.tracker.state().incidents.is_empty());
    // Not remembered as written: after the raise the next poll writes it.
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V60 });
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.state().incidents.len(), 1);
}
