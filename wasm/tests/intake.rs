//! The page's rule checks answer what the tracker would, in its words.

use kbl_wasm::{Folder, check_source_rules, check_template_rules, source_id_problem};
use serde_json::{Value, json};

fn checked(vendor: &str, source: &str, level: &str, template: &str, rules: Value) -> Value {
    serde_json::from_str(&check_source_rules(
        vendor,
        source,
        level,
        template,
        "",
        &rules.to_string(),
    ))
    .expect("json")
}

#[test]
fn rules_resolve_for_the_source_with_their_findings() {
    let r = checked(
        "github",
        "github:GetFelix/felix",
        "read",
        "",
        json!([{ "name": "all", "mode": "admit" }]),
    );
    assert_eq!(r["ok"], true);
    assert_eq!(r["effective"][0]["repo"], "GetFelix/felix");
    assert_eq!(r["effective"][0]["name"], "all@GetFelix/felix");
    assert!(
        r["findings"][0]["message"]
            .as_str()
            .unwrap()
            .contains("every open issue")
    );
}

#[test]
fn an_open_filter_that_proposes_has_no_finding() {
    let r = checked(
        "github",
        "github:GetFelix/felix",
        "read",
        "",
        json!([{ "name": "all", "mode": "propose" }]),
    );
    assert_eq!(r["ok"], true);
    assert_eq!(r["findings"].as_array().unwrap().len(), 0);
}

#[test]
fn refusals_use_the_trackers_words() {
    let jira = checked(
        "jira",
        "jira:acme.atlassian.net/OPS",
        "read",
        "",
        json!([{ "name": "j", "mode": "admit", "jql": "labels = x ORDER BY created" }]),
    );
    assert_eq!(
        jira["error"],
        "rule \"j@acme.atlassian.net/OPS\": jql must not have ORDER BY; ingest orders the search itself"
    );
    let writes = checked(
        "ado",
        "ado:org/Proj",
        "read",
        "",
        json!([{ "name": "a", "mode": "admit", "comment": true }]),
    );
    assert!(writes["error"].as_str().unwrap().contains("read only"));
    let ok = checked(
        "ado",
        "ado:org/Proj",
        "write",
        "",
        json!([{ "name": "a", "mode": "admit", "comment": true }]),
    );
    assert_eq!(ok["ok"], true);
    let other = checked(
        "github",
        "github:a/b",
        "read",
        "",
        json!([{ "name": "x", "mode": "admit", "repo": "c/d" }]),
    );
    assert!(other["error"].as_str().unwrap().contains("source's own"));
    let bad: Value = serde_json::from_str(&check_source_rules(
        "github",
        "github:a/b",
        "read",
        "",
        "",
        "[{",
    ))
    .unwrap();
    assert!(
        bad["error"]
            .as_str()
            .unwrap()
            .starts_with("rules are not valid JSON")
    );
}

#[test]
fn templates_and_overrides_resolve_like_a_source_naming_them() {
    let template = json!([{ "name": "agent", "mode": "admit", "labels_any": ["agent-ok"] }]);
    let r: Value = serde_json::from_str(&check_source_rules(
        "github",
        "github:a/b",
        "read",
        &template.to_string(),
        r#"{"cap": 3}"#,
        "",
    ))
    .unwrap();
    assert_eq!(r["effective"][0]["cap"], 3);
    let t: Value = serde_json::from_str(&check_template_rules(
        r#"[{"name":"x","mode":"admit","repo":"a/b"}]"#,
    ))
    .unwrap();
    assert!(
        t["error"]
            .as_str()
            .unwrap()
            .contains("a template names no repo")
    );
    assert_eq!(source_id_problem("github", "github:a/b"), "");
    assert!(source_id_problem("jira", "jira:OPS").contains("site/PROJECT"));
}

#[test]
fn places_count_open_and_new_roots_by_repo_or_project() {
    let mut fold = Folder::new();
    let log = [
        json!({ "by": "ingest", "actor": "tracker", "kind": "imported", "item": "r1", "at_ms": 1_000,
                "source": "github", "upstream_id": "GetFelix/felix#1", "title": "one" }),
        json!({ "by": "ingest", "actor": "tracker", "kind": "imported", "item": "r2", "at_ms": 90_000_000,
                "source": "github", "upstream_id": "GetFelix/felix#2", "title": "two" }),
        json!({ "by": "ingest", "actor": "tracker", "kind": "imported", "item": "r3", "at_ms": 90_000_000,
                "source": "jira", "upstream_id": "OPS-7", "title": "three" }),
        json!({ "by": "gabriel", "actor": "person", "kind": "closed", "item": "r1", "why": "completed", "at_ms": 95_000_000 }),
    ];
    for (i, r) in log.iter().enumerate() {
        assert!(fold.apply(i as f64, r.to_string().as_bytes()), "record {i}");
    }
    let places: Value = serde_json::from_str(&fold.places_json(100_000_000.0)).unwrap();
    assert_eq!(
        places,
        json!([
            { "vendor": "github", "place": "GetFelix/felix", "open": 1, "arrived": 1, "last_ms": 90_000_000 },
            { "vendor": "jira", "place": "OPS", "open": 1, "arrived": 1, "last_ms": 90_000_000 },
        ])
    );
}
