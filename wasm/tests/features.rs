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
fn an_item_row_carries_the_stale_mark_and_rework_the_feature_page_shows() {
    let mut lines: Vec<String> = std::fs::read_to_string(format!("{DIR}/format_30.jsonl"))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    // No golden log marks an item, so a person marks the done `c1` here.
    lines.push(
        r#"{"v":30,"at_ms":1700,"by":"ana","actor":"person","kind":"item_marked_stale","item":"f1","items":["c1"],"why":"the unit changed"}"#
            .to_owned(),
    );
    let mut folder = Folder::new();
    for (i, line) in lines.iter().enumerate() {
        folder.apply(i as f64, line.as_bytes());
    }
    let rows: Vec<Value> = serde_json::from_str(&folder.items_json()).unwrap();
    let page: Value = serde_json::from_str(&folder.feature_json("f1")).unwrap();
    for item in page["items"].as_array().unwrap() {
        let row = rows.iter().find(|r| r["id"] == item["id"]).unwrap();
        for key in ["stale", "rework_of"] {
            assert_eq!(row[key], item[key], "{} {key}", item["id"]);
        }
    }
    let row = |id: &Value| rows.iter().find(|r| r["id"] == *id).unwrap();
    let marked = row(&Value::from("c1"));
    let rework = row(&marked["stale"]["rework"]);
    assert_eq!(rework["rework_of"], "c1");
    assert!(rework["stale"].is_null());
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

#[test]
fn a_record_rebuilds_only_the_features_it_touches() {
    let mut folder = Folder::new();
    let mut at = 0.0;
    let mut send = |folder: &mut Folder, line: &str| {
        assert!(folder.apply(at, line.as_bytes()), "{line}");
        at += 1.0;
    };
    send(
        &mut folder,
        r#"{"v":30,"at_ms":1000,"by":"ana","actor":"person","kind":"format_raised","to":30}"#,
    );
    for id in ["f1", "f2"] {
        send(
            &mut folder,
            &format!(
                r#"{{"v":30,"at_ms":1010,"by":"ana","actor":"person","kind":"feature_created","item":"{id}","title":"T","owner":"ana","source":"github","repo":"GetFelix/felix","items":60,"max_depth":4}}"#
            ),
        );
    }
    assert_eq!(folder.feature_count(), 2);
    folder.features_json();
    assert_eq!(folder.feature_builds(), 2, "the first read builds both");
    folder.features_json();
    assert_eq!(
        folder.feature_builds(),
        2,
        "a read with no new record builds nothing"
    );
    let note = |item: &str, n: u32| {
        format!(
            r#"{{"v":30,"at_ms":2000,"by":"ana","actor":"person","kind":"thread_entry","item":"{item}","n":{n},"entry_kind":"comment","text":"hi"}}"#
        )
    };
    send(&mut folder, &note("f2", 1));
    let rows: Vec<Value> = serde_json::from_str(&folder.features_json()).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        folder.feature_builds(),
        3,
        "one feature's record rebuilds one row"
    );
    send(&mut folder, &note("f1", 1));
    folder.features_json();
    assert_eq!(folder.feature_builds(), 4);
}

#[test]
fn a_row_names_the_people_holding_unfinished_work_under_it() {
    let mut folder = Folder::new();
    let mut at = 0.0;
    let mut send = |folder: &mut Folder, line: &str| {
        assert!(folder.apply(at, line.as_bytes()), "{line}");
        at += 1.0;
    };
    let holders = |folder: &Folder| -> Vec<String> {
        let rows: Vec<Value> = serde_json::from_str(&folder.features_json()).unwrap();
        serde_json::from_value(rows[0]["holders"].clone()).unwrap()
    };
    send(
        &mut folder,
        r#"{"v":30,"at_ms":1000,"by":"ana","actor":"person","kind":"format_raised","to":30}"#,
    );
    send(
        &mut folder,
        r#"{"v":30,"at_ms":1010,"by":"ana","actor":"person","kind":"feature_created","item":"f1","title":"T","owner":"ana","source":"github","repo":"GetFelix/felix","items":60,"max_depth":4}"#,
    );
    send(
        &mut folder,
        r#"{"at_ms":1020,"by":"ana","actor":"person","kind":"proposed","item":"c1","parent":"f1","key":"a","work":"test","title":"a"}"#,
    );
    assert!(holders(&folder).is_empty());
    let give = |folder: &mut Folder, at: f64, to: &str| {
        let line = format!(
            r#"{{"v":30,"at_ms":2000,"by":"ana","actor":"person","kind":"reassigned","item":"c1","to":{to}}}"#
        );
        assert!(folder.apply(at, line.as_bytes()), "{line}");
    };
    give(&mut folder, 10.0, r#"{"person":"lee"}"#);
    assert_eq!(holders(&folder), ["lee"]);
    // An agent assignee is no person.
    give(&mut folder, 11.0, r#"{"agent":"w1"}"#);
    assert!(holders(&folder).is_empty());
}

#[test]
fn a_row_and_page_say_when_a_spec_was_published_and_fetched() {
    let mut folder = Folder::new();
    let mut at = 0.0;
    let mut send = |folder: &mut Folder, at_ms: u64, by: &str, actor: &str, rest: &str| {
        let line = format!(r#"{{"v":30,"at_ms":{at_ms},"by":"{by}","actor":"{actor}",{rest}}}"#);
        assert!(folder.apply(at, line.as_bytes()), "{line}");
        at += 1.0;
    };
    let spec = |folder: &Folder| -> Value {
        let rows: Vec<Value> = serde_json::from_str(&folder.features_json()).unwrap();
        rows[0]["spec"].clone()
    };
    let one = "1".repeat(40);
    let two = "2".repeat(40);
    let publish = |c: &str| format!(r#""kind":"spec_published","item":"f1","commit":"{c}""#);
    let fetch = |c: &str, digest: &str| {
        format!(r#""kind":"spec_fetched","item":"f1","commit":"{c}","digest":"{digest}""#)
    };
    let digest = kbl_core::artifact::ArtifactId::of(b"spec")
        .as_str()
        .to_owned();
    send(
        &mut folder,
        1000,
        "ana",
        "person",
        r#""kind":"format_raised","to":30"#,
    );
    send(
        &mut folder,
        1010,
        "ana",
        "person",
        r#""kind":"feature_created","item":"f1","title":"T","owner":"ana","source":"github","repo":"GetFelix/felix","items":60,"max_depth":4"#,
    );
    send(
        &mut folder,
        1020,
        "ana",
        "person",
        r#""kind":"spec_linked","item":"f1","repo":"GetFelix/felix","path":"spec.md""#,
    );
    send(&mut folder, 2000, "ana", "person", &publish(&one));
    let row = spec(&folder);
    assert_eq!(
        (&row["published_ms"], &row["copied"], &row["fetched_ms"]),
        (&Value::from(2000), &Value::from(false), &Value::Null)
    );
    // A person cannot record a copy, so a refused one leaves no time.
    send(&mut folder, 2500, "ana", "person", &fetch(&one, &digest));
    assert_eq!(spec(&folder)["fetched_ms"], Value::Null);
    send(
        &mut folder,
        3000,
        "ingest",
        "tracker",
        &fetch(&one, &digest),
    );
    send(
        &mut folder,
        3500,
        "ingest",
        "tracker",
        &fetch(&one, &digest),
    );
    let row = spec(&folder);
    assert_eq!(
        (&row["copied"], &row["fetched_ms"]),
        (&Value::from(true), &Value::from(3000)),
        "the first copy's time stands"
    );
    send(&mut folder, 4000, "ana", "person", &publish(&two));
    let row = spec(&folder);
    assert_eq!(
        (&row["published_ms"], &row["copied"], &row["fetched_ms"]),
        (&Value::from(4000), &Value::from(false), &Value::from(3000))
    );
    let page: Value = serde_json::from_str(&folder.feature_json("f1")).unwrap();
    assert_eq!(page["published"][0]["fetched_ms"], 3000);
    assert_eq!(page["published"][1]["fetched_ms"], Value::Null);
}

#[test]
fn the_wasm_summary_is_the_one_ingest_writes() {
    use kbl_core::doc_read::summarize;
    use kbl_core::work::DocKind;
    let api = "openapi: 3.0.0\npaths:\n  /a:\n    get:\n      responses:\n        '200':\n          $ref: ../m/a.json\n";
    let got: Value =
        serde_json::from_str(&kbl_wasm::summarize_doc("api", "docs/a.yaml", api)).unwrap();
    let native = summarize(DocKind::Api, "docs/a.yaml", api.as_bytes()).unwrap();
    assert_eq!(got["summary"], serde_json::to_value(&native).unwrap());
    assert_eq!(got["summary"]["ops"][0]["returns"][0], "m/a.json");
    let bad: Value =
        serde_json::from_str(&kbl_wasm::summarize_doc("api", "a.yaml", "swagger: 2")).unwrap();
    assert_eq!(bad["error"], "unsupported_version");
    // A flow doc's summary is its `%% kbl` bindings, as ingest writes it.
    let flow: Value = serde_json::from_str(&kbl_wasm::summarize_doc(
        "flow",
        "a.mmd",
        "graph TD\n%% kbl A -> api/a.yaml#GET /a\nA --> B\n",
    ))
    .unwrap();
    assert_eq!(
        flow["summary"]["nodes"],
        serde_json::json!([{ "id": "A", "doc": "api/a.yaml", "section": "GET /a" }])
    );
    let bad: Value = serde_json::from_str(&kbl_wasm::summarize_doc("chart", "a.mmd", "")).unwrap();
    assert_eq!(bad["error"], "unsupported_kind");
}

#[test]
fn the_page_lists_link_proposals_as_the_tracker_queue_does() {
    let mut lines: Vec<String> = std::fs::read_to_string(format!("{DIR}/format_31.jsonl"))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    // The first publish opened the analysis item; an agent claims it and proposes two links.
    let a = "fx-KHpUv9Fkag5Ru-W8Q2dF";
    let source = format!(r#"{{"kind":"agent","agent":"w1","item":"{a}","attempt":1}}"#);
    for line in [
        format!(r#"{{"at_ms":2400,"by":"w1","actor":"agent","kind":"claimed","item":"{a}","attempt":1,"deadline_ms":92400}}"#),
        format!(r#"{{"v":31,"at_ms":2410,"by":"w1","actor":"agent","kind":"analysis_proposed","item":"f1","q":1,"link":{{"what":"edge","item":"t1","on":"t2"}},"reason":"t1 reads the orders API t2 changes","docs":[1],"source":{source}}}"#),
        format!(r#"{{"v":31,"at_ms":2420,"by":"w1","actor":"agent","kind":"analysis_proposed","item":"f1","q":2,"link":{{"what":"item_code","item":"t1","repo":"GetFelix/felix","symbol":"felix::orders"}},"reason":"t1 changes it","source":{source}}}"#),
        r#"{"v":31,"at_ms":2430,"by":"ana","actor":"person","kind":"analysis_accepted","item":"f1","q":1}"#.to_owned(),
    ] {
        lines.push(line);
    }
    let mut folder = Folder::new();
    let mut pairs = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        folder.apply(i as f64, line.as_bytes());
        if let Ok(rec) = WorkLogged::decode(line.as_bytes()) {
            pairs.push((i as u64, rec));
        }
        let state = fold(&pairs);
        let page: Value = serde_json::from_str(&folder.feature_json("f1")).unwrap();
        if page.is_null() {
            continue;
        }
        let f1 = kbl_core::names::ItemId::new("f1").unwrap();
        let want = serde_json::to_value(state.link_queue(&f1)).unwrap();
        assert_eq!(page["links"], want, "after record {i}");
    }
    let state = fold(&pairs);
    // The four records added here all decode; the golden log keeps its own bad lines.
    let n = lines.len() as u64;
    assert!((n - 4..n).all(|o| pairs.iter().any(|(at, _)| *at == o)));
    assert!(
        state.rejections.iter().all(|r| r.offset < 38),
        "{:?}",
        state.rejections
    );
    let page: Value = serde_json::from_str(&folder.feature_json("f1")).unwrap();
    let links = page["links"].as_array().unwrap();
    assert_eq!(links.len(), 2);
    assert_eq!(links[0]["state"]["state"], "accepted");
    // A code link is accepted as any other link since the call graph landed.
    assert!(links[1].get("refused").is_none());
    assert_eq!(page["analysis"], a);
}
