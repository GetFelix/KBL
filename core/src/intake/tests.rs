use super::*;

fn rule(json: serde_json::Value) -> Rule {
    serde_json::from_value(json).unwrap()
}

#[test]
fn vendor_fields_stay_with_their_vendor() {
    let jql = rule(serde_json::json!({"name": "a", "repo": "site/P", "mode": "admit", "jql": "x"}));
    assert!(check_rules("jira", std::slice::from_ref(&jql)).is_ok());
    let err = check_rules("github", &[jql]).unwrap_err();
    assert!(err.contains("jql and components are for jira"), "{err}");
    let write =
        rule(serde_json::json!({"name": "a", "repo": "o/r", "mode": "admit", "comment": true}));
    assert!(check_rules("github", &[write]).is_err());
}

#[test]
fn names_are_unique_and_skip_is_short() {
    let r = rule(serde_json::json!({"name": "a", "repo": "o/r", "mode": "admit"}));
    let err = check_rules("github", &[r.clone(), r]).unwrap_err();
    assert!(err.contains("listed twice"), "{err}");
    let long = rule(serde_json::json!({
        "name": "x".repeat(121), "repo": "o/r", "mode": "admit", "triage": "skip"
    }));
    assert!(check_rules("github", &[long]).is_err());
}

#[test]
fn writes_back_counts_opened_prerequisites() {
    let r = rule(
        serde_json::json!({"name": "a", "repo": "o/r", "mode": "admit", "open_prerequisites": true}),
    );
    assert!(r.writes_back());
}
