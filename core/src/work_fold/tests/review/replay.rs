//! Replaying candidate lane rules over a repo's past: the merges whose lane
//! or would-merge changes, what happened to the ones the candidate would
//! have auto-merged, and the gate under it.

use super::auto_merge::{merge, ready_root, rules};
use super::*;
use crate::replay::{lane_candidate, replay_lanes};
use crate::work::{FORMAT_V57, Lane, LaneRule, Target};

fn felix() -> Target {
    Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    }
}

#[test]
fn lowering_docs_shows_the_reverted_merge_the_candidate_would_have_taken() {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V57 });
    // In force: docs are high, so nothing would auto-merge.
    l.person(rules(Lane::High));
    ready_root(&mut l, 1, "docs/a.md");
    merge(&mut l, 1);
    ready_root(&mut l, 2, "src/x.rs");
    merge(&mut l, 2);
    l.tracker(WorkRecord::Reverted {
        item: id("r1"),
        pr: "GetFelix/felix#9".into(),
    });
    ready_root(&mut l, 3, "docs/b.md");
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);

    let candidate = lane_candidate(
        &felix(),
        &[LaneRule {
            paths: vec!["docs/".into()],
            labels: vec![],
            elements: vec![],
            lane: Lane::Low,
        }],
        None,
    )
    .unwrap();
    let r = replay_lanes(&l.0, candidate, 0, u64::MAX);
    assert_eq!(r.merged, 2);
    assert_eq!(r.would_merge_now.merged, 0);
    assert_eq!(r.would_merge_candidate.merged, 1);
    assert_eq!(r.would_merge_candidate.reverted, 1);
    assert_eq!(r.would_merge_candidate.disagreed, 1);
    assert_eq!(r.changed_merged_count, 1);
    let c = &r.changed_merged[0];
    assert_eq!(c.item, id("r1"));
    assert_eq!((c.now.lane, c.now.would_merge), (Lane::High, false));
    assert_eq!(
        (c.candidate.lane, c.candidate.would_merge),
        (Lane::Low, true)
    );
    // The open docs request is low now under the candidate.
    assert_eq!(r.changed_open_count, 1);
    assert_eq!(r.changed_open[0].item, id("r3"));
    // Its gate counts the shadow merge, and the revert against it.
    assert_eq!(
        (r.gate_candidate.shadow, r.gate_candidate.disagreed),
        (1, 1)
    );
    assert!(!r.gate_candidate.open);
    assert_eq!(r.refused.now, r.refused.candidate);
    // The real fold still has the rules a person set.
    assert_eq!(s.lanes_for(&felix()).unwrap().rules[0].lane, Lane::High);
}
