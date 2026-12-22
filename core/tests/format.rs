//! The record format rules of `docs/upgrades.md`: records of the first format
//! read and fold as they always did, and a reader refuses a record of a newer
//! format instead of skipping it.

use kbl_core::codec::Codec;
use kbl_core::work::{
    Actor, FORMAT, FORMAT_V1, FORMAT_V2, FORMAT_V3, FORMAT_V4, FORMAT_V5, FORMAT_V6, FORMAT_V7,
    FORMAT_V8, FORMAT_V9, FORMAT_V10, FORMAT_V11, FORMAT_V12, FORMAT_V13, FORMAT_V14, FORMAT_V15,
    FORMAT_V16, FORMAT_V17, FORMAT_V18, FORMAT_V19, FORMAT_V20, ReadError, WorkLogged, WorkRecord,
    read,
};
use kbl_core::work_fold::{NeedsYou, Reject, Rejection, Stage, State, fold};

/// Logs written before records carried a version.
const LOGS: [(&str, &str); 4] = [
    (
        "every_record",
        include_str!("../../wasm/golden/every_record.jsonl"),
    ),
    (
        "pre_prerequisite",
        include_str!("work_pre_prerequisite.jsonl"),
    ),
    ("pre_questions", include_str!("work_pre_questions.jsonl")),
    ("pre_review", include_str!("work_pre_review.jsonl")),
];

/// Every kind of the first format. Frozen: a new kind is not added here, it
/// gets a higher format in `WorkRecord::format`.
const V1_KINDS: [&str; 36] = [
    "imported",
    "proposed",
    "triaged",
    "accepted",
    "prerequisite",
    "shipped",
    "linked",
    "unlinked",
    "context",
    "claimed",
    "progress",
    "done",
    "released",
    "gave_up",
    "question",
    "answer",
    "decision",
    "finding",
    "review_verdict",
    "step",
    "edit",
    "human_input",
    "forked_from",
    "closed",
    "rejected",
    "updated",
    "left_scope",
    "reopened",
    "attempt_closed",
    "tier_changed",
    "edited",
    "budget_set",
    "pr_status",
    "source_stalled",
    "rules_set",
    "refused",
];

fn entries(log: &str) -> Vec<(u64, WorkLogged)> {
    log.lines()
        .enumerate()
        .map(|(i, l)| (i as u64, read(l.as_bytes()).unwrap()))
        .collect()
}

fn state_json(s: &State) -> String {
    serde_json::to_string(s).unwrap()
}

#[test]
fn the_first_format_is_frozen_at_one() {
    assert_eq!(FORMAT_V1, 1);
    const { assert!(FORMAT >= FORMAT_V1) };
}

#[test]
fn a_record_without_a_version_is_the_first_format_and_is_written_without_one() {
    for (name, log) in LOGS {
        for (i, line) in log.lines().enumerate() {
            let rec = read(line.as_bytes()).unwrap();
            assert_eq!(rec.v, FORMAT_V1, "{name}:{i}");
            assert_eq!(rec.record.format(), FORMAT_V1, "{name}:{i}");
            let again: serde_json::Value = serde_json::from_slice(&rec.encode()).unwrap();
            assert!(again.get("v").is_none(), "{name}:{i} gained a version");
            assert_eq!(
                again,
                serde_json::from_str::<serde_json::Value>(line).unwrap(),
                "{name}:{i}"
            );
        }
    }
}

/// `work_wire.jsonl` is every kind as the encoder writes it. Logged, each is
/// the envelope the tracker always wrote in front of those same bytes.
#[test]
fn a_first_format_record_is_logged_with_the_bytes_it_always_had() {
    let by = kbl_core::names::Key::new("w3").unwrap();
    for (i, line) in include_str!("work_wire.jsonl").lines().enumerate() {
        let record = WorkRecord::decode(line.as_bytes()).unwrap();
        let logged = WorkLogged::new(1_800_000_000_000, by.clone(), Actor::Agent, record);
        let want = format!(
            r#"{{"at_ms":1800000000000,"by":"w3","actor":"agent",{}"#,
            &line[1..]
        );
        assert_eq!(
            String::from_utf8(logged.encode()).unwrap(),
            want,
            "line {i}"
        );
        assert_eq!(read(want.as_bytes()).unwrap(), logged, "line {i}");
    }
}

#[test]
fn naming_the_first_format_changes_nothing() {
    for (name, log) in LOGS {
        let plain = fold(&entries(log));
        let named: String = log
            .lines()
            .map(|l| l.replacen('{', r#"{"v":1,"#, 1) + "\n")
            .collect();
        assert_eq!(
            state_json(&fold(&entries(&named))),
            state_json(&plain),
            "{name}"
        );
        // A log of the first format folds to a state with no format in it,
        // the JSON an older build wrote.
        assert_eq!(plain.format(), FORMAT_V1);
        let json: serde_json::Value = serde_json::to_value(&plain).unwrap();
        assert!(json.get("format").is_none(), "{name}");
    }
}

/// The two first-format kinds no stored log holds.
const MORE: [&str; 2] = [
    r#"{"at_ms":5,"by":"gab","actor":"person","kind":"tier_changed","item":"r1","tier":2}"#,
    r#"{"at_ms":5,"by":"gab","actor":"person","kind":"edited","item":"r1","title":"t"}"#,
];

#[test]
fn every_kind_of_the_first_format_still_needs_only_the_first_format() {
    let mut seen = Vec::new();
    let stored = LOGS.iter().flat_map(|(_, log)| log.lines());
    for line in stored.chain(MORE) {
        let rec = read(line.as_bytes()).unwrap();
        let kind = rec.record.kind();
        assert_ne!(kind, "unknown", "{line}");
        assert_eq!(rec.record.format(), FORMAT_V1, "{kind}");
        seen.push(kind);
    }
    seen.sort_unstable();
    seen.dedup();
    let mut frozen = V1_KINDS.to_vec();
    frozen.sort_unstable();
    // Every first-format kind is read from a stored record, and nothing else is.
    assert_eq!(seen, frozen);
    // A kind added later says which format introduced it.
    let raise = WorkRecord::FormatRaised { to: 2 };
    assert!(!V1_KINDS.contains(&raise.kind()));
    assert!(raise.format() > FORMAT_V1);
}

const NEWER: &str =
    r#"{"v":999,"at_ms":5,"by":"gab","actor":"person","kind":"accepted","item":"r1","tier":0}"#;

#[test]
fn a_record_of_a_newer_format_is_refused_not_skipped() {
    assert!(matches!(
        read(NEWER.as_bytes()),
        Err(ReadError::Newer { v: 999 })
    ));
    // The plain decoder cannot be used to get around it.
    assert!(WorkLogged::decode(NEWER.as_bytes()).is_err());
    // A kind this build has never heard of is refused the same way, where a
    // record of a readable format would be skipped as `unknown`.
    let kind = r#"{"v":999,"at_ms":5,"by":"gab","actor":"person","kind":"teleported","item":"r1"}"#;
    assert!(matches!(
        read(kind.as_bytes()),
        Err(ReadError::Newer { v: 999 })
    ));
    let old = r#"{"at_ms":5,"by":"gab","actor":"person","kind":"teleported","item":"r1"}"#;
    assert_eq!(read(old.as_bytes()).unwrap().record, WorkRecord::Unknown);
}

#[test]
fn a_version_that_is_not_a_format_is_malformed() {
    for v in ["0", "-1", "\"2\"", "1.5", "null", "4294967296"] {
        let line = NEWER.replacen("999", v, 1);
        assert!(
            matches!(read(line.as_bytes()), Err(ReadError::Malformed(_))),
            "v = {v}"
        );
    }
    assert!(matches!(read(b"not json"), Err(ReadError::Malformed(_))));
}

#[test]
fn an_unknown_field_in_a_readable_format_is_ignored() {
    let with = r#"{"at_ms":5,"by":"gab","actor":"person","kind":"accepted","item":"r1","tier":0,"later":true}"#;
    let without = with.replace(r#","later":true"#, "");
    assert_eq!(
        read(with.as_bytes()).unwrap(),
        read(without.as_bytes()).unwrap()
    );
}

#[test]
fn a_raise_is_written_with_the_format_it_raises_to() {
    let by = kbl_core::names::Key::new("gab").unwrap();
    let raise = WorkLogged::new(7, by, Actor::Person, WorkRecord::FormatRaised { to: 2 });
    assert_eq!(
        String::from_utf8(raise.encode()).unwrap(),
        r#"{"v":2,"at_ms":7,"by":"gab","actor":"person","kind":"format_raised","to":2}"#
    );
}

/// A raise past the newest format this build reads is refused and the log
/// keeps its format.
#[test]
fn a_raise_past_what_this_build_reads_is_refused() {
    let by = kbl_core::names::Key::new("gab").unwrap();
    let raise = WorkLogged::new(
        7,
        by,
        Actor::Person,
        WorkRecord::FormatRaised { to: FORMAT + 1 },
    );
    let mut state = fold(&entries(LOGS[1].1));
    let before = state.clone();
    assert_eq!(
        state.try_apply(100, &raise),
        Err(kbl_core::work_fold::Reject::Format)
    );
    assert_eq!(state, before);
    assert_eq!(state.format(), FORMAT_V1);
}

/// Every kind of the second format. Frozen like `V1_KINDS`.
const V2_KINDS: [&str; 1] = ["returned_to_scope"];

/// A log that raises to the second format and uses it. Its folded state is
/// pinned in `wasm/golden/format_2.state.json`.
const FORMAT_2_LOG: &str = include_str!("work_format_2.jsonl");

#[test]
fn the_second_format_is_two_and_names_its_kinds() {
    assert_eq!(FORMAT_V2, 2);
    const { assert!(FORMAT >= FORMAT_V2) };
    let mut seen: Vec<&str> = entries(FORMAT_2_LOG)
        .iter()
        .filter(|(_, r)| r.v == FORMAT_V2 && r.record.kind() != "format_raised")
        .map(|(_, r)| {
            assert_eq!(r.record.format(), FORMAT_V2, "{}", r.record.kind());
            r.record.kind()
        })
        .collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen, V2_KINDS);
}

#[test]
fn a_second_format_record_is_written_with_its_format() {
    let by = kbl_core::names::Key::new("ingest").unwrap();
    let rec = WorkLogged::new(
        7,
        by,
        Actor::Tracker,
        WorkRecord::ReturnedToScope {
            item: kbl_core::names::ItemId::new("r1").unwrap(),
        },
    );
    assert_eq!(
        String::from_utf8(rec.encode()).unwrap(),
        r#"{"v":2,"at_ms":7,"by":"ingest","actor":"tracker","kind":"returned_to_scope","item":"r1"}"#
    );
}

/// The record before the raise is refused on replay, the one after it folds,
/// and a first-format record still folds after the raise.
#[test]
fn a_second_format_log_folds_after_its_raise() {
    let s = fold(&entries(FORMAT_2_LOG));
    assert_eq!(s.format(), FORMAT_V2);
    assert_eq!(
        s.rejections,
        vec![kbl_core::work_fold::Rejection {
            offset: 6,
            why: kbl_core::work_fold::Reject::Format
        }]
    );
    let r1 = kbl_core::names::ItemId::new("r1").unwrap();
    let r2 = kbl_core::names::ItemId::new("r2").unwrap();
    assert!(s.items[&r1].left_scope);
    assert!(!s.items[&r2].left_scope);
}

/// A log that raises to the third format and uses it: triage posts a
/// prerequisite for the item it triages. Its folded state is pinned in
/// `wasm/golden/format_3.state.json`.
const FORMAT_3_LOG: &str = include_str!("work_format_3.jsonl");

#[test]
fn the_third_format_is_three_and_is_a_prerequisite_from_triage() {
    assert_eq!(FORMAT_V3, 3);
    const { assert!(FORMAT >= FORMAT_V3) };
    let third: Vec<_> = entries(FORMAT_3_LOG)
        .into_iter()
        .filter(|(_, r)| r.v == FORMAT_V3 && r.record.kind() != "format_raised")
        .collect();
    assert!(!third.is_empty());
    for (_, r) in third {
        assert_eq!(r.record.format(), FORMAT_V3);
        assert!(matches!(
            r.record,
            WorkRecord::Prerequisite {
                triage: Some(_),
                ..
            }
        ));
    }
    // The same kind without `triage` is still the first format.
    let plain = entries(FORMAT_3_LOG)
        .into_iter()
        .find(|(_, r)| matches!(r.record, WorkRecord::Prerequisite { triage: None, .. }))
        .unwrap();
    assert_eq!((plain.1.v, plain.1.record.format()), (FORMAT_V1, FORMAT_V1));
}

/// The record before the raise is refused on replay and the ones after it
/// fold: the item under triage waits on both.
#[test]
fn a_third_format_log_folds_after_its_raise() {
    let s = fold(&entries(FORMAT_3_LOG));
    assert_eq!(s.format(), FORMAT_V3);
    assert_eq!(
        s.rejections,
        vec![kbl_core::work_fold::Rejection {
            offset: 5,
            why: kbl_core::work_fold::Reject::Format
        }]
    );
    let id = |s: &str| kbl_core::names::ItemId::new(s).unwrap();
    assert!(s.edges.contains(&(id("r1"), id("g1"))));
    assert!(s.edges.contains(&(id("r1"), id("r2"))));
    // Both posts were counted on the triage claim, which went on to finish.
    assert_eq!(s.items[&id("t1")].paths[0].posts, 2);
    assert!(!s.items.contains_key(&id("g0")));
}

/// A log that raises to the fourth format: a redo waits on an item whose
/// request has a failed check. Its folded state is pinned in
/// `wasm/golden/format_4.state.json`.
const FORMAT_4_LOG: &str = include_str!("work_format_4.jsonl");

/// Format 4 adds no record: only the raise is stamped 4.
#[test]
fn the_fourth_format_is_four_and_adds_no_record() {
    assert_eq!(FORMAT_V4, 4);
    const { assert!(FORMAT >= FORMAT_V4) };
    for (_, r) in entries(FORMAT_4_LOG) {
        let raise = r.record.kind() == "format_raised";
        assert_eq!(r.v, if raise { FORMAT_V4 } else { FORMAT_V1 });
        assert_eq!(r.record.format(), r.v);
    }
}

/// Before the raise the redo waits for green and its claim is refused; after
/// it the item is Ready and the same claim folds.
#[test]
fn a_redo_of_a_red_item_is_handed_out_once_the_log_is_at_format_4() {
    let log = entries(FORMAT_4_LOG);
    let r1 = kbl_core::names::ItemId::new("r1").unwrap();
    let before = fold(&log[..9]);
    assert_eq!(before.needs_you(&r1), Some(NeedsYou::CheckFailed));
    assert_eq!(before.stage(&r1), Some(Stage::NeedsYou));
    let raised = fold(&log[..11]);
    assert_eq!(raised.format(), FORMAT_V4);
    assert_eq!(raised.needs_you(&r1), None);
    assert_eq!(raised.stage(&r1), Some(Stage::Ready));

    let s = fold(&log[..14]);
    assert_eq!(
        s.rejections,
        vec![Rejection {
            offset: 9,
            why: Reject::NotReady
        }]
    );
    // w2's claim was released and w3 retried the same attempt.
    let it = &s.items[&r1];
    assert_eq!(
        it.hold.as_ref().map(|h| (h.by.as_str(), h.attempt)),
        Some(("w3", 2))
    );
    assert_eq!(it.paths[1].tries, 2);
    assert!(it.paths[1].forked_from.is_some());
}

/// r2's redo pushed, its checks failed again and its claim lapsed. The note
/// the redo named is older than the new failure, so the retry waits; a new
/// note on the item frees it without another redo.
#[test]
fn a_redo_that_goes_red_again_waits_for_a_new_note() {
    let log = entries(FORMAT_4_LOG);
    let r2 = kbl_core::names::ItemId::new("r2").unwrap();
    let lapsed = fold(&log[..28]);
    assert_eq!(lapsed.items[&r2].red_since, Some(26));
    assert_eq!(lapsed.needs_you(&r2), Some(NeedsYou::CheckFailed));
    let noted = fold(&log[..30]);
    assert_eq!(noted.needs_you(&r2), None);
    assert_eq!(noted.stage(&r2), Some(Stage::Ready));

    let s = fold(&log);
    assert_eq!(
        s.rejections,
        vec![
            Rejection {
                offset: 9,
                why: Reject::NotReady
            },
            Rejection {
                offset: 28,
                why: Reject::NotReady
            }
        ]
    );
    let it = &s.items[&r2];
    assert_eq!(
        it.hold.as_ref().map(|h| (h.by.as_str(), h.attempt)),
        Some(("w4", 2))
    );
    assert_eq!(it.paths[1].tries, 2);
}

/// A raise to format 3 is not enough: the redo still waits for green.
#[test]
fn a_redo_of_a_red_item_waits_at_format_3() {
    let raise4 =
        r#"{"v":4,"at_ms":1100,"by":"gabriel","actor":"person","kind":"format_raised","to":4}"#;
    let raise3 =
        r#"{"v":3,"at_ms":1100,"by":"gabriel","actor":"person","kind":"format_raised","to":3}"#;
    assert!(FORMAT_4_LOG.contains(raise4));
    let log = entries(&FORMAT_4_LOG.replace(raise4, raise3));
    let s = fold(&log[..12]);
    assert_eq!(s.format(), FORMAT_V3);
    let r1 = kbl_core::names::ItemId::new("r1").unwrap();
    assert_eq!(s.needs_you(&r1), Some(NeedsYou::CheckFailed));
    assert!(s.items[&r1].hold.is_none());
    assert_eq!(s.rejections.len(), 2);
    assert!(s.rejections.iter().all(|r| r.why == Reject::NotReady));
}

/// A log that raises to the fifth format: an agent waits on the release of
/// work that is already merged, and a later prerequisite on the same link asks
/// only for the merge. Its folded state is pinned in
/// `wasm/golden/format_5.state.json`.
const FORMAT_5_LOG: &str = include_str!("work_format_5.jsonl");

/// Format 5 adds no record: only the raise is stamped 5.
#[test]
fn the_fifth_format_is_five_and_adds_no_record() {
    assert_eq!(FORMAT_V5, 5);
    const { assert!(FORMAT >= FORMAT_V5) };
    for (_, r) in entries(FORMAT_5_LOG) {
        if r.record.kind() == "format_raised" {
            assert_eq!(r.v, FORMAT_V5);
        } else {
            assert!(r.v < FORMAT_V5);
        }
        assert_eq!(r.record.format(), r.v);
    }
}

/// Before the raise a merged item with no release is refused as `closed`;
/// after it the same prerequisite folds and the item waits for the release.
#[test]
fn a_merged_item_with_no_release_is_a_prerequisite_from_format_5() {
    let log = entries(FORMAT_5_LOG);
    let r1 = kbl_core::names::ItemId::new("r1").unwrap();
    let g1 = kbl_core::names::ItemId::new("g1").unwrap();
    let before = fold(&log[..7]);
    assert_eq!(
        before.rejections,
        vec![Rejection {
            offset: 6,
            why: Reject::Closed
        }]
    );
    assert_eq!(before.stage(&r1), Some(Stage::Held));

    let waiting = fold(&log[..9]);
    assert_eq!(waiting.format(), FORMAT_V5);
    assert_eq!(waiting.rejections.len(), 1);
    assert!(waiting.release_edges.contains(&(r1.clone(), g1.clone())));
    assert_eq!(waiting.stage(&r1), Some(Stage::Blocked));
    let shipped = fold(&log[..10]);
    assert_eq!(shipped.stage(&r1), Some(Stage::Ready));
}

/// A later prerequisite asking only for the merge keeps the earlier ask for
/// the release, so r2 waits after g2 merges.
#[test]
fn a_later_merged_ask_keeps_the_release_ask_from_format_5() {
    let s = fold(&entries(FORMAT_5_LOG));
    let r2 = kbl_core::names::ItemId::new("r2").unwrap();
    let g2 = kbl_core::names::ItemId::new("g2").unwrap();
    assert_eq!(s.rejections.len(), 1);
    assert!(s.release_edges.contains(&(r2.clone(), g2)));
    assert_eq!(s.stage(&r2), Some(Stage::Blocked));
}

/// A raise to format 4 is not enough: the merged item is still refused and
/// the later merged ask replaces the release ask.
#[test]
fn format_4_keeps_the_old_prerequisite_rules() {
    let raise5 =
        r#"{"v":5,"at_ms":1070,"by":"gabriel","actor":"person","kind":"format_raised","to":5}"#;
    let raise4 =
        r#"{"v":4,"at_ms":1070,"by":"gabriel","actor":"person","kind":"format_raised","to":4}"#;
    assert!(FORMAT_5_LOG.contains(raise5));
    let s = fold(&entries(&FORMAT_5_LOG.replace(raise5, raise4)));
    assert_eq!(s.format(), FORMAT_V4);
    let id = |s: &str| kbl_core::names::ItemId::new(s).unwrap();
    assert_eq!(
        s.rejections,
        vec![
            Rejection {
                offset: 6,
                why: Reject::Closed
            },
            Rejection {
                offset: 8,
                why: Reject::Closed
            }
        ]
    );
    assert!(s.release_edges.is_empty());
    assert_eq!(s.stage(&id("r2")), Some(Stage::Ready));
}

/// The format 5 log with `more` appended, one record per line.
fn format_5_with(more: &str) -> State {
    fold(&entries(&format!("{FORMAT_5_LOG}{more}")))
}

fn id(s: &str) -> kbl_core::names::ItemId {
    kbl_core::names::ItemId::new(s).unwrap()
}

/// Re-opening a prerequisite keeps every release wait: dropping it would turn
/// a `released` ask into `merged` and free the waiter on unreleased work. The
/// reopen clears the release, so the waiter waits for the next one. Other
/// edges survive, and the rule is the same in a format 4 log.
#[test]
fn a_reopened_prerequisite_keeps_its_release_waits() {
    let raise5 =
        r#"{"v":5,"at_ms":1070,"by":"gabriel","actor":"person","kind":"format_raised","to":5}"#;
    let raise4 =
        r#"{"v":4,"at_ms":1070,"by":"gabriel","actor":"person","kind":"format_raised","to":4}"#;
    // Up to the release ask on g2, while g2 is still open.
    let head: String = FORMAT_5_LOG
        .lines()
        .take(17)
        .map(|l| format!("{l}\n"))
        .collect();
    let more = r#"{"at_ms":1300,"by":"gabriel","actor":"person","kind":"linked","item":"r2","to":"g1"}
{"at_ms":1310,"by":"gabriel","actor":"person","kind":"closed","item":"g2","why":"merged"}
{"at_ms":1320,"by":"gabriel","actor":"person","kind":"reopened","item":"g2"}
{"at_ms":1330,"by":"gabriel","actor":"person","kind":"accepted","item":"g2","tier":1}
{"at_ms":1340,"by":"gabriel","actor":"person","kind":"closed","item":"g2","why":"merged"}
"#;
    let shipped = r#"{"at_ms":1350,"by":"gabriel","actor":"person","kind":"shipped","item":"g2","release":"0.5.0"}
"#;
    for log in [head.clone(), head.replace(raise5, raise4)] {
        let s = fold(&entries(&format!("{log}{more}")));
        let (r2, g2, g1) = (id("r2"), id("g2"), id("g1"));
        assert!(s.release_edges.contains(&(r2.clone(), g2.clone())));
        assert!(s.edges.contains(&(r2.clone(), g1)), "{:?}", s.rejections);
        assert_eq!(s.stage(&r2), Some(Stage::Blocked));
        let s = fold(&entries(&format!("{log}{more}{shipped}")));
        assert_ne!(s.stage(&r2), Some(Stage::Blocked));
    }
}

/// Items for the format 5 refusal tests: r3 is held by w3, g3 dismissed, g4
/// rejected, g5 merged, g6 completed.
const FORMAT_5_MORE: &str = r#"{"at_ms":1300,"by":"gabriel","actor":"person","kind":"imported","item":"r3","source":"github","upstream_id":"GetFelix/felix-blocks#3","title":"undo"}
{"at_ms":1301,"by":"gabriel","actor":"person","kind":"accepted","item":"r3","tier":1}
{"at_ms":1302,"by":"gabriel","actor":"person","kind":"imported","item":"g3","source":"github","upstream_id":"GetFelix/felix-gateway#9","title":"dismissed"}
{"at_ms":1303,"by":"gabriel","actor":"person","kind":"accepted","item":"g3","tier":1}
{"at_ms":1304,"by":"gabriel","actor":"person","kind":"closed","item":"g3","why":"dismissed"}
{"at_ms":1305,"by":"gabriel","actor":"person","kind":"imported","item":"g4","source":"github","upstream_id":"GetFelix/felix-gateway#10","title":"rejected"}
{"at_ms":1306,"by":"gabriel","actor":"person","kind":"rejected","item":"g4"}
{"at_ms":1307,"by":"gabriel","actor":"person","kind":"imported","item":"g5","source":"github","upstream_id":"GetFelix/felix-gateway#11","title":"merged"}
{"at_ms":1308,"by":"gabriel","actor":"person","kind":"accepted","item":"g5","tier":1}
{"at_ms":1309,"by":"gabriel","actor":"person","kind":"closed","item":"g5","why":"merged"}
{"at_ms":1310,"by":"gabriel","actor":"person","kind":"imported","item":"g6","source":"github","upstream_id":"GetFelix/felix-gateway#12","title":"completed"}
{"at_ms":1311,"by":"gabriel","actor":"person","kind":"accepted","item":"g6","tier":1}
{"at_ms":1312,"by":"gabriel","actor":"person","kind":"closed","item":"g6","why":"completed"}
{"at_ms":1313,"by":"w3","actor":"agent","kind":"claimed","item":"r3","attempt":1,"deadline_ms":1800000090000}
"#;

/// w3 asks on r3 to wait for `on` until `done_when`.
fn ask_from_r3(at: u64, on: &str, done_when: &str) -> String {
    format!(
        r#"{{"at_ms":{at},"by":"w3","actor":"agent","kind":"prerequisite","item":"r3","attempt":1,"prerequisite":"{on}","key":"need-{on}","done_when":"{done_when}","cost_micros":0}}
"#
    )
}

/// Only finished, unreleased work is worth a release wait: a released,
/// dismissed or rejected item is refused, and so is a `merged` ask on merged
/// work.
#[test]
fn closed_prerequisites_are_still_refused_at_format_5() {
    let base = FORMAT_5_LOG.lines().count() + FORMAT_5_MORE.lines().count();
    for (on, done_when) in [
        ("g1", "released"),
        ("g3", "released"),
        ("g4", "released"),
        ("g5", "merged"),
    ] {
        let s = format_5_with(&format!(
            "{FORMAT_5_MORE}{}",
            ask_from_r3(1400, on, done_when)
        ));
        assert_eq!(
            s.rejections.last(),
            Some(&Rejection {
                offset: base as u64,
                why: Reject::Closed
            }),
            "{on} {done_when}"
        );
        assert_eq!(s.rejections.len(), 2, "{on} {done_when}");
    }
}

/// Completed work waits for a release like merged work, until a person ships
/// it or unlinks the waiter.
#[test]
fn a_completed_item_is_a_release_prerequisite_until_unlinked_at_format_5() {
    let asked = format!("{FORMAT_5_MORE}{}", ask_from_r3(1400, "g6", "released"));
    let s = format_5_with(&asked);
    assert_eq!(s.rejections.len(), 1, "{:?}", s.rejections);
    assert!(s.release_edges.contains(&(id("r3"), id("g6"))));
    assert_eq!(s.stage(&id("r3")), Some(Stage::Blocked));

    let unlinked = r#"{"at_ms":1410,"by":"gabriel","actor":"person","kind":"unlinked","item":"r3","to":"g6"}
"#;
    let s = format_5_with(&format!("{asked}{unlinked}"));
    assert!(!s.release_edges.contains(&(id("r3"), id("g6"))));
    assert_ne!(s.stage(&id("r3")), Some(Stage::Blocked));
}

/// A log that raises to the sixth format: ingest opened an issue for each of
/// two prerequisites, one a person accepted and one the tracker did. Its folded
/// state is pinned in `wasm/golden/format_6.state.json`.
const FORMAT_6_LOG: &str = include_str!("work_format_6.jsonl");

const RAISE_6: &str =
    r#"{"v":6,"at_ms":1110,"by":"gabriel","actor":"person","kind":"format_raised","to":6}"#;

/// Format 6 adds no record: only the raise is stamped 6.
#[test]
fn the_sixth_format_is_six_and_adds_no_record() {
    assert_eq!(FORMAT_V6, 6);
    const { assert!(FORMAT >= FORMAT_V6) };
    assert!(FORMAT_6_LOG.contains(RAISE_6));
    for (_, r) in entries(FORMAT_6_LOG) {
        if r.record.kind() == "format_raised" {
            assert_eq!(r.v, FORMAT_V6);
        } else {
            assert!(r.v < FORMAT_V6);
        }
        assert_eq!(r.record.format(), r.v);
    }
}

fn imported_as<'a>(s: &'a State, item: &str) -> Vec<&'a str> {
    s.imported()
        .filter(|(_, _, i)| i.as_str() == item)
        .map(|(_, up, _)| up)
        .collect()
}

/// Before the raise `imported` on an existing item is a duplicate. After it,
/// a prerequisite a person accepted takes the issue once. An acceptance from
/// before the raise or by the tracker is not enough.
#[test]
fn an_accepted_prerequisite_takes_its_upstream_issue_from_format_6() {
    let log = entries(FORMAT_6_LOG);
    let before = fold(&log[..11]);
    assert_eq!(
        before.rejections,
        vec![Rejection {
            offset: 10,
            why: Reject::Duplicate
        }]
    );
    assert!(imported_as(&before, "g1").is_empty());

    let s = fold(&log);
    assert_eq!(s.format(), FORMAT_V6);
    let rejected: Vec<(u64, Reject)> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(
        rejected,
        vec![
            (10, Reject::Duplicate),
            (12, Reject::ActorNotAllowed),
            (15, Reject::Duplicate),
            (16, Reject::ActorNotAllowed),
            (29, Reject::NotAProposal)
        ]
    );
    assert_eq!(imported_as(&s, "g1"), vec!["GetFelix/felix-gateway#40"]);
    assert!(imported_as(&s, "g2").is_empty());
    assert!(s.items[&id("g1")].closed_by_sync);
    assert_eq!(s.stage(&id("r1")), Some(Stage::Ready));
    assert_eq!(s.stage(&id("r2")), Some(Stage::Blocked));
}

/// A format 5 log keeps `imported` on an existing item a duplicate, so the
/// prerequisite stays unimported.
#[test]
fn format_5_refuses_an_issue_for_an_existing_item() {
    let raise5 =
        r#"{"v":5,"at_ms":1110,"by":"gabriel","actor":"person","kind":"format_raised","to":5}"#;
    let s = fold(&entries(&FORMAT_6_LOG.replace(RAISE_6, raise5)));
    assert_eq!(s.format(), FORMAT_V5);
    assert!(imported_as(&s, "g1").is_empty());
    let rejected: Vec<(u64, Reject)> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(
        rejected,
        [10, 12, 14, 15, 16, 29]
            .map(|o| (o, Reject::Duplicate))
            .to_vec()
    );
}

/// The issue must be in the repo the prerequisite targets, on an open item;
/// a person accepting the tracker-accepted one lets it take its issue.
#[test]
fn the_issue_must_match_the_target_on_an_open_item_at_format_6() {
    let more = r#"{"at_ms":1200,"by":"gabriel","actor":"person","kind":"accepted","item":"g2","tier":1}
{"at_ms":1210,"by":"ingest","actor":"tracker","kind":"imported","item":"g2","source":"github","upstream_id":"GetFelix/felix-blocks#43","title":"gateway rate limits"}
{"at_ms":1220,"by":"ingest","actor":"tracker","kind":"imported","item":"g2","source":"gitlab","upstream_id":"GetFelix/felix-gateway#43","title":"gateway rate limits"}
{"at_ms":1230,"by":"ingest","actor":"tracker","kind":"imported","item":"g2","source":"github","upstream_id":"GetFelix/felix-gateway#43","title":"gateway rate limits"}
{"at_ms":1240,"by":"ingest","actor":"tracker","kind":"imported","item":"r1","source":"github","upstream_id":"GetFelix/felix-blocks#44","title":"swap blocks atomically"}
"#;
    let s = fold(&entries(&format!("{FORMAT_6_LOG}{more}")));
    let rejected: Vec<(u64, Reject)> = s.rejections[5..]
        .iter()
        .map(|r| (r.offset, r.why))
        .collect();
    assert_eq!(
        rejected,
        vec![
            (31, Reject::Duplicate),
            (32, Reject::Duplicate),
            (34, Reject::Duplicate)
        ]
    );
    assert_eq!(imported_as(&s, "g2"), vec!["GetFelix/felix-gateway#43"]);

    let closed = r#"{"at_ms":1200,"by":"gabriel","actor":"person","kind":"accepted","item":"g2","tier":1}
{"at_ms":1210,"by":"gabriel","actor":"person","kind":"closed","item":"g2","why":"dismissed"}
{"at_ms":1220,"by":"ingest","actor":"tracker","kind":"imported","item":"g2","source":"github","upstream_id":"GetFelix/felix-gateway#43","title":"gateway rate limits"}
"#;
    let s = fold(&entries(&format!("{FORMAT_6_LOG}{closed}")));
    assert_eq!(s.rejections.last().map(|r| r.why), Some(Reject::Closed));
    assert!(imported_as(&s, "g2").is_empty());
}

/// A deferred review finding targets the reviewed repo and a person may accept
/// it, but it is not a prerequisite: ingest never opens an issue for it.
#[test]
fn a_deferred_finding_is_never_opened_upstream_at_format_6() {
    let s = fold(&entries(FORMAT_6_LOG));
    let deferred = s
        .items
        .values()
        .find(|it| it.finding.is_some())
        .expect("the golden defers a finding");
    assert!(deferred.accepted_by_person && deferred.target.is_some());
    assert!(!deferred.is_prerequisite());
    assert!(imported_as(&s, deferred.id.as_str()).is_empty());
    assert_eq!(
        s.rejections.last().map(|r| r.why),
        Some(Reject::NotAProposal)
    );
    let unopened: Vec<&str> = s
        .unopened_prerequisites()
        .iter()
        .map(|(it, _)| it.id.as_str())
        .collect();
    assert!(!unopened.contains(&deferred.id.as_str()));
}

/// GitHub names are case-insensitive, so an issue in `getfelix/...` matches
/// a prerequisite that targets `GetFelix/...`.
#[test]
fn the_target_repo_matches_without_case_at_format_6() {
    let more = r#"{"at_ms":1300,"by":"gabriel","actor":"person","kind":"accepted","item":"g2","tier":1}
{"at_ms":1310,"by":"ingest","actor":"tracker","kind":"imported","item":"g2","source":"github","upstream_id":"getfelix/FELIX-gateway#43","title":"gateway rate limits"}
"#;
    let s = fold(&entries(&format!("{FORMAT_6_LOG}{more}")));
    assert_eq!(imported_as(&s, "g2"), vec!["getfelix/FELIX-gateway#43"]);
}

/// A log that raises to the seventh format and flags items. Its folded state
/// is pinned in `wasm/golden/format_7.state.json`; `work_replay.rs` checks it.
const FORMAT_7_LOG: &str = include_str!("work_format_7.jsonl");

#[test]
fn the_seventh_format_is_seven_and_names_its_kinds() {
    assert_eq!(FORMAT_V7, 7);
    const { assert!(FORMAT >= FORMAT_V7) };
    let mut seen: Vec<&str> = entries(FORMAT_7_LOG)
        .iter()
        .filter(|(_, r)| r.v == FORMAT_V7 && r.record.kind() != "format_raised")
        .map(|(_, r)| {
            assert_eq!(r.record.format(), FORMAT_V7, "{}", r.record.kind());
            r.record.kind()
        })
        .collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen, ["flagged"]);
}

#[test]
fn a_flagged_record_is_written_with_its_format() {
    let rec = WorkLogged::new(
        7,
        kbl_core::names::Key::new("gabriel").unwrap(),
        Actor::Person,
        WorkRecord::Flagged {
            item: kbl_core::names::ItemId::new("r1").unwrap(),
            flagged: true,
        },
    );
    assert_eq!(
        String::from_utf8(rec.encode()).unwrap(),
        r#"{"v":7,"at_ms":7,"by":"gabriel","actor":"person","kind":"flagged","item":"r1","flagged":true}"#
    );
}

/// Usage, a floor or a price is format 8: a format 7 reader would ignore the
/// fields and fold a different spend. A report without them stays format 1.
#[test]
fn usage_floors_and_prices_are_format_8() {
    use kbl_core::names::{ItemId, Key};
    use kbl_core::work::{PriceUnit, Usage};
    assert_eq!(FORMAT_V8, 8);
    const { assert!(FORMAT >= FORMAT_V8) };
    let done = |usage: Vec<Usage>, floor_micros| WorkRecord::Done {
        item: ItemId::new("r1").unwrap(),
        attempt: 1,
        cost_micros: 0,
        usage,
        floor_micros,
        runs: Vec::new(),
    };
    let aic = Usage::Aic {
        model: "m".into(),
        milli: 1,
    };
    assert_eq!(done(vec![], 0).format(), FORMAT_V1);
    assert_eq!(done(vec![aic], 0).format(), FORMAT_V8);
    assert_eq!(done(vec![], 1).format(), FORMAT_V8);
    let price = WorkRecord::PriceSet {
        model: "m".into(),
        unit: PriceUnit::Aic,
        price_micros: 1,
        effective_from_ms: None,
        as_of: None,
    };
    assert_eq!(price.format(), FORMAT_V8);
    let rec = WorkLogged::new(7, Key::new("gabriel").unwrap(), Actor::Person, price);
    assert_eq!(
        String::from_utf8(rec.encode()).unwrap(),
        r#"{"v":8,"at_ms":7,"by":"gabriel","actor":"person","kind":"price_set","model":"m","unit":"aic","price_micros":1}"#
    );
}

/// The fold reads `as_of` on a price, so a format 8 reader would fold it
/// differently: a price with it is format 9, one without stays format 8.
#[test]
fn a_price_with_as_of_is_format_9() {
    use kbl_core::names::Key;
    use kbl_core::work::PriceUnit;
    assert_eq!(FORMAT_V9, 9);
    const { assert!(FORMAT >= FORMAT_V9) };
    let price = |as_of: Option<&str>| WorkRecord::PriceSet {
        model: "m".into(),
        unit: PriceUnit::Aic,
        price_micros: 1,
        effective_from_ms: None,
        as_of: as_of.map(Into::into),
    };
    assert_eq!(price(None).format(), FORMAT_V8);
    assert_eq!(price(Some("2026-11-15")).format(), FORMAT_V9);
    let rec = WorkLogged::new(
        7,
        Key::new("gabriel").unwrap(),
        Actor::Person,
        price(Some("2026-11-15")),
    );
    assert!(
        String::from_utf8(rec.encode())
            .unwrap()
            .starts_with(r#"{"v":9,"#)
    );
}

/// A log that raises to the tenth format and takes the card actions. Its
/// folded state is pinned in `wasm/golden/format_10.state.json`; `work_replay.rs`
/// checks each step.
const FORMAT_10_LOG: &str = include_str!("work_format_10.jsonl");

#[test]
fn the_tenth_format_is_ten_and_names_its_kinds() {
    assert_eq!(FORMAT_V10, 10);
    const { assert!(FORMAT >= FORMAT_V10) };
    let mut seen: Vec<&str> = entries(FORMAT_10_LOG)
        .iter()
        .filter(|(_, r)| r.v == FORMAT_V10 && r.record.kind() != "format_raised")
        .map(|(_, r)| {
            assert_eq!(r.record.format(), FORMAT_V10, "{}", r.record.kind());
            r.record.kind()
        })
        .collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen, ["parked", "retried", "snoozed", "unblocked"]);
}

#[test]
fn a_card_action_is_written_with_its_format() {
    let item = |s: &str| kbl_core::names::ItemId::new(s).unwrap();
    let write = |record| {
        String::from_utf8(
            WorkLogged::new(
                7,
                kbl_core::names::Key::new("gabriel").unwrap(),
                Actor::Person,
                record,
            )
            .encode(),
        )
        .unwrap()
    };
    assert_eq!(
        write(WorkRecord::Snoozed {
            item: item("r1"),
            until_ms: 9
        }),
        r#"{"v":10,"at_ms":7,"by":"gabriel","actor":"person","kind":"snoozed","item":"r1","until_ms":9}"#
    );
    assert_eq!(
        write(WorkRecord::Parked {
            item: item("r1"),
            parked: true
        }),
        r#"{"v":10,"at_ms":7,"by":"gabriel","actor":"person","kind":"parked","item":"r1","parked":true}"#
    );
}

/// A log that raises to the eleventh format and takes a person's moves on a
/// pull request and on the summary. Its folded state is pinned in
/// `wasm/golden/format_11.state.json`; `work_replay.rs` checks each step.
const FORMAT_11_LOG: &str = include_str!("work_format_11.jsonl");

#[test]
fn the_eleventh_format_is_eleven_and_names_its_kinds() {
    assert_eq!(FORMAT_V11, 11);
    const { assert!(FORMAT >= FORMAT_V11) };
    let mut seen: Vec<&str> = entries(FORMAT_11_LOG)
        .iter()
        .filter(|(_, r)| r.v == FORMAT_V11 && r.record.kind() != "format_raised")
        .map(|(_, r)| {
            assert_eq!(r.record.format(), FORMAT_V11, "{}", r.record.kind());
            r.record.kind()
        })
        .collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(
        seen,
        [
            "changes_requested",
            "merge_marked",
            "review_requested",
            "summary_rated"
        ]
    );
}

#[test]
fn a_review_action_is_written_with_its_format() {
    let item = |s: &str| kbl_core::names::ItemId::new(s).unwrap();
    let write = |record| {
        String::from_utf8(
            WorkLogged::new(
                7,
                kbl_core::names::Key::new("gabriel").unwrap(),
                Actor::Person,
                record,
            )
            .encode(),
        )
        .unwrap()
    };
    assert_eq!(
        write(WorkRecord::SummaryRated {
            item: item("r1"),
            attempt: 2,
            accurate: true
        }),
        r#"{"v":11,"at_ms":7,"by":"gabriel","actor":"person","kind":"summary_rated","item":"r1","attempt":2,"accurate":true}"#
    );
    assert_eq!(
        write(WorkRecord::ReviewRequested {
            item: item("r1"),
            reviewer: "kim".into()
        }),
        r#"{"v":11,"at_ms":7,"by":"gabriel","actor":"person","kind":"review_requested","item":"r1","reviewer":"kim"}"#
    );
    assert_eq!(
        write(WorkRecord::MergeMarked { item: item("r1") }),
        r#"{"v":11,"at_ms":7,"by":"gabriel","actor":"person","kind":"merge_marked","item":"r1"}"#
    );
}

/// A log that raises to the twelfth format and assigns, takes and steers.
/// Its folded state is pinned in `wasm/golden/format_12.state.json`;
/// `work_replay.rs` checks each step.
const FORMAT_12_LOG: &str = include_str!("work_format_12.jsonl");

#[test]
fn the_twelfth_format_is_twelve_and_names_its_kinds() {
    assert_eq!(FORMAT_V12, 12);
    const { assert!(FORMAT >= FORMAT_V12) };
    let mut seen: Vec<&str> = entries(FORMAT_12_LOG)
        .iter()
        .filter(|(_, r)| r.v == FORMAT_V12 && r.record.kind() != "format_raised")
        .map(|(_, r)| {
            assert_eq!(r.record.format(), FORMAT_V12, "{}", r.record.kind());
            r.record.kind()
        })
        .collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen, ["reassigned", "steered", "taken"]);
}

/// A reader at format 11 refuses any `v` above 11, so it stops at the raise
/// to 12 and at every record of it, instead of folding them wrong.
#[test]
fn an_assignee_record_and_the_raise_to_it_stop_a_format_11_reader() {
    let item = |s: &str| kbl_core::names::ItemId::new(s).unwrap();
    let write = |record| {
        String::from_utf8(
            WorkLogged::new(
                7,
                kbl_core::names::Key::new("gabriel").unwrap(),
                Actor::Person,
                record,
            )
            .encode(),
        )
        .unwrap()
    };
    let raise = write(WorkRecord::FormatRaised { to: 12 });
    assert_eq!(
        raise,
        r#"{"v":12,"at_ms":7,"by":"gabriel","actor":"person","kind":"format_raised","to":12}"#
    );
    assert_eq!(
        write(WorkRecord::Taken { item: item("r1") }),
        r#"{"v":12,"at_ms":7,"by":"gabriel","actor":"person","kind":"taken","item":"r1"}"#
    );
    assert_eq!(
        write(WorkRecord::Reassigned {
            item: item("r1"),
            to: Some(kbl_core::work::Assignee::Person(
                kbl_core::names::Key::new("ana").unwrap()
            )),
        }),
        r#"{"v":12,"at_ms":7,"by":"gabriel","actor":"person","kind":"reassigned","item":"r1","to":{"person":"ana"}}"#
    );
    assert_eq!(
        write(WorkRecord::Reassigned {
            item: item("r1"),
            to: None
        }),
        r#"{"v":12,"at_ms":7,"by":"gabriel","actor":"person","kind":"reassigned","item":"r1","to":null}"#
    );
    // What a format 11 build does with a `v` above its own: the same check
    // this build makes against FORMAT, here one above it.
    let above = raise.replacen("\"v\":12", &format!("\"v\":{}", FORMAT + 1), 1);
    assert!(matches!(
        read(above.as_bytes()),
        Err(ReadError::Newer { v }) if v == FORMAT + 1
    ));
}

/// A log that raises to the thirteenth format and assigns an agent. Its
/// folded state is pinned in `wasm/golden/format_13.state.json`.
const FORMAT_13_LOG: &str = include_str!("work_format_13.jsonl");

/// Format 13 adds no record: only the raise is stamped 13.
#[test]
fn the_thirteenth_format_is_thirteen_and_adds_no_record() {
    assert_eq!(FORMAT_V13, 13);
    for (_, r) in entries(FORMAT_13_LOG) {
        assert!(r.v <= FORMAT_V12 || r.record.kind() == "format_raised");
        assert_eq!(r.record.format(), r.v, "{}", r.record.kind());
    }
}

/// Below 13 an agent assignee is refused; at 13 only the assignee claims,
/// and the tracker may drop an agent that stayed away.
#[test]
fn an_agent_assignee_routes_the_claim_once_the_log_is_at_format_13() {
    let log = entries(FORMAT_13_LOG);
    let r1 = kbl_core::names::ItemId::new("r1").unwrap();
    let holder = |n: usize| {
        fold(&log[..n]).items[&r1]
            .hold
            .as_ref()
            .map(|h| h.by.as_str().to_owned())
    };
    assert_eq!(holder(8), Some("w1".into()));
    assert_eq!(holder(12), None);
    assert_eq!(fold(&log[..13]).items[&r1].assignee, None);
    assert_eq!(holder(14), Some("w1".into()));
    let why = |offset, why| Rejection { offset, why };
    assert_eq!(
        fold(&log).rejections,
        vec![
            why(3, Reject::BadAssignee),
            why(6, Reject::NotAssignee),
            why(9, Reject::NotReady),
            why(11, Reject::NotAssignee),
        ]
    );
}

/// A log at the fourteenth format: a question and waits that end the hold
/// without using a try, and a note from an agent whose claim lapsed. Its
/// folded state is pinned in `wasm/golden/format_14.state.json`.
const FORMAT_14_LOG: &str = include_str!("work_format_14.jsonl");

/// Format 14 stamps only a release that waits.
#[test]
fn the_fourteenth_format_is_fourteen_and_stamps_only_waits() {
    assert_eq!(FORMAT_V14, 14);
    for (_, r) in entries(FORMAT_14_LOG) {
        assert_eq!(r.record.format(), r.v, "{}", r.record.kind());
    }
}

/// The question frees w1 and blocks w2 until the answer; the wait parks the
/// item until a person unflags it; w1's late note lands, w2's is refused.
#[test]
fn a_question_or_a_wait_frees_the_agent_at_format_14() {
    let log = entries(FORMAT_14_LOG);
    let mut s = kbl_core::work_fold::State::default();
    let mut refused = Vec::new();
    for (offset, r) in &log {
        if s.try_apply(*offset, r).is_err() {
            refused.push(*offset);
        }
    }
    // w2's claim on the open question, w1's claim on the parked item, w2's late note.
    assert_eq!(refused, vec![5, 9, 14]);
    let r1 = &s.items[&kbl_core::names::ItemId::new("r1").unwrap()];
    assert!(r1.hold.is_none());
    assert_eq!(r1.paths[0].tries, 0, "no failure used a try");
    assert!(r1.flagged);
    // Read below 14, the stamped releases stop the reader.
    assert!(
        log.iter()
            .any(|(_, r)| r.v == FORMAT_V14 && r.record.kind() == "released")
    );
}

/// A log at the fifteenth format: a claim that says the tracker handed the item
/// over directly. Its folded state is pinned in `wasm/golden/format_15.state.json`.
const FORMAT_15_LOG: &str = include_str!("work_format_15.jsonl");

/// Format 15 stamps only a claim that is direct; a lane claim stays format 1.
#[test]
fn the_fifteenth_format_is_fifteen_and_stamps_only_direct_claims() {
    assert_eq!(FORMAT_V15, 15);
    let log = entries(FORMAT_15_LOG);
    for (_, r) in &log {
        assert_eq!(r.record.format(), r.v, "{}", r.record.kind());
    }
    let direct = |r: &kbl_core::work::WorkRecord| {
        matches!(r, kbl_core::work::WorkRecord::Claimed { direct: true, .. })
    };
    assert_eq!(
        log.iter().filter(|(_, r)| direct(&r.record)).count(),
        1,
        "one direct claim in the log"
    );
}

/// A log below 15 refuses the stamped claim, and a reader that reads only 14 stops at it.
#[test]
fn a_direct_claim_is_refused_below_format_15_and_stops_an_older_reader() {
    let log = entries(FORMAT_15_LOG);
    let mut s = kbl_core::work_fold::State::default();
    let refused: Vec<u64> = log
        .iter()
        .filter(|(o, r)| s.try_apply(*o, r).is_err())
        .map(|(o, _)| *o)
        .collect();
    assert!(refused.is_empty(), "{refused:?}");
    let direct = log
        .iter()
        .find(|(_, r)| r.record.format() == FORMAT_V15)
        .expect("a direct claim");
    assert!(
        direct.1.v > FORMAT_V14,
        "an older reader sees v above its own"
    );
}

/// A log at the sixteenth format: a person blocks an item and lifts a block.
/// Its folded state is pinned in `wasm/golden/format_16.state.json`.
const FORMAT_16_LOG: &str = include_str!("work_format_16.jsonl");

#[test]
fn the_sixteenth_format_is_sixteen_and_stamps_both_block_records() {
    assert_eq!(FORMAT_V16, 16);
    const { assert!(FORMAT >= FORMAT_V16) };
    let log = entries(FORMAT_16_LOG);
    for (_, r) in &log {
        assert_eq!(r.record.format(), r.v, "{}", r.record.kind());
    }
    let blocks = log
        .iter()
        .filter(|(_, r)| matches!(r.record.kind(), "block_set" | "block_cleared"))
        .count();
    assert_eq!(blocks, 3);
}

/// Below 16 the fold refuses a block, and a reader that reads only 15 stops at it.
#[test]
fn a_block_is_refused_below_format_16_and_stops_an_older_reader() {
    let log = entries(FORMAT_16_LOG);
    let mut s = State::default();
    let refused: Vec<u64> = log
        .iter()
        .filter(|(o, r)| s.try_apply(*o, r).is_err())
        .map(|(o, _)| *o)
        .collect();
    assert!(refused.is_empty(), "{refused:?}");
    // The same records on a log raised only to 15 are refused.
    let mut below = State::default();
    for (o, r) in log.iter().take(4) {
        below.try_apply(*o, r).unwrap();
    }
    let raise15 = WorkLogged::new(
        1030,
        kbl_core::names::Key::new("gabriel").unwrap(),
        Actor::Person,
        WorkRecord::FormatRaised { to: 15 },
    );
    below.try_apply(4, &raise15).unwrap();
    let block = log
        .iter()
        .find(|(_, r)| r.record.kind() == "block_set")
        .unwrap();
    assert_eq!(below.try_apply(5, &block.1), Err(Reject::Format));
    assert!(
        block.1.v > FORMAT_V15,
        "an older reader sees v above its own"
    );
}

/// A log at the seventeenth format: a person adjusts triage's dependencies and
/// split. Its folded state is pinned in `wasm/golden/format_17.state.json`.
const FORMAT_17_LOG: &str = include_str!("work_format_17.jsonl");

#[test]
fn the_seventeenth_format_is_seventeen_and_stamps_only_an_edit_of_advice() {
    assert_eq!(FORMAT_V17, 17);
    const { assert!(FORMAT >= FORMAT_V17) };
    let log = entries(FORMAT_17_LOG);
    for (_, r) in &log {
        assert_eq!(r.record.format(), r.v, "{}", r.record.kind());
    }
    let edit = log
        .iter()
        .find(|(_, r)| r.record.kind() == "edited")
        .expect("an edit of advice");
    assert_eq!(edit.1.v, FORMAT_V17);
    assert_eq!(edit.1.record.format(), FORMAT_V17);
}

/// Below 17 the fold refuses the edit, and a reader that reads only 16 stops at it.
#[test]
fn an_edit_of_advice_is_refused_below_format_17_and_stops_an_older_reader() {
    let log = entries(FORMAT_17_LOG);
    let mut s = State::default();
    let refused: Vec<u64> = log
        .iter()
        .filter(|(o, r)| s.try_apply(*o, r).is_err())
        .map(|(o, _)| *o)
        .collect();
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(
        s.items[&kbl_core::names::ItemId::new("r1").unwrap()]
            .proposal
            .as_ref()
            .unwrap()
            .split,
        ["matrix"]
    );
    let mut below = State::default();
    for (o, r) in log.iter().take(2) {
        below.try_apply(*o, r).unwrap();
    }
    let raise16 = WorkLogged::new(
        1020,
        kbl_core::names::Key::new("gabriel").unwrap(),
        Actor::Person,
        WorkRecord::FormatRaised { to: 16 },
    );
    below.try_apply(2, &raise16).unwrap();
    below.try_apply(3, &log[3].1).unwrap();
    assert_eq!(below.try_apply(4, &log[4].1), Err(Reject::Format));
    assert!(
        log[4].1.v > FORMAT_V16,
        "an older reader sees v above its own"
    );
}

/// A log at the eighteenth format: a soft relation between items. Its folded
/// state is pinned in `wasm/golden/format_18.state.json`.
const FORMAT_18_LOG: &str = include_str!("work_format_18.jsonl");

#[test]
fn the_eighteenth_format_stamps_relations_and_a_triage_answer_that_names_them() {
    assert_eq!(FORMAT_V18, 18);
    for (_, r) in &entries(FORMAT_18_LOG) {
        if matches!(r.record.kind(), "related" | "unrelated") {
            assert_eq!(r.record.format(), FORMAT_V18, "{}", r.record.kind());
        }
    }
    let plain: WorkRecord =
        serde_json::from_str(r#"{"kind":"triaged","item":"r1","tier":1,"why":"w"}"#).unwrap();
    assert_eq!(
        plain.format(),
        FORMAT_V1,
        "a triage answer with no relation stays at its old format"
    );
}

/// A relation, and a triage answer that names one, are refused below 18; from
/// 18 only a person relates, never to itself, and a relation holds nothing back.
#[test]
fn relations_are_refused_below_format_18_and_from_an_agent() {
    let log = entries(FORMAT_18_LOG);
    let mut s = State::default();
    let refused: Vec<(u64, Reject)> = log
        .iter()
        .filter_map(|(o, r)| s.try_apply(*o, r).err().map(|e| (*o, e)))
        .collect();
    assert_eq!(
        refused,
        vec![
            (8, Reject::Format),
            (9, Reject::Format),
            (12, Reject::ActorNotAllowed),
            (15, Reject::Cycle),
        ]
    );
    let id = |x: &str| kbl_core::names::ItemId::new(x).unwrap();
    assert_eq!(s.related_to(&id("r1")).collect::<Vec<_>>(), [&id("r2")]);
    assert_eq!(s.related_to(&id("r2")).collect::<Vec<_>>(), [&id("r1")]);
    assert_eq!(
        s.related_to(&id("r3")).count(),
        0,
        "unrelated removes both directions"
    );
    assert_eq!(
        s.items[&id("r3")].proposal.as_ref().unwrap().related,
        [id("r1")]
    );
    assert!(s.edges.is_empty(), "a relation is not a dependency");
    assert_eq!(
        s.stage(&id("r1")),
        Some(Stage::Held),
        "r1 was claimed while related to open r2"
    );
}

/// A reader below 18 stops at the first relation.
#[test]
fn a_reader_below_18_stops_at_a_relation() {
    let first = entries(FORMAT_18_LOG)
        .into_iter()
        .find(|(_, r)| r.record.kind() == "related")
        .unwrap();
    assert!(first.1.v > 17);
    // A build that reads up to 17 refuses the record, so its fold stops there.
    let raised = entries(FORMAT_18_LOG)
        .into_iter()
        .find(|(_, r)| r.record.kind() == "format_raised")
        .unwrap();
    assert_eq!(
        raised.1.v, FORMAT_V18,
        "the raise itself stops an older reader"
    );
}

/// A log at the nineteenth format: upstream labels and milestone on an import
/// and an edit, a vocabulary, triage's class and a person's override. Its
/// folded state is pinned in `wasm/golden/format_19.state.json`.
const FORMAT_19_LOG: &str = include_str!("work_format_19.jsonl");

#[test]
fn the_nineteenth_format_is_nineteen_and_stamps_each_use_of_a_new_field() {
    assert_eq!(FORMAT_V19, 19);
    let log = entries(FORMAT_19_LOG);
    for (_, r) in &log {
        assert_eq!(r.record.format(), r.v, "{}", r.record.kind());
    }
}

#[test]
fn the_nineteenth_format_log_folds_with_its_class_and_facts() {
    let log = entries(FORMAT_19_LOG);
    let s = fold(&log);
    // The last record names a type outside the vocabulary.
    assert_eq!(s.rejections.len(), 1, "{:?}", s.rejections);
    assert_eq!(s.rejections[0].offset, 10);
    assert_eq!(s.rejections[0].why, Reject::BadClass);
    assert!(
        s.items[&kbl_core::names::ItemId::new("r2").unwrap()]
            .class
            .is_empty()
    );
    let r1 = &s.items[&kbl_core::names::ItemId::new("r1").unwrap()];
    // Reconcile replaced the labels and milestone the import carried.
    assert_eq!(r1.labels, ["Perf", "P1"]);
    assert_eq!(r1.milestone.as_deref(), Some("0.9"));
    // A person's type outlasts a later triage answer; triage's size and area replace its own.
    assert_eq!(r1.class.item_type.as_ref().unwrap().value, "bug");
    assert_eq!(r1.class.area.as_ref().unwrap().value, "dashboard");
    assert_eq!(r1.class.size.as_ref().unwrap().value, "L");
}

/// Below 19 the fold refuses each new field, and an older reader stops at the first one.
#[test]
fn a_new_field_is_refused_below_format_19() {
    let log = entries(FORMAT_19_LOG);
    for (i, (_, r)) in log.iter().enumerate().skip(1) {
        if r.v < FORMAT_V19 {
            continue;
        }
        let mut below = State::default();
        let raise = WorkLogged::new(
            1,
            kbl_core::names::Key::new("gabriel").unwrap(),
            Actor::Person,
            WorkRecord::FormatRaised { to: 18 },
        );
        below.try_apply(0, &raise).unwrap();
        // Prepare the items the record acts on, then offer the record itself.
        for (o, prior) in log[1..i].iter().filter(|(_, p)| p.v < FORMAT_V19) {
            let _ = below.try_apply(*o, prior);
        }
        assert_eq!(
            below.try_apply(i as u64, r),
            Err(Reject::Format),
            "{}",
            r.record.kind()
        );
    }
}

/// A log at the twentieth format: a vocabulary's needs, needs set by a rule,
/// triage and a person, blocks on a resource and the one record that lifts
/// them. Its folded state is pinned in `wasm/golden/format_20.state.json`.
const FORMAT_20_LOG: &str = include_str!("work_format_20.jsonl");

#[test]
fn the_twentieth_format_is_twenty_and_stamps_each_use_of_a_new_field() {
    assert_eq!(FORMAT_V20, 20);
    for (_, r) in &entries(FORMAT_20_LOG) {
        assert_eq!(r.record.format(), r.v, "{}", r.record.kind());
    }
}

#[test]
fn the_twentieth_format_log_folds_with_needs_and_a_resource_lift() {
    let s = fold(&entries(FORMAT_20_LOG));
    // The last record names a need outside the vocabulary.
    assert_eq!(s.rejections.len(), 1, "{:?}", s.rejections);
    assert_eq!(s.rejections[0].offset, 14);
    assert_eq!(s.rejections[0].why, Reject::BadClass);
    let item = |x: &str| &s.items[&kbl_core::names::ItemId::new(x).unwrap()];
    // A person's needs outlast triage's later answer.
    let n = item("r1").class.needs.as_ref().unwrap();
    assert_eq!(n.values, ["azure", "gpu"]);
    assert_eq!(n.by, kbl_core::work_fold::ClassBy::Person);
    assert!(item("r2").class.needs.is_none());
    // The lift ended both blocks on the resource and left the one with only a time.
    assert!(item("r1").block.is_none());
    let b = item("r2").block.as_ref().unwrap();
    assert!(b.resource.is_none() && b.until_ms == Some(9_000_000));
}

/// Below 20 the fold refuses each new field, and an older reader stops at the first one.
#[test]
fn a_new_field_is_refused_below_format_20() {
    let log = entries(FORMAT_20_LOG);
    for (i, (_, r)) in log.iter().enumerate().skip(1) {
        if r.v < FORMAT_V20 {
            continue;
        }
        let mut below = State::default();
        let raise = WorkLogged::new(
            1,
            kbl_core::names::Key::new("gabriel").unwrap(),
            Actor::Person,
            WorkRecord::FormatRaised { to: 19 },
        );
        below.try_apply(0, &raise).unwrap();
        for (o, prior) in log[1..i].iter().filter(|(_, p)| p.v < FORMAT_V20) {
            let _ = below.try_apply(*o, prior);
        }
        assert_eq!(
            below.try_apply(i as u64, r),
            Err(Reject::Format),
            "{}",
            r.record.kind()
        );
    }
}

/// A log at format 21: a supervisor registers a worker, the worker claims and
/// reports for it, and a record after the stop is refused. Its folded state is
/// pinned in `wasm/golden/format_21.state.json`.
const FORMAT_21_LOG: &str = include_str!("work_format_21.jsonl");

#[test]
fn the_twenty_first_format_stamps_workers_and_their_records() {
    assert_eq!(kbl_core::work::FORMAT_V21, 21);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V21) };
    for (_, r) in &entries(FORMAT_21_LOG) {
        assert_eq!(
            r.min_format(),
            r.v.max(r.min_format()),
            "{}",
            r.record.kind()
        );
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&entries(FORMAT_21_LOG));
    assert_eq!(s.rejections.len(), 1, "{:?}", s.rejections);
    assert_eq!(s.rejections[0].offset, 7);
    assert_eq!(s.rejections[0].why, Reject::BadWorker);
    let w = &s.workers[&kbl_core::names::Key::new("sup-w1").unwrap()];
    assert_eq!(w.supervisor.as_str(), "sup");
    assert!(w.stopped_ms.is_some());
}

#[test]
fn a_reader_of_format_20_stops_at_the_raise_to_21() {
    let log = entries(FORMAT_21_LOG);
    let raise = &log[0].1;
    assert_eq!(raise.v, 21);
    // A worker record carries format 21 even when its kind is older.
    assert_eq!(log[4].1.record.format(), 1);
    assert_eq!(log[4].1.min_format(), 21);
}

/// A log at format 22: a person keeps the flake list, ingest records its
/// re-runs, and a re-run of an entry that is gone or a list edit by an agent
/// is refused. Its folded state is pinned in `wasm/golden/format_22.state.json`.
const FORMAT_22_LOG: &str = include_str!("work_format_22.jsonl");

#[test]
fn the_twenty_second_format_stamps_the_flake_records() {
    assert_eq!(kbl_core::work::FORMAT_V22, 22);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V22) };
    for (_, r) in &entries(FORMAT_22_LOG) {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&entries(FORMAT_22_LOG));
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(why, [(6, Reject::BadFlake), (7, Reject::ActorNotAllowed)]);
    let flake = &s.flakes[&kbl_core::names::Key::new("lint-timeout").unwrap()];
    assert_eq!(flake.hits, 2);
    let kept = s.items[&kbl_core::names::ItemId::new("r1").unwrap()]
        .flake_retried
        .as_ref()
        .unwrap();
    assert_eq!(kept.offset, 5);
}

#[test]
fn a_reader_of_format_21_stops_at_the_raise_to_22() {
    let log = entries(FORMAT_22_LOG);
    assert_eq!(log[0].1.v, 22);
    assert_eq!(log[4].1.min_format(), 22);
}

/// A log at format 23: ingest reports a failed check, the tracker opens one
/// `fix_check` for it, a repeat and an agent's report are refused, and green
/// checks close the fix. Its folded state is pinned in `wasm/golden/format_23.state.json`.
const FORMAT_23_LOG: &str = include_str!("work_format_23.jsonl");

#[test]
fn the_twenty_third_format_stamps_check_failed_and_opens_one_fix() {
    use kbl_core::work::WorkKind;
    use kbl_core::work_fold::Closure;
    assert_eq!(kbl_core::work::FORMAT_V23, 23);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V23) };
    let log = entries(FORMAT_23_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    assert_eq!(log[7].1.min_format(), 23);
    let s = fold(&log);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(why, [(8, Reject::Duplicate), (9, Reject::ActorNotAllowed)]);
    let root = &s.items[&kbl_core::names::ItemId::new("r1").unwrap()];
    assert_eq!(root.check_failures.len(), 1);
    let fix = &s.items[root.check_failures[0].fix.as_ref().unwrap()];
    assert_eq!(fix.work, WorkKind::FixCheck);
    assert_eq!(fix.closed, Some(Closure::Completed));
}

/// A log at format 24: a worker reports it is done and its hold goes back
/// with no try spent; a second finish, a claim, a stop and a finish by anyone
/// else are refused. Its folded state is pinned in `wasm/golden/format_24.state.json`.
const FORMAT_24_LOG: &str = include_str!("work_format_24.jsonl");

#[test]
fn the_twenty_fourth_format_stamps_worker_finished_and_ends_the_worker() {
    assert_eq!(kbl_core::work::FORMAT_V24, 24);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V24) };
    let log = entries(FORMAT_24_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    assert_eq!(log[5].1.min_format(), 24);
    let s = fold(&log);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(
        why,
        [
            (7, Reject::BadWorker),
            (8, Reject::BadWorker),
            (9, Reject::BadWorker),
            (10, Reject::ActorNotAllowed),
            (11, Reject::ActorNotAllowed)
        ]
    );
    let w = &s.workers[&kbl_core::names::Key::new("sup-w1").unwrap()];
    assert!(w.finished && w.stopped_ms.is_some());
    let item = &s.items[&kbl_core::names::ItemId::new("r1").unwrap()];
    assert!(item.hold.is_none());
    assert_eq!(item.paths[0].tries, 0);
}

/// A log at format 25: the tracker accepts a root for a rule once its triage
/// is done, a person takes that back and the rule stays off, and a rule's
/// acceptance is refused before triage finishes, from an agent, twice, and
/// once work has started. Its folded state is pinned in `wasm/golden/format_25.state.json`.
const FORMAT_25_LOG: &str = include_str!("work_format_25.jsonl");

#[test]
fn the_twenty_fifth_format_stamps_the_policy_acceptance_and_its_take_back() {
    assert_eq!(kbl_core::work::FORMAT_V25, 25);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V25) };
    let log = entries(FORMAT_25_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    assert_eq!(log[5].1.min_format(), 25);
    assert_eq!(log[10].1.min_format(), 25);
    let s = fold(&log);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(
        why,
        [
            (5, Reject::NotAdmissible),
            (8, Reject::ActorNotAllowed),
            (9, Reject::NotAdmissible),
            (11, Reject::NotAdmissible),
            (19, Reject::NotAdmissible),
            (20, Reject::ActorNotAllowed)
        ]
    );
    let r1 = &s.items[&kbl_core::names::ItemId::new("r1").unwrap()];
    assert!(!r1.accepted && r1.policy_held && r1.admitted_by.is_none());
    let r2 = &s.items[&kbl_core::names::ItemId::new("r2").unwrap()];
    assert_eq!(r2.admitted_by.as_deref(), Some("routine"));
    assert!(r2.hold.is_some());
}

/// A log at format 26: a supervisor records which of its own live workers
/// are running; a note naming another supervisor's worker, no worker, a
/// stopped worker, or written by a worker or a person is refused. Its folded
/// state is pinned in `wasm/golden/format_26.state.json`.
const FORMAT_26_LOG: &str = include_str!("work_format_26.jsonl");

#[test]
fn the_twenty_sixth_format_stamps_worker_alive_and_records_only_a_supervisors_own_workers() {
    assert_eq!(kbl_core::work::FORMAT_V26, 26);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V26) };
    let log = entries(FORMAT_26_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    assert_eq!(log[4].1.min_format(), 26);
    let s = fold(&log);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(
        why,
        [
            (5, Reject::BadWorker),
            (6, Reject::BadWorker),
            (7, Reject::ActorNotAllowed),
            (8, Reject::ActorNotAllowed),
            (10, Reject::BadWorker)
        ]
    );
    let alive = |w: &str| s.workers[&kbl_core::names::Key::new(w).unwrap()].alive_ms;
    assert_eq!(alive("sup-w1"), Some(1040));
    assert_eq!(alive("sup-w2"), None);
    assert_eq!(alive("other-w1"), None);
}

/// A log at format 27: an item accepted before its triage ends is claimed, and
/// triage then answers that it is unclear. The question frees the holder, so
/// its later `done` is refused. Its folded state is pinned in
/// `wasm/golden/format_27.state.json`.
const FORMAT_27_LOG: &str = include_str!("work_format_27.jsonl");

#[test]
fn the_twenty_seventh_format_frees_the_holder_of_an_item_triage_finds_unclear() {
    assert_eq!(kbl_core::work::FORMAT_V27, 27);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V27) };
    let log = entries(FORMAT_27_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(why, [(7, Reject::NotHolder)]);
    let r1 = &s.items[&kbl_core::names::ItemId::new("r1").unwrap()];
    assert!(r1.open_question.is_some() && r1.hold.is_none());
    // Below the format the same answer leaves both, which is what the raise stops.
    let old = log
        .iter()
        .map(|(o, r)| {
            let mut r = r.clone();
            if let WorkRecord::FormatRaised { to } = &mut r.record {
                *to = 26;
            }
            (*o, r)
        })
        .collect::<Vec<_>>();
    let r1 = &fold(&old).items[&kbl_core::names::ItemId::new("r1").unwrap()];
    assert!(r1.open_question.is_some() && r1.hold.is_some());
}

/// A log at format 28: main goes red after a merge and opens one `fix_main`
/// root with the merge as its suspect; a repeat red and an agent's report are
/// refused, and green closes the fix. Its folded state is pinned in
/// `wasm/golden/format_28.state.json`.
const FORMAT_28_LOG: &str = include_str!("work_format_28.jsonl");

#[test]
fn the_twenty_eighth_format_stamps_main_status_and_opens_one_fix_main() {
    use kbl_core::work::{MainState, WorkKind};
    use kbl_core::work_fold::Closure;
    assert_eq!(kbl_core::work::FORMAT_V28, 28);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V28) };
    let log = entries(FORMAT_28_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    assert_eq!(log[8].1.min_format(), 28);
    let s = fold(&log);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(why, [(9, Reject::NoChange), (10, Reject::ActorNotAllowed)]);
    let fixes: Vec<_> = s
        .items
        .values()
        .filter(|i| i.work == WorkKind::FixMain)
        .collect();
    assert_eq!(fixes.len(), 1);
    let r1 = kbl_core::names::ItemId::new("r1").unwrap();
    assert_eq!(fixes[0].fix_main.as_ref().unwrap().suspects, [r1]);
    assert_eq!(fixes[0].closed, Some(Closure::Completed));
    assert_eq!(s.mains[0].state, MainState::Green);
    assert!(s.mains[0].merged.is_empty());
}

/// A log at format 29: the request turns conflicting and opens one
/// `update_branch`; a red on the merge with the head green before is reported
/// as a `semantic_conflict` and opens a tagged `fix_check`; an agent's status
/// is refused, and mergeable and green closes both. Its folded state is
/// pinned in `wasm/golden/format_29.state.json`.
const FORMAT_29_LOG: &str = include_str!("work_format_29.jsonl");

#[test]
fn the_twenty_ninth_format_stamps_mergeable_and_opens_one_update_branch() {
    use kbl_core::work::WorkKind;
    use kbl_core::work_fold::Closure;
    assert_eq!(kbl_core::work::FORMAT_V29, 29);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V29) };
    let log = entries(FORMAT_29_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    assert_eq!(log[7].1.min_format(), 29);
    assert_eq!(log[9].1.min_format(), 29);
    let s = fold(&log);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(why, [(10, Reject::ActorNotAllowed)]);
    let updates: Vec<_> = s
        .items
        .values()
        .filter(|i| i.work == WorkKind::UpdateBranch)
        .collect();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].closed, Some(Closure::Completed));
    let root = &s.items[&kbl_core::names::ItemId::new("r1").unwrap()];
    let fix = &s.items[root.check_failures[0].fix.as_ref().unwrap()];
    assert!(fix.fix_check.as_ref().unwrap().semantic_conflict);
    assert_eq!(fix.closed, Some(Closure::Completed));
}

/// A log at format 30: a feature before the raise is refused; after it a
/// person creates one, two deciders race and the second is refused with
/// `rulings_moved`, D3 is superseded by D4 and a second supersede of D3 is
/// `not_current`, an accepted proposal becomes D5 while a rejected one cannot
/// be accepted, the feature is never claimed, and a closed feature refuses a
/// commit until it is reopened. Its folded state is pinned in
/// `wasm/golden/format_30.state.json`.
const FORMAT_30_LOG: &str = include_str!("work_format_30.jsonl");

#[test]
fn the_thirtieth_format_stamps_the_feature_records_and_folds_the_ruling_set() {
    use kbl_core::names::ItemId;
    use kbl_core::work_fold::{Light, ProposalState};
    assert_eq!(kbl_core::work::FORMAT_V30, 30);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V30) };
    let log = entries(FORMAT_30_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    assert_eq!(log[2].1.min_format(), 30);
    let s = fold(&log);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(
        why,
        [
            (0, Reject::Format),
            (3, Reject::ActorNotAllowed),
            (8, Reject::RulingsMoved),
            (12, Reject::NotCurrent),
            (18, Reject::ProposalClosed),
            (25, Reject::NotReady),
            (30, Reject::FeatureClosed),
            (37, Reject::NotHolder),
            (38, Reject::ActorNotAllowed),
            (42, Reject::ActorNotAllowed),
            (43, Reject::ActorNotAllowed),
            (45, Reject::ActorNotAllowed),
            (48, Reject::ActorNotAllowed),
            (49, Reject::Duplicate),
            (54, Reject::ActorNotAllowed),
            (55, Reject::ActorNotAllowed),
            (59, Reject::Duplicate),
        ]
    );
    let f1 = ItemId::new("f1").unwrap();
    let f = &s.features[&f1];
    assert_eq!(f.current().map(|r| r.n).collect::<Vec<_>>(), [1, 2, 4, 5]);
    assert_eq!(f.version, 17);
    assert_eq!(f.ruling(3).unwrap().superseded_by, Some(4));
    assert_eq!(f.ruling(5).unwrap().from_proposal, Some(1));
    assert_eq!(f.proposal(2).unwrap().state, ProposalState::Rejected);
    assert_eq!(s.stage(&f1), Some(Stage::Blocked));

    // The bulk read is the per-feature one, at every point of the log.
    for upto in 0..=log.len() {
        let at = fold(&log[..upto]);
        let each: std::collections::BTreeMap<_, _> = at
            .features
            .keys()
            .map(|id| (id.clone(), at.feature_light(id).unwrap()))
            .collect();
        assert_eq!(at.feature_lights(), each, "after {upto} records");
    }
    let light = |upto: usize| fold(&log[..upto]).feature_light(&f1).unwrap();
    assert_eq!(light(3).light, Light::Gray);
    // Published with D5 uncovered and the question open.
    let red = light(20);
    assert_eq!(red.light, Light::Red);
    assert_eq!((red.uncovered, red.open_questions), (vec![5], vec![1]));
    // Everything a person must do is done; agents have work until both items finish.
    let amber = light(22);
    assert_eq!((amber.light, amber.work_items), (Light::Amber, 0));
    assert_eq!(light(27).light, Light::Amber);
    // The split and the spec updates the fold opened are still open.
    assert_eq!(light(29).light, Light::Amber);
    assert_eq!(light(30).light, Light::Closed);
    assert_eq!(light(33).light, Light::Amber);
    // An agent holding c3 proposed a ruling and left a finding. The proposal
    // is open and holds the light red; the finding does not. A proposal that
    // names another attempt and a finding from a person are refused.
    let end = s.feature_light(&f1).unwrap();
    assert_eq!(
        (end.light, end.open_proposals.clone()),
        (Light::Red, vec![3, 4])
    );
    assert!(end.open_questions.is_empty());
    let p3 = f.proposal(3).unwrap();
    assert_eq!(p3.by.as_str(), "w3");
    assert!(p3.source.is_some() && f.proposals.len() == 4);
    assert_eq!(f.thread.len(), 3);
    assert_eq!(f.thread[2].kind, kbl_core::work::ThreadKind::Finding);
    assert_eq!(f.current().map(|r| r.n).collect::<Vec<_>>(), [1, 2, 4, 5]);
    // Ingest, writing as the tracker, proposed from the upstream issue,
    // stored a copy of the last published spec and noted that the comment was
    // edited. It cannot commit a ruling, and a person cannot pose as upstream.
    let p4 = f.proposal(4).unwrap();
    assert!(matches!(
        p4.source,
        Some(kbl_core::work::Source::Upstream { .. })
    ));
    assert!(p4.source_change.is_some() && p4.text.starts_with("Keep the cache"));
    assert!(f.published[2].digest.is_some() && f.published[0].digest.is_none());
    assert!(f.proposal(5).is_none() && f.ruling(6).is_none());
    // Each commit queued a comment for the upstream issue. Only ingest's
    // records settle one: the first is posted once, the second failed and a
    // person put it back, and a person cannot post or ingest retry.
    let wb = |n: u32| f.writebacks.iter().find(|w| w.ruling == n).unwrap();
    assert!(matches!(
        wb(1).state,
        kbl_core::work_fold::WriteBackState::Posted { .. }
    ));
    assert_eq!(wb(2).state, kbl_core::work_fold::WriteBackState::Queued);
    assert_eq!(wb(2).retries, 1);
    // The first publish opened a split, the last one asked for another, and
    // each ruling committed with the spec linked opened a spec update.
    let under = |work| {
        s.items
            .values()
            .filter(|i| i.root == f1 && i.work == work)
            .count()
    };
    assert_eq!(under(kbl_core::work::WorkKind::SpecUpdate), 5);
    assert_eq!(under(kbl_core::work::WorkKind::Split), 3);

    // Feature f2: `lee` proved her login after a challenge and the tracker's
    // note of a `/decide` committed D1 as her. A person cannot pass a proof or
    // write a note, a comment acts once, and after the unmap the next command
    // from that login is refused as unmapped.
    let f2 = ItemId::new("f2").unwrap();
    let g = &s.features[&f2];
    assert_eq!(g.rulings.len(), 1);
    assert_eq!(g.ruling(1).unwrap().by.as_str(), "lee");
    assert_eq!(g.ruling(1).unwrap().via.as_deref(), Some("9300"));
    assert_eq!(g.decides.len(), 2);
    assert!(s.logins.is_empty() && s.login_challenges.is_empty());
    assert!(matches!(
        g.decides[1].outcome,
        kbl_core::work::DecideOutcome::Refused {
            why: kbl_core::work::DecideWhy::Unmapped,
            person: None
        }
    ));
    // Before the unmap the login maps to her.
    let mid = fold(&log[..60]);
    assert_eq!(
        mid.login_map("github", 7001).unwrap().person.as_str(),
        "lee"
    );

    // A reader at format 29 takes none of it.
    let old = log
        .iter()
        .map(|(o, r)| {
            let mut r = r.clone();
            if let WorkRecord::FormatRaised { to } = &mut r.record {
                *to = 29;
                r.v = 29;
            }
            (*o, r)
        })
        .collect::<Vec<_>>();
    let s = fold(&old);
    assert!(s.features.is_empty());
    assert!(!s.items.contains_key(&f1));
}

/// A log at format 31: docs are refused before the raise; after it a feature
/// links two docs and a rel, items link docs and the fold derives who waits for
/// whom, a hand edge makes one derived edge close a cycle so it is skipped and
/// the light is red, a dismissal and a restore move it, and a bad path, an
/// agent's record and a looping hand edge are refused. Its folded state is
/// pinned in `wasm/golden/format_31.state.json`.
const FORMAT_31_LOG: &str = include_str!("work_format_31.jsonl");

#[test]
fn the_thirty_first_format_stamps_the_doc_records_and_derives_edges() {
    use kbl_core::names::ItemId;
    use kbl_core::work_fold::Light;
    assert_eq!(kbl_core::work::FORMAT_V31, 31);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V31) };
    let log = entries(FORMAT_31_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    assert_eq!(log[0].1.min_format(), 31);
    assert_eq!(
        log[25].1.min_format(),
        31,
        "a proposal that names a section"
    );
    let s = fold(&log);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(
        why,
        [
            (0, Reject::Format),
            (8, Reject::BadPath),
            (9, Reject::ActorNotAllowed),
            (17, Reject::Cycle),
            (21, Reject::NoChange),
            (29, Reject::ActorNotAllowed),
            (30, Reject::BadSpec),
            (33, Reject::ActorNotAllowed),
            (37, Reject::UnknownEntry),
        ]
    );
    let id = |s: &str| ItemId::new(s).unwrap();
    let f1 = id("f1");
    let edges = |upto: usize| {
        fold(&log[..upto])
            .derived_edges
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect::<Vec<_>>()
    };
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    // t2 waits for t1 through a rel, and t3 reads the spec t2 changes.
    assert_eq!(edges(16), [pair("t2", "t1"), pair("t3", "t2")]);
    // t1 waiting for t3 by hand makes t3 waiting for t2 close a loop, so it is skipped.
    assert_eq!(edges(17), [pair("t2", "t1")]);
    let at = |upto: usize| fold(&log[..upto]).feature_light(&f1).unwrap();
    assert_eq!(at(19).light, Light::Gray);
    let red = at(20);
    assert_eq!((red.light, red.derived_skipped.len()), (Light::Red, 1));
    // Dismissed, it is no longer a skip; restored, it is again.
    assert!(at(21).derived_skipped.is_empty());
    assert_eq!(at(23).derived_skipped.len(), 1);
    // The hand edge goes and the skipped edge applies.
    assert_eq!(edges(24), [pair("t2", "t1"), pair("t3", "t2")]);
    // Unlinking a doc takes the rel and the links with it.
    assert_eq!(edges(28), [pair("t3", "t2")]);
    assert!(s.features[&f1].docs.rels.is_empty());
    assert_eq!(
        s.features[&f1].proposals[0].section.as_deref(),
        Some("retention")
    );
    // Ingest's read of the api doc stands, and one that names a branch, or a person wrote, does not.
    let read = s.features[&f1].docs.docs[&1].read.as_ref().unwrap();
    assert_eq!(read.summary.ops[0].key, "GET /orders");
    assert!(s.features[&f1].docs.docs[&3].read.is_none());
    assert_eq!(
        s.features[&f1].docs.docs[&3]
            .read_error
            .as_ref()
            .unwrap()
            .code,
        "bad_syntax"
    );
    assert_eq!(s.features[&f1].docs.unlinked_refs().len(), 1);
    // A save the tracker ended stands, a person's end of it does not, and a
    // failed update keeps the pull request the first save opened.
    let api = &s.features[&f1].docs.docs[&1];
    let save = api.save.as_ref().unwrap();
    assert_eq!(
        (save.request, save.state, save.code),
        (
            2,
            kbl_core::work_fold::SaveState::Failed,
            Some(kbl_core::work::SaveCode::Conflict)
        )
    );
    assert_eq!(api.pr.as_ref().map(|p| p.request), Some(1));
    assert_eq!(s.features[&f1].docs.saves_issued, 2);

    // A reader at format 30 refuses the raise and every doc record: their `v` is above its own.
    let above: Vec<_> = log
        .iter()
        .filter(|(_, r)| r.min_format() > kbl_core::work::FORMAT_V30)
        .collect();
    assert!(above.len() > 10);
    assert!(above.iter().all(|(_, r)| r.v > kbl_core::work::FORMAT_V30));
    let raise = FORMAT_31_LOG.lines().nth(1).unwrap();
    assert!(raise.starts_with(r#"{"v":31,"#));

    // A log that never reaches 31 takes none of it.
    let held = log
        .iter()
        .map(|(o, r)| {
            let mut r = r.clone();
            if let WorkRecord::FormatRaised { to } = &mut r.record {
                *to = 30;
                r.v = 30;
            }
            (*o, r)
        })
        .collect::<Vec<_>>();
    let s = fold(&held);
    assert!(s.derived_edges.is_empty());
    assert!(s.features[&f1].docs.docs.is_empty());
}

/// A log at format 32: a worker bound to a project is refused before the raise;
/// after it one worker is bound to `GetFelix/KBL`, one with a source that is no
/// project is refused, and one starts unbound as before. Items land in their
/// projects, a triage child in its root's. Its folded state is pinned in
/// `wasm/golden/format_32.state.json`.
const FORMAT_32_LOG: &str = include_str!("work_format_32.jsonl");

#[test]
fn the_thirty_second_format_binds_a_worker_to_a_project() {
    use kbl_core::names::{ItemId, Key};
    assert_eq!(kbl_core::work::FORMAT_V32, 32);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V32) };
    let log = entries(FORMAT_32_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    assert_eq!(log[0].1.min_format(), 32);
    assert_eq!(
        log[4].1.min_format(),
        21,
        "an unbound worker needs no new format"
    );
    let s = fold(&log);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(why, [(0, Reject::Format), (3, Reject::BadWorker)]);
    let worker = |w: &str| s.workers.get(&Key::new(w).unwrap());
    let bound = worker("sup-w1").unwrap().project.as_ref().unwrap();
    assert_eq!(
        (bound.source.as_str(), bound.repo.as_str()),
        ("github", "GetFelix/KBL")
    );
    assert!(worker("sup-w2").is_none());
    assert!(worker("sup-w3").unwrap().project.is_none());
    let project = |i: &str| s.project_of(&ItemId::new(i).unwrap()).map(|p| p.key);
    assert_eq!(project("k1").as_deref(), Some("github:getfelix/kbl"));
    assert_eq!(project("k1-t").as_deref(), Some("github:getfelix/kbl"));
    assert_eq!(project("f1").as_deref(), Some("github:getfelix/felix"));
}

/// The thirty-third format records the work procedure a claim was made under.
/// A claim naming one before the raise is refused, so is one with a bad name;
/// a retry names its own revision, and a claim with none still needs no new
/// format. Its folded state is pinned in `wasm/golden/format_33.state.json`.
const FORMAT_33_LOG: &str = include_str!("work_format_33.jsonl");

#[test]
fn the_thirty_third_format_records_the_procedure_a_claim_was_made_under() {
    use kbl_core::names::ItemId;
    assert_eq!(kbl_core::work::FORMAT_V33, 33);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V33) };
    let log = entries(FORMAT_33_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    assert_eq!(log[3].1.min_format(), 33);
    assert!(
        log[11].1.min_format() < 33,
        "a claim with no procedure needs no new format"
    );
    let s = fold(&log);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(why, [(3, Reject::Format), (5, Reject::BadProcedure)]);
    let path = &s.items[&ItemId::new("k1").unwrap()].paths[0];
    assert_eq!(path.tries, 2);
    let p = path.procedure.as_ref().unwrap();
    assert_eq!(
        (p.name.as_str(), p.revision.as_str()),
        ("kbl-fix", "fedcba9876543210"),
        "the retry's own revision"
    );
    assert!(
        s.items[&ItemId::new("k2").unwrap()].paths[0]
            .procedure
            .is_none()
    );
}

/// The thirty-fourth format lets a person start and stop a project's agents from
/// the dashboard. A request before the raise is refused; a replayed request id
/// starts nothing; only a person asks, and only the named supervisor answers, once.
/// Its folded state is pinned in `wasm/golden/format_34.state.json`.
const FORMAT_34_LOG: &str = include_str!("work_format_34.jsonl");

#[test]
fn the_thirty_fourth_format_records_pool_requests_and_their_answers() {
    use kbl_core::names::Key;
    assert_eq!(kbl_core::work::FORMAT_V34, 34);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V34) };
    let log = entries(FORMAT_34_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(
        why,
        [
            (1, Reject::Format),
            (4, Reject::Duplicate),
            (5, Reject::ActorNotAllowed),
            (6, Reject::BadPool),
            (8, Reject::BadPool),
            (10, Reject::BadPool),
        ]
    );
    let kbl = &s.pools[&Key::new("kblsup").unwrap()];
    assert_eq!(
        (kbl.request.as_str(), kbl.count, kbl.by.as_str()),
        ("r-1", 2, "gabriel")
    );
    let ack = kbl.ack.as_ref().unwrap();
    assert_eq!((ack.applied, ack.live, ack.at_ms), (true, 2, 1070));
    let felix = &s.pools[&Key::new("felixsup").unwrap()];
    assert_eq!(
        (felix.request.as_str(), felix.count),
        ("r-3", 0),
        "0 stops the pool"
    );
    assert_eq!(
        felix.ack.as_ref().unwrap().reason.as_deref(),
        Some("this supervisor has no pool to stop")
    );
    assert_eq!(s.pool_request_ids.len(), 2, "a refused request keeps no id");
}

/// The thirty-fifth format records CI's result per check on the exact head of
/// a request, and the head a final review's verdict is on. Evidence before the
/// raise is refused; only the tracker writes it; the same results twice are a
/// duplicate; a verdict on an older head than CI settled on is refused; and a
/// later head takes `merge_ready` away. Its folded state is pinned in
/// `wasm/golden/format_35.state.json`.
const FORMAT_35_LOG: &str = include_str!("work_format_35.jsonl");

#[test]
fn the_thirty_fifth_format_records_check_evidence_on_the_head() {
    use kbl_core::names::ItemId;
    use kbl_core::work::CheckResult;
    assert_eq!(kbl_core::work::FORMAT_V35, 35);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V35) };
    let log = entries(FORMAT_35_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let r1 = ItemId::new("r1").unwrap();
    let upto = |n: usize| fold(&log[..n]);
    let s = upto(16);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(
        why,
        [
            (6, Reject::Format),
            (10, Reject::ActorNotAllowed),
            (11, Reject::Duplicate),
            (14, Reject::StaleHead),
        ]
    );
    let e = s.current_evidence(&r1).unwrap();
    assert_eq!(e.head, "abc123");
    assert_eq!(e.checks[0].result, CheckResult::NotRun);
    assert!(e.green(), "a skipped check is no pass, but blocks nothing");
    let v = s.items[&r1].review_verdict.clone().unwrap();
    assert_eq!(v.head.as_deref(), Some("abc123"));
    assert!(s.merge_ready(&r1));
    // A push after the verdict, green on a new head.
    let s = fold(&log);
    assert_eq!(s.current_evidence(&r1).unwrap().head, "def456");
    assert!(!s.merge_ready(&r1));
    assert!(s.verdict_behind_head(&r1));
    // The new head gets a fresh final review, unclaimed.
    let fresh: Vec<_> = s.items[&r1]
        .children
        .iter()
        .filter(|c| s.items[*c].review.is_some() && s.items[*c].hold.is_none())
        .filter(|c| s.items[*c].closed.is_none())
        .collect();
    assert_eq!(fresh.len(), 1, "{fresh:?}");
}

const FORMAT_36_LOG: &str = include_str!("work_format_36.jsonl");

#[test]
fn the_thirty_sixth_format_maps_rules_checks_to_ci_checks() {
    use kbl_core::names::ItemId;
    use kbl_core::work::CheckResult;
    assert_eq!(kbl_core::work::FORMAT_V36, 36);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V36) };
    let log = entries(FORMAT_36_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let r1 = ItemId::new("r1").unwrap();
    let upto = |n: usize| fold(&log[..n]);
    // A mapping before the raise is refused, and the verdict stays ready.
    let s = upto(18);
    assert_eq!(
        s.rejections.last().map(|r| (r.offset, r.why)),
        Some((16, Reject::Format))
    );
    assert!(s.merge_ready(&r1));
    // CI skipped the docs check the rules map: not ready.
    let s = upto(19);
    assert!(!s.merge_ready(&r1));
    let checks = s.rule_checks(&r1);
    let seen: Vec<_> = checks
        .iter()
        .map(|c| (c.command.as_str(), c.result))
        .collect();
    assert_eq!(
        seen,
        [
            ("cargo test", Some(CheckResult::Passed)),
            ("task docs", Some(CheckResult::NotRun)),
            ("task lint", None),
        ]
    );
    // A mapping for a command the record does not list is refused.
    let s = upto(20);
    assert_eq!(
        s.rejections.last().map(|r| (r.offset, r.why)),
        Some((19, Reject::BadCheck))
    );
    // Only the test check mapped, and CI passed it: ready again.
    let s = fold(&log);
    assert!(s.merge_ready(&r1));
}

const FORMAT_37_LOG: &str = include_str!("work_format_37.jsonl");

#[test]
fn the_thirty_seventh_format_holds_merges_for_holdout_scenarios() {
    use kbl_core::names::ItemId;
    use kbl_core::work::{ScenarioResult, WorkKind};
    assert_eq!(kbl_core::work::FORMAT_V37, 37);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V37) };
    let log = entries(FORMAT_37_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let r1 = ItemId::new("r1").unwrap();
    let verify = ItemId::new("w5OaN0jxlp-NB0KCrV_s_").unwrap();
    let upto = |n: usize| fold(&log[..n]);
    // Scenarios before the raise are refused, and the verdict stays ready.
    let s = upto(13);
    assert_eq!(
        s.rejections
            .iter()
            .map(|r| (r.offset, r.why))
            .collect::<Vec<_>>(),
        [(6, Reject::Format)]
    );
    assert!(s.holdouts.is_empty());
    assert!(s.merge_ready(&r1));
    // The scenarios open a verify item on the green head, and hold the merge.
    let s = upto(14);
    assert!(!s.merge_ready(&r1));
    let v = s.open_verify(&r1).expect("verify item");
    assert_eq!(v.id, verify);
    assert_eq!(v.verify.as_ref().unwrap().head, "abc123");
    // The author may not claim it; a result on another head is refused.
    let s = upto(18);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(
        why,
        [
            (6, Reject::Format),
            (14, Reject::SelfReview),
            (16, Reject::StaleHead),
        ]
    );
    assert!(!s.merge_ready(&r1), "restart has no result yet");
    // A failed scenario opens a fix that names it, and nothing more.
    let s = upto(19);
    let results = s.items[&r1].holdout_results.as_ref().unwrap();
    assert_eq!(results.results["login"].result, ScenarioResult::Passed);
    assert_eq!(results.results["restart"].result, ScenarioResult::Failed);
    let fix = &s.items[&ItemId::new("w9c0yU_f9Q7tf_KrAD8Xp").unwrap()];
    assert_eq!(fix.work, WorkKind::Fix);
    assert_eq!(fix.title, "Fix: holdout scenario \"restart\" failed");
    assert!(fix.context.is_empty());
    // A push that goes green: a fresh verify item for the new head.
    let s = fold(&log);
    assert_eq!(s.rejections.len(), 3);
    let fresh = s.open_verify(&r1).expect("fresh verify item");
    assert_eq!(fresh.id.as_str(), "wjPsbES28a3wWzOGfGz3Z");
    assert_eq!(fresh.verify.as_ref().unwrap().head, "def456");
    assert!(s.items[&verify].closed.is_some());
    assert!(!s.merge_ready(&r1));
}

/// The thirty-eighth format sorts requests into risk lanes in shadow mode.
/// Lane rules before the raise are refused; only the tracker writes changes;
/// a truncated list and a CI configuration path are high whatever the rules
/// say; and the merge keeps the lane it merged in, with `merge_ready` as it
/// was. Its folded state is pinned in `wasm/golden/format_38.state.json`.
const FORMAT_38_LOG: &str = include_str!("work_format_38.jsonl");

#[test]
fn the_thirty_eighth_format_records_risk_lanes_in_shadow_mode() {
    use kbl_core::names::ItemId;
    use kbl_core::work::Lane;
    use kbl_core::work_fold::LaneBy;
    assert_eq!(kbl_core::work::FORMAT_V38, 38);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V38) };
    let log = entries(FORMAT_38_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let r1 = ItemId::new("r1").unwrap();
    let upto = |n: usize| fold(&log[..n]);
    // Rules before the raise are refused; with none the lane is high, and
    // the request is ready as before.
    let s = upto(13);
    assert_eq!(
        s.rejections
            .iter()
            .map(|r| (r.offset, r.why))
            .collect::<Vec<_>>(),
        [(6, Reject::Format)]
    );
    assert!(s.lanes.is_empty());
    let v = s.lane(&r1).unwrap();
    assert_eq!((v.lane, v.why.by), (Lane::High, LaneBy::NoChanges));
    assert!(s.merge_ready(&r1));
    // Docs only: low, and a lane-based merge would merge it.
    let s = upto(15);
    let v = s.lane(&r1).unwrap();
    assert_eq!(
        (v.lane, v.why.by, v.would_merge),
        (Lane::Low, LaneBy::Rule, true)
    );
    assert_eq!(v.rules, Some(13));
    // An agent's changes are refused; a truncated list is high.
    let s = upto(17);
    assert_eq!(s.rejections.last().map(|r| r.offset), Some(15));
    assert_eq!(
        s.rejections.last().map(|r| r.why),
        Some(Reject::ActorNotAllowed)
    );
    let v = s.lane(&r1).unwrap();
    assert_eq!(
        (v.lane, v.why.by, v.would_merge),
        (Lane::High, LaneBy::Truncated, false)
    );
    // A workflow file is high whatever the rules say; the lane moves nothing.
    let s = upto(18);
    let v = s.lane(&r1).unwrap();
    assert_eq!((v.lane, v.why.by), (Lane::High, LaneBy::BuiltIn));
    assert!(s.merge_ready(&r1));
    // The merge keeps the lane it merged in.
    let s = fold(&log);
    assert_eq!(s.rejections.len(), 2);
    let o = s.items[&r1].lane_at_merge.clone().unwrap();
    assert_eq!(
        (o.lane, o.would_merge, o.at, o.at_ms),
        (Lane::Low, true, 19, 1190)
    );
    let stats = s.lane_stats(0, u64::MAX);
    assert_eq!(stats.lanes[Lane::Low as usize].merged, 1);
    assert_eq!(stats.lanes[Lane::Low as usize].would_merge, 1);
}

/// The thirty-ninth format records where a supervisor ran a worker. A
/// container worker before the raise is refused; after it, one whose image is
/// not pinned by digest is refused; a worker with no environment still needs
/// only format 21; and the environment stays on the worker after it stops.
/// Its folded state is pinned in `wasm/golden/format_39.state.json`.
const FORMAT_39_LOG: &str = include_str!("work_format_39.jsonl");

#[test]
fn the_thirty_ninth_format_records_a_workers_environment() {
    use kbl_core::names::Key;
    use kbl_core::work::EnvironmentKind;
    assert_eq!(kbl_core::work::FORMAT_V39, 39);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V39) };
    let log = entries(FORMAT_39_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    assert_eq!(log[3].1.min_format(), 39);
    assert_eq!(
        log[5].1.min_format(),
        21,
        "a worker on its supervisor's host needs no new format"
    );
    let s = fold(&log);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(why, [(1, Reject::Format), (4, Reject::BadWorker)]);
    let worker = |w: &str| s.workers.get(&Key::new(w).unwrap());
    let w1 = worker("sup-w1").unwrap();
    let env = w1.environment.as_ref().unwrap();
    assert_eq!(env.kind, EnvironmentKind::Container);
    assert!(env.image.as_deref().unwrap().contains("@sha256:"));
    assert_eq!(env.network.as_deref(), Some("none"));
    assert!(w1.stopped_ms.is_some(), "a stop keeps the environment");
    assert!(worker("sup-w2").is_none(), "a tag alone is refused");
    assert!(worker("sup-w3").unwrap().environment.is_none());
    let w4 = worker("sup-w4").unwrap();
    assert_eq!(
        w4.environment.as_ref().unwrap().network.as_deref(),
        Some("kbl-mirror")
    );
    assert_eq!(w4.alive_ms, Some(1070));
}

/// The fortieth format opens a retro for a repo whose failures reach its
/// threshold. A retro setting before the raise is refused; after it, a failed
/// release and a give-up reach a threshold of two and open one retro whose
/// context points at both; only its holder proposes and only a person
/// accepts; and the accepted rules text is the repo's rules from the accept
/// on, so a root imported after it is built under that version. Its folded
/// state is pinned in `wasm/golden/format_40.state.json`.
const FORMAT_40_LOG: &str = include_str!("work_format_40.jsonl");

#[test]
fn the_fortieth_format_opens_a_retro_from_repeated_failures() {
    use kbl_core::names::ItemId;
    use kbl_core::work::RetroChange;
    use kbl_core::work_fold::SignalKind;
    assert_eq!(kbl_core::work::FORMAT_V40, 40);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V40) };
    let log = entries(FORMAT_40_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let retro = ItemId::new("w6RGm7dzXbc7nSKgEzCnW").unwrap();
    // One signal is below the threshold of two.
    let s = fold(&log[..12]);
    assert!(s.open_retros().next().is_none());
    // The give-up reaches it.
    let s = fold(&log[..13]);
    let r = &s.items[&retro];
    assert_eq!(s.stage(&retro), Some(Stage::Ready));
    let note = r.retro.as_ref().unwrap();
    assert_eq!(
        note.signals
            .iter()
            .map(|x| (x.kind, x.at))
            .collect::<Vec<_>>(),
        [
            (SignalKind::FailedAttempt, 8),
            (SignalKind::FailedAttempt, 12)
        ]
    );
    assert_eq!(r.context.values().copied().collect::<Vec<_>>(), [8, 12]);
    // Done with a proposal waits for the person.
    let s = fold(&log[..17]);
    assert_eq!(s.stage(&retro), Some(Stage::InReview));
    assert_eq!(s.rules_for(&ItemId::new("r1").unwrap()).unwrap().version, 3);
    let s = fold(&log);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(
        why,
        [
            (1, Reject::Format),
            (14, Reject::NotHolder),
            (17, Reject::ActorNotAllowed)
        ]
    );
    let p = s.items[&retro]
        .retro
        .as_ref()
        .and_then(|n| n.proposal.as_ref())
        .unwrap();
    assert!(matches!(p.change, RetroChange::Rules { .. }));
    assert_eq!(p.base, Some(3));
    assert!(p.decided.as_ref().unwrap().accepted);
    assert!(s.items[&retro].closed.is_some());
    let rules = s.rules_for(&ItemId::new("r3").unwrap()).unwrap();
    assert_eq!(rules.version, 18);
    assert!(rules.text.unwrap().contains("clippy"));
    assert!(s.open_retros().next().is_none());
}

/// The forty-first format charges usage as a claim is extended. A report
/// before the raise is refused; only the tracker reports; a repeat or a lower
/// count charges nothing; once the root's cost budget is spent the tracker's
/// `over_budget` release ends the claim with its try given back and the root
/// in Needs you; and the report that ends a claim pays only the rest. Its
/// folded state is pinned in `wasm/golden/format_41.state.json`.
const FORMAT_41_LOG: &str = include_str!("work_format_41.jsonl");

#[test]
fn the_forty_first_format_charges_usage_as_claims_are_extended() {
    use kbl_core::names::ItemId;
    assert_eq!(kbl_core::work::FORMAT_V41, 41);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V41) };
    let log = entries(FORMAT_41_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let r1 = ItemId::new("r1").unwrap();
    let left = |s: &State| s.budgets[&r1].cost_left_micros;
    // Before the raise nothing is charged.
    let s = fold(&log[..8]);
    assert_eq!(s.items[&r1].cost_micros, 0);
    assert_eq!(left(&s), 1_000_000);
    // The first report charges what it reported; a repeat, an agent's report
    // and a lower count charge nothing.
    let s = fold(&log[..9]);
    assert_eq!((s.items[&r1].cost_micros, left(&s)), (400_000, 600_000));
    let s = fold(&log[..12]);
    assert_eq!((s.items[&r1].cost_micros, left(&s)), (400_000, 600_000));
    // The rise spends the budget, and the release over budget ends the claim.
    let s = fold(&log[..13]);
    assert_eq!((s.items[&r1].cost_micros, left(&s)), (1_100_000, 0));
    assert!(s.items[&r1].hold.is_some());
    let s = fold(&log[..14]);
    let it = &s.items[&r1];
    assert!(it.hold.is_none());
    assert!(it.over_budget);
    assert_eq!(it.paths[0].tries, 0);
    assert_eq!(it.cost_micros, 1_150_000);
    assert_eq!(s.needs_you(&r1), Some(NeedsYou::OverBudget));
    // A person raises the budget; the next claim's completion pays only the
    // rise over its extension's report, its floor already covered.
    let s = fold(&log);
    assert_eq!(
        s.rejections
            .iter()
            .map(|r| (r.offset, r.why))
            .collect::<Vec<_>>(),
        [(6, Reject::Format), (9, Reject::ActorNotAllowed)]
    );
    assert_eq!(s.needs_you(&r1), None);
    assert_eq!(s.items[&r1].cost_micros, 1_400_000);
    assert_eq!(left(&s), 750_000);
    assert_eq!(s.spend().by_model["claude-opus-5-5"].input, 1_400_000);
}

/// The forty-second format records the state of the pull request a doc was
/// last saved to. A read before the raise is refused; a closed pull request
/// takes no more commits, so the next save opens a new one; a read of an
/// older pull request is refused; and a merge names its commit. Its folded
/// state is pinned in `wasm/golden/format_42.state.json`.
const FORMAT_42_LOG: &str = include_str!("work_format_42.jsonl");

#[test]
fn the_forty_second_format_reads_a_saved_docs_pull_request() {
    use kbl_core::names::ItemId;
    use kbl_core::work::PrPhase;
    assert_eq!(kbl_core::work::FORMAT_V42, 42);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V42) };
    let log = entries(FORMAT_42_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let f1 = ItemId::new("f1").unwrap();
    let pr = |s: &State| s.features[&f1].docs.docs[&1].pr.clone().unwrap();
    // Open, then closed: the pull request takes no more commits.
    let s = fold(&log[..9]);
    assert_eq!(pr(&s).phase, Some(PrPhase::Closed));
    assert!(!pr(&s).open());
    let s = fold(&log);
    assert_eq!(
        s.rejections
            .iter()
            .map(|r| (r.offset, r.why))
            .collect::<Vec<_>>(),
        [
            (5, Reject::Format),
            (9, Reject::UnknownEntry),
            (12, Reject::WrongPr)
        ]
    );
    let p = pr(&s);
    assert_eq!(p.pr, "https://github.com/GetFelix/felix/pull/12");
    assert_eq!(
        (p.phase, p.merged.as_deref()),
        (
            Some(PrPhase::Merged),
            Some("cc8c7b6a5f4e3d2c1b0a99887766554433221100")
        )
    );
}

/// The forty-third format gates publishing on the spec's proofs. A read with
/// proofs before the raise is refused; before the raise a commit publishes
/// with no read of its proofs. After it, a publish needs ingest's read of that
/// commit made after the raise, with no section that states a requirement and
/// names no proof, and every scenario a proof names among the feature's
/// holdout scenarios. Its folded state is pinned in
/// `wasm/golden/format_43.state.json`.
const FORMAT_43_LOG: &str = include_str!("work_format_43.jsonl");

#[test]
fn the_forty_third_format_gates_publish_on_the_specs_proofs() {
    use kbl_core::names::ItemId;
    assert_eq!(kbl_core::work::FORMAT_V43, 43);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V43) };
    let log = entries(FORMAT_43_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let f1 = ItemId::new("f1").unwrap();
    let s = fold(&log);
    assert_eq!(
        s.rejections
            .iter()
            .map(|r| (r.offset, r.why))
            .collect::<Vec<_>>(),
        [
            (5, Reject::Format),
            (9, Reject::SpecUnread),
            (11, Reject::Unproven),
            (13, Reject::UnknownProof),
            (16, Reject::SpecUnread)
        ]
    );
    let published: Vec<_> = s.features[&f1]
        .published
        .iter()
        .map(|c| &c.commit[..4])
        .collect();
    assert_eq!(published, ["7c1e", "af4b"]);
    let read = s.features[&f1].docs.docs[&1].read.clone().unwrap();
    assert!(read.gated);
    assert_eq!(read.summary.proofs.len(), 2);
}

const FORMAT_44_LOG: &str = include_str!("work_format_44.jsonl");

#[test]
fn the_forty_fourth_format_holds_a_splits_plan_for_a_person() {
    use kbl_core::names::ItemId;
    assert_eq!(kbl_core::work::FORMAT_V44, 44);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V44) };
    let log = entries(FORMAT_44_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let id = |s: &str| ItemId::new(s).unwrap();
    let split = id("fx-MDMMlgh_Vs5iJghuHTro");
    let s = fold(&log);
    assert_eq!(
        s.rejections
            .iter()
            .map(|r| (r.offset, r.why))
            .collect::<Vec<_>>(),
        [
            (1, Reject::Format),
            (8, Reject::NotReady),
            (13, Reject::NotReady),
            (15, Reject::ActorNotAllowed)
        ]
    );
    assert!(s.items[&split].gated);
    assert_eq!(s.needs_you(&split), None);
    assert_eq!(s.stage(&split), Some(Stage::Done));
    assert!(s.items[&id("a")].hold.is_some());
    assert_eq!(s.stage(&id("b")), Some(Stage::Blocked));
    // Before the approval the plan waited on a person.
    let before = fold(&log[..16]);
    assert_eq!(before.needs_you(&split), Some(NeedsYou::PlanWaiting));
}

const FORMAT_45_LOG: &str = include_str!("work_format_45.jsonl");

#[test]
fn the_forty_fifth_format_leaves_a_failure_main_shares_to_the_fix_main() {
    use kbl_core::names::ItemId;
    use kbl_core::work::WorkKind;
    assert_eq!(kbl_core::work::FORMAT_V45, 45);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V45) };
    let log = entries(FORMAT_45_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let r1 = ItemId::new("r1").unwrap();
    let kids = |s: &State, kind: WorkKind| {
        s.items[&r1]
            .children
            .iter()
            .filter(|c| s.items[*c].work == kind)
            .count()
    };
    // Main was red on `test` when the request failed it: no fix, and the
    // root waits on the fix_main, not on a person.
    let before = fold(&log[..10]);
    assert!(before.rejections.is_empty(), "{:?}", before.rejections);
    let main_fix = before
        .items
        .values()
        .find(|i| i.work == WorkKind::FixMain)
        .map(|i| i.id.clone())
        .unwrap();
    assert_eq!(
        before.items[&r1].check_failures[0].inherited,
        Some(main_fix)
    );
    assert_eq!(kids(&before, WorkKind::FixCheck), 0);
    assert!(before.waits_on_main(&r1));
    assert_eq!(before.needs_you(&r1), None);
    // Main went green: an update brings the fix in, and the failure on the
    // new head is the request's own.
    let s = fold(&log);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(kids(&s, WorkKind::UpdateBranch), 1);
    assert_eq!(kids(&s, WorkKind::FixCheck), 1);
    assert_eq!(s.items[&r1].check_failures[1].inherited, None);
}

const FORMAT_46_LOG: &str = include_str!("work_format_46.jsonl");

#[test]
fn the_forty_sixth_format_bounds_asks_and_lists_assumptions_on_the_root() {
    use kbl_core::names::ItemId;
    assert_eq!(kbl_core::work::FORMAT_V46, 46);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V46) };
    let log = entries(FORMAT_46_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let r1 = ItemId::new("r1").unwrap();
    let s = fold(&log);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    // The one ask the person allowed is spent.
    assert_eq!(s.budgets[&r1].asks_left, Some(0));
    let r = &s.items[&r1];
    assert_eq!(r.assumed_total, 1);
    assert_eq!(r.assumptions[0].offset, 8);
    assert_eq!(r.assumptions[0].chosen, "warn");
    // Stamped below 46, the ask budget and the assumed mark are refused.
    for (i, (_, rec)) in log.iter().enumerate() {
        if rec.v == 46 && i > 0 {
            let mut below = rec.clone();
            below.v = 45;
            assert!(below.v < below.min_format(), "{}", rec.record.kind());
        }
    }
}

const FORMAT_47_LOG: &str = include_str!("work_format_47.jsonl");

#[test]
fn the_forty_seventh_format_opens_a_review_per_check_a_change_covers() {
    use kbl_core::names::ItemId;
    use kbl_core::work::ReviewPass;
    assert_eq!(kbl_core::work::FORMAT_V47, 47);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V47) };
    let log = entries(FORMAT_47_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let r1 = ItemId::new("r1").unwrap();
    let v1 = ItemId::new("v1").unwrap();
    let s = fold(&log);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let checks: Vec<_> = s.items[&r1]
        .children
        .iter()
        .filter(|c| s.items[*c].check.is_some())
        .collect();
    // The migration matched; nothing touched the wire protocol.
    assert_eq!(checks.len(), 1);
    let c = &s.items[checks[0]];
    let brief = c.check.as_ref().unwrap();
    assert_eq!(brief.name, "migrations");
    assert_eq!(brief.paths, vec!["db/migrations/0042_tenant_index.sql"]);
    assert_eq!(brief.version, 1);
    let spec = c.review.as_ref().unwrap();
    assert_eq!(
        (spec.pass, spec.tier.as_str()),
        (ReviewPass::Check, "careful")
    );
    assert!(s.edges.contains(&(v1, checks[0].clone())));
    // Stamped below 47, the checks are refused.
    let mut below = log[1].1.clone();
    below.v = 46;
    assert!(below.v < below.min_format());
}

const FORMAT_48_LOG: &str = include_str!("work_format_48.jsonl");

#[test]
fn the_forty_eighth_format_finds_a_flaky_check_from_its_history() {
    use kbl_core::names::ItemId;
    use kbl_core::work::{Target, WorkKind};
    assert_eq!(kbl_core::work::FORMAT_V48, 48);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V48) };
    let log = entries(FORMAT_48_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let r1 = ItemId::new("r1").unwrap();
    let s = fold(&log);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let felix = Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    };
    // `test` failed and then passed on two unchanged heads: a suspect.
    let suspects = s.flake_suspects();
    assert_eq!(suspects.len(), 1);
    assert_eq!((suspects[0].check.as_str(), suspects[0].flips), ("test", 2));
    assert_eq!(suspects[0].heads, vec!["aaa111", "bbb222"]);
    assert_eq!(s.suspect_flips(&felix, "test"), 2);
    let failures = &s.items[&r1].check_failures;
    assert!(failures[0].flipped && failures[1].flipped && !failures[2].flipped);
    // The fix opened for the third failure carries the warning; the first two
    // closed when the check went green.
    let open: Vec<_> = s.items[&r1]
        .children
        .iter()
        .map(|c| &s.items[c])
        .filter(|c| c.work == WorkKind::FixCheck && c.closed.is_none())
        .collect();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].fix_check.as_ref().unwrap().flips, 2);
}

const FORMAT_49_LOG: &str = include_str!("work_format_49.jsonl");

#[test]
fn the_forty_ninth_format_waits_for_a_person_on_an_outside_authors_issue() {
    use kbl_core::names::ItemId;
    assert_eq!(kbl_core::work::FORMAT_V49, 49);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V49) };
    let log = entries(FORMAT_49_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let (r1, r2) = (ItemId::new("r1").unwrap(), ItemId::new("r2").unwrap());
    assert!(s.items[&r1].outside_author && !s.items[&r2].outside_author);
    // A person accepted r1, so its triage could be queued after.
    assert!(s.items[&r1].accepted);
    assert_eq!(s.items[&r1].children.len(), 1);
    assert_eq!(s.stage(&r2), Some(Stage::Triage));
    // The same record from the tracker before the person's would be refused.
    let mut early = log[..4].to_vec();
    early.push((4, log[5].1.clone()));
    assert_eq!(
        fold(&early).rejections.last().map(|r| r.why),
        Some(Reject::OutsideAuthor)
    );
}

const FORMAT_50_LOG: &str = include_str!("work_format_50.jsonl");

#[test]
fn the_fiftieth_format_records_the_merge_commit_a_statement_names() {
    use kbl_core::names::ItemId;
    assert_eq!(kbl_core::work::FORMAT_V50, 50);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V50) };
    let log = entries(FORMAT_50_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let r1 = ItemId::new("r1").unwrap();
    let merge = "0123456789abcdef0123456789abcdef01234567";
    let status = s.items[&r1].pr_status.as_ref().unwrap();
    assert_eq!(status.merged_as.as_deref(), Some(merge));
    let st = kbl_core::provenance::statement(&s, &r1).unwrap();
    assert_eq!(st["subject"][0]["digest"]["gitCommit"], merge);
    assert_eq!(st["predicate"]["evidence"]["head"], "aaa111");
    assert_eq!(st["predicate"]["agents"][0], "w1");
}

const FORMAT_51_LOG: &str = include_str!("work_format_51.jsonl");

#[test]
fn the_fifty_first_format_tries_a_root_by_contenders_and_goes_on_from_the_pick() {
    use kbl_core::names::ItemId;
    assert_eq!(kbl_core::work::FORMAT_V51, 51);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V51) };
    let log = entries(FORMAT_51_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let r1 = ItemId::new("r1").unwrap();
    let tried = s.contenders_of(&r1);
    assert_eq!(tried.len(), 2);
    let sel = s.items[&r1].selection.as_ref().unwrap();
    assert_eq!((&sel.winner, sel.branch.as_str()), (tried[1], "try-2"));
    assert_eq!(s.items[&r1].pr.as_deref(), Some("GetFelix/felix#9"));
}

/// The fifty-second format reads the requirement shape. A read that lists
/// unshaped sections is refused before the raise, and a spec publishes as
/// before. After it a read may list the sections of a doc that asks for the
/// EARS shapes whose requirements are in none, and name a property-based test
/// as a proof; a commit with an unshaped section does not publish. Its folded
/// state is pinned in `wasm/golden/format_52.state.json`.
const FORMAT_52_LOG: &str = include_str!("work_format_52.jsonl");

#[test]
fn the_fifty_second_format_gates_publish_on_the_requirement_shape() {
    use kbl_core::doc_read::ProofKind;
    use kbl_core::names::ItemId;
    assert_eq!(kbl_core::work::FORMAT_V52, 52);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V52) };
    let log = entries(FORMAT_52_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    assert_eq!(
        s.rejections
            .iter()
            .map(|r| (r.offset, r.why))
            .collect::<Vec<_>>(),
        [(4, Reject::Format), (9, Reject::Unshaped)]
    );
    let f1 = ItemId::new("f1").unwrap();
    let published: Vec<_> = s.features[&f1]
        .published
        .iter()
        .map(|c| &c.commit[..4])
        .collect();
    assert_eq!(published, ["1a2b", "3c4d"]);
    let read = s.features[&f1].docs.docs[&1].read.clone().unwrap();
    assert_eq!(read.summary.proofs[0].kind, ProofKind::Property);
    assert!(read.summary.unshaped.is_empty());
}

/// The fifty-third format records where a merged root's merge went. A deploy
/// is refused before the raise. After it a merged root keeps one deploy per
/// environment, a rollback marks one and a later deploy replaces it, a
/// revert is recorded once, and lane metrics count all three. An agent writes
/// none, and an unmerged item takes none. Its folded state is pinned in
/// `wasm/golden/format_53.state.json`.
const FORMAT_53_LOG: &str = include_str!("work_format_53.jsonl");

#[test]
fn the_fifty_third_format_records_deploys_rollbacks_and_reverts() {
    use kbl_core::names::ItemId;
    assert_eq!(kbl_core::work::FORMAT_V53, 53);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V53) };
    let log = entries(FORMAT_53_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    assert_eq!(
        s.rejections
            .iter()
            .map(|r| (r.offset, r.why))
            .collect::<Vec<_>>(),
        [
            (8, Reject::Format),
            (10, Reject::ActorNotAllowed),
            (16, Reject::Duplicate),
            (18, Reject::NotMerged)
        ]
    );
    let r1 = &s.items[&ItemId::new("r1").unwrap()];
    let envs: Vec<_> = r1
        .deploys
        .iter()
        .map(|d| (d.env.as_str(), &d.sha[..4], d.rolled_back.is_some()))
        .collect();
    assert_eq!(
        envs,
        [("staging", "1111", false), ("production", "3333", false)]
    );
    assert_eq!(r1.rollbacks, 1);
    assert_eq!(r1.reverted.as_ref().unwrap().pr, "GetFelix/felix#12");
    let lane = r1.lane_at_merge.as_ref().unwrap().lane;
    let stats = s.lane_stats(0, 10_000);
    let c = &stats.lanes[lane as usize];
    assert_eq!(
        (c.merged, c.deployed, c.rolled_back, c.reverted),
        (1, 1, 1, 1)
    );
}

/// The fifty-fourth format adds the architecture station. Its two records
/// are refused before the raise. After it ingest opens a first draft for a
/// repo with no files once, and a sweep for one whose head moved once its
/// first sweep ask started the clock and the interval ran out; a person
/// sets a repo's interval, turns it off, and asks for a review, which opens
/// even after the draft closed. One pass a repo is open at a time, and an
/// agent writes neither record. Its folded state is pinned in
/// `wasm/golden/format_54.state.json`.
const FORMAT_54_LOG: &str = include_str!("work_format_54.jsonl");

#[test]
fn the_fifty_fourth_format_runs_the_architecture_station() {
    use kbl_core::work::{ArchitectureReason, TIERS, Target, WorkKind};
    assert_eq!(kbl_core::work::FORMAT_V54, 54);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V54) };
    let log = entries(FORMAT_54_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    assert_eq!(
        s.rejections
            .iter()
            .map(|r| (r.offset, r.why))
            .collect::<Vec<_>>(),
        [
            (1, Reject::Format),
            (4, Reject::ActorNotAllowed),
            (5, Reject::Duplicate),
            (10, Reject::StationOff),
            (14, Reject::Duplicate),
            (18, Reject::Duplicate),
        ]
    );
    let target = |repo: &str| Target {
        source: "github".into(),
        repo: repo.into(),
    };
    let open: Vec<_> = s
        .open_architecture()
        .map(|i| {
            let n = i.architecture.as_ref().unwrap();
            (n.target.repo.as_str(), n.reason, i.tier)
        })
        .collect();
    assert_eq!(
        open,
        [
            ("GetFelix/felix", ArchitectureReason::Asked, Some(TIERS - 2)),
            ("GetFelix/kbl", ArchitectureReason::Asked, Some(TIERS - 2)),
            ("GetFelix/api", ArchitectureReason::Sweep, Some(TIERS - 1)),
        ]
    );
    let felix = s.architecture_scope(&target("GetFelix/felix")).unwrap();
    assert!(felix.drafted);
    let draft = &s.items[felix.last.as_ref().unwrap()];
    assert_eq!(draft.work, WorkKind::Architecture);
    assert!(draft.closed.is_some());
    let kbl = s.architecture_scope(&target("GetFelix/kbl")).unwrap();
    assert_eq!(kbl.every_days(), 3);
    assert_eq!(kbl.last_commit.as_deref().map(|c| &c[..4]), Some("bbbb"));
    assert!(s.architecture_scope(&target("GetFelix/web")).unwrap().off);
    // The first sweep ask of a repo starts its clock and opens nothing; the
    // next one a day later, at the interval a person set, opens a pass.
    assert_eq!(kbl.first_seen_ms, Some(1070));
    assert_eq!(kbl.last_opened_ms, Some(1080));
    let api = s.architecture_scope(&target("GetFelix/api")).unwrap();
    assert_eq!(api.first_seen_ms, Some(1160));
    assert_eq!(api.last_opened_ms, Some(86_401_160));
    assert_eq!(api.last_commit.as_deref().map(|c| &c[..4]), Some("eeee"));
}

/// The fifty-fifth format keeps on a root how many times a person sent its
/// request back for changes, which lane metrics count with the other signals
/// that the lane misjudged a merge. The log raises from 54, so the root's
/// lane rules and changes are older than the raise; an agent's send-back is
/// refused and a second one on the same request changes nothing. Its folded
/// state is pinned in `wasm/golden/format_55.state.json`.
const FORMAT_55_LOG: &str = include_str!("work_format_55.jsonl");

#[test]
fn the_fifty_fifth_format_counts_requested_changes_as_a_disagreement() {
    use kbl_core::work::{Lane, Target};
    assert_eq!(kbl_core::work::FORMAT_V55, 55);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V55) };
    let log = entries(FORMAT_55_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    assert_eq!(
        s.rejections
            .iter()
            .map(|r| (r.offset, r.why))
            .collect::<Vec<_>>(),
        [(19, Reject::ActorNotAllowed), (21, Reject::NoChange)]
    );
    let r1 = kbl_core::names::ItemId::new("r1".to_owned()).unwrap();
    assert_eq!(s.items[&r1].changes_asked, 1);
    let d = s.disagreement(&r1).unwrap();
    assert!(d.changes_requested && d.reverted && !d.review_fix);
    let stats = s.lane_stats(0, u64::MAX);
    let low = stats.lanes[Lane::Low as usize];
    assert_eq!((low.merged, low.disagreed.roots), (1, 1));
    assert_eq!(stats.disagreed.len(), 1);
    let gate = s
        .lane_gate(&Target {
            source: "github".into(),
            repo: "GetFelix/felix".into(),
        })
        .unwrap();
    assert!(!gate.open);
}

/// The fifty-sixth format stops a repo's line. Its records are refused
/// before the raise and from an agent. After it a person opts the repo in, a
/// red default branch stops the line naming its `fix_main`, a second stop is
/// `no_change`, green leaves it stopped until a person restarts it, and a
/// person's own stop and restart follow. Its folded state is pinned in
/// `wasm/golden/format_56.state.json`.
const FORMAT_56_LOG: &str = include_str!("work_format_56.jsonl");

#[test]
fn the_fifty_sixth_format_stops_the_line() {
    use kbl_core::work::Target;
    use kbl_core::work_fold::LineCause;
    assert_eq!(kbl_core::work::FORMAT_V56, 56);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V56) };
    let log = entries(FORMAT_56_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    assert_eq!(
        s.rejections
            .iter()
            .map(|r| (r.offset, r.why))
            .collect::<Vec<_>>(),
        [
            (1, Reject::Format),
            (6, Reject::ActorNotAllowed),
            (9, Reject::NoChange),
        ]
    );
    let line = s
        .line(&Target {
            source: "github".into(),
            repo: "GetFelix/felix".into(),
        })
        .unwrap();
    assert!(line.on_main_red);
    let stop = line.stop.as_ref().unwrap();
    assert_eq!(
        (stop.cause, stop.reason.as_str()),
        (LineCause::Person, "holding for the release")
    );
    assert_eq!(
        line.history.iter().map(|h| h.cause).collect::<Vec<_>>(),
        [LineCause::MainRed, LineCause::Person]
    );
    let r1 = kbl_core::names::ItemId::new("r1".to_owned()).unwrap();
    assert!(s.line_holds(&r1).is_some());
}

/// The fifty-seventh format turns auto-merge on for a repo through its lane
/// gate. Both records are refused before the raise. After it, with one
/// low-lane merge, turning it on is `gate_closed`, off is `no_change`, an
/// agent's switch is refused, and the tracker's merge of a ready root is
/// `not_due_to_merge` while auto-merge is off. Its folded state is pinned in
/// `wasm/golden/format_57.state.json`; the gate opening and the kill switch
/// are covered by the fold's own tests.
const FORMAT_57_LOG: &str = include_str!("work_format_57.jsonl");

#[test]
fn the_fifty_seventh_format_gates_auto_merge() {
    use kbl_core::work::Target;
    assert_eq!(kbl_core::work::FORMAT_V57, 57);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V57) };
    let log = entries(FORMAT_57_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    let whys: Vec<Reject> = s.rejections.iter().map(|r| r.why).collect();
    assert_eq!(
        whys,
        [
            Reject::Format,
            Reject::GateClosed,
            Reject::NoChange,
            Reject::ActorNotAllowed,
            Reject::NotDueToMerge,
        ]
    );
    let felix = Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    };
    assert!(s.auto_merge(&felix).is_none());
    let gate = s.lane_gate(&felix).unwrap();
    assert_eq!((gate.shadow, gate.open), (1, false));
    assert!(s.auto_merges_due().is_empty());
}

/// The fifty-eighth format puts a repo's architecture changes on the log.
/// The record is refused before the raise. After it, the first read starts
/// the history, an agent's record is refused, a read of the same tree is
/// `duplicate`, and one that does not start from the tree the history ends
/// at is `stale_tree`. A change after a merge names the root merged since
/// the change before. Its folded state is pinned in
/// `wasm/golden/format_58.state.json`.
const FORMAT_58_LOG: &str = include_str!("work_format_58.jsonl");

#[test]
fn the_fifty_eighth_format_keeps_architecture_history() {
    use kbl_core::work::Target;
    assert_eq!(kbl_core::work::FORMAT_V58, 58);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V58) };
    let log = entries(FORMAT_58_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    let whys: Vec<Reject> = s.rejections.iter().map(|r| r.why).collect();
    assert_eq!(
        whys,
        [
            Reject::Format,
            Reject::ActorNotAllowed,
            Reject::Duplicate,
            Reject::StaleTree,
        ]
    );
    let felix = Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    };
    let h = s.architecture_history(&felix).unwrap();
    assert_eq!(h.count, 2);
    assert_eq!(h.digest.as_deref(), Some("b".repeat(64).as_str()));
    assert!(h.changes[0].roots.is_empty());
    let r1 = kbl_core::names::ItemId::new("r1".to_owned()).unwrap();
    assert_eq!(h.changes[1].roots, [r1]);
    assert_eq!(h.changes[1].counts.uses_added, 1);
}

/// The fifty-ninth format lets a person backfill a repo's architecture
/// history from git. A backfill is refused before the raise; after it, only
/// a person backfills, and only until the repo's first change from ingest's
/// reads, which goes on from the backfilled tree. Its folded state is pinned
/// in `wasm/golden/format_59.state.json`.
const FORMAT_59_LOG: &str = include_str!("work_format_59.jsonl");

#[test]
fn the_fifty_ninth_format_backfills_architecture_history() {
    use kbl_core::work::Target;
    assert_eq!(kbl_core::work::FORMAT_V59, 59);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V59) };
    let log = entries(FORMAT_59_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    let whys: Vec<Reject> = s.rejections.iter().map(|r| r.why).collect();
    assert_eq!(
        whys,
        [
            Reject::Format,
            Reject::ActorNotAllowed,
            Reject::HistoryStarted,
        ]
    );
    let felix = Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    };
    let h = s.architecture_history(&felix).unwrap();
    assert_eq!(h.count, 3);
    assert!(h.live());
    let backfilled: Vec<bool> = h.changes.iter().map(|c| c.backfill).collect();
    assert_eq!(backfilled, [true, true, false]);
    assert_eq!(h.changes[1].committed_ms, Some(950));
    assert_eq!(h.digest.as_deref(), Some("c".repeat(64).as_str()));
}

/// The sixtieth format records incidents. The record is refused before the
/// raise. After it an agent's incident is refused and the same incident
/// again changes nothing until its resolution moves. Two roots reached
/// production an hour apart and one was rolled back before the incident
/// started, so only the other is a suspect; a person names it the cause,
/// and its lane counts one escaped defect. Its folded state is pinned in
/// `wasm/golden/format_60.state.json`.
const FORMAT_60_LOG: &str = include_str!("work_format_60.jsonl");

#[test]
fn the_sixtieth_format_ties_incidents_to_merged_roots() {
    use kbl_core::work::{IncidentSource, Lane};
    assert_eq!(kbl_core::work::FORMAT_V60, 60);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V60) };
    let log = entries(FORMAT_60_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    let whys: Vec<Reject> = s.rejections.iter().map(|r| r.why).collect();
    assert_eq!(
        whys,
        [Reject::Format, Reject::ActorNotAllowed, Reject::NoChange]
    );
    let inc = s.incident(IncidentSource::Pagerduty, "Q1ABC").unwrap();
    assert_eq!(inc.resolved_ms, Some(9_000_000));
    let r2 = kbl_core::names::ItemId::new("r2".to_owned()).unwrap();
    let sus = s.incident_suspects(inc);
    let ids: Vec<&kbl_core::names::ItemId> = sus.roots.iter().map(|r| &r.item).collect();
    assert_eq!(ids, [&r2]);
    assert_eq!(sus.window_hours, 24);
    assert_eq!(
        inc.attributed.as_ref().unwrap().roots,
        std::slice::from_ref(&r2)
    );
    assert_eq!(s.items[&r2].incidents.len(), 1);
    let high = &s.lane_stats(0, u64::MAX).lanes[Lane::High as usize];
    assert_eq!((high.merged, high.escaped, high.rolled_back), (2, 1, 1));
}

/// The sixty-first format holds structural changes for a person. Both new
/// records are refused before the raise. After it, an agent's read and an
/// agent's approval are refused, and the same read again is a duplicate.
/// The read names a new link between two components: the request is high
/// for its structure until a person approves the link, which then covers
/// it. A lane rule may name elements. Its folded state is pinned in
/// `wasm/golden/format_61.state.json`.
const FORMAT_61_LOG: &str = include_str!("work_format_61.jsonl");

#[test]
fn the_sixty_first_format_holds_structural_changes_for_a_person() {
    use kbl_core::work::Lane;
    use kbl_core::work_fold::LaneBy;
    assert_eq!(kbl_core::work::FORMAT_V61, 61);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V61) };
    let log = entries(FORMAT_61_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    let whys: Vec<Reject> = s.rejections.iter().map(|r| r.why).collect();
    assert_eq!(
        whys,
        [
            Reject::Format,
            Reject::ActorNotAllowed,
            Reject::Duplicate,
            Reject::ActorNotAllowed,
        ]
    );
    let r1 = kbl_core::names::ItemId::new("r1".to_owned()).unwrap();
    let v = s.structure_view(&r1).unwrap();
    assert!(!v.unknown);
    assert_eq!(v.edges.len(), 1);
    assert!(v.edges[0].covered);
    assert!(s.structure_covered(&r1));
    let lane = s.lane(&r1).unwrap();
    assert_eq!((lane.lane, lane.why.by), (Lane::High, LaneBy::Structure));
    // A proposal and a ruling name the link they decide.
    let f1 = kbl_core::names::ItemId::new("f1".to_owned()).unwrap();
    let f = &s.features[&f1];
    let link = kbl_core::architecture::Edge {
        from: "app/ui".into(),
        to: "tracker/http".into(),
    };
    assert_eq!(f.proposals[0].edges, std::slice::from_ref(&link));
    assert_eq!(f.rulings[0].edges, [link]);
    assert_eq!(s.lanes[0].rules[1].elements, ["core/work-fold/**"]);
}

/// The sixty-second format holds architecture drift. A drift is refused
/// before the raise and from an agent; the tracker's first one is the
/// repo's baseline, the same commit again is a duplicate, and the next
/// commit's lower counts start the trend. Its folded state is pinned in
/// `wasm/golden/format_62.state.json`.
const FORMAT_62_LOG: &str = include_str!("work_format_62.jsonl");

#[test]
fn the_sixty_second_format_holds_architecture_drift() {
    use kbl_core::work::Target;
    assert_eq!(kbl_core::work::FORMAT_V62, 62);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V62) };
    let log = entries(FORMAT_62_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    let whys: Vec<Reject> = s.rejections.iter().map(|r| r.why).collect();
    assert_eq!(
        whys,
        [Reject::Format, Reject::ActorNotAllowed, Reject::Duplicate]
    );
    let felix = Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    };
    let d = s.architecture_drift_of(&felix).unwrap();
    assert_eq!((d.count, d.calls, d.between), (2, 2410, 312));
    let trend: Vec<(u32, u32)> = d
        .points
        .iter()
        .map(|p| (p.totals.gate(), p.totals.unbacked))
        .collect();
    assert_eq!(trend, [(4, 2), (1, 0)]);
}

/// The sixty-third format holds review comments. A comment is refused before
/// the raise and from an agent; the same comment id sent twice counts once.
/// Four comments ingest read and a person's note on a file, all under
/// `src/db`, open one retro for that group. Its holder proposes a review
/// check, a person accepts it, and the next request touching `src/db` gets
/// a check review. Its folded state is pinned in
/// `wasm/golden/format_63.state.json`.
const FORMAT_63_LOG: &str = include_str!("work_format_63.jsonl");

#[test]
fn the_sixty_third_format_holds_review_comments() {
    use kbl_core::work::Target;
    assert_eq!(kbl_core::work::FORMAT_V63, 63);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V63) };
    let log = entries(FORMAT_63_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    let whys: Vec<Reject> = s.rejections.iter().map(|r| r.why).collect();
    assert_eq!(whys, [Reject::Format, Reject::ActorNotAllowed]);
    let retro = s
        .items
        .values()
        .find(|i| i.work == kbl_core::work::WorkKind::Retro)
        .unwrap();
    assert_eq!(
        retro.title,
        "Retro: 5 review comments on path:src/db in GetFelix/kbl"
    );
    let note = retro.retro.as_ref().unwrap();
    assert_eq!(note.group.as_deref(), Some("path:src/db"));
    assert!(
        note.proposal
            .as_ref()
            .unwrap()
            .decided
            .as_ref()
            .unwrap()
            .accepted
    );
    let kbl = Target {
        source: "github".into(),
        repo: "GetFelix/kbl".into(),
    };
    assert_eq!(s.review_checks_for(&kbl).unwrap().checks[0].name, "db");
    let r4 = kbl_core::names::ItemId::new("r4".to_owned()).unwrap();
    assert!(
        s.items
            .values()
            .any(|i| i.parent.as_ref() == Some(&r4) && i.check.is_some())
    );
}

/// The sixty-fourth format holds fixes a person asks for, and compares a
/// request's failure with the default branch's by the jobs behind them. An
/// ask is refused before the raise, from an agent, and while a fix is open.
/// The request first fails what main fails and waits on it; a job of its own
/// then fails with no automatic try left, and the person's ask opens the fix
/// with their note. The fix of main ends with main still red, and the next ask
/// opens another. Its folded state is pinned in
/// `wasm/golden/format_64.state.json`.
const FORMAT_64_LOG: &str = include_str!("work_format_64.jsonl");

#[test]
fn the_sixty_fourth_format_holds_fixes_a_person_asks_for() {
    use kbl_core::work::WorkKind;
    assert_eq!(kbl_core::work::FORMAT_V64, 64);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V64) };
    let log = entries(FORMAT_64_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    let whys: Vec<Reject> = s.rejections.iter().map(|r| r.why).collect();
    assert_eq!(
        whys,
        [
            Reject::Format,
            Reject::ActorNotAllowed,
            Reject::NoChange,
            Reject::NoChange
        ]
    );
    let of = |k| s.items.values().filter(move |i| i.work == k);
    let check = of(WorkKind::FixCheck).next().unwrap();
    assert!(check.context.keys().any(|k| k.as_str() == "asked"));
    assert_eq!(
        check.fix_check.as_ref().unwrap().jobs,
        ["CI ok", "dev stack", "rust"]
    );
    let mains: Vec<_> = of(WorkKind::FixMain).collect();
    assert_eq!(mains.len(), 2);
    let open = s.open_fix_main(&s.mains[0]).unwrap();
    assert_eq!(open.fix_main.as_ref().unwrap().head, "c3c3c3");
}

/// The sixty-sixth format holds verified tests. A `verification_set` is
/// refused before the raise and from an agent. Of three fixes that claim a
/// revert check, the one CI confirmed is `merge_ready`; one that changes CI
/// verifies nothing, and one with no check waits. Its folded state is pinned in
/// `wasm/golden/format_66.state.json`.
const FORMAT_66_LOG: &str = include_str!("work_format_66.jsonl");

#[test]
fn the_sixty_sixth_format_holds_verified_tests() {
    assert_eq!(kbl_core::work::FORMAT_V66, 66);
    const { assert!(FORMAT >= kbl_core::work::FORMAT_V66) };
    let log = entries(FORMAT_66_LOG);
    for (_, r) in &log {
        assert!(r.v >= r.min_format(), "{}", r.record.kind());
    }
    let s = fold(&log);
    let whys: Vec<Reject> = s.rejections.iter().map(|r| r.why).collect();
    assert_eq!(whys, [Reject::Format, Reject::ActorNotAllowed]);
    let root = |n: &str| kbl_core::names::ItemId::new(n.to_owned()).unwrap();
    let proof = |n: &str| s.revert_proof(&root(n), "reads_are_fresh");
    assert_eq!(proof("r1").verified, Some(true));
    assert_eq!((proof("r2").verified, proof("r2").ci_changed), (None, true));
    assert_eq!(proof("r3").verified, None);
    assert!(s.merge_ready(&root("r1")));
    assert!(!s.merge_ready(&root("r2")));
    assert!(!s.merge_ready(&root("r3")));
}
