//! The fold the page runs must give the state the tracker's fold gives, on the
//! logs the core tests already pin. The app folds with this crate's `Folder`, so
//! a change to the fold shows up here against the `.state.json` files until they
//! are regenerated: `WRITE_GOLDEN=1 cargo test -p kbl-wasm --test golden`.

use kbl_core::codec::Codec;
use kbl_core::work::{WorkLogged, WorkRecord};
use kbl_core::work_fold::fold;
use kbl_wasm::Folder;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/golden");

/// Who logs a record. Everyone is a person, except the records of the reviewed request
/// (`rv` and its reviews `v1`, `v2`), which only the tracker and agents may write.
fn who(rec: &WorkRecord) -> (&'static str, &'static str) {
    let item = serde_json::to_value(rec).unwrap()["item"]
        .as_str()
        .map(str::to_owned);
    let reviewed = matches!(item.as_deref(), Some("rv" | "v1" | "v2"));
    match (reviewed, rec.kind(), item.as_deref()) {
        (false, ..) | (_, "imported" | "accepted", _) => ("gabriel", "person"),
        (_, "pr_status" | "proposed", _) => ("ingest", "tracker"),
        (_, _, Some("v1")) => ("w2", "agent"),
        (_, _, Some("v2")) => ("w3", "agent"),
        _ => ("w1", "agent"),
    }
}

fn logs() -> Vec<(&'static str, String)> {
    let core = concat!(env!("CARGO_MANIFEST_DIR"), "/../core/tests");
    let every = std::fs::read_to_string(format!("{core}/work_wire.jsonl")).unwrap();
    // Wrap each bare record the way the tracker logs it, so every kind is folded.
    let wrapped: String = every
        .lines()
        .enumerate()
        .map(|(i, l)| {
            let rec = WorkRecord::decode(l.as_bytes()).unwrap();
            let (by, actor) = who(&rec);
            let logged = serde_json::json!({ "at_ms": 1000 + i, "by": by, "actor": actor });
            let mut logged = logged.as_object().unwrap().clone();
            let body = serde_json::to_value(&rec).unwrap();
            logged.extend(body.as_object().unwrap().clone());
            serde_json::to_string(&logged).unwrap() + "\n"
        })
        .collect();
    vec![
        ("every_record", wrapped),
        (
            "pre_prerequisite",
            std::fs::read_to_string(format!("{core}/work_pre_prerequisite.jsonl")).unwrap(),
        ),
        (
            "pre_questions",
            std::fs::read_to_string(format!("{core}/work_pre_questions.jsonl")).unwrap(),
        ),
        (
            "format_2",
            std::fs::read_to_string(format!("{core}/work_format_2.jsonl")).unwrap(),
        ),
        (
            "format_3",
            std::fs::read_to_string(format!("{core}/work_format_3.jsonl")).unwrap(),
        ),
        (
            "format_4",
            std::fs::read_to_string(format!("{core}/work_format_4.jsonl")).unwrap(),
        ),
        (
            "format_5",
            std::fs::read_to_string(format!("{core}/work_format_5.jsonl")).unwrap(),
        ),
        (
            "format_6",
            std::fs::read_to_string(format!("{core}/work_format_6.jsonl")).unwrap(),
        ),
        (
            "format_7",
            std::fs::read_to_string(format!("{core}/work_format_7.jsonl")).unwrap(),
        ),
        (
            "format_8",
            std::fs::read_to_string(format!("{core}/work_format_8.jsonl")).unwrap(),
        ),
        (
            "format_9",
            std::fs::read_to_string(format!("{core}/work_format_9.jsonl")).unwrap(),
        ),
        (
            "format_10",
            std::fs::read_to_string(format!("{core}/work_format_10.jsonl")).unwrap(),
        ),
        (
            "format_11",
            std::fs::read_to_string(format!("{core}/work_format_11.jsonl")).unwrap(),
        ),
        (
            "format_12",
            std::fs::read_to_string(format!("{core}/work_format_12.jsonl")).unwrap(),
        ),
        (
            "format_13",
            std::fs::read_to_string(format!("{core}/work_format_13.jsonl")).unwrap(),
        ),
        (
            "format_14",
            std::fs::read_to_string(format!("{core}/work_format_14.jsonl")).unwrap(),
        ),
        (
            "format_15",
            std::fs::read_to_string(format!("{core}/work_format_15.jsonl")).unwrap(),
        ),
        (
            "format_16",
            std::fs::read_to_string(format!("{core}/work_format_16.jsonl")).unwrap(),
        ),
        (
            "format_17",
            std::fs::read_to_string(format!("{core}/work_format_17.jsonl")).unwrap(),
        ),
        (
            "format_18",
            std::fs::read_to_string(format!("{core}/work_format_18.jsonl")).unwrap(),
        ),
        (
            "format_19",
            std::fs::read_to_string(format!("{core}/work_format_19.jsonl")).unwrap(),
        ),
        (
            "format_20",
            std::fs::read_to_string(format!("{core}/work_format_20.jsonl")).unwrap(),
        ),
        (
            "format_21",
            std::fs::read_to_string(format!("{core}/work_format_21.jsonl")).unwrap(),
        ),
        (
            "format_22",
            std::fs::read_to_string(format!("{core}/work_format_22.jsonl")).unwrap(),
        ),
        (
            "format_23",
            std::fs::read_to_string(format!("{core}/work_format_23.jsonl")).unwrap(),
        ),
        (
            "format_24",
            std::fs::read_to_string(format!("{core}/work_format_24.jsonl")).unwrap(),
        ),
        (
            "format_25",
            std::fs::read_to_string(format!("{core}/work_format_25.jsonl")).unwrap(),
        ),
        (
            "format_26",
            std::fs::read_to_string(format!("{core}/work_format_26.jsonl")).unwrap(),
        ),
        (
            "format_27",
            std::fs::read_to_string(format!("{core}/work_format_27.jsonl")).unwrap(),
        ),
        (
            "format_28",
            std::fs::read_to_string(format!("{core}/work_format_28.jsonl")).unwrap(),
        ),
        (
            "format_29",
            std::fs::read_to_string(format!("{core}/work_format_29.jsonl")).unwrap(),
        ),
        (
            "format_30",
            std::fs::read_to_string(format!("{core}/work_format_30.jsonl")).unwrap(),
        ),
        (
            "format_31",
            std::fs::read_to_string(format!("{core}/work_format_31.jsonl")).unwrap(),
        ),
        (
            "format_32",
            std::fs::read_to_string(format!("{core}/work_format_32.jsonl")).unwrap(),
        ),
        (
            "format_33",
            std::fs::read_to_string(format!("{core}/work_format_33.jsonl")).unwrap(),
        ),
        (
            "format_34",
            std::fs::read_to_string(format!("{core}/work_format_34.jsonl")).unwrap(),
        ),
        (
            "format_35",
            std::fs::read_to_string(format!("{core}/work_format_35.jsonl")).unwrap(),
        ),
        (
            "format_36",
            std::fs::read_to_string(format!("{core}/work_format_36.jsonl")).unwrap(),
        ),
        (
            "format_37",
            std::fs::read_to_string(format!("{core}/work_format_37.jsonl")).unwrap(),
        ),
        (
            "format_38",
            std::fs::read_to_string(format!("{core}/work_format_38.jsonl")).unwrap(),
        ),
        (
            "format_39",
            std::fs::read_to_string(format!("{core}/work_format_39.jsonl")).unwrap(),
        ),
        (
            "format_40",
            std::fs::read_to_string(format!("{core}/work_format_40.jsonl")).unwrap(),
        ),
        (
            "format_41",
            std::fs::read_to_string(format!("{core}/work_format_41.jsonl")).unwrap(),
        ),
        (
            "format_42",
            std::fs::read_to_string(format!("{core}/work_format_42.jsonl")).unwrap(),
        ),
        (
            "format_43",
            std::fs::read_to_string(format!("{core}/work_format_43.jsonl")).unwrap(),
        ),
        (
            "format_44",
            std::fs::read_to_string(format!("{core}/work_format_44.jsonl")).unwrap(),
        ),
        (
            "format_45",
            std::fs::read_to_string(format!("{core}/work_format_45.jsonl")).unwrap(),
        ),
        (
            "format_46",
            std::fs::read_to_string(format!("{core}/work_format_46.jsonl")).unwrap(),
        ),
        (
            "format_47",
            std::fs::read_to_string(format!("{core}/work_format_47.jsonl")).unwrap(),
        ),
        (
            "format_48",
            std::fs::read_to_string(format!("{core}/work_format_48.jsonl")).unwrap(),
        ),
        (
            "format_49",
            std::fs::read_to_string(format!("{core}/work_format_49.jsonl")).unwrap(),
        ),
        (
            "format_50",
            std::fs::read_to_string(format!("{core}/work_format_50.jsonl")).unwrap(),
        ),
        (
            "format_51",
            std::fs::read_to_string(format!("{core}/work_format_51.jsonl")).unwrap(),
        ),
        (
            "format_52",
            std::fs::read_to_string(format!("{core}/work_format_52.jsonl")).unwrap(),
        ),
        (
            "format_53",
            std::fs::read_to_string(format!("{core}/work_format_53.jsonl")).unwrap(),
        ),
        (
            "format_54",
            std::fs::read_to_string(format!("{core}/work_format_54.jsonl")).unwrap(),
        ),
        (
            "format_55",
            std::fs::read_to_string(format!("{core}/work_format_55.jsonl")).unwrap(),
        ),
        (
            "format_56",
            std::fs::read_to_string(format!("{core}/work_format_56.jsonl")).unwrap(),
        ),
        (
            "format_57",
            std::fs::read_to_string(format!("{core}/work_format_57.jsonl")).unwrap(),
        ),
        (
            "format_58",
            std::fs::read_to_string(format!("{core}/work_format_58.jsonl")).unwrap(),
        ),
        (
            "format_59",
            std::fs::read_to_string(format!("{core}/work_format_59.jsonl")).unwrap(),
        ),
        (
            "format_60",
            std::fs::read_to_string(format!("{core}/work_format_60.jsonl")).unwrap(),
        ),
        (
            "format_61",
            std::fs::read_to_string(format!("{core}/work_format_61.jsonl")).unwrap(),
        ),
        (
            "format_62",
            std::fs::read_to_string(format!("{core}/work_format_62.jsonl")).unwrap(),
        ),
        (
            "format_63",
            std::fs::read_to_string(format!("{core}/work_format_63.jsonl")).unwrap(),
        ),
        (
            "format_64",
            std::fs::read_to_string(format!("{core}/work_format_64.jsonl")).unwrap(),
        ),
        (
            "format_65",
            std::fs::read_to_string(format!("{core}/work_format_65.jsonl")).unwrap(),
        ),
        (
            "format_66",
            std::fs::read_to_string(format!("{core}/work_format_66.jsonl")).unwrap(),
        ),
        (
            "pre_review",
            std::fs::read_to_string(format!("{core}/work_pre_review.jsonl")).unwrap(),
        ),
        (
            "agent_context",
            std::fs::read_to_string(format!("{core}/work_agent_context.jsonl")).unwrap(),
        ),
    ]
}

#[test]
fn the_page_fold_matches_the_core_fold_on_the_golden_logs() {
    for (name, log) in logs() {
        let path = format!("{DIR}/{name}.jsonl");
        let state_path = format!("{DIR}/{name}.state.json");
        let log_pairs: Vec<(u64, WorkLogged)> = log
            .lines()
            .enumerate()
            .map(|(i, l)| (i as u64, WorkLogged::decode(l.as_bytes()).unwrap()))
            .collect();
        let native = serde_json::to_string(&fold(&log_pairs)).unwrap();

        let mut folder = Folder::new();
        for (i, l) in log.lines().enumerate() {
            assert!(folder.apply(i as f64, l.as_bytes()), "{name}:{i}");
        }
        assert_eq!(folder.state_json(), native, "{name}");
        let spend = serde_json::to_string(&fold(&log_pairs).spend()).unwrap();
        assert_eq!(folder.spend_json(), spend, "{name} spend");

        if std::env::var_os("WRITE_GOLDEN").is_some() {
            std::fs::write(&path, &log).unwrap();
            std::fs::write(&state_path, &native).unwrap();
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), log, "{name} log");
        assert_eq!(
            std::fs::read_to_string(&state_path).unwrap(),
            native,
            "{name} state"
        );
    }
}

/// A new format or old-log file cannot skip the corpus: every `work_*.jsonl` in core's tests is
/// folded above, and every format from 2 to the current one has a log.
#[test]
fn the_corpus_holds_every_format_and_every_old_log() {
    let core = concat!(env!("CARGO_MANIFEST_DIR"), "/../core/tests");
    let names: Vec<_> = logs().into_iter().map(|(n, _)| n).collect();
    for entry in std::fs::read_dir(core).unwrap() {
        let file = entry.unwrap().file_name().into_string().unwrap();
        let Some(stem) = file
            .strip_suffix(".jsonl")
            .and_then(|f| f.strip_prefix("work_"))
        else {
            continue;
        };
        // `work_wire` is the every-record log, wrapped above.
        let name = if stem == "wire" { "every_record" } else { stem };
        assert!(names.contains(&name), "{file} is not in the golden corpus");
    }
    for v in 2..=kbl_core::work::FORMAT {
        let name = format!("format_{v}");
        assert!(
            names.contains(&name.as_str()),
            "no golden log for format {v}"
        );
    }
}

#[test]
fn a_repeat_or_a_bad_payload_changes_nothing() {
    let mut f = Folder::new();
    let rec = br#"{"at_ms":1,"by":"gabriel","actor":"person","kind":"imported","item":"r1","source":"github","upstream_id":"a#1","title":"t"}"#;
    assert!(f.apply(3.0, rec));
    let before = f.state_json();
    assert!(!f.apply(3.0, rec), "same offset");
    assert!(!f.apply(2.0, rec), "older offset");
    assert!(!f.apply(4.0, b"not json"));
    assert_eq!(f.state_json(), before);
    assert_eq!(f.at(), 3.0);
}

#[test]
fn a_record_of_a_newer_format_stops_the_fold() {
    let mut f = Folder::new();
    let rec = br#"{"at_ms":1,"by":"gabriel","actor":"person","kind":"imported","item":"r1","source":"github","upstream_id":"a#1","title":"t"}"#;
    assert!(f.apply(0.0, rec));
    assert_eq!(f.newer(), 0);
    let newer =
        br#"{"v":999,"at_ms":2,"by":"gabriel","actor":"person","kind":"accepted","item":"r1"}"#;
    assert!(!f.apply(1.0, newer));
    assert_eq!(f.newer(), 999);
    // Nothing after it is applied either: the state would skip a record.
    let before = f.state_json();
    let next = br#"{"at_ms":3,"by":"gabriel","actor":"person","kind":"accepted","item":"r1"}"#;
    assert!(!f.apply(2.0, next));
    assert_eq!(f.state_json(), before);
    assert_eq!(f.at(), 0.0);
}

#[test]
fn items_name_the_source_their_import_recorded() {
    let mut f = Folder::new();
    let imported = |item: &str, source: &str, upstream: &str| {
        format!(
            r#"{{"at_ms":1,"by":"gabriel","actor":"person","kind":"imported","item":"{item}","source":"{source}","upstream_id":"{upstream}","title":"t"}}"#
        )
    };
    assert!(f.apply(0.0, imported("a1", "ado", "4377").as_bytes()));
    assert!(f.apply(1.0, imported("j1", "jira", "FEL-1").as_bytes()));
    let items: serde_json::Value = serde_json::from_str(&f.items_json()).unwrap();
    let sources: Vec<_> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["id"].as_str().unwrap(), i["source"].as_str()))
        .collect();
    assert_eq!(sources, [("a1", Some("ado")), ("j1", Some("jira"))]);
}

#[test]
fn items_carry_triage_s_proposed_tier_and_what_it_found_unclear() {
    let mut f = Folder::new();
    let recs = [
        r#"{"at_ms":1,"by":"gabriel","actor":"person","kind":"imported","item":"t0","source":"github","upstream_id":"o/r#1","title":"t"}"#,
        r#"{"at_ms":2,"by":"gabriel","actor":"person","kind":"triaged","item":"t0","tier":0,"why":"urgent"}"#,
        r#"{"at_ms":3,"by":"gabriel","actor":"person","kind":"imported","item":"u1","source":"github","upstream_id":"o/r#2","title":"u"}"#,
        r#"{"at_ms":4,"by":"gabriel","actor":"person","kind":"triaged","item":"u1","tier":1,"unclear":"repo","why":"which repo"}"#,
    ];
    for (i, r) in recs.iter().enumerate() {
        assert!(f.apply(i as f64, r.as_bytes()), "{i}");
    }
    let items: serde_json::Value = serde_json::from_str(&f.items_json()).unwrap();
    let row = |id: &str| {
        items
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .unwrap()
            .clone()
    };
    // Triage proposes a tier; only acceptance or a tier change records one.
    assert_eq!(row("t0")["tier"], serde_json::Value::Null);
    assert_eq!(row("t0")["proposed_tier"], 0);
    assert_eq!(row("t0")["unclear"], serde_json::Value::Null);
    assert_eq!(row("u1")["needs"], "unclear");
    assert_eq!(row("u1")["unclear"], "repo");
}

#[test]
fn blocked_names_each_blocker_with_its_own_repo() {
    let mut f = Folder::new();
    let recs = [
        r#"{"at_ms":1,"by":"ingest","actor":"tracker","kind":"imported","item":"blk","source":"github","upstream_id":"GetFelix/felix-blocks#40","title":"place blocks"}"#,
        r#"{"at_ms":2,"by":"ingest","actor":"tracker","kind":"imported","item":"gw","source":"github","upstream_id":"GetFelix/felix-gateway#31","title":"compare and set"}"#,
        r#"{"at_ms":3,"by":"gabriel","actor":"person","kind":"accepted","item":"blk"}"#,
        r#"{"at_ms":4,"by":"gabriel","actor":"person","kind":"linked","item":"blk","to":"gw"}"#,
    ];
    for (i, r) in recs.iter().enumerate() {
        assert!(f.apply(i as f64, r.as_bytes()), "{i}");
    }
    let blocked: serde_json::Value = serde_json::from_str(&f.blocked_json()).unwrap();
    assert_eq!(
        blocked,
        serde_json::json!([{
            "id": "blk",
            "title": "place blocks",
            "repo": { "source": "github", "repo": "GetFelix/felix-blocks" },
            "source": "github",
            "waits_on": [{
                "id": "gw",
                "title": "compare and set",
                "repo": { "source": "github", "repo": "GetFelix/felix-gateway" },
                "stage": "triage",
                "source": "github",
                "awaiting_release": false,
            }],
        }])
    );
    // A child item reports its root's repo.
    let child = [
        r#"{"at_ms":5,"by":"gabriel","actor":"person","kind":"proposed","item":"c1","parent":"blk","key":"k1","work":"split","title":"child"}"#,
        r#"{"at_ms":6,"by":"gabriel","actor":"person","kind":"linked","item":"c1","to":"gw"}"#,
    ];
    for (i, r) in child.iter().enumerate() {
        assert!(f.apply(10.0 + i as f64, r.as_bytes()), "{i}");
    }
    let rows: serde_json::Value = serde_json::from_str(&f.blocked_json()).unwrap();
    let c1 = rows.as_array().unwrap().iter().find(|r| r["id"] == "c1");
    assert_eq!(
        c1.map(|r| r["repo"].clone()),
        Some(serde_json::json!({ "source": "github", "repo": "GetFelix/felix-blocks" }))
    );
    let done = r#"{"at_ms":5,"by":"gabriel","actor":"person","kind":"closed","item":"gw","why":"completed"}"#;
    assert!(f.apply(20.0, done.as_bytes()));
    assert_eq!(f.blocked_json(), "[]");
}

fn feed(f: &mut Folder, at: &mut f64, recs: &[&str]) {
    for r in recs {
        assert!(f.apply(*at, r.as_bytes()), "{r}");
        *at += 1.0;
    }
}

fn blocked_ids(f: &Folder) -> Vec<String> {
    let rows: serde_json::Value = serde_json::from_str(&f.blocked_json()).unwrap();
    rows.as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn blocked_lists_only_blocked_items() {
    let mut f = Folder::new();
    let mut at = 0.0;
    feed(
        &mut f,
        &mut at,
        &[
            r#"{"at_ms":1,"by":"ingest","actor":"tracker","kind":"imported","item":"dep","source":"github","upstream_id":"a/b#1","title":"dep"}"#,
            r#"{"at_ms":2,"by":"ingest","actor":"tracker","kind":"imported","item":"tri","source":"github","upstream_id":"a/b#2","title":"triage"}"#,
            r#"{"at_ms":3,"by":"ingest","actor":"tracker","kind":"imported","item":"hld","source":"github","upstream_id":"a/b#3","title":"held"}"#,
            r#"{"at_ms":4,"by":"ingest","actor":"tracker","kind":"imported","item":"blk","source":"github","upstream_id":"a/b#4","title":"blocked"}"#,
            r#"{"at_ms":5,"by":"gabriel","actor":"person","kind":"accepted","item":"hld"}"#,
            r#"{"at_ms":6,"by":"gabriel","actor":"person","kind":"accepted","item":"blk"}"#,
            r#"{"at_ms":7,"by":"w1","actor":"agent","kind":"claimed","item":"hld","attempt":1,"deadline_ms":1800000090000}"#,
            r#"{"at_ms":8,"by":"gabriel","actor":"person","kind":"linked","item":"tri","to":"dep"}"#,
            r#"{"at_ms":9,"by":"gabriel","actor":"person","kind":"linked","item":"hld","to":"dep"}"#,
            r#"{"at_ms":10,"by":"gabriel","actor":"person","kind":"linked","item":"blk","to":"dep"}"#,
        ],
    );
    let state: serde_json::Value = serde_json::from_str(&f.items_json()).unwrap();
    let stage = |id: &str| {
        state
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .map(|i| i["stage"].clone())
    };
    assert_eq!(stage("tri"), Some(serde_json::json!("triage")));
    assert_eq!(stage("hld"), Some(serde_json::json!("held")));
    assert_eq!(blocked_ids(&f), ["blk"]);
}

#[test]
fn a_merged_blocker_awaiting_its_release_says_so() {
    let mut f = Folder::new();
    let mut at = 0.0;
    feed(
        &mut f,
        &mut at,
        &[
            r#"{"at_ms":1,"by":"ingest","actor":"tracker","kind":"imported","item":"r1","source":"github","upstream_id":"a/b#1","title":"waits"}"#,
            r#"{"at_ms":2,"by":"ingest","actor":"tracker","kind":"imported","item":"r2","source":"github","upstream_id":"a/b#2","title":"ships"}"#,
            r#"{"at_ms":3,"by":"gabriel","actor":"person","kind":"accepted","item":"r1"}"#,
            r#"{"at_ms":4,"by":"w1","actor":"agent","kind":"claimed","item":"r1","attempt":1,"deadline_ms":1800000090000}"#,
            r#"{"at_ms":5,"by":"w1","actor":"agent","kind":"prerequisite","item":"r1","attempt":1,"prerequisite":"r2","key":"need","done_when":"released","cost_micros":0}"#,
            r#"{"at_ms":6,"by":"gabriel","actor":"person","kind":"closed","item":"r2","why":"merged"}"#,
        ],
    );
    let rows: serde_json::Value = serde_json::from_str(&f.blocked_json()).unwrap();
    assert_eq!(rows[0]["id"], "r1");
    assert_eq!(rows[0]["waits_on"][0]["awaiting_release"], true);
}

#[test]
fn review_load_is_the_count_the_tracker_pause_uses() {
    let mut f = Folder::new();
    let mut at = 0.0;
    let mut recs = Vec::new();
    for id in ["a", "b", "c"] {
        recs.push(format!(r#"{{"at_ms":1,"by":"ingest","actor":"tracker","kind":"imported","item":"{id}","source":"github","upstream_id":"x/y#{id}","title":"{id}"}}"#));
        recs.push(format!(
            r#"{{"at_ms":2,"by":"gabriel","actor":"person","kind":"accepted","item":"{id}"}}"#
        ));
        recs.push(format!(r#"{{"at_ms":3,"by":"w1","actor":"agent","kind":"claimed","item":"{id}","attempt":1,"deadline_ms":1800000090000}}"#));
    }
    for id in ["a", "b"] {
        recs.push(format!(r#"{{"at_ms":4,"by":"w1","actor":"agent","kind":"done","item":"{id}","attempt":1,"cost_micros":0}}"#));
    }
    feed(
        &mut f,
        &mut at,
        &recs.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let load: serde_json::Value = serde_json::from_str(&f.review_load_json()).unwrap();
    assert_eq!(load, serde_json::json!({ "load": 3, "in_review": 2 }));
}

#[test]
fn items_carry_their_assignee_and_held_attempt() {
    let mut f = Folder::new();
    for (i, l) in include_str!("../../core/tests/work_format_12.jsonl")
        .lines()
        .enumerate()
    {
        f.apply(i as f64, l.as_bytes());
    }
    let items: serde_json::Value = serde_json::from_str(&f.items_json()).unwrap();
    let row = |id: &str| {
        items
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(
        row("r1")["assignee"],
        serde_json::json!({"person": "gabriel"})
    );
    assert_eq!(row("r1")["needs"], "taken");
    assert!(row("r1")["held_attempt"].is_null());
    assert!(row("r2")["assignee"].is_null());

    // While an agent holds it, the row names the attempt.
    let mut f = Folder::new();
    for (i, l) in include_str!("../../core/tests/work_format_12.jsonl")
        .lines()
        .take(13)
        .enumerate()
    {
        f.apply(i as f64, l.as_bytes());
    }
    let items: serde_json::Value = serde_json::from_str(&f.items_json()).unwrap();
    let r1 = items
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "r1")
        .unwrap();
    assert_eq!(r1["held_attempt"], 1);
    assert!(r1["holder"].is_string());
    assert!(r1["active_ms"].as_u64().is_some());
    assert_eq!(r1["work"], "fix");
    assert!(r1["parent"].is_null());
}

#[test]
fn a_root_row_carries_the_stage_of_its_triage_child() {
    let mut f = Folder::new();
    for (i, l) in include_str!("../../core/tests/work_format_5.jsonl")
        .lines()
        .enumerate()
    {
        f.apply(i as f64, l.as_bytes());
    }
    let items: serde_json::Value = serde_json::from_str(&f.items_json()).unwrap();
    let find = |id: &str| {
        items
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .unwrap()
            .clone()
    };
    assert!(!find("r2")["triage"].is_null());
    assert!(find("t2")["triage"].is_null());
}

#[test]
fn items_carry_the_proposal_a_person_can_accept() {
    let mut f = Folder::new();
    let recs = [
        r#"{"at_ms":1,"by":"gabriel","actor":"person","kind":"imported","item":"p1","source":"github","upstream_id":"o/r#1","title":"t"}"#,
        r#"{"at_ms":2,"by":"gabriel","actor":"person","kind":"imported","item":"p0","source":"github","upstream_id":"o/r#2","title":"u"}"#,
        r#"{"at_ms":3,"by":"gabriel","actor":"person","kind":"triaged","item":"p1","tier":2,"why":"needs p0 first","depends_on":["p0"],"split":["api","docs"]}"#,
    ];
    for (i, r) in recs.iter().enumerate() {
        assert!(f.apply(i as f64, r.as_bytes()), "{i}");
    }
    let items: serde_json::Value = serde_json::from_str(&f.items_json()).unwrap();
    let find = |id: &str| {
        items
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(
        find("p1")["proposal"],
        serde_json::json!({"at": 2, "why": "needs p0 first", "depends_on": ["p0"], "related": [], "split": ["api", "docs"]})
    );
    // It began waiting at the triage record, which the inbox sorts by.
    assert_eq!(find("p1")["waiting_at"], 2);
    assert!(find("p0")["waiting_at"].is_null());
    assert!(find("p0")["proposal"].is_null());
    assert!(find("p1")["finding"].is_null());
}

#[test]
fn a_root_admitted_without_triage_names_the_rule() {
    let mut f = Folder::new();
    let rec =
        |o: &str| format!(r#"{{"at_ms":1,"by":"ingest","actor":"tracker",{o}}}"#).into_bytes();
    f.apply(
        0.0,
        &rec(
            r#""kind":"imported","item":"r1","source":"github","upstream_id":"o/r#1","title":"t""#,
        ),
    );
    f.apply(
        1.0,
        &rec(r#""kind":"accepted","item":"r1","tier":1,"triage_skipped":"curated""#),
    );
    let items: serde_json::Value = serde_json::from_str(&f.items_json()).unwrap();
    assert_eq!(items[0]["triage_skipped"], "curated");
    assert_eq!(items[0]["stage"], "ready");
    assert!(items[0]["triage"].is_null());
}

#[test]
fn items_list_what_they_are_related_to_on_both_sides() {
    let mut f = Folder::new();
    let recs = [
        r#"{"at_ms":1,"by":"gabriel","actor":"person","kind":"imported","item":"p1","source":"github","upstream_id":"o/r#1","title":"t"}"#,
        r#"{"at_ms":2,"by":"gabriel","actor":"person","kind":"imported","item":"p0","source":"github","upstream_id":"o/r#2","title":"u"}"#,
        r#"{"v":18,"at_ms":3,"by":"gabriel","actor":"person","kind":"format_raised","to":18}"#,
        r#"{"v":18,"at_ms":4,"by":"gabriel","actor":"person","kind":"related","item":"p1","to":"p0"}"#,
    ];
    for (i, r) in recs.iter().enumerate() {
        assert!(f.apply(i as f64, r.as_bytes()), "{i}");
    }
    let items: serde_json::Value = serde_json::from_str(&f.items_json()).unwrap();
    let related = |id: &str| {
        items
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .unwrap()["related"]
            .clone()
    };
    assert_eq!(related("p1"), serde_json::json!(["p0"]));
    assert_eq!(related("p0"), serde_json::json!(["p1"]));
}

fn row(f: &Folder, id: &str) -> serde_json::Value {
    let items: serde_json::Value = serde_json::from_str(&f.items_json()).unwrap();
    items
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == id)
        .unwrap()
        .clone()
}

#[test]
fn items_say_what_an_open_request_waits_for_and_since_when() {
    let mut f = Folder::new();
    let mut at = 0.0;
    feed(
        &mut f,
        &mut at,
        &[
            r#"{"at_ms":1,"by":"ingest","actor":"tracker","kind":"imported","item":"r1","source":"github","upstream_id":"a/b#1","title":"r1"}"#,
            r#"{"at_ms":2,"by":"gabriel","actor":"person","kind":"accepted","item":"r1"}"#,
            r#"{"at_ms":3,"by":"w1","actor":"agent","kind":"claimed","item":"r1","attempt":1,"deadline_ms":1800000090000}"#,
            r#"{"at_ms":4,"by":"w1","actor":"agent","kind":"progress","item":"r1","attempt":1,"note":{"text":"opened"},"pr":"a/b#9"}"#,
            r#"{"at_ms":5,"by":"w1","actor":"agent","kind":"done","item":"r1","attempt":1}"#,
            r#"{"at_ms":6,"by":"ingest","actor":"tracker","kind":"pr_status","item":"r1","status":{"pr":"a/b#9","phase":"open","review":"unreviewed","checks":"green"}}"#,
        ],
    );
    let r = row(&f, "r1");
    assert_eq!(r["stage"], "in_review");
    assert_eq!(r["stage_since_ms"], 5);
    assert_eq!(r["pr_review"], "unreviewed");
    assert_eq!(r["pr_waits"], "ci_green_no_reviewer");
    feed(
        &mut f,
        &mut at,
        &[
            r#"{"at_ms":7,"by":"ingest","actor":"tracker","kind":"pr_status","item":"r1","status":{"pr":"a/b#9","phase":"open","review":"approved","checks":"pending"}}"#,
        ],
    );
    let r = row(&f, "r1");
    assert_eq!(r["pr_waits"], "approved_not_merged");
    // Still In review, so the stay did not restart.
    assert_eq!(r["stage_since_ms"], 5);
}

#[test]
fn items_count_what_a_root_blocker_holds_up() {
    let mut f = Folder::new();
    let mut at = 0.0;
    let mut recs = Vec::new();
    for (n, i) in ["a", "b", "c"].iter().enumerate() {
        recs.push(format!(
            r#"{{"at_ms":{n},"by":"ingest","actor":"tracker","kind":"imported","item":"{i}","source":"github","upstream_id":"a/b#{n}","title":"{i}"}}"#
        ));
        recs.push(format!(
            r#"{{"at_ms":{n},"by":"gabriel","actor":"person","kind":"accepted","item":"{i}"}}"#
        ));
    }
    recs.push(
        r#"{"at_ms":9,"by":"gabriel","actor":"person","kind":"linked","item":"a","to":"b"}"#.into(),
    );
    recs.push(
        r#"{"at_ms":9,"by":"gabriel","actor":"person","kind":"linked","item":"b","to":"c"}"#.into(),
    );
    feed(
        &mut f,
        &mut at,
        &recs.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let held = |id: &str| {
        let r = row(&f, id);
        (
            r["holds_up"].as_u64().unwrap(),
            r["root_blocker"].as_bool().unwrap(),
        )
    };
    assert_eq!(held("c"), (2, true));
    assert_eq!(held("b"), (1, false));
    assert_eq!(held("a"), (0, false));
}

#[test]
fn sources_count_open_roots_and_the_last_day_s_arrivals() {
    let mut f = Folder::new();
    let mut at = 0.0;
    let day = 86_400_000u64;
    let recs = [
        r#"{"at_ms":1,"by":"ingest","actor":"tracker","kind":"imported","item":"old","source":"github","upstream_id":"a/b#1","title":"old"}"#
            .to_string(),
        format!(
            r#"{{"at_ms":{},"by":"ingest","actor":"tracker","kind":"imported","item":"new","source":"github","upstream_id":"a/b#2","title":"new"}}"#,
            day + 5
        ),
        format!(
            r#"{{"at_ms":{},"by":"ingest","actor":"tracker","kind":"imported","item":"j1","source":"jira","upstream_id":"FEL-1","title":"j"}}"#,
            day + 6
        ),
        format!(
            r#"{{"at_ms":{},"by":"gabriel","actor":"person","kind":"closed","item":"j1","why":"dismissed"}}"#,
            day + 7
        ),
        format!(
            r#"{{"at_ms":{},"by":"ingest","actor":"tracker","kind":"source_stalled","source":"github","repo":"a/gone","status":404}}"#,
            day + 8
        ),
    ];
    feed(
        &mut f,
        &mut at,
        &recs.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let got: serde_json::Value = serde_json::from_str(&f.sources_json((day + 10) as f64)).unwrap();
    assert_eq!(
        got,
        serde_json::json!({
            "sources": [
                { "source": "github", "open": 2, "arrived": 1 },
                { "source": "jira", "open": 0, "arrived": 1 },
            ],
            "stalled": [{ "source": "github", "repo": "a/gone", "status": 404 }],
        })
    );
}

/// `items_json` and `activity_json` write their rows one at a time instead of
/// serializing one large `Value`; the text must be what serializing that value gives.
#[test]
fn row_by_row_json_is_what_one_value_serializes_to() {
    let canonical = |s: &str| {
        serde_json::to_string(&serde_json::from_str::<serde_json::Value>(s).unwrap()).unwrap()
    };
    for (name, log) in logs() {
        let mut folder = Folder::new();
        for (i, l) in log.lines().enumerate() {
            assert!(folder.apply(i as f64, l.as_bytes()), "{name}:{i}");
        }
        let items = folder.items_json();
        assert_eq!(canonical(&items), items, "{name} items");
        let rows: Vec<serde_json::Value> = serde_json::from_str(&items).unwrap();
        for row in &rows {
            let id = row["id"].as_str().unwrap();
            let events = folder.activity_json(id);
            assert_eq!(canonical(&events), events, "{name} {id} activity");
        }
    }
}

#[test]
fn an_item_says_when_it_began_waiting_on_a_person_in_the_records_clock() {
    let mut f = Folder::new();
    let waiting_ms = |f: &Folder| {
        let items: serde_json::Value = serde_json::from_str(&f.items_json()).unwrap();
        items[0]["waiting_ms"].as_u64()
    };
    let lines: Vec<&str> = include_str!("../golden/format_14.jsonl").lines().collect();
    // Up to the question: it waits from the question's own time.
    for (i, l) in lines[..5].iter().enumerate() {
        assert!(f.apply(i as f64, l.as_bytes()), "{l}");
    }
    assert_eq!(waiting_ms(&f), Some(1050));
    // Answered, it waits on nobody; released to wait outside, it waits again from then.
    for (i, l) in lines[5..9].iter().enumerate() {
        assert!(f.apply((i + 5) as f64, l.as_bytes()), "{l}");
    }
    assert_eq!(waiting_ms(&f), Some(1090));
}
