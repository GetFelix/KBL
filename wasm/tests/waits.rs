//! The page's Needs you card shows why an agent released an item to wait.

use kbl_wasm::Folder;
use serde_json::{Value, json};

fn feed(fold: &mut Folder, who: (&str, &str), record: Value) {
    let mut rec = json!({ "at_ms": 1000, "by": who.0, "actor": who.1, "v": 14 });
    rec.as_object_mut()
        .unwrap()
        .extend(record.as_object().unwrap().clone());
    let at = fold.at() + 1.0;
    assert!(fold.apply(at, rec.to_string().as_bytes()), "{record}");
}

fn row(fold: &Folder) -> Value {
    serde_json::from_str::<Value>(&fold.items_json()).unwrap()[0].clone()
}

#[test]
fn a_waiting_release_is_on_the_item_until_a_person_moves_it() {
    let (ingest, person, agent) = (("ingest", "tracker"), ("ana", "person"), ("w1", "agent"));
    let mut fold = Folder::new();
    // Raised before anything else: every record below is stamped with this format.
    feed(
        &mut fold,
        person,
        json!({ "kind": "format_raised", "to": 14 }),
    );
    feed(
        &mut fold,
        ingest,
        json!({ "kind": "imported", "item": "r1", "source": "github",
                "upstream_id": "GetFelix/felix#1", "title": "r1" }),
    );
    feed(
        &mut fold,
        person,
        json!({ "kind": "accepted", "item": "r1", "tier": 1 }),
    );
    let claim = |attempt: u32| {
        json!({ "kind": "claimed", "item": "r1", "attempt": attempt,
                "deadline_ms": 9_000_000_000_000u64 })
    };
    feed(&mut fold, agent, claim(1));
    assert_eq!(row(&fold)["wait"], Value::Null);
    feed(
        &mut fold,
        agent,
        json!({ "kind": "released", "item": "r1", "attempt": 1,
                "why": "waits_on_outside", "reason": "needs a release" }),
    );
    assert_eq!(row(&fold)["needs"], "flagged");
    assert_eq!(
        row(&fold)["wait"],
        json!({ "why": "waits_on_outside", "reason": "needs a release" })
    );
    feed(
        &mut fold,
        person,
        json!({ "kind": "flagged", "item": "r1", "flagged": false }),
    );
    assert_eq!(row(&fold)["wait"], Value::Null);
    // A person's own flag afterwards does not bring the old release back.
    feed(
        &mut fold,
        person,
        json!({ "kind": "flagged", "item": "r1", "flagged": true }),
    );
    assert_eq!(row(&fold)["needs"], "flagged");
    assert_eq!(row(&fold)["wait"], Value::Null);
}
