use serde_json::{Value, json};

use super::*;
use crate::testing::{Script, ok, status};

const NOW: u64 = 1_766_160_000_000; // 2025-12-19T16:00:00Z

fn cfg(keep_titles: bool, reads: u32) -> PagerdutyConfig {
    serde_json::from_value(json!({
        "token_env": "PD_TOKEN",
        "keep_titles": keep_titles,
        "incident_reads_per_poll": reads,
        "services": [
            { "service_id": "PSVC1", "env": "production", "repos": ["github:GetFelix/felix"] }
        ]
    }))
    .unwrap()
}

fn incident(id: &str, service: &str, status: &str) -> Value {
    json!({
        "id": id,
        "title": "Checkout errors for customer acme@example.com",
        "status": status,
        "created_at": "2025-12-19T15:00:00Z",
        "last_status_change_at": "2025-12-19T15:30:00Z",
        "service": { "id": service },
        "html_url": format!("https://acme.pagerduty.com/incidents/{id}")
    })
}

fn pd(script: &Script, keep_titles: bool, reads: u32) -> Pagerduty<PdTransport> {
    Pagerduty::new(
        &cfg(keep_titles, reads),
        PdTransport::Script(script.clone()),
    )
    .unwrap()
}

fn page(incidents: Vec<Value>, more: bool) -> crate::github::Res {
    ok(json!({ "incidents": incidents, "more": more }))
}

#[test]
fn times_print_as_pagerduty_reads_them() {
    assert_eq!(iso(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso(NOW), "2025-12-19T16:00:00Z");
    assert_eq!(parse_utc_ms(&iso(NOW)), Some(NOW));
}

#[tokio::test]
async fn a_mapped_service_s_incident_becomes_a_record_without_its_title() {
    let script = Script::default();
    script.on(
        "GET",
        "/incidents?",
        page(
            vec![
                incident("Q1", "PSVC1", "triggered"),
                incident("Q2", "POTHER", "triggered"),
            ],
            false,
        ),
    );
    let pd = pd(&script, false, 5);
    let read = pd.read(NOW).await.unwrap();
    assert_eq!((read.pages, read.more), (1, false));
    assert_eq!(read.records.len(), 1, "the unmapped service writes nothing");
    let (id, resolved, rec) = &read.records[0];
    assert_eq!((id.as_str(), *resolved), ("Q1", None));
    let WorkRecord::Incident {
        source,
        env,
        repos,
        started_ms,
        url,
        title,
        ..
    } = rec
    else {
        panic!("{rec:?}");
    };
    assert_eq!(*source, IncidentSource::Pagerduty);
    assert_eq!(env, "production");
    assert_eq!(repos[0].repo, "GetFelix/felix");
    assert_eq!(*started_ms, NOW - 3_600_000);
    assert_eq!(
        url.as_deref(),
        Some("https://acme.pagerduty.com/incidents/Q1")
    );
    assert_eq!(*title, None, "titles stay off unless configured");
    // The request asks for the mapped services in the lookback, and only reads.
    let sent = script.sent();
    assert!(sent.iter().all(|r| r.method == "GET"));
    assert!(
        sent[0].url.contains("service_ids[]=PSVC1"),
        "{}",
        sent[0].url
    );
    assert!(
        sent[0].url.contains("since=2025-12-12T16:00:00Z"),
        "{}",
        sent[0].url
    );
}

#[tokio::test]
async fn a_title_is_kept_when_configured_and_a_resolution_is_read() {
    let script = Script::default();
    script.on(
        "GET",
        "/incidents?",
        page(vec![incident("Q1", "PSVC1", "resolved")], false),
    );
    let read = pd(&script, true, 5).read(NOW).await.unwrap();
    let (_, resolved, rec) = &read.records[0];
    assert_eq!(*resolved, Some(NOW - 1_800_000));
    let WorkRecord::Incident { title, .. } = rec else {
        panic!()
    };
    assert!(title.as_deref().unwrap().starts_with("Checkout errors"));
}

#[tokio::test]
async fn what_this_run_wrote_is_not_offered_again_until_it_resolves() {
    let script = Script::default();
    script.on(
        "GET",
        "/incidents?",
        page(vec![incident("Q1", "PSVC1", "triggered")], false),
    );
    let pd = pd(&script, false, 5);
    let read = pd.read(NOW).await.unwrap();
    pd.wrote("Q1", read.records[0].1);
    assert!(pd.read(NOW).await.unwrap().records.is_empty());
    script.on(
        "GET",
        "/incidents?",
        page(vec![incident("Q1", "PSVC1", "resolved")], false),
    );
    let read = pd.read(NOW).await.unwrap();
    assert_eq!(read.records.len(), 1);
    assert_eq!(read.records[0].1, Some(NOW - 1_800_000));
}

#[tokio::test]
async fn the_page_budget_is_honoured() {
    let script = Script::default();
    script.on_seq(
        "GET",
        "/incidents?",
        vec![
            page(vec![incident("Q1", "PSVC1", "triggered")], true),
            page(vec![incident("Q2", "PSVC1", "triggered")], true),
            page(vec![incident("Q3", "PSVC1", "triggered")], false),
        ],
    );
    let read = pd(&script, false, 2).read(NOW).await.unwrap();
    assert_eq!((read.pages, read.more, read.records.len()), (2, true, 2));
    let sent = script.sent();
    assert_eq!(sent.len(), 2);
    assert!(sent[1].url.contains("offset=1"), "{}", sent[1].url);
}

#[tokio::test]
async fn a_refusal_or_a_rate_limit_ends_the_read() {
    for (code, says) in [(429, "slow down"), (401, "incidents:read"), (500, "500")] {
        let script = Script::default();
        script.on("GET", "/incidents?", status(code, &[]));
        let e = pd(&script, false, 5).read(NOW).await.unwrap_err();
        assert!(format!("{e:#}").contains(says), "{code}: {e:#}");
    }
}

#[test]
fn the_config_is_checked() {
    let base = json!({
        "token_env": "PD_TOKEN",
        "services": [{ "service_id": "PSVC1", "env": "production", "repos": ["github:GetFelix/felix"] }]
    });
    let check = |edit: &dyn Fn(&mut Value)| {
        let mut v = base.clone();
        edit(&mut v);
        serde_json::from_value::<PagerdutyConfig>(v)
            .map_err(anyhow::Error::from)
            .and_then(|c| c.check())
    };
    assert!(check(&|_| {}).is_ok());
    assert!(check(&|v| v["token_file"] = json!("/run/pd")).is_err());
    assert!(check(&|v| v["api"] = json!("http://api.pagerduty.com")).is_err());
    assert!(check(&|v| v["services"] = json!([])).is_err());
    assert!(check(&|v| v["services"][0]["repos"] = json!(["GetFelix/felix"])).is_err());
    assert!(check(&|v| v["services"][0]["env"] = json!("prod east")).is_err());
    assert!(check(&|v| v["incident_reads_per_poll"] = json!(0)).is_err());
    assert!(check(&|v| v["title"] = json!(true)).is_err());
    let twice = json!([
        { "service_id": "PSVC1", "env": "production", "repos": ["github:GetFelix/felix"] },
        { "service_id": "PSVC1", "env": "staging", "repos": ["github:GetFelix/felix"] }
    ]);
    assert!(check(&|v| v["services"] = twice.clone()).is_err());
}
