//! Incidents through ingest: one from an incident source goes on the log,
//! a hand-written one is a person's, and an attribution never is ingest's.

use kbl_core::work::{FORMAT_V60, IncidentSource, Target};

use super::*;

fn incident(source: IncidentSource) -> WorkRecord {
    WorkRecord::Incident {
        source,
        id: "Q1".into(),
        env: "production".into(),
        repos: vec![Target {
            source: "github".into(),
            repo: "GetFelix/felix".into(),
        }],
        started_ms: 1_000,
        resolved_ms: None,
        url: None,
        title: None,
    }
}

fn why(e: Result<Value, Error>) -> String {
    match e {
        Err(Error::Refused { why }) => why,
        Err(e) => format!("{e}"),
        Ok(v) => panic!("accepted: {v}"),
    }
}

#[tokio::test]
async fn ingest_writes_an_incident_from_a_source_and_nothing_a_person_decides() {
    let fake = Fake::default();
    let t = start(&fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V60 })
        .await
        .unwrap();
    t.ingest_record(key("ingest-pd"), incident(IncidentSource::Pagerduty))
        .await
        .unwrap();
    let e = t
        .ingest_record(key("ingest-pd"), incident(IncidentSource::Manual))
        .await;
    assert_eq!(why(e), "not_allowed");
    let attributed = WorkRecord::IncidentAttributed {
        source: IncidentSource::Pagerduty,
        id: "Q1".into(),
        roots: vec![],
    };
    assert_eq!(
        why(t.ingest_record(key("ingest-pd"), attributed).await),
        "not_allowed"
    );
    let core = t.0.core.lock().await;
    assert_eq!(core.state.incidents.len(), 1);
    assert!(core.state.incidents[0].attributed.is_none());
}
