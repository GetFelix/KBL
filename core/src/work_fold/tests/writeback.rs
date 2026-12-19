//! The write-back of a committed ruling to the feature's upstream issue: the
//! fold queues it with the commit and only ingest settles it, so a crafted
//! record cannot post, fail or skip one (docs/design/feature-spaces.md#upstream).

use super::*;
use crate::work::{FORMAT_V30, MAX_WRITEBACK_RETRIES};
use crate::work_fold::{WriteBack, WriteBackState};

const URL: &str = "https://github.com/GetFelix/felix/issues/9#issuecomment-1";

fn feature(upstream: Option<&str>) -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V30 });
    l.person(WorkRecord::FeatureCreated {
        item: id("f1"),
        title: "Retention windows".into(),
        owner: key("ana"),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        upstream: upstream.map(Into::into),
        items: 200,
        max_depth: 4,
    });
    l
}

fn commit(n: u32, version: u64) -> WorkRecord {
    WorkRecord::RulingCommitted {
        edges: Vec::new(),
        item: id("f1"),
        n,
        title: format!("D{n}"),
        text: format!("ruling {n}"),
        supersedes: None,
        from_proposal: None,
        expected_version: version,
        affects: vec![],
    }
}

fn posted_at(ruling: u32, url: &str) -> WorkRecord {
    WorkRecord::WritebackPosted {
        item: id("f1"),
        ruling,
        url: url.into(),
    }
}

fn posted(ruling: u32) -> WorkRecord {
    posted_at(ruling, URL)
}

fn failed_why(ruling: u32, why: &str) -> WorkRecord {
    WorkRecord::WritebackFailed {
        item: id("f1"),
        ruling,
        why: why.into(),
    }
}

fn failed(ruling: u32) -> WorkRecord {
    failed_why(ruling, "GitHub answered 403")
}

fn retried(ruling: u32) -> WorkRecord {
    WorkRecord::WritebackRetried {
        item: id("f1"),
        ruling,
    }
}

fn last(l: &Log) -> Option<Reject> {
    fold(&l.0).rejections.last().map(|r| r.why)
}

fn refusals(l: &Log) -> usize {
    fold(&l.0).rejections.len()
}

fn wb(l: &Log, n: u32) -> Option<WriteBack> {
    fold(&l.0).features[&id("f1")]
        .writebacks
        .iter()
        .find(|w| w.ruling == n)
        .cloned()
}

fn committed() -> Log {
    let mut l = feature(Some("GetFelix/felix#9"));
    l.person(commit(1, 1));
    l
}

#[test]
fn a_commit_queues_its_write_back_and_a_feature_with_no_issue_queues_none() {
    let l = committed();
    assert_eq!(last(&l), None);
    assert_eq!(wb(&l, 1).unwrap().state, WriteBackState::Queued);
    let mut none = feature(None);
    none.person(commit(1, 1));
    assert!(fold(&none.0).features[&id("f1")].writebacks.is_empty());
}

#[test]
fn each_ruling_queues_its_own_including_a_superseding_one() {
    let mut l = committed();
    let v = fold(&l.0).features[&id("f1")].version;
    l.person(WorkRecord::RulingCommitted {
        edges: Vec::new(),
        item: id("f1"),
        n: 2,
        title: "D2".into(),
        text: "ruling 2 replaces 1".into(),
        supersedes: Some(1),
        from_proposal: None,
        expected_version: v,
        affects: vec![],
    });
    assert_eq!(last(&l), None);
    let f = &fold(&l.0).features[&id("f1")].writebacks.clone();
    assert_eq!(f.iter().map(|w| w.ruling).collect::<Vec<_>>(), [1, 2]);
    assert!(f.iter().all(|w| w.state == WriteBackState::Queued));
}

#[test]
fn only_ingest_settles_a_write_back() {
    let mut l = committed();
    for rec in [posted(1), failed(1)] {
        l.person(rec.clone());
        assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
        l.agent("w1", rec);
        assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    }
    assert_eq!(wb(&l, 1).unwrap().state, WriteBackState::Queued);
    // Ingest cannot retry: that is a person's call.
    l.tracker(retried(1));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    l.agent("w1", retried(1));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
}

#[test]
fn a_ruling_is_posted_once_whoever_asks_again() {
    let mut l = committed();
    l.tracker(posted(1));
    assert_eq!(refusals(&l), 0);
    let at = wb(&l, 1).unwrap().state;
    assert!(matches!(at, WriteBackState::Posted { .. }));
    // A second worker that found the comment, or a retry after a lost reply.
    l.tracker(posted(1));
    assert_eq!(last(&l), Some(Reject::Duplicate));
    l.tracker(failed(1));
    assert_eq!(last(&l), Some(Reject::NoChange));
    assert_eq!(wb(&l, 1).unwrap().state, at);
}

#[test]
fn a_write_back_names_a_queued_ruling_and_a_web_link() {
    let mut l = committed();
    l.tracker(posted(2));
    assert_eq!(last(&l), Some(Reject::UnknownEntry));
    for url in ["javascript:alert(1)", "ftp://x/y"] {
        l.tracker(posted_at(1, url));
        assert_eq!(last(&l), Some(Reject::BadSpec), "{url}");
    }
    l.tracker(posted_at(1, &format!("https://x/{}", "a".repeat(600))));
    assert_eq!(last(&l), Some(Reject::TooLong));
    l.tracker(failed_why(1, ""));
    assert_eq!(last(&l), Some(Reject::MissingField));
    assert_eq!(wb(&l, 1).unwrap().state, WriteBackState::Queued);
}

#[test]
fn a_failed_write_back_waits_for_a_person_and_is_bounded() {
    let mut l = committed();
    l.person(retried(1));
    assert_eq!(last(&l), Some(Reject::NoChange));
    let base = refusals(&l);
    for round in 1..=MAX_WRITEBACK_RETRIES {
        l.tracker(failed(1));
        assert!(matches!(
            wb(&l, 1).unwrap().state,
            WriteBackState::Failed { .. }
        ));
        l.person(retried(1));
        assert_eq!(refusals(&l), base, "retry {round}");
        assert_eq!(wb(&l, 1).unwrap().state, WriteBackState::Queued);
    }
    l.tracker(failed(1));
    l.person(retried(1));
    assert_eq!(last(&l), Some(Reject::LimitReached));
    assert!(matches!(
        wb(&l, 1).unwrap().state,
        WriteBackState::Failed { .. }
    ));
}

#[test]
fn a_failed_write_back_can_still_be_found_posted() {
    let mut l = committed();
    l.tracker(failed(1));
    l.tracker(posted(1));
    assert_eq!(refusals(&l), 0);
    assert!(matches!(
        wb(&l, 1).unwrap().state,
        WriteBackState::Posted { .. }
    ));
}

#[test]
fn a_stuck_write_back_never_changes_the_light() {
    let mut l = committed();
    let queued = fold(&l.0).feature_light(&id("f1")).unwrap();
    l.tracker(failed(1));
    assert_eq!(fold(&l.0).feature_light(&id("f1")).unwrap(), queued);
}

#[test]
fn a_closed_feature_takes_no_write_back_record() {
    let mut l = committed();
    l.person(WorkRecord::FeatureClosed {
        item: id("f1"),
        reason: "shipped".into(),
    });
    l.tracker(posted(1));
    assert_eq!(last(&l), Some(Reject::FeatureClosed));
    assert_eq!(wb(&l, 1).unwrap().state, WriteBackState::Queued);
}
