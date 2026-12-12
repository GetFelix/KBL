//! The call graph through the wasm surface: a stored slice reads as the page
//! draws it, placed by the dependency graph's layout, and a slice the
//! tracker's own check would refuse reads as an error and nothing else.

use kbl_core::callgraph::{CodeLinks, code_edges};
use serde_json::{Value, json};

const LINKS: &str = include_str!("../../core/tests/callgraph/links.json");
const INDEX: &str = include_str!("../../core/tests/callgraph/index.json");

fn parse(s: String) -> Value {
    serde_json::from_str(&s).unwrap()
}

fn slice_text() -> String {
    let links: CodeLinks = serde_json::from_str(LINKS).unwrap();
    let a = code_edges(INDEX.as_bytes(), &links).unwrap();
    String::from_utf8(a.slice_bytes).unwrap()
}

#[test]
fn the_fixtures_slice_is_placed_callee_first_with_its_call_paths() {
    let v = parse(kbl_wasm::slice_view(&slice_text()));
    assert_eq!(v["repo"], "GetFelix/felix");
    let nodes = v["nodes"].as_array().unwrap();
    let col = |label: &str| {
        nodes
            .iter()
            .find(|n| n["label"] == label)
            .unwrap_or_else(|| panic!("{label} in {nodes:?}"))["col"]
            .as_u64()
            .unwrap()
    };
    // users/get calls purge, which calls sweep, which calls retain.
    assert!(col("orders/retain()") < col("orders/sweep()"));
    assert!(col("orders/sweep()") < col("orders/purge()"));
    assert!(col("orders/purge()") < col("users/get()"));
    let retain = nodes
        .iter()
        .find(|n| n["label"] == "orders/retain()")
        .unwrap();
    assert_eq!(retain["items"], json!(["t1", "t4"]));
    assert_eq!(retain["file"], "src/orders.rs");
    assert_eq!(v["paths"].as_array().unwrap().len(), 3);
    assert_eq!(
        v["not_in_index"],
        json!([{ "item": "t5", "symbol": "rust-analyzer cargo felix 0.4.0 billing/charge()." }])
    );
}

#[test]
fn a_forged_slice_reads_as_an_error() {
    let mut v: Value = serde_json::from_str(&slice_text()).unwrap();
    v["edges"] = json!([[0, 99]]);
    assert_eq!(
        parse(kbl_wasm::slice_view(&v.to_string())),
        json!({ "error": "bad_slice" })
    );
    v["edges"] = json!([]);
    v["onclick"] = json!("alert(1)");
    assert_eq!(
        parse(kbl_wasm::slice_view(&v.to_string())),
        json!({ "error": "bad_slice" })
    );
    assert_eq!(
        parse(kbl_wasm::slice_view("not json")),
        json!({ "error": "bad_slice" })
    );
}
