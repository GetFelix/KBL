//! What ingest may write on a feature (docs/design/feature-spaces.md#upstream):
//! upstream proposals, the spec copy and the changed-source flag, and nothing
//! that rules. The fold checks it, so a crafted record cannot skip the route.

use super::*;
use crate::artifact::ArtifactId;
use crate::work::{
    FORMAT_V30, MAX_OPEN_AGENT_PROPOSALS, MAX_OPEN_PER_AGENT, MAX_OPEN_UPSTREAM_PROPOSALS,
    MAX_UPSTREAM_PROPOSALS_PER_MARKER, Source, SourceChange,
};

const COMMIT: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";
const OTHER: &str = "8d2f0b5c3e4a516273849506b7c8d9e0f1a2b3c4";

fn digest(body: &str) -> String {
    ArtifactId::of(body.as_bytes()).as_str().to_owned()
}

fn upstream(comment: u64) -> Source {
    Source::Upstream {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        issue: "GetFelix/felix#9".into(),
        comment: comment.to_string(),
        author: "lee".into(),
        url: format!("https://github.com/GetFelix/felix/issues/9#issuecomment-{comment}"),
        digest: digest(&format!("body {comment}")),
        marked_by: "ana".into(),
    }
}

fn proposal(p: u32, source: Option<Source>) -> WorkRecord {
    WorkRecord::RulingProposed {
        edges: Vec::new(),
        section: None,
        item: id("f1"),
        p,
        title: format!("P{p}"),
        text: format!("body {p}"),
        source,
    }
}

/// Feature `f1` on `github` / `GetFelix/felix` whose upstream issue is `GetFelix/felix#9`.
fn log() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V30 });
    l.person(WorkRecord::FeatureCreated {
        item: id("f1"),
        title: "Retention windows".into(),
        owner: key("ana"),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        upstream: Some("GetFelix/felix#9".into()),
        items: 200,
        max_depth: 4,
    });
    l
}

fn last(l: &Log) -> Option<Reject> {
    fold(&l.0).rejections.last().map(|r| r.why)
}

fn proposals(l: &Log) -> usize {
    fold(&l.0).features[&id("f1")].proposals.len()
}

fn published(l: &mut Log) {
    l.person(WorkRecord::SpecLinked {
        item: id("f1"),
        repo: "GetFelix/felix".into(),
        path: "docs/design/retention.md".into(),
    });
    l.person(WorkRecord::SpecPublished {
        item: id("f1"),
        commit: COMMIT.into(),
        covers: vec![],
        resplit: false,
    });
}

fn fetched(commit: &str, body: &str) -> WorkRecord {
    WorkRecord::SpecFetched {
        item: id("f1"),
        commit: commit.into(),
        digest: digest(body),
    }
}

fn changed(p: u32, change: SourceChange) -> WorkRecord {
    WorkRecord::ProposalSourceChanged {
        item: id("f1"),
        p,
        change,
    }
}

#[test]
fn ingest_proposes_from_the_named_issue_and_the_proposal_keeps_its_source() {
    let mut l = log();
    l.tracker(proposal(1, Some(upstream(1))));
    assert_eq!(last(&l), None);
    let s = fold(&l.0);
    let p = &s.features[&id("f1")].proposals[0];
    assert_eq!(p.source, Some(upstream(1)));
    assert_eq!(p.state, ProposalState::Open);
    // A proposal commits nothing.
    assert!(s.features[&id("f1")].rulings.is_empty());
}

#[test]
fn only_ingest_writes_an_upstream_source() {
    let mut l = log();
    // A person who sends the upstream shape through a record route.
    l.person(proposal(1, Some(upstream(1))));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    // An agent, even one that holds nothing, cannot claim to be upstream.
    l.agent("w1", proposal(1, Some(upstream(1))));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    // Ingest cannot speak as an agent or as a person (no source).
    let agent = Source::Agent {
        agent: key("w1"),
        item: id("t1"),
        attempt: 1,
    };
    l.tracker(proposal(1, Some(agent)));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    l.tracker(proposal(1, None));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    assert_eq!(proposals(&l), 0);
}

#[test]
fn ingest_writes_no_ruling_acceptance_rejection_or_close() {
    let mut l = log();
    l.tracker(proposal(1, Some(upstream(1))));
    let item = || id("f1");
    let attempts = [
        WorkRecord::RulingCommitted {
            edges: Vec::new(),
            item: item(),
            n: 1,
            title: "D1".into(),
            text: "ruling".into(),
            supersedes: None,
            from_proposal: None,
            expected_version: 1,
            affects: vec![],
        },
        WorkRecord::ProposalAccepted {
            item: item(),
            p: 1,
            ruling: 1,
        },
        WorkRecord::ProposalRejected {
            item: item(),
            p: 1,
            reason: "no".into(),
        },
        WorkRecord::SpecPublished {
            item: item(),
            commit: COMMIT.into(),
            covers: vec![],
            resplit: false,
        },
        WorkRecord::FeatureClosed {
            item: item(),
            reason: "done".into(),
        },
        WorkRecord::FeatureOwnerSet {
            item: item(),
            owner: key("ingest"),
        },
    ];
    for rec in attempts {
        let kind = rec.kind();
        l.tracker(rec);
        assert_eq!(last(&l), Some(Reject::ActorNotAllowed), "{kind}");
    }
    let s = fold(&l.0);
    let f = &s.features[&id("f1")];
    assert!(f.rulings.is_empty() && f.closed.is_none() && f.published.is_empty());
    assert_eq!(f.proposals[0].state, ProposalState::Open);
}

#[test]
fn a_proposal_must_name_the_features_own_source_repo_and_issue() {
    let mut l = log();
    let edits: [fn(&mut Source); 3] = [
        |s| {
            if let Source::Upstream { source, .. } = s {
                *source = "gitlab".into();
            }
        },
        |s| {
            if let Source::Upstream { repo, .. } = s {
                *repo = "GetFelix/other".into();
            }
        },
        |s| {
            if let Source::Upstream { issue, .. } = s {
                *issue = "GetFelix/felix#10".into();
            }
        },
    ];
    for edit in edits {
        let mut src = upstream(1);
        edit(&mut src);
        l.tracker(proposal(1, Some(src)));
        assert_eq!(last(&l), Some(Reject::BadSpec));
    }
    assert_eq!(proposals(&l), 0);
}

#[test]
fn a_feature_with_no_upstream_issue_takes_no_upstream_proposal() {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V30 });
    l.person(WorkRecord::FeatureCreated {
        item: id("f1"),
        title: "x".into(),
        owner: key("ana"),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        upstream: None,
        items: 20,
        max_depth: 4,
    });
    l.tracker(proposal(1, Some(upstream(1))));
    assert_eq!(last(&l), Some(Reject::BadSpec));
}

#[test]
fn a_comment_is_proposed_once_even_after_it_was_decided() {
    let mut l = log();
    l.tracker(proposal(1, Some(upstream(7))));
    l.tracker(proposal(2, Some(upstream(7))));
    assert_eq!(last(&l), Some(Reject::Duplicate));
    l.person(WorkRecord::ProposalRejected {
        item: id("f1"),
        p: 1,
        reason: "no".into(),
    });
    // The next sync lists the same comment again.
    l.tracker(proposal(2, Some(upstream(7))));
    assert_eq!(last(&l), Some(Reject::Duplicate));
    assert_eq!(proposals(&l), 1);
}

#[test]
fn upstream_fields_are_bounded_and_the_link_is_a_web_link() {
    let mut l = log();
    let long = "x".repeat(300);
    type Edit = (fn(&mut Source, &str), Reject);
    let edits: [Edit; 4] = [
        (
            |s, v| {
                if let Source::Upstream { author, .. } = s {
                    *author = v.into();
                }
            },
            Reject::TooLong,
        ),
        (
            |s, v| {
                if let Source::Upstream { url, .. } = s {
                    *url = format!("https://github.com/{v}");
                }
            },
            Reject::TooLong,
        ),
        (
            |s, _| {
                if let Source::Upstream { url, .. } = s {
                    *url = "javascript:alert(1)".into();
                }
            },
            Reject::BadSpec,
        ),
        (
            |s, _| {
                if let Source::Upstream { digest, .. } = s {
                    *digest = "not-a-digest".into();
                }
            },
            Reject::BadSpec,
        ),
    ];
    let big = "y".repeat(600);
    for (i, (edit, want)) in edits.iter().enumerate() {
        let mut src = upstream(1);
        edit(&mut src, if i == 1 { &big } else { &long });
        l.tracker(proposal(1, Some(src)));
        assert_eq!(last(&l), Some(*want), "case {i}");
    }
    assert_eq!(proposals(&l), 0);
}

#[test]
fn open_upstream_proposals_are_capped_and_deciding_frees_room() {
    let mut l = log();
    let cap = MAX_OPEN_UPSTREAM_PROPOSALS as u32;
    for c in 1..=cap {
        l.tracker(proposal(c, Some(upstream(u64::from(c)))));
        assert_eq!(last(&l), None);
    }
    l.tracker(proposal(cap + 1, Some(upstream(99))));
    assert_eq!(last(&l), Some(Reject::LimitReached));
    l.person(WorkRecord::ProposalRejected {
        item: id("f1"),
        p: 1,
        reason: "no".into(),
    });
    l.tracker(proposal(cap + 1, Some(upstream(99))));
    assert_eq!(proposals(&l), cap as usize + 1);
}

fn marked_by(comment: u64, who: &str) -> Source {
    let mut src = upstream(comment);
    if let Source::Upstream { marked_by, .. } = &mut src {
        *marked_by = who.into();
    }
    src
}

#[test]
fn one_writers_lifetime_share_is_capped_and_decided_ones_still_count() {
    let mut l = log();
    // Decided ones free the open count, not the writer's share.
    for c in 1..=MAX_UPSTREAM_PROPOSALS_PER_MARKER as u32 {
        l.tracker(proposal(c, Some(marked_by(u64::from(c), "ana"))));
        assert_eq!(last(&l), None, "proposal {c}");
        l.person(WorkRecord::ProposalRejected {
            item: id("f1"),
            p: c,
            reason: "no".into(),
        });
    }
    let next = MAX_UPSTREAM_PROPOSALS_PER_MARKER as u32 + 1;
    l.tracker(proposal(next, Some(marked_by(5000, "ana"))));
    assert_eq!(last(&l), Some(Reject::LimitReached));
    // Another writer's marks are not stopped by it.
    l.tracker(proposal(next, Some(marked_by(5001, "bo"))));
    assert_eq!(proposals(&l), MAX_UPSTREAM_PROPOSALS_PER_MARKER + 1);
}

#[test]
fn rejections_free_open_room_beyond_the_old_lifetime_cap() {
    let mut l = log();
    // Two writers, each below their share, together past the old lifetime cap
    // of 50, with the open room freed each time.
    for c in 1..=40u32 {
        let who = if c % 2 == 0 { "ana" } else { "bo" };
        l.tracker(proposal(c, Some(marked_by(u64::from(c), who))));
        assert_eq!(last(&l), None, "proposal {c}");
        l.person(WorkRecord::ProposalRejected {
            item: id("f1"),
            p: c,
            reason: "no".into(),
        });
    }
    assert_eq!(proposals(&l), 40);
}

#[test]
fn upstream_proposals_do_not_count_against_the_agents_caps() {
    let mut l = log();
    for c in 1..=MAX_OPEN_UPSTREAM_PROPOSALS as u32 {
        l.tracker(proposal(c, Some(upstream(u64::from(c)))));
    }
    // Ten agents fill the agents' whole open room. Upstream's ten sit beside
    // it and take none of it.
    let agents = MAX_OPEN_AGENT_PROPOSALS / MAX_OPEN_PER_AGENT;
    let mut p = MAX_OPEN_UPSTREAM_PROPOSALS as u32;
    for i in 1..=agents {
        l.person(proposed(
            &format!("t{i}"),
            Some("f1"),
            &format!("k{i}"),
            WorkKind::Test,
        ));
        l.agent(&format!("w{i}"), claimed(&format!("t{i}"), 1));
        for _ in 0..MAX_OPEN_PER_AGENT {
            p += 1;
            let src = Source::Agent {
                agent: key(&format!("w{i}")),
                item: id(&format!("t{i}")),
                attempt: 1,
            };
            l.agent(&format!("w{i}"), proposal(p, Some(src)));
        }
    }
    assert!(fold(&l.0).rejections.is_empty());
    assert_eq!(
        proposals(&l),
        MAX_OPEN_UPSTREAM_PROPOSALS + MAX_OPEN_AGENT_PROPOSALS
    );
}

#[test]
fn a_closed_feature_takes_no_upstream_proposal() {
    let mut l = log();
    l.person(WorkRecord::FeatureClosed {
        item: id("f1"),
        reason: "done".into(),
    });
    l.tracker(proposal(1, Some(upstream(1))));
    assert_eq!(last(&l), Some(Reject::FeatureClosed));
    assert_eq!(proposals(&l), 0);
}

#[test]
fn the_spec_copy_is_recorded_once_for_a_published_commit() {
    let mut l = log();
    published(&mut l);
    l.tracker(fetched(COMMIT, "spec text"));
    assert_eq!(last(&l), None);
    let s = fold(&l.0);
    assert_eq!(
        s.features[&id("f1")].published[0].digest,
        Some(digest("spec text"))
    );
    // The same copy again is no change, and another copy cannot replace it.
    l.tracker(fetched(COMMIT, "spec text"));
    assert_eq!(last(&l), Some(Reject::NoChange));
    l.tracker(fetched(COMMIT, "other text"));
    assert_eq!(last(&l), Some(Reject::Duplicate));
}

#[test]
fn a_spec_copy_needs_a_published_commit_a_real_digest_and_ingest() {
    let mut l = log();
    published(&mut l);
    l.tracker(fetched(OTHER, "x"));
    assert_eq!(last(&l), Some(Reject::BadSpec));
    l.tracker(WorkRecord::SpecFetched {
        item: id("f1"),
        commit: COMMIT.into(),
        digest: "b-short".into(),
    });
    assert_eq!(last(&l), Some(Reject::BadSpec));
    // A person cannot attach a digest to a commit they published.
    l.person(fetched(COMMIT, "x"));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    l.agent("w1", fetched(COMMIT, "x"));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    assert_eq!(fold(&l.0).features[&id("f1")].published[0].digest, None);
}

#[test]
fn a_spec_copy_on_a_closed_feature_or_a_non_feature_is_refused() {
    let mut l = log();
    published(&mut l);
    l.person(WorkRecord::FeatureClosed {
        item: id("f1"),
        reason: "done".into(),
    });
    l.tracker(fetched(COMMIT, "x"));
    assert_eq!(last(&l), Some(Reject::FeatureClosed));
    l.tracker(WorkRecord::SpecFetched {
        item: id("nope"),
        commit: COMMIT.into(),
        digest: digest("x"),
    });
    assert_eq!(last(&l), Some(Reject::NotAFeature));
}

#[test]
fn an_edited_or_deleted_comment_flags_the_proposal_and_keeps_its_text() {
    let mut l = log();
    l.tracker(proposal(1, Some(upstream(1))));
    let edited = SourceChange::Edited {
        digest: digest("new body"),
    };
    l.tracker(changed(1, edited.clone()));
    assert_eq!(last(&l), None);
    let s = fold(&l.0);
    let p = &s.features[&id("f1")].proposals[0];
    assert_eq!(p.source_change, Some(edited.clone()));
    assert_eq!(p.text, "body 1");
    l.tracker(changed(1, edited));
    assert_eq!(last(&l), Some(Reject::NoChange));
    l.tracker(changed(1, SourceChange::Removed));
    assert_eq!(
        fold(&l.0).features[&id("f1")].proposals[0].source_change,
        Some(SourceChange::Removed)
    );
}

#[test]
fn an_edit_back_to_the_original_clears_the_flag() {
    let mut l = log();
    l.tracker(proposal(1, Some(upstream(1))));
    // Nothing to clear yet.
    l.tracker(changed(
        1,
        SourceChange::Edited {
            digest: digest("body 1"),
        },
    ));
    assert_eq!(last(&l), Some(Reject::NoChange));
    l.tracker(changed(1, SourceChange::Removed));
    l.tracker(changed(
        1,
        SourceChange::Edited {
            digest: digest("body 1"),
        },
    ));
    // Still the one refusal above: the edit back was taken.
    assert_eq!(fold(&l.0).rejections.len(), 1);
    assert_eq!(
        fold(&l.0).features[&id("f1")].proposals[0].source_change,
        None
    );
}

#[test]
fn a_change_flag_is_ingests_and_only_for_an_open_upstream_proposal() {
    let mut l = log();
    l.tracker(proposal(1, Some(upstream(1))));
    l.person(proposal(2, None));
    let flag = SourceChange::Removed;
    l.person(changed(1, flag.clone()));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    l.agent("w1", changed(1, flag.clone()));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    // A person's proposal has no comment behind it.
    l.tracker(changed(2, flag.clone()));
    assert_eq!(last(&l), Some(Reject::NotAProposal));
    l.tracker(changed(9, flag.clone()));
    assert_eq!(last(&l), Some(Reject::UnknownEntry));
    // After a decision an edit changes nothing.
    l.person(WorkRecord::ProposalRejected {
        item: id("f1"),
        p: 1,
        reason: "no".into(),
    });
    l.tracker(changed(1, flag));
    assert_eq!(last(&l), Some(Reject::ProposalClosed));
}
