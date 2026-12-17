//! The fold's performance budget on a 10,000-item log, and the dependency graph's layout of a
//! feature at its ceiling. These ran against the TypeScript page's wasm build in node; the app
//! calls the same `Folder`, so they run here on the crate itself. Timings compare two runs of
//! the same build where they can, because runner speed scales both alike.

use std::time::Instant;

use kbl_wasm::Folder;
use serde_json::{Value, json};

/// The log size the page is held to (docs/design/dioxus-port.md).
const ITEMS: usize = 10_000;
const SMALL_ITEMS: usize = 1_000;
/// A linear fold costs the same per record at any size; quadratic work grows it with size.
const MAX_PER_RECORD_GROWTH: f64 = 4.0;
const HANG_MS: f64 = 10_000.0;
/// A feature at its ceiling: 200 items (the feature and 199 under it) and 1,000 links.
const GRAPH_ITEMS: usize = 199;
const GRAPH_LINKS: usize = 1_000;
const GRAPH_BUDGET_MS: f64 = 150.0;
/// The budgets are for an optimised build, as the page ships; `cargo test` builds without
/// optimisation, which runs these about five times slower, so the fixed limits stretch by this.
/// The per-record ratio needs no stretch: both folds run in the same build.
const SLOW: f64 = if cfg!(debug_assertions) { 6.0 } else { 1.0 };

fn ms_since(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

/// An ordinary log of `n` items spread over four repos and every stage.
fn big_log(n: usize) -> Vec<Vec<u8>> {
    let mut log = Vec::new();
    let mut at: u64 = 1_700_000_000_000;
    let mut rec = |r: Value| {
        let mut base = json!({ "actor": "person", "by": "maintainer", "at_ms": at });
        at += 1;
        base.as_object_mut()
            .unwrap()
            .extend(r.as_object().unwrap().clone());
        log.push(base.to_string().into_bytes());
    };
    let repos = [
        "GetFelix/felix",
        "GetFelix/felix-gateway",
        "GetFelix/KBL",
        "GetFelix/felix-blocks",
    ];
    for i in 0..n {
        let item = format!("gh-{}", 100_000 + i);
        let repo = repos[i % repos.len()];
        let tier = 1 + (i % 3);
        rec(
            json!({ "kind": "imported", "item": item, "source": "github",
                    "title": format!("Item {i}: a recorded title of ordinary length"),
                    "upstream_id": format!("{repo}#{}", 100_000 + i) }),
        );
        let stage = i % 7;
        if stage == 0 {
            continue;
        }
        rec(json!({ "kind": "triaged", "item": item, "tier": tier, "why": "seen in the field" }));
        rec(json!({ "kind": "accepted", "item": item, "tier": tier }));
        if stage < 3 {
            continue;
        }
        rec(
            json!({ "actor": "agent", "by": "agent-1", "kind": "claimed", "item": item,
                    "attempt": 1, "deadline_ms": 1_700_003_600_000u64 }),
        );
        if stage == 3 {
            continue;
        }
        rec(
            json!({ "actor": "agent", "by": "agent-1", "kind": "done", "item": item,
                    "attempt": 1, "cost_micros": 1_000_000 }),
        );
        if stage == 5 {
            rec(json!({ "kind": "closed", "item": item, "why": "merged" }));
        }
    }
    log
}

/// Folds a log of `n` items and reads the rows, as the page does on load.
fn time_fold(n: usize) -> (f64, Folder) {
    let log = big_log(n);
    let mut fold = Folder::new();
    let start = Instant::now();
    for (i, p) in log.iter().enumerate() {
        assert!(fold.apply(i as f64, p), "record {i}");
    }
    let rows: Vec<Value> = serde_json::from_str(&fold.items_json()).unwrap();
    let ms = ms_since(start);
    assert_eq!(rows.len(), n);
    (ms / log.len() as f64, fold)
}

#[test]
fn folding_ten_thousand_items_costs_about_the_same_per_record_as_a_thousand() {
    time_fold(SMALL_ITEMS);
    let small = (0..3)
        .map(|_| time_fold(SMALL_ITEMS).0)
        .fold(f64::INFINITY, f64::min);
    let start = Instant::now();
    let (big, _) = time_fold(ITEMS);
    let ms = ms_since(start);
    println!(
        "fold of {ITEMS} items: {ms:.0} ms, per record {:.2}x the {SMALL_ITEMS}-item fold",
        big / small
    );
    assert!(ms < HANG_MS * SLOW, "{ms:.0} ms: the fold hung");
    assert!(
        big < small * MAX_PER_RECORD_GROWTH,
        "per-record cost grew {:.1}x from {SMALL_ITEMS} to {ITEMS} items (limit {MAX_PER_RECORD_GROWTH}x)",
        big / small
    );
}

/// Home reads the flow once per snapshot, so one read must stay cheap on a log of this size.
#[test]
fn one_flow_read_over_ten_thousand_items_stays_well_under_the_hang_limit() {
    let (_, fold) = time_fold(ITEMS);
    let now = 1_700_100_000_000.0;
    fold.flow_json(now, 14);
    let start = Instant::now();
    let r: Value = serde_json::from_str(&fold.flow_json(now, 14)).unwrap();
    let ms = ms_since(start);
    println!("flow_json over {ITEMS} items: {ms:.1} ms");
    assert_eq!(r["per_day"].as_array().map(Vec::len), Some(14));
    assert!(ms < 250.0 * SLOW, "{ms:.0} ms for one flow read");
}

#[test]
fn two_hundred_items_and_a_thousand_links_lay_out_inside_the_budget() {
    let mut times = Vec::new();
    let mut map_times = Vec::new();
    for _ in 0..3 {
        let mut f = Folder::new();
        let mut at = 0u64;
        let mut send = |f: &mut Folder, r: Value| {
            let mut base = json!({ "v": 30, "actor": "person", "by": "ana", "at_ms": 1000 + at });
            at += 1;
            base.as_object_mut()
                .unwrap()
                .extend(r.as_object().unwrap().clone());
            let offset = f.at() + 1.0;
            assert!(f.apply(offset, base.to_string().as_bytes()), "{r}");
        };
        send(&mut f, json!({ "kind": "format_raised", "to": 30 }));
        send(
            &mut f,
            json!({ "kind": "feature_created", "item": "big", "title": "Big", "owner": "ana",
                    "source": "github", "repo": "GetFelix/felix", "items": 200, "max_depth": 6 }),
        );
        let ids: Vec<String> = (0..GRAPH_ITEMS).map(|i| format!("n{i:03}")).collect();
        for id in &ids {
            send(
                &mut f,
                json!({ "kind": "proposed", "item": id, "parent": "big", "key": id,
                        "work": "test", "title": id }),
            );
        }
        let mut wanted = Vec::new();
        for i in 1..ids.len() {
            for back in [1, 2, 3, 5, 8, 13, 21, 34] {
                if i >= back {
                    wanted.push((ids[i].clone(), ids[i - back].clone()));
                }
            }
        }
        assert!(
            wanted.len() >= GRAPH_LINKS,
            "{} possible links",
            wanted.len()
        );
        for (item, to) in wanted.iter().take(GRAPH_LINKS) {
            send(&mut f, json!({ "kind": "linked", "item": item, "to": to }));
        }
        let start = Instant::now();
        let g: Value = serde_json::from_str(&f.feature_graph_json("big")).unwrap();
        times.push(ms_since(start));
        assert_eq!(g["nodes"].as_array().map(Vec::len), Some(GRAPH_ITEMS));
        assert_eq!(g["edges"].as_array().map(Vec::len), Some(GRAPH_LINKS));
        let start = Instant::now();
        let m: Value = serde_json::from_str(&f.work_map_json()).unwrap();
        map_times.push(ms_since(start));
        assert_eq!(m["nodes"].as_array().map(Vec::len), Some(GRAPH_ITEMS));
        assert_eq!(m["links"].as_array().map(Vec::len), Some(GRAPH_LINKS));
    }
    let best = times.into_iter().fold(f64::INFINITY, f64::min);
    let limit = GRAPH_BUDGET_MS * SLOW;
    println!("graph of {GRAPH_ITEMS} items: {best:.1} ms, budget {limit} ms");
    assert!(best < limit, "{best:.1} ms over the {limit} ms budget");
    let best = map_times.into_iter().fold(f64::INFINITY, f64::min);
    println!("work map of {GRAPH_ITEMS} items: {best:.1} ms, budget {limit} ms");
    assert!(
        best < limit,
        "work map: {best:.1} ms over the {limit} ms budget"
    );
}
