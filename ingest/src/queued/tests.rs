use serde_json::json;

use super::*;

#[test]
fn a_report_is_sampled_and_cut_to_fit_the_trackers_cap() {
    let pick =
        |n: usize| json!({ "issue": format!("o/a#{n}"), "title": "t".repeat(200), "tier": 2 });
    let picks: Vec<Value> = (0..500).map(pick).collect();
    let report = json!({
        "ok": true,
        "findings": [{ "level": "ok", "scope": "config", "message": "é".repeat(400) }],
        "rules": [{ "rule": "r", "would_import": picks, "over_cap": [] }],
    });
    let cut = trim(report);
    assert_eq!(
        cut["rules"][0]["would_import"].as_array().unwrap().len(),
        SAMPLE
    );
    assert_eq!(cut["rules"][0]["would_import_total"], 500);
    assert_eq!(cut["rules"][0]["over_cap_total"], 0);
    assert!(
        cut["findings"][0]["message"]
            .as_str()
            .unwrap()
            .ends_with('…')
    );
    assert!(cut.get("trimmed").is_none());
    assert!(size(&cut) <= MAX_REPORT);

    // Many rules with long titles lose their samples, keep their totals.
    let rule = json!({ "rule": "r", "would_import": (0..SAMPLE).map(|n| json!({ "title": "x".repeat(2_000), "n": n })).collect::<Vec<_>>(), "over_cap": [] });
    let big = json!({ "ok": true, "findings": [], "rules": vec![rule; 20] });
    let cut = trim(big);
    assert_eq!(cut["trimmed"], true);
    assert_eq!(cut["rules"][0]["would_import"], json!([]));
    assert_eq!(cut["rules"][0]["would_import_total"], SAMPLE);
    assert!(size(&cut) <= MAX_REPORT);
}
