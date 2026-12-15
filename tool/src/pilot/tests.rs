use serde_json::json;

use super::*;

const SHA_W: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_S: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

fn rec(at: u64, by: &str, actor: &str, body: Value) -> Vec<u8> {
    let mut r = json!({ "v": 33, "at_ms": at, "by": by, "actor": actor });
    if by.contains('-') {
        r["sup"] = json!("sup");
    }
    r.as_object_mut()
        .unwrap()
        .extend(body.as_object().unwrap().clone());
    r.to_string().into_bytes()
}

/// A worker bound to KBL claims a KBL item and, wrongly, a Felix one; it asks on each,
/// one answer comes, and the Felix item closes with its question unanswered.
fn log() -> Vec<(u64, Vec<u8>)> {
    let (g, t) = (("gabriel", "person"), ("ingest", "tracker"));
    let w = |at: u64, body: Value| rec(at, "sup-w1", "agent", body);
    let lines = vec![
        rec(1000, g.0, g.1, json!({ "kind": "format_raised", "to": 33 })),
        rec(
            1010,
            "sup",
            "agent",
            json!({ "kind": "worker_started", "worker": "sup-w1", "token_sha256": SHA_W, "supervisor_token_sha256": SHA_S, "project": { "source": "github", "repo": "GetFelix/KBL" } }),
        ),
        rec(
            1020,
            t.0,
            t.1,
            json!({ "kind": "imported", "item": "k1", "source": "github", "upstream_id": "GetFelix/KBL#1", "title": "a KBL bug" }),
        ),
        rec(
            1030,
            t.0,
            t.1,
            json!({ "kind": "imported", "item": "f1", "source": "github", "upstream_id": "GetFelix/felix#2", "title": "a Felix bug" }),
        ),
        rec(
            1040,
            g.0,
            g.1,
            json!({ "kind": "accepted", "item": "k1", "tier": 1 }),
        ),
        rec(
            1050,
            g.0,
            g.1,
            json!({ "kind": "accepted", "item": "f1", "tier": 1 }),
        ),
        w(
            1060,
            json!({ "kind": "claimed", "item": "k1", "attempt": 1, "deadline_ms": 9_000_000 }),
        ),
        w(
            1070,
            json!({ "kind": "question", "item": "k1", "attempt": 1, "text": { "text": "which client?" } }),
        ),
        rec(
            1080,
            g.0,
            g.1,
            json!({ "kind": "answer", "item": "k1", "question": 7, "text": { "text": "the CLI" } }),
        ),
        w(
            1085,
            json!({ "kind": "claimed", "item": "k1", "attempt": 1, "deadline_ms": 9_000_000 }),
        ),
        w(1090, json!({ "kind": "done", "item": "k1", "attempt": 1 })),
        w(
            1100,
            json!({ "kind": "claimed", "item": "f1", "attempt": 1, "deadline_ms": 9_000_000 }),
        ),
        w(
            1110,
            json!({ "kind": "question", "item": "f1", "attempt": 1, "text": { "text": "which region?" } }),
        ),
        rec(
            1120,
            g.0,
            g.1,
            json!({ "kind": "closed", "item": "f1", "why": "dismissed" }),
        ),
    ];
    lines
        .into_iter()
        .enumerate()
        .map(|(i, b)| (i as u64, b))
        .collect()
}

fn row<'a>(out: &'a Value, key: &str) -> &'a Value {
    out["criteria"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["key"] == key)
        .unwrap()
}

#[test]
fn the_log_counts_wrong_project_claims_and_lost_questions_per_project() {
    let out = report(&log(), 0, 10_000, "GetFelix/KBL", &Observed::default()).unwrap();
    assert_eq!(out["records_refused"], 0, "{out:#}");
    let wrong = row(&out, "wrong_project");
    assert_eq!(
        (
            wrong["count"].as_u64(),
            wrong["of"].as_u64(),
            wrong["status"].as_str()
        ),
        (Some(1), Some(3), Some("missed"))
    );
    assert_eq!(
        wrong["by_project"]["wrong_project"],
        json!({ "github:getfelix/felix": 1 })
    );
    let lost = row(&out, "questions_lost");
    assert_eq!(
        (lost["count"].as_u64(), lost["of"].as_u64()),
        (Some(1), Some(2)),
        "{lost:#}"
    );
    assert_eq!(
        lost["by_project"]["answered"],
        json!({ "github:getfelix/kbl": 1 })
    );
}

#[test]
fn nothing_observed_is_untested_never_a_pass() {
    let out = report(&log(), 0, 10_000, "GetFelix/KBL", &Observed::default()).unwrap();
    for key in [
        "onboarding",
        "restart_loss",
        "idle_reason",
        "inbox_answers",
        "status",
        "manual_prompting",
        "kbl_adoption",
    ] {
        assert_eq!(row(&out, key)["status"], "untested", "{key}");
        assert!(
            row(&out, key)["needs"]
                .as_str()
                .is_some_and(|n| !n.is_empty()),
            "{key}"
        );
    }
    // One project with a claim and a finished attempt: concurrent operation is missed, not met.
    assert_eq!(row(&out, "concurrent_projects")["status"], "missed");
    // A window with nothing in it leaves the log's criteria untested too.
    let empty = report(&log(), 50_000, 60_000, "GetFelix/KBL", &Observed::default()).unwrap();
    assert_eq!(row(&empty, "wrong_project")["status"], "untested");
    assert_eq!(row(&empty, "questions_lost")["status"], "untested");
}

#[test]
fn observations_give_raw_counts_beside_percentages() {
    let o = Observed {
        onboarding_minutes: vec![3.5, 6.0],
        status_seconds: vec![40.0],
        routine_roots: Some(20),
        routine_roots_prompted: Some(1),
        answers_out_of_band: Some(0),
        restarts: Some(3),
        work_lost_in_restarts: Some(0),
        kbl_merged_prs: Some(3),
        first_misleading: vec!["Paused reads as stopped".into()],
        ..Observed::default()
    };
    let out = report(&log(), 0, 10_000, "GetFelix/KBL", &o).unwrap();
    let on = row(&out, "onboarding");
    assert_eq!(
        (
            on["count"].as_u64(),
            on["of"].as_u64(),
            on["status"].as_str()
        ),
        (Some(1), Some(2), Some("missed"))
    );
    assert_eq!(row(&out, "status")["status"], "met");
    let prompted = row(&out, "manual_prompting");
    assert_eq!(
        (
            prompted["count"].as_u64(),
            prompted["of"].as_u64(),
            prompted["percent"].as_f64(),
            prompted["status"].as_str()
        ),
        (Some(1), Some(20), Some(5.0), Some("met"))
    );
    assert_eq!(row(&out, "restart_loss")["status"], "met");
    // One answer in KBL of one in all is too few to be a rate; three merged pull requests too.
    assert_eq!(row(&out, "inbox_answers")["status"], "untested");
    assert_eq!(row(&out, "kbl_adoption")["status"], "untested");
    let md = markdown(&out);
    assert!(
        md.contains(
            "| Routine work requiring manual agent prompting | under 10% | 1 of 20 (5.0%) | Met |"
        ),
        "{md}"
    );
    assert!(md.contains("- Paused reads as stopped"), "{md}");
}
