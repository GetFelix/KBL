//! The API form through the wasm surface: the JSON shapes the page reads, and
//! edit offsets in UTF-16 code units, as a textarea counts them.

use serde_json::{Value, json};

fn parse(s: String) -> Value {
    serde_json::from_str(&s).unwrap()
}

const API: &str = "openapi: 3.1.0\ninfo:\n  title: Ünïcode 🎉\n  version: '1'\npaths:\n  /orders:\n    get:\n      summary: List\n      responses:\n        '200':\n          description: OK\n          content:\n            application/json:\n              schema:\n                $ref: ../models/order.json\n";

#[test]
fn an_edit_after_wide_characters_is_placed_in_utf16_units() {
    let e = parse(kbl_wasm::api_edit(
        "api/orders.yaml",
        API,
        &json!({ "op": "set", "pointer": "/paths/~1orders/get/summary", "value": "All" })
            .to_string(),
    ));
    let units: Vec<u16> = API.encode_utf16().collect();
    let (start, end) = (
        e["start"].as_u64().unwrap() as usize,
        e["end"].as_u64().unwrap() as usize,
    );
    assert_eq!(String::from_utf16(&units[start..end]).unwrap(), "List");
    assert_eq!(e["text"], "All");
}

#[test]
fn the_shapes_the_page_reads() {
    let f = parse(kbl_wasm::api_form("api/orders.yaml", API));
    let op = &f["form"]["paths"][0]["ops"][0];
    assert_eq!(op["key"], "GET /orders");
    assert_eq!(
        op["responses"][0]["content"][0]["schema"]["ref"],
        "../models/order.json"
    );
    assert_eq!(
        parse(kbl_wasm::api_form("api/o.json", "{"))["error"],
        "bad_syntax"
    );
    let p = parse(kbl_wasm::api_problems("api/orders.yaml", API, "[]"));
    assert_eq!(p[0]["line"], 15);
    assert_eq!(p[0]["link"], "models/order.json");
    let p = parse(kbl_wasm::api_problems(
        "api/orders.yaml",
        API,
        r#"[{"path":"models/order.json"}]"#,
    ));
    assert_eq!(p, json!([]));
    let bad = parse(kbl_wasm::api_edit(
        "api/orders.yaml",
        API,
        "{\"op\":\"nope\"}",
    ));
    assert!(bad["error"].is_string());
    let docs = json!({ "own": 1, "repo": "acme/shop", "docs": [{ "a": 1, "repo": "acme/shop", "path": "api/orders.yaml" }, { "a": 2, "repo": "acme/shop", "path": "models/order.json" }] });
    let v = parse(kbl_wasm::api_preview(
        "api/orders.yaml",
        API,
        &docs.to_string(),
    ));
    assert_eq!(v["ops"][0]["returns"][0]["doc"], 2);
    assert_eq!(v["rels"], json!([{ "from": 1, "to": 2, "rel": "returns" }]));
    assert_eq!(v["unlinked"], json!([]));
    assert_eq!(
        parse(kbl_wasm::api_preview(
            "api/orders.yaml",
            "openapi: 2.0\n",
            &docs.to_string()
        ))["error"],
        "unsupported_version"
    );
    assert_eq!(
        parse(kbl_wasm::api_preview("api/orders.yaml", API, "{}"))["error"],
        "bad_syntax"
    );
}
