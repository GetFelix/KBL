use serde_json::json;

use super::*;

const H: u64 = 3_600_000;
const DAY: u64 = 24 * H;

fn rec(at: u64, by: (&str, &str), body: Value) -> Vec<u8> {
    let mut r = json!({ "at_ms": at, "by": by.0, "actor": by.1, "v": 8 });
    r.as_object_mut()
        .unwrap()
        .extend(body.as_object().unwrap().clone());
    r.to_string().into_bytes()
}

/// One fix a person accepted and closed as merged, at offsets 0 to 3.
fn log() -> Vec<(u64, Vec<u8>)> {
    let t = ("ingest", "tracker");
    let p = ("gabriel", "person");
    vec![
        rec(0, p, json!({ "kind": "format_raised", "to": 8, "v": 8 })),
        rec(DAY, t, json!({ "kind": "imported", "item": "i1", "source": "github", "upstream_id": "o/r#1", "title": "i1" })),
        rec(DAY + H, p, json!({ "kind": "accepted", "item": "i1", "tier": 1 })),
        rec(DAY + 2 * H, p, json!({ "kind": "closed", "item": "i1", "why": "merged" })),
    ]
    .into_iter()
    .enumerate()
    .map(|(n, r)| (n as u64, r))
    .collect()
}

#[test]
fn a_past_export_is_reproduced_after_new_records() {
    let mut records = log();
    let first = export(&records, 14, None, Some(3), 9 * DAY).unwrap();
    assert_eq!(first["at"], 3);
    assert_eq!(first["scorecard"]["to_ms"], DAY + 2 * H);
    assert_eq!(first["scorecard"]["overall"]["merged"], 1);

    let p = ("gabriel", "person");
    records.push((
        4,
        rec(5 * DAY, p, json!({ "kind": "reopened", "item": "i1" })),
    ));
    let again = export(&records, 14, None, Some(3), 20 * DAY).unwrap();
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&again).unwrap()
    );

    // A live export names the same window back.
    let live = export(&records, 14, None, None, 6 * DAY).unwrap();
    let replayed = export(&records, 14, Some(6 * DAY), Some(4), 30 * DAY).unwrap();
    assert_eq!(live, replayed);
    assert_eq!(
        live["command"],
        format!(
            "kbl-tool work scorecard --days 14 --to-ms {} --at 4",
            6 * DAY
        )
    );
    assert!(export(&records, 14, None, Some(9), 6 * DAY).is_err());
    assert!(export(&records, 14, Some(DAY), None, 6 * DAY).is_err());
}

#[test]
fn csv_and_markdown_carry_the_same_figures_and_withhold_the_same_ones() {
    let out = export(&log(), 14, None, Some(3), 0).unwrap();
    let csv = csv(&out);
    let mut lines = csv.lines();
    let names: Vec<&str> = lines.next().unwrap().split(',').collect();
    let all: Vec<&str> = lines.next().unwrap().split(',').collect();
    let cell = |n: &str| all[names.iter().position(|x| *x == n).unwrap()];
    assert_eq!(cell("merged"), "1");
    assert_eq!(cell("touches"), "2");
    assert_eq!(cell("touches_per_fix"), "");
    assert_eq!(cell("min_merged"), "20");
    let md = markdown(&out);
    assert!(md.contains("| merged | 1 | 1 | 1 |"), "{md}");
    assert!(md.contains("| touches_per_fix | - | - | - |"), "{md}");
}

#[test]
fn a_model_name_cannot_become_a_formula_or_split_a_row() {
    assert_eq!(field("=1+1"), "'=1+1");
    assert_eq!(field("a,\"b\""), "\"a,\"\"b\"\"\"");
    assert_eq!(field("claude"), "claude");
}
