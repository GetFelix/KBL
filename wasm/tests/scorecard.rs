//! The factory scorecard: merged fixes only, no rate under 20 of them, escapes within 14
//! days, and a model row for each model that claimed work on a fix.

use kbl_wasm::Folder;
use serde_json::{Value, json};

const H: u64 = 3_600_000;
const DAY: u64 = 24 * H;

const T: (&str, &str) = ("ingest", "tracker");
const P: (&str, &str) = ("gabriel", "person");
const A: (&str, &str) = ("w1", "agent");

fn put_by(fold: &mut Folder, t: u64, who: (&str, &str), sup: Option<&str>, r: Value) {
    let mut rec = json!({ "at_ms": t, "by": who.0, "actor": who.1, "v": 53 });
    let o = rec.as_object_mut().unwrap();
    o.extend(r.as_object().unwrap().clone());
    if let Some(s) = sup {
        o.insert("sup".into(), json!(s));
    }
    let at = fold.at() + 1.0;
    assert!(fold.apply(at, rec.to_string().as_bytes()), "{r}");
}

fn put(fold: &mut Folder, t: u64, who: (&str, &str), r: Value) {
    put_by(fold, t, who, None, r);
}

fn setup() -> Folder {
    let mut f = Folder::new();
    put(&mut f, 0, P, json!({ "kind": "format_raised", "to": 53 }));
    for (unit, price) in [("input", 1_000_000u64), ("output", 2_000_000)] {
        put(
            &mut f,
            0,
            P,
            json!({ "kind": "price_set", "model": "m1", "unit": unit, "price_micros": price }),
        );
    }
    f
}

fn pr(n: u32) -> String {
    format!("GetFelix/felix#{n}")
}

fn open(f: &mut Folder, t: u64, n: u32) -> String {
    let id = format!("r{n}");
    put(
        f,
        t,
        T,
        json!({ "kind": "imported", "item": id, "source": "github",
                "upstream_id": pr(n), "title": id }),
    );
    put(
        f,
        t,
        P,
        json!({ "kind": "accepted", "item": id, "tier": 1 }),
    );
    id
}

/// Claimed by `who`, then merged at `t`.
fn finish(f: &mut Folder, t: u64, n: u32, who: (&str, &str), sup: Option<&str>) {
    let id = format!("r{n}");
    put_by(
        f,
        t,
        who,
        sup,
        json!({ "kind": "claimed", "item": id, "attempt": 1, "deadline_ms": 9_000_000_000_000u64 }),
    );
    put_by(
        f,
        t,
        who,
        sup,
        json!({ "kind": "progress", "item": id, "attempt": 1, "note": { "text": "pr" }, "pr": pr(n) }),
    );
    put_by(
        f,
        t,
        who,
        sup,
        json!({ "kind": "done", "item": id, "attempt": 1,
                "usage": [{ "unit": "tokens", "model": "m1", "input": 100, "output": 50 }] }),
    );
    put(
        f,
        t,
        T,
        json!({ "kind": "pr_status", "item": id, "status": { "pr": pr(n), "phase": "merged",
                "review": "approved", "checks": "green" } }),
    );
    put(
        f,
        t,
        T,
        json!({ "kind": "closed", "item": id, "why": "merged" }),
    );
}

fn merged(f: &mut Folder, t: u64, n: u32) {
    open(f, t, n);
    finish(f, t, n, A, None);
}

fn card(f: &Folder, now: u64, days: u32) -> Value {
    serde_json::from_str(&f.scorecard_json(now as f64, days)).unwrap()
}

const RATES: [&str; 8] = [
    "per_day",
    "touches_per_fix",
    "wait_p50_ms",
    "wait_p85_ms",
    "escaped_share",
    "cost_median_micros",
    "cost_p85_micros",
    "cost_mean_micros",
];

#[test]
fn rates_are_withheld_under_20_merged_fixes_and_counts_are_not() {
    let mut f = setup();
    for n in 1..=19 {
        merged(&mut f, DAY + u64::from(n), n);
    }
    let c = card(&f, 2 * DAY, 14);
    let all = &c["overall"];
    assert_eq!(all["merged"], 19);
    assert_eq!(all["touches"], 19);
    assert_eq!(all["escaped"], 0);
    assert_eq!(all["cost_micros"], 19 * 200);
    for rate in RATES {
        assert_eq!(all[rate], Value::Null, "{rate}");
        assert_eq!(c["by_lane"][0][rate], Value::Null, "{rate}");
    }

    merged(&mut f, DAY + 20, 20);
    let c = card(&f, 2 * DAY, 14);
    let all = &c["overall"];
    for rate in RATES {
        assert_ne!(all[rate], Value::Null, "{rate}");
    }
    assert_eq!(c["by_lane"][0]["lane"], "no lane");
    assert_eq!(all["per_day"]["value"], 20.0 / 14.0);
    assert_eq!(
        all["touches_per_fix"],
        json!({ "value": 1.0, "lo": 1.0, "hi": 1.0 })
    );
    assert_eq!(all["cost_median_micros"], 200);
    assert_eq!(all["escaped_share"]["value"], 0.0);
    assert!(all["escaped_share"]["hi"].as_f64().unwrap() > 0.1);
    let lo = all["per_day"]["lo"].as_f64().unwrap();
    let hi = all["per_day"]["hi"].as_f64().unwrap();
    assert!(lo < hi, "all the merges were on one day: {lo} {hi}");
    assert_eq!(card(&f, 2 * DAY, 14), c, "the same log, the same intervals");
}

#[test]
fn only_merged_fix_roots_count() {
    let mut f = setup();
    merged(&mut f, DAY, 1);
    // Completed without a merge.
    open(&mut f, DAY, 2);
    put(
        &mut f,
        DAY,
        P,
        json!({ "kind": "closed", "item": "r2", "why": "completed" }),
    );
    // A child of a fix, closed as merged, is part of its root's tree and not a fix of its own.
    open(&mut f, DAY, 3);
    put(
        &mut f,
        DAY,
        P,
        json!({ "kind": "proposed", "item": "kid", "parent": "r3", "key": "k1",
                "work": "fix", "title": "child" }),
    );
    put(
        &mut f,
        DAY,
        P,
        json!({ "kind": "closed", "item": "kid", "why": "merged" }),
    );
    assert_eq!(card(&f, 2 * DAY, 14)["overall"]["merged"], 1);
    assert_eq!(card(&f, 30 * DAY, 14)["overall"]["merged"], 0);
}

#[test]
fn a_revert_or_reopen_within_14_days_is_an_escaped_defect() {
    let mut f = setup();
    for n in 1..=3 {
        merged(&mut f, DAY, n);
    }
    put(
        &mut f,
        3 * DAY,
        P,
        json!({ "kind": "reopened", "item": "r3" }),
    );
    put(
        &mut f,
        15 * DAY,
        T,
        json!({ "kind": "reverted", "item": "r1", "pr": pr(100) }),
    );
    put(
        &mut f,
        15 * DAY + 1,
        T,
        json!({ "kind": "reverted", "item": "r2", "pr": pr(101) }),
    );
    let all = &card(&f, 20 * DAY, 30)["overall"];
    assert_eq!(all["merged"], 3, "a reopened fix still merged");
    assert_eq!(all["escaped"], 2, "14 days after counts, later does not");
}

fn main_status(f: &mut Folder, t: u64, head: char, red: bool) {
    let mut r = json!({ "kind": "main_status", "source": "github", "repo": "GetFelix/felix",
                        "head": head.to_string().repeat(40),
                        "state": if red { "red" } else { "green" } });
    if red {
        r["check"] = json!("ci");
    }
    put(f, t, T, r);
}

#[test]
fn a_red_branch_blames_a_merge_only_when_it_is_the_one_suspect() {
    let mut f = setup();
    main_status(&mut f, H, 'a', false);
    for n in 1..=3 {
        merged(&mut f, DAY, n);
    }
    main_status(&mut f, DAY + H, 'b', true);
    assert_eq!(card(&f, 2 * DAY, 14)["overall"]["escaped"], 0);

    main_status(&mut f, DAY + 2 * H, 'c', false);
    merged(&mut f, DAY + 3 * H, 4);
    main_status(&mut f, DAY + 4 * H, 'd', true);
    assert_eq!(card(&f, 2 * DAY, 14)["overall"]["escaped"], 1);
}

#[test]
fn a_fix_two_models_worked_counts_under_each_and_is_marked() {
    let mut f = setup();
    let hash = |c: char| c.to_string().repeat(64);
    for (worker, model, c) in [("sup-a", "small", 'a'), ("sup-b", "large", 'b')] {
        put(
            &mut f,
            H,
            ("sup", "agent"),
            json!({ "kind": "worker_started", "worker": worker, "model": model,
                    "token_sha256": hash(c), "supervisor_token_sha256": hash('f') }),
        );
    }
    open(&mut f, DAY, 1);
    put_by(
        &mut f,
        DAY,
        ("sup-a", "agent"),
        Some("sup"),
        json!({ "kind": "claimed", "item": "r1", "attempt": 1, "deadline_ms": 9_000_000_000_000u64 }),
    );
    put_by(
        &mut f,
        DAY,
        ("sup-a", "agent"),
        Some("sup"),
        json!({ "kind": "released", "item": "r1", "attempt": 1 }),
    );
    put_by(
        &mut f,
        DAY,
        ("sup-b", "agent"),
        Some("sup"),
        json!({ "kind": "claimed", "item": "r1", "attempt": 2, "deadline_ms": 9_000_000_000_000u64 }),
    );
    put(
        &mut f,
        DAY,
        P,
        json!({ "kind": "closed", "item": "r1", "why": "merged" }),
    );
    let c = card(&f, 2 * DAY, 14);
    assert_eq!(c["overall"]["merged"], 1);
    let rows: Vec<_> = c["by_model"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["model"].as_str().unwrap(),
                m["merged"].as_u64().unwrap(),
                m["also_under_another"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(rows, [("large", 1, 1), ("small", 1, 1)]);
}
