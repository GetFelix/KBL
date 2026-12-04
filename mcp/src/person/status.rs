//! `feature_status`: the page's data from `features/get`, cut to a size a model
//! can read. Only recorded fields come through and nothing is ranked or scored.
//! The text was redacted when it was written, so this adds no redaction of its own.

use serde_json::{Map, Value, json};

/// Most of each list the reply carries. What is left out is counted in `omitted`.
const RULINGS: usize = 40;
const OPEN_PROPOSALS: usize = 20;
const THREAD: usize = 20;
const PUBLISHED: usize = 5;
const BUILT: usize = 20;

/// Cuts the `features/get` reply. Keeps the current rulings, the open
/// proposals, the newest unresolved thread entries and the newest published
/// commits, in the order the tracker gave them.
pub(super) fn bound(full: &Value) -> Value {
    let mut omitted = Map::new();
    let mut out = Map::new();
    for key in [
        "item", "title", "owner", "upstream", "spec", "version", "closed", "light",
    ] {
        out.insert(key.into(), full[key].clone());
    }
    let list = |key: &str| full[key].as_array().cloned().unwrap_or_default();
    let ns = |key: &str| -> Vec<u64> { list(key).iter().filter_map(Value::as_u64).collect() };

    let current = ns("current");
    let rulings: Vec<Value> = list("rulings")
        .into_iter()
        .filter(|r| r["n"].as_u64().is_some_and(|n| current.contains(&n)))
        .collect();
    out.insert(
        "rulings".into(),
        first(rulings, RULINGS, "rulings", &mut omitted),
    );

    let open = ns("open_proposals");
    let proposals: Vec<Value> = list("proposals")
        .into_iter()
        .filter(|p| p["p"].as_u64().is_some_and(|n| open.contains(&n)))
        .collect();
    out.insert(
        "open_proposals".into(),
        first(proposals, OPEN_PROPOSALS, "open_proposals", &mut omitted),
    );

    let thread: Vec<Value> = list("thread")
        .into_iter()
        .filter(|e| e["resolved"].is_null())
        .collect();
    out.insert(
        "thread".into(),
        last(thread, THREAD, "thread", &mut omitted),
    );
    out.insert(
        "published".into(),
        last(list("published"), PUBLISHED, "published", &mut omitted),
    );
    out.insert(
        "built".into(),
        first(list("built"), BUILT, "built", &mut omitted),
    );
    out.insert("truncated".into(), json!(!omitted.is_empty()));
    out.insert("omitted".into(), Value::Object(omitted));
    Value::Object(out)
}

/// The first `cap` entries.
fn first(mut v: Vec<Value>, cap: usize, name: &str, omitted: &mut Map<String, Value>) -> Value {
    if v.len() > cap {
        omitted.insert(name.into(), json!(v.len() - cap));
        v.truncate(cap);
    }
    Value::Array(v)
}

/// The newest `cap` entries.
fn last(mut v: Vec<Value>, cap: usize, name: &str, omitted: &mut Map<String, Value>) -> Value {
    if v.len() > cap {
        omitted.insert(name.into(), json!(v.len() - cap));
        v.drain(..v.len() - cap);
    }
    Value::Array(v)
}
