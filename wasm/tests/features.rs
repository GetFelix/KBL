//! The light the page shows is the light the tracker computes. The tracker
//! answers its page with `State::feature_light`; the page's WebAssembly build
//! must give the same bytes for every feature on every golden log, after each
//! record and not only at the end. The node test in
//! `dashboard/test/features.test.ts` checks the compiled build against
//! `golden/format_30.lights.json`, which the native fold writes here:
//! `WRITE_GOLDEN=1 cargo test -p kbl-wasm --test features`.

use std::collections::BTreeMap;

use kbl_core::codec::Codec;
use kbl_core::work::WorkLogged;
use kbl_core::work_fold::fold;
use kbl_wasm::Folder;
use serde_json::Value;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/golden");

fn golden_logs() -> Vec<(String, Vec<String>)> {
    let mut logs: Vec<_> = std::fs::read_dir(DIR)
        .unwrap()
        .filter_map(|e| {
            let file = e.unwrap().file_name().into_string().unwrap();
            let name = file.strip_suffix(".jsonl")?.to_owned();
            let text = std::fs::read_to_string(format!("{DIR}/{file}")).unwrap();
            Some((name, text.lines().map(str::to_owned).collect()))
        })
        .collect();
    logs.sort();
    logs
}

/// Each feature's light from the tracker's own fold of `lines`.
fn native_lights(lines: &[String]) -> BTreeMap<String, Value> {
    let pairs: Vec<(u64, WorkLogged)> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| Some((i as u64, WorkLogged::decode(l.as_bytes()).ok()?)))
        .collect();
    let state = fold(&pairs);
    state
        .features
        .keys()
        .map(|id| {
            let light = serde_json::to_value(state.feature_light(id)).unwrap();
            (id.to_string(), light)
        })
        .collect()
}

fn page_lights(folder: &Folder) -> BTreeMap<String, Value> {
    let rows: Vec<Value> = serde_json::from_str(&folder.features_json()).unwrap();
    rows.into_iter()
        .map(|r| (r["id"].as_str().unwrap().to_owned(), r["light"].clone()))
        .collect()
}

#[test]
fn the_page_light_equals_the_tracker_light_after_every_record_of_every_golden_log() {
    let mut seen = 0;
    for (name, lines) in golden_logs() {
        let mut folder = Folder::new();
        for (i, line) in lines.iter().enumerate() {
            folder.apply(i as f64, line.as_bytes());
            let want = native_lights(&lines[..=i]);
            assert_eq!(page_lights(&folder), want, "{name} after record {i}");
            assert_eq!(folder.feature_count() as usize, want.len(), "{name} {i}");
            for (id, light) in &want {
                let page: Value = serde_json::from_str(&folder.feature_json(id)).unwrap();
                assert_eq!(&page["light"], light, "{name} {id} page after {i}");
            }
            seen += want.len();
        }
    }
    assert!(seen > 0, "no golden log holds a feature");
}

#[test]
fn the_golden_lights_are_the_trackers() {
    let lines: Vec<String> = std::fs::read_to_string(format!("{DIR}/format_30.jsonl"))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    let lights = serde_json::to_string_pretty(&native_lights(&lines)).unwrap() + "\n";
    let path = format!("{DIR}/format_30.lights.json");
    if std::env::var_os("WRITE_GOLDEN").is_some() {
        std::fs::write(&path, &lights).unwrap();
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), lights);
}

#[test]
fn a_page_for_an_id_that_is_no_feature_is_null_and_text_is_kept() {
    let lines: Vec<String> = std::fs::read_to_string(format!("{DIR}/format_30.jsonl"))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    let mut folder = Folder::new();
    for (i, l) in lines.iter().enumerate() {
        folder.apply(i as f64, l.as_bytes());
    }
    assert_eq!(folder.feature_json("nope"), "null");
    assert_eq!(folder.feature_json("not a valid id"), "null");
    let page: Value = serde_json::from_str(&folder.feature_json("f1")).unwrap();
    let thread = page["thread"].as_array().unwrap();
    assert!(!thread.is_empty());
    assert!(thread.iter().all(|e| e["text"].is_string()), "{thread:?}");
    assert!(
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["id"] == "c1")
    );
}
