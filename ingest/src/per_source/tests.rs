use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use anyhow::{Result, ensure};
use serde_json::{Value, json};

use super::*;

#[derive(Default)]
struct Fake {
    entries: Mutex<BTreeMap<String, (Value, u64)>>,
    writes: Mutex<Vec<String>>,
    refused: Mutex<BTreeSet<String>>,
}

impl Store for Fake {
    async fn get(&self, name: &str) -> Result<Saved> {
        Ok(match self.entries.lock().unwrap().get(name) {
            Some((v, n)) => (Some(v.clone()), Some(*n)),
            None => (None, None),
        })
    }

    async fn put(&self, name: &str, state: &Value, version: Option<u64>) -> Result<u64> {
        ensure!(!self.refused.lock().unwrap().contains(name), "stale_lease");
        let mut entries = self.entries.lock().unwrap();
        let now = entries.get(name).map(|(_, n)| *n);
        ensure!(now == version, "stale_state");
        let next = now.unwrap_or(0) + 1;
        entries.insert(name.to_owned(), (state.clone(), next));
        self.writes.lock().unwrap().push(name.to_owned());
        Ok(next)
    }

    async fn delete(&self, name: &str, version: u64) -> Result<()> {
        let mut entries = self.entries.lock().unwrap();
        ensure!(entries.get(name).map(|e| e.1) == Some(version), "stale");
        entries.remove(name);
        Ok(())
    }
}

fn rules() -> BTreeMap<String, String> {
    BTreeMap::from([("a".into(), "o/A".into()), ("b".into(), "o/b".into())])
}

fn both() -> Vec<String> {
    vec!["github:o/a".into(), "github:o/b".into()]
}

fn old_blob() -> Value {
    json!({
        "stalled": { "o/A": 404, "o/b": 403 },
        "items": {},
        "waiting": ["o/A#1", "o/b#2"],
        "reconcile_after": "o/b#2",
    })
}

#[tokio::test]
async fn the_old_blob_is_split_by_source_and_deleted() {
    let store = Fake::default();
    store.put("github", &old_blob(), None).await.unwrap();
    let mut loaded = Loaded::default();
    let (state, _) = load(&store, "github", &both(), &rules(), &mut loaded)
        .await
        .unwrap();
    let entries = store.entries.lock().unwrap().clone();
    assert_eq!(
        entries.keys().collect::<Vec<_>>(),
        ["github:o/a", "github:o/b"]
    );
    assert_eq!(entries["github:o/a"].0["waiting"], json!(["o/A#1"]));
    assert_eq!(entries["github:o/b"].0["waiting"], json!(["o/b#2"]));
    let state = state.unwrap();
    assert_eq!(state["waiting"], json!(["o/A#1", "o/b#2"]));
    assert_eq!(state["reconcile_after"], "o/b#2");
}

#[tokio::test]
async fn a_split_leaves_an_entry_that_already_exists() {
    let store = Fake::default();
    let newer = json!({ "items": {}, "waiting": ["o/A#9"] });
    store.put("github:o/a", &newer, None).await.unwrap();
    store.put("github", &old_blob(), None).await.unwrap();
    load(&store, "github", &both(), &rules(), &mut Loaded::default())
        .await
        .unwrap();
    let entries = store.entries.lock().unwrap();
    assert_eq!(entries["github:o/a"].0, newer);
    assert!(!entries.contains_key("github"));
}

#[tokio::test]
async fn a_save_writes_only_what_changed_and_a_refused_entry_spares_the_rest() {
    let store = Fake::default();
    store.put("github", &old_blob(), None).await.unwrap();
    let mut loaded = Loaded::default();
    let (state, version) = load(&store, "github", &both(), &rules(), &mut loaded)
        .await
        .unwrap();
    let mut state = state.unwrap();
    store.writes.lock().unwrap().clear();
    save(&store, "github", &rules(), &state, version, &mut loaded)
        .await
        .unwrap();
    assert!(store.writes.lock().unwrap().is_empty());

    store.refused.lock().unwrap().insert("github:o/a".into());
    state["waiting"] = json!(["o/A#3", "o/b#4"]);
    let refused = save(&store, "github", &rules(), &state, version, &mut loaded).await;
    assert!(refused.is_err());
    assert_eq!(*store.writes.lock().unwrap(), ["github:o/b"]);
}

#[tokio::test]
async fn only_the_held_sources_are_read() {
    let store = Fake::default();
    store.put("github", &old_blob(), None).await.unwrap();
    let held = vec!["github:o/b".to_owned()];
    let (state, _) = load(&store, "github", &held, &rules(), &mut Loaded::default())
        .await
        .unwrap();
    assert_eq!(state.unwrap()["waiting"], json!(["o/b#2"]));
    assert!(store.entries.lock().unwrap().contains_key("github:o/a"));
}

#[test]
fn an_upstream_id_names_its_repo() {
    assert_eq!(repo_of("o/r#7"), Some("o/r"));
    assert_eq!(repo_of("jira:AB-12"), Some("AB"));
    assert_eq!(repo_of("AB-12"), Some("AB"));
    assert_eq!(repo_of("fix-thing"), None);
}
