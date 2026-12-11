//! The model form through the wasm surface: the JSON shapes the page reads, and
//! edit offsets in UTF-16 code units, as a textarea counts them.

use serde_json::{Value, json};

fn parse(s: String) -> Value {
    serde_json::from_str(&s).unwrap()
}

#[test]
fn an_edit_after_wide_characters_is_placed_in_utf16_units() {
    let text = "title: Ünïcode 🎉\ntype: string\n";
    let e = parse(kbl_wasm::model_edit(
        "m.yaml",
        text,
        &json!({ "op": "set", "pointer": "/type", "value": "integer" }).to_string(),
    ));
    let units: Vec<u16> = text.encode_utf16().collect();
    let (start, end) = (
        e["start"].as_u64().unwrap() as usize,
        e["end"].as_u64().unwrap() as usize,
    );
    assert_eq!(String::from_utf16(&units[start..end]).unwrap(), "string");
    assert_eq!(e["text"], "integer");
}

#[test]
fn the_shapes_the_page_reads() {
    let text = "type: object\nproperties:\n  a:\n    $ref: other.json\n";
    let f = parse(kbl_wasm::model_form("m.yaml", text));
    assert_eq!(f["form"]["schemas"][0]["fields"][0]["ref"], "other.json");
    assert_eq!(
        parse(kbl_wasm::model_form("m.json", "{"))["error"],
        "bad_syntax"
    );
    let p = parse(kbl_wasm::model_problems("m.yaml", text, "[]"));
    assert_eq!(p[0]["line"], 4);
    assert_eq!(p[0]["pointer"], "/properties/a/$ref");
    let p = parse(kbl_wasm::model_problems(
        "m.yaml",
        text,
        r#"[{"path":"other.json"}]"#,
    ));
    assert_eq!(p, json!([]));
    let bad = parse(kbl_wasm::model_edit("m.yaml", text, "{\"op\":\"nope\"}"));
    assert!(bad["error"].is_string());
    let g = parse(kbl_wasm::model_graph("m.yaml", text));
    assert_eq!(g["nodes"][1]["label"], "other.json");
    assert_eq!(g["edges"], json!([[0, 1]]));
}
