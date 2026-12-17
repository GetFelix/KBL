//! A merged root's provenance statement, and the merge commit it names
//! (format 50).

use super::*;
use crate::provenance::{NoStatement, PREDICATE_TYPE, STATEMENT_TYPE, statement};
use crate::work::{CheckResult, CheckRun, FORMAT_V49, FORMAT_V50};

const PR: &str = "GetFelix/felix#9";
const MERGE: &str = "0123456789abcdef0123456789abcdef01234567";

fn merged(merged_as: Option<&str>) -> WorkRecord {
    let mut s = snapshot(PR, PrChecks::Green, PrReview::Approved);
    s.phase = PrPhase::Merged;
    s.merged_as = merged_as.map(str::to_owned);
    pr_status("r1", s)
}

/// r1 in GetFelix/felix, accepted by a person, worked by w1 on PR, checked
/// green on head h1, at format `to`.
fn worked(to: u32) -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to });
    l.tracker(imported_in_felix("r1"));
    l.person(WorkRecord::Accepted {
        item: id("r1"),
        tier: Some(1),
        triage_skipped: None,
        admitted_by: None,
    });
    l.agent("w1", claimed("r1", 1));
    l.agent(
        "w1",
        WorkRecord::Progress {
            item: id("r1"),
            attempt: 1,
            note: text("opened"),
            branch: None,
            pr: Some(PR.into()),
        },
    );
    l.agent("w1", done("r1", 1, 0));
    l.tracker(pr_status(
        "r1",
        snapshot(PR, PrChecks::Green, PrReview::Unreviewed),
    ));
    l.tracker(WorkRecord::CheckEvidence {
        item: id("r1"),
        pr: PR.into(),
        head: "h1".into(),
        checks: vec![CheckRun {
            name: "test".into(),
            result: CheckResult::Passed,
            url: String::new(),
        }],
    });
    l
}

#[test]
fn a_merged_root_states_its_merge_commit_and_how_it_was_made() {
    let mut l = worked(FORMAT_V50);
    l.tracker(merged(Some(MERGE)));
    // Ingest closes the root once upstream says the request merged.
    let at = l.tracker(WorkRecord::Closed {
        item: id("r1"),
        why: CloseWhy::Merged,
    });
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let st = statement(&s, &id("r1")).unwrap();
    assert_eq!(st["_type"], STATEMENT_TYPE);
    assert_eq!(st["predicateType"], PREDICATE_TYPE);
    assert_eq!(st["subject"][0]["digest"]["gitCommit"], MERGE);
    assert_eq!(st["subject"][0]["name"], "github:GetFelix/felix");
    assert_eq!(st["subject"][0]["annotations"]["kbl.commit"], "merge");
    let p = &st["predicate"];
    assert_eq!(p["version"], 1);
    assert_eq!(p["log"]["at"], at);
    assert_eq!(p["log"]["format"], FORMAT_V50);
    assert_eq!(p["root"]["upstream"][0], "github:GetFelix/felix#r1");
    assert_eq!(p["intake"]["accepted_by_person"], true);
    assert_eq!(p["intake"]["outside_author"], false);
    assert_eq!(p["request"]["pr"], PR);
    assert_eq!(p["request"]["merged_as"], MERGE);
    assert_eq!(p["agents"][0], "w1");
    assert_eq!(p["evidence"]["head"], "h1");
    assert_eq!(p["evidence"]["checks"][0]["name"], "test");
    assert_eq!(p["cost_micros"], 0);
    // The root first, then the reviews the open request started.
    assert_eq!(p["items"][0]["item"], "r1");
    assert_eq!(p["items"][0]["closed"], "merged");
}

#[test]
fn without_the_merge_commit_the_statement_names_the_checked_head() {
    let mut l = worked(FORMAT_V50);
    l.tracker(merged(None));
    let st = statement(&fold(&l.0), &id("r1")).unwrap();
    assert_eq!(st["subject"][0]["digest"]["gitCommit"], "h1");
    assert_eq!(st["subject"][0]["annotations"]["kbl.commit"], "head");
    assert_eq!(
        st["predicate"]["request"]["merged_as"],
        serde_json::Value::Null
    );
}

#[test]
fn only_a_merged_root_has_a_statement() {
    let l = worked(FORMAT_V50);
    let s = fold(&l.0);
    assert_eq!(statement(&s, &id("r1")), Err(NoStatement::NotMerged));
    assert_eq!(statement(&s, &id("nope")), Err(NoStatement::Unknown));
    let child = s.items[&id("r1")].children.first().cloned();
    if let Some(c) = child {
        assert_eq!(statement(&s, &c), Err(NoStatement::NotARoot));
    }
}

#[test]
fn a_merge_with_neither_commit_nor_evidence_has_no_statement() {
    let mut l = worked(FORMAT_V50);
    l.0.retain(|(_, r)| r.record.kind() != "check_evidence");
    l.tracker(merged(None));
    assert_eq!(
        statement(&fold(&l.0), &id("r1")),
        Err(NoStatement::NoCommit)
    );
}

#[test]
fn the_merge_commit_needs_the_fiftieth_format_a_merge_and_forty_hex_digits() {
    let mut l = worked(FORMAT_V49);
    l.tracker(merged(Some(MERGE)));
    assert_eq!(
        fold(&l.0).rejections.last().map(|r| r.why),
        Some(Reject::Format)
    );

    let mut l = worked(FORMAT_V50);
    let mut open = snapshot(PR, PrChecks::Green, PrReview::Unreviewed);
    open.merged_as = Some(MERGE.into());
    l.tracker(pr_status("r1", open));
    assert_eq!(
        fold(&l.0).rejections.last().map(|r| r.why),
        Some(Reject::MissingField)
    );
    l.tracker(merged(Some("not-a-commit")));
    assert_eq!(
        fold(&l.0).rejections.last().map(|r| r.why),
        Some(Reject::MissingField)
    );
}
