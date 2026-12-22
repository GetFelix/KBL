//! Home's live tail, through the fold the page runs.

use kbl_wasm::{Folder, TAIL_LINES};
use serde_json::Value;

fn imported(item: &str) -> String {
    format!(
        r#"{{"at_ms":1,"by":"ingest","actor":"tracker","kind":"imported","item":"{item}","source":"github","upstream_id":"a/b#{item}","title":"T"}}"#
    )
}

fn feed(f: &mut Folder, records: &[String]) {
    for (offset, r) in records.iter().enumerate() {
        f.apply(offset as f64, r.as_bytes());
    }
}

fn tail(f: &Folder) -> Vec<Value> {
    serde_json::from_str(&f.tail_json()).unwrap()
}

#[test]
fn the_tail_keeps_the_newest_in_order_and_a_replay_adds_nothing() {
    let mut records: Vec<String> = (0..25).map(|n| imported(&format!("i{n}"))).collect();
    records.extend((0..25).map(|n| {
        format!(r#"{{"at_ms":2,"by":"ana","actor":"person","kind":"accepted","item":"i{n}"}}"#)
    }));
    let mut f = Folder::new();
    feed(&mut f, &records);
    let items: Vec<String> = tail(&f)
        .iter()
        .map(|e| e["item"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(items.len(), TAIL_LINES);
    let newest: Vec<String> = (5..25).map(|n| format!("i{n}")).collect();
    assert_eq!(items, newest);

    // A resubscribe delivers a range the fold already has.
    let before = tail(&f);
    for (offset, r) in records.iter().enumerate().skip(30) {
        assert!(!f.apply(offset as f64, r.as_bytes()));
    }
    assert_eq!(tail(&f), before);
}

#[test]
fn a_refused_record_is_no_event_and_a_merge_is_one() {
    let status = |phase: &str| {
        format!(
            r#"{{"at_ms":6,"by":"ingest","actor":"tracker","kind":"pr_status","item":"r1","status":{{"pr":"a/b#9","phase":"{phase}","review":"approved","checks":"green"}}}}"#
        )
    };
    let claim = |by: &str| {
        format!(
            r#"{{"at_ms":3,"by":"{by}","actor":"agent","kind":"claimed","item":"r1","attempt":1,"deadline_ms":1800000090000}}"#
        )
    };
    let records = [
        imported("r1"),
        r#"{"at_ms":2,"by":"ana","actor":"person","kind":"accepted","item":"r1"}"#.to_string(),
        claim("w1"),
        // Refused: w1 holds the item.
        claim("w2"),
        r#"{"at_ms":4,"by":"w1","actor":"agent","kind":"progress","item":"r1","attempt":1,"note":{"text":"opened"},"pr":"a/b#9"}"#.to_string(),
        r#"{"at_ms":5,"by":"w1","actor":"agent","kind":"done","item":"r1","attempt":1}"#.to_string(),
        status("open"),
        status("merged"),
        status("merged"),
    ];
    let mut f = Folder::new();
    feed(&mut f, &records);
    let seen: Vec<(String, String)> = tail(&f)
        .iter()
        .map(|e| {
            (
                e["kind"].as_str().unwrap().to_string(),
                e["by"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let expected = [
        ("accepted", "ana"),
        ("claimed", "w1"),
        ("done", "w1"),
        ("merged", "ingest"),
    ];
    assert_eq!(seen, expected.map(|(k, b)| (k.to_string(), b.to_string())));
}
