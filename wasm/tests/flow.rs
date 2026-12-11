//! Flow docs through the wasm surface: the list form's reading of a text, its
//! bindings as the summary holds them, and the overlay the page shows, which is
//! the native fold's overlay with each item at its recorded stage.

use kbl_core::codec::Codec;
use kbl_core::doc_read::summarize;
use kbl_core::names::ItemId;
use kbl_core::work::DocKind;
use kbl_core::work::WorkLogged;
use kbl_core::work_fold::fold;
use serde_json::{Value, json};

fn parse(s: String) -> Value {
    serde_json::from_str(&s).unwrap()
}

const FLOW: &str = "flowchart LR
  %% kbl A -> api/orders.yaml#GET /orders
  %% kbl B -> docs/orders.md
  A[\"<img src=x onerror=alert(1)>\"] -->|<script>alert(1)</script>| B(Keep a week)
  click A \"javascript:alert(1)\"
";

#[test]
fn a_flow_text_reads_as_steps_with_hostile_labels_as_text() {
    let r = parse(kbl_wasm::flow_read(FLOW));
    let d = &r["diagram"];
    assert_eq!(d["kind"], "flowchart");
    assert_eq!(d["nodes"][0]["label"], "<img src=x onerror=alert(1)>");
    assert_eq!(d["edges"][0]["label"], "<script>alert(1)</script>");
    assert_eq!(
        d["unsupported"],
        json!([{ "feature": "html", "line": 4 }, { "feature": "click", "line": 5 }])
    );
    assert_eq!(
        r["bindings"][0],
        json!({ "id": "A", "doc": "api/orders.yaml", "section": "GET /orders" })
    );
    // The bindings are the summary ingest writes for the same text.
    let s = summarize(DocKind::Flow, "docs/order.mmd", FLOW.as_bytes()).unwrap();
    assert_eq!(r["bindings"], serde_json::to_value(&s.nodes).unwrap());
}

/// The format 31 golden log with a flow doc linked and read: A bound to the
/// API (doc 1, which t2 changes) and B to the retention doc (doc 3, which t2
/// changes and t3 reads).
fn flow_log() -> Vec<String> {
    let mut lines: Vec<String> = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/golden/format_31.jsonl"
    ))
    .unwrap()
    .lines()
    .map(str::to_owned)
    .collect();
    lines.push(r#"{"v":31,"at_ms":9000,"by":"ana","actor":"person","kind":"doc_linked","item":"f1","a":4,"doc_kind":"flow","repo":"GetFelix/felix","path":"docs/order.mmd","title":"Order flow"}"#.into());
    lines.push(r#"{"v":31,"at_ms":9010,"by":"tracker","actor":"tracker","kind":"doc_read","item":"f1","a":4,"commit":"7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3","digest":"b-ZTG6QmFr2eA5jOJ5Fwp9dyEtYcHYvccC4CL3S_2RYLI","bytes":10,"summary":{"nodes":[{"id":"A","doc":"api/orders.yaml","section":"GET /orders"},{"id":"B","doc":"docs/orders.md"}]}}"#.into());
    lines
}

fn folded(lines: &[String]) -> (kbl_wasm::Folder, kbl_core::work_fold::State) {
    let mut folder = kbl_wasm::Folder::new();
    let mut pairs = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        folder.apply(i as f64, line.as_bytes());
        if let Ok(rec) = WorkLogged::decode(line.as_bytes()) {
            pairs.push((i as u64, rec));
        }
    }
    (folder, fold(&pairs))
}

#[test]
fn the_page_s_overlay_is_the_native_overlay_with_each_item_at_its_recorded_stage() {
    let mut lines = flow_log();
    let f1 = ItemId::new("f1").unwrap();
    let (mut folder, _) = folded(&lines);
    // The page is read, then t2 is claimed and it is read again: the overlay follows the record.
    for extra in [
        None,
        Some(
            r#"{"at_ms":9020,"by":"w1","actor":"agent","kind":"claimed","item":"t2","attempt":1,"deadline_ms":90000}"#,
        ),
    ] {
        if let Some(e) = extra {
            assert!(folder.apply(lines.len() as f64, e.as_bytes()));
            lines.push(e.into());
        }
        let (_, state) = folded(&lines);
        assert!(
            state.features[&f1].docs.docs[&4].read.is_some(),
            "the flow read was folded"
        );
        let page = parse(folder.feature_json("f1"));
        let native = serde_json::to_value(state.flow_overlays(&f1)).unwrap();
        assert_eq!(page["flows"], native);
        let steps = page["flows"][0]["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 2);
        for step in steps {
            for item in step["items"].as_array().unwrap() {
                let id = ItemId::new(item["item"].as_str().unwrap()).unwrap();
                assert_eq!(
                    item["stage"],
                    serde_json::to_value(state.stage(&id)).unwrap()
                );
            }
        }
        assert_eq!(steps[0]["items"][0]["item"], "t2");
    }
    assert_eq!(
        parse(folder.feature_json("f1"))["flows"][0]["steps"][0]["items"][0]["stage"],
        "held"
    );
}

#[test]
fn the_editor_preview_binds_an_unsaved_text_by_the_fold_s_function() {
    let (folder, state) = folded(&flow_log());
    let f1 = ItemId::new("f1").unwrap();
    let text = "graph TD\n%% kbl X -> docs/orders.md#retention\nX --> Y\n";
    let p = parse(folder.flow_preview("f1", 4, text));
    assert_eq!(p["read"], parse(kbl_wasm::flow_read(text)));
    let native = state.flow_steps(&f1, "GetFelix/felix", &kbl_core::flow::read(text).bindings);
    assert_eq!(p["steps"], serde_json::to_value(native).unwrap());
    assert_eq!(p["steps"][0]["a"], 3);
    // A doc that is not linked, or no feature, has no preview.
    assert_eq!(folder.flow_preview("f1", 99, text), "null");
    assert_eq!(folder.flow_preview("nope", 4, text), "null");
}
