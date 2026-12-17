//! The modeler views through the wasm surface: the outline and diff shapes the
//! page reads, the marker edit in UTF-16 code units, and the split preview run
//! on the page's own fold.

use kbl_core::codec::Codec;
use kbl_core::names::Key;
use kbl_core::work::WorkLogged;
use kbl_core::work_fold::{fold, preview_publish};
use serde_json::{Value, json};

fn parse(s: String) -> Value {
    serde_json::from_str(&s).unwrap()
}

#[test]
fn the_outline_names_each_section_s_rulings_and_flags_none_itself() {
    let text = "# Spec\n\n## Retention\n<!-- kbl: D3 D5 -->\nKeep a week.\n\n## Windows\nNone.\n";
    let o = parse(kbl_wasm::spec_outline(text));
    assert_eq!(o["covers"], json!([3, 5]));
    assert_eq!(o["sections"][1]["slug"], "retention");
    assert_eq!(o["sections"][1]["covers"], json!([3, 5]));
    assert_eq!(o["sections"][1]["line"], 3);
    assert_eq!(o["sections"][1]["marker"], true);
    assert_eq!(o["sections"][2]["covers"], json!([]));
    // The same covers the summary ingest writes.
    let s = parse(kbl_wasm::summarize_doc("spec", "spec.md", text));
    assert_eq!(s["summary"]["covers"], o["covers"]);
}

#[test]
fn a_cover_after_wide_characters_is_placed_in_utf16_units() {
    let text = "# Ünïcode 🎉\n<!-- kbl: D1 -->\n\n## Wïndows 🪟\nText.\n";
    let units: Vec<u16> = text.encode_utf16().collect();
    let apply = |e: &Value| {
        let (start, end) = (
            e["start"].as_u64().unwrap() as usize,
            e["end"].as_u64().unwrap() as usize,
        );
        let mut out = units[..start].to_vec();
        out.extend(e["text"].as_str().unwrap().encode_utf16());
        out.extend(&units[end..]);
        String::from_utf16(&out).unwrap()
    };
    let slug = parse(kbl_wasm::spec_outline(text))["sections"][1]["slug"].clone();
    let e = parse(kbl_wasm::spec_cover(text, slug.as_str().unwrap(), 4));
    assert_eq!(
        apply(&e),
        "# Ünïcode 🎉\n<!-- kbl: D1 -->\n\n## Wïndows 🪟\n<!-- kbl: D4 -->\nText.\n"
    );
    let slug0 = parse(kbl_wasm::spec_outline(text))["sections"][0]["slug"].clone();
    let e = parse(kbl_wasm::spec_cover(text, slug0.as_str().unwrap(), 2));
    assert_eq!(
        apply(&e),
        "# Ünïcode 🎉\n<!-- kbl: D1 D2 -->\n\n## Wïndows 🪟\nText.\n"
    );
    let e = parse(kbl_wasm::spec_cover(text, slug0.as_str().unwrap(), 1));
    assert_eq!(e["error"], "D1 is already named in this section.");
}

#[test]
fn the_diff_says_what_each_change_brings_in_or_drops() {
    let old = "# A\n<!-- kbl: D1 -->\nOne.\n";
    let new = "# A\n<!-- kbl: D1 D2 -->\nOne.\nTwo.\n";
    let d = parse(kbl_wasm::spec_diff(old, new));
    assert_eq!(d["brought"], json!([2]));
    assert_eq!(d["dropped"], json!([]));
    assert_eq!(
        (d["added"].as_u64(), d["removed"].as_u64()),
        (Some(2), Some(1))
    );
    assert_eq!(d["too_large"], false);
    let h = &d["hunks"][0];
    assert_eq!(h["section"], "a");
    assert_eq!(h["brought"], json!([2]));
    assert!(
        h["lines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["change"] == "removed" && l["old"] == 2 && l.get("new").is_none())
    );
}

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/golden");

#[test]
fn the_page_s_preview_is_the_native_preview_on_every_feature_of_every_golden_log() {
    let mut seen = 0;
    let mut names: Vec<_> = std::fs::read_dir(DIR)
        .unwrap()
        .filter_map(|e| e.unwrap().file_name().into_string().ok())
        .filter(|f| f.ends_with(".jsonl"))
        .collect();
    names.sort();
    for file in names {
        let text = std::fs::read_to_string(format!("{DIR}/{file}")).unwrap();
        let mut folder = kbl_wasm::Folder::new();
        let mut pairs = Vec::new();
        for (i, line) in text.lines().enumerate() {
            folder.apply(i as f64, line.as_bytes());
            if let Ok(rec) = WorkLogged::decode(line.as_bytes()) {
                pairs.push((i as u64, rec));
            }
        }
        let state = fold(&pairs);
        for (id, f) in &state.features {
            // The commits it has published, a new one, and one that is no commit.
            let mut commits: Vec<String> = f.published.iter().map(|c| c.commit.clone()).collect();
            commits.push("a".repeat(40));
            commits.push("main".into());
            let current: Vec<u32> = f.current().map(|r| r.n).collect();
            for commit in &commits {
                for covers in [vec![], current.clone(), vec![9999]] {
                    for resplit in [false, true] {
                        let native = preview_publish(
                            &state,
                            id,
                            Key::new("ana").unwrap(),
                            commit,
                            &covers,
                            resplit,
                        );
                        let page = folder.publish_preview(
                            id.as_str(),
                            "ana",
                            commit,
                            &json!(covers).to_string(),
                            resplit,
                        );
                        assert_eq!(parse(page), json!(native), "{file} {id} {commit}");
                        seen += 1;
                    }
                }
            }
        }
    }
    assert!(seen > 0, "no golden log holds a feature");
}

#[test]
fn a_preview_the_fold_cannot_read_is_refused_with_a_code() {
    let f = kbl_wasm::Folder::new();
    // An empty log is below the format a feature needs, so the fold says that first.
    let p = parse(f.publish_preview("f0", "ana", &"a".repeat(40), "[]", false));
    assert_eq!(p["refused"], "format");
    let p = parse(f.publish_preview("not an id", "ana", "x", "[]", false));
    assert_eq!(p["refused"], "unknown_item");
}

#[test]
fn the_feature_page_carries_the_markers_of_the_spec_file_as_ingest_read_them() {
    let digest = kbl_core::artifact::ArtifactId::of(b"spec").to_string();
    let lines = [
        json!({"v":30,"at_ms":1,"by":"gab","actor":"person","kind":"format_raised","to":30}),
        json!({"v":31,"at_ms":1,"by":"gab","actor":"person","kind":"format_raised","to":31}),
        json!({"v":30,"at_ms":2,"by":"ana","actor":"person","kind":"feature_created","item":"f1","title":"Retention","owner":"ana","source":"github","repo":"o/r","items":60,"max_depth":4}),
        json!({"v":30,"at_ms":3,"by":"ana","actor":"person","kind":"spec_linked","item":"f1","repo":"o/r","path":"docs/spec.md"}),
        json!({"v":31,"at_ms":4,"by":"ana","actor":"person","kind":"doc_linked","item":"f1","a":1,"doc_kind":"spec","repo":"o/r","path":"docs/other.md","title":"Other"}),
        json!({"v":31,"at_ms":5,"by":"ana","actor":"person","kind":"doc_linked","item":"f1","a":2,"doc_kind":"spec","repo":"o/r","path":"docs/spec.md","title":"Spec"}),
        json!({"v":31,"at_ms":6,"by":"tracker","actor":"tracker","kind":"doc_read","item":"f1","a":1,"commit":"b".repeat(40),"digest":digest,"bytes":4,"summary":{"sections":["a"],"covers":[9]}}),
    ];
    let mut f = kbl_wasm::Folder::new();
    for (i, l) in lines.iter().enumerate() {
        assert!(f.apply(i as f64, l.to_string().as_bytes()), "{l}");
    }
    // Only the doc that is the spec file counts, and it is not read yet.
    assert_eq!(parse(f.feature_json("f1"))["spec_read"], Value::Null);
    let read = json!({"v":31,"at_ms":7,"by":"tracker","actor":"tracker","kind":"doc_read","item":"f1","a":2,"commit":"c".repeat(40),"digest":digest,"bytes":4,"summary":{"sections":["a"],"covers":[1,2]}});
    assert!(f.apply(9.0, read.to_string().as_bytes()));
    assert_eq!(parse(f.state_json())["rejections"], json!([]));
    assert_eq!(
        parse(f.feature_json("f1"))["spec_read"],
        json!({"commit": "c".repeat(40), "covers": [1, 2], "proofs": [], "unproven": [], "unshaped": [], "gated": false})
    );
}
