//! Replaying the rules a log already holds changes nothing, on every format
//! log that can hold lane rules.

use super::*;
use crate::work::read;

#[test]
fn replaying_the_rules_in_force_changes_nothing() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut replayed = 0;
    for n in 38..=crate::work::FORMAT {
        let path = dir.join(format!("work_format_{n}.jsonl"));
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let log: Vec<(u64, WorkLogged)> = text
            .lines()
            .enumerate()
            .map(|(i, l)| (i as u64, read(l.as_bytes()).unwrap()))
            .collect();
        let s = fold(&log);
        for rules in &s.lanes {
            let candidate =
                lane_candidate(&rules.target, &rules.rules, Some(rules.default)).unwrap();
            let r = replay_lanes(&log, candidate, 0, u64::MAX);
            assert_eq!(r.changed_merged_count, 0, "format {n}: {r:?}");
            assert_eq!(r.changed_open_count, 0, "format {n}: {r:?}");
            assert_eq!(r.would_merge_now, r.would_merge_candidate, "format {n}");
            assert_eq!(r.refused.now, r.refused.candidate, "format {n}");
            replayed += 1;
        }
    }
    // Formats 38, 55, 57 and 58 set lane rules; a log that drops them should be noticed.
    assert!(replayed >= 4, "only {replayed} logs had lane rules");
}

#[test]
fn a_candidate_the_fold_would_refuse_is_refused_with_its_reason() {
    let target = Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    };
    let rule = |paths: Vec<&str>| LaneRule {
        paths: paths.into_iter().map(str::to_owned).collect(),
        labels: vec![],
        elements: vec![],
        lane: Lane::Low,
    };
    assert_eq!(
        lane_candidate(&target, &[rule(vec![])], None),
        Err(Reject::BadLane)
    );
    assert_eq!(lane_candidate(&target, &[], None), Err(Reject::BadLane));
    assert_eq!(
        lane_candidate(&target, &[rule(vec!["../x"])], None),
        Err(Reject::BadLane)
    );
    let ok = lane_candidate(&target, &[rule(vec!["./docs/"])], None).unwrap();
    assert_eq!(ok.rules[0].paths, ["docs/"]);
    assert_eq!(ok.default, Lane::High);
}
