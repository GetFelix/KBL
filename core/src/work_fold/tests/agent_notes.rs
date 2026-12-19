//! An agent's proposals and findings on a feature
//! (docs/design/feature-spaces.md#routes): only from the holder of an item
//! under the feature, bounded, and never a decision.

use super::*;
use crate::work::{
    FORMAT_V30, MAX_FINDINGS_PER_AGENT, MAX_OPEN_AGENT_PROPOSALS, MAX_OPEN_PER_AGENT,
    MAX_OPEN_PER_PERSON, MAX_OPEN_PERSON_PROPOSALS, MAX_PROPOSALS, MAX_PROPOSALS_PER_AGENT,
    MAX_PROPOSALS_PER_PERSON, MAX_THREAD_FINDINGS, MAX_THREAD_FINDINGS_PER_ATTEMPT, Source,
    ThreadKind,
};

fn src(agent: &str, item: &str, attempt: u32) -> Source {
    Source::Agent {
        agent: key(agent),
        item: id(item),
        attempt,
    }
}

fn proposal(p: u32, source: Option<Source>) -> WorkRecord {
    WorkRecord::RulingProposed {
        edges: Vec::new(),
        section: None,
        item: id("f1"),
        p,
        title: format!("P{p}"),
        text: format!("proposal {p}"),
        source,
    }
}

fn finding(n: u32, source: Option<Source>) -> WorkRecord {
    note(n, ThreadKind::Finding, source)
}

fn note(n: u32, kind: ThreadKind, source: Option<Source>) -> WorkRecord {
    WorkRecord::ThreadEntry {
        item: id("f1"),
        n,
        entry_kind: kind,
        text: format!("entry {n}"),
        reply_to: None,
        source,
    }
}

fn reject(p: u32) -> WorkRecord {
    WorkRecord::ProposalRejected {
        item: id("f1"),
        p,
        reason: "no".into(),
    }
}

/// Feature `f1` with `agents` items `t1`.. under it, each held by `w1`.. on attempt 1.
fn held(agents: usize) -> Log {
    held_by(agents, |i| format!("w{i}"))
}

/// Like `held`, but one agent `w1` holds every item.
fn held_by_one(items: usize) -> Log {
    held_by(items, |_| "w1".to_string())
}

fn held_by(agents: usize, who: impl Fn(usize) -> String) -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V30 });
    l.person(WorkRecord::FeatureCreated {
        item: id("f1"),
        title: "Retention windows".into(),
        owner: key("ana"),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        upstream: None,
        items: 200,
        max_depth: 4,
    });
    for i in 1..=agents {
        l.person(proposed(
            &format!("t{i}"),
            Some("f1"),
            &format!("k{i}"),
            WorkKind::Test,
        ));
        l.agent(&who(i), claimed(&format!("t{i}"), 1));
    }
    l
}

fn state(l: &Log) -> State {
    fold(&l.0)
}

fn rejected(l: &Log) -> Option<Reject> {
    state(l).rejections.last().map(|r| r.why)
}

fn open_of(l: &Log) -> usize {
    let s = state(l);
    let f = &s.features[&id("f1")];
    f.proposals
        .iter()
        .filter(|p| p.state == ProposalState::Open)
        .count()
}

#[test]
fn the_holder_proposes_and_the_proposal_names_its_source() {
    let mut l = held(1);
    l.agent("w1", proposal(1, Some(src("w1", "t1", 1))));
    assert_eq!(rejected(&l), None);
    let s = state(&l);
    let p = &s.features[&id("f1")].proposals[0];
    assert_eq!((p.by.as_str(), p.state), ("w1", ProposalState::Open));
    assert_eq!(p.source, Some(src("w1", "t1", 1)));
    // A proposal commits nothing.
    assert!(s.features[&id("f1")].rulings.is_empty());
    assert_eq!(s.feature_light(&id("f1")).unwrap().open_proposals, [1]);
}

#[test]
fn a_person_proposal_has_no_source_and_an_agent_proposal_must_have_one() {
    let mut l = held(1);
    l.person(proposal(1, Some(src("w1", "t1", 1))));
    assert_eq!(rejected(&l), Some(Reject::ActorNotAllowed));
    l.agent("w1", proposal(1, None));
    assert_eq!(rejected(&l), Some(Reject::ActorNotAllowed));
    l.person(proposal(1, None));
    assert_eq!(state(&l).features[&id("f1")].proposals.len(), 1);
}

#[test]
fn a_proposal_cannot_speak_for_another_agent_item_or_attempt() {
    let mut l = held(2);
    // Another agent's name in the source.
    l.agent("w2", proposal(1, Some(src("w1", "t1", 1))));
    assert_eq!(rejected(&l), Some(Reject::ActorNotAllowed));
    // An item the writer does not hold.
    l.agent("w2", proposal(1, Some(src("w2", "t1", 1))));
    assert_eq!(rejected(&l), Some(Reject::NotHolder));
    // An attempt it is not on.
    l.agent("w1", proposal(1, Some(src("w1", "t1", 2))));
    assert_eq!(rejected(&l), Some(Reject::NotHolder));
    // An item that does not exist.
    l.agent("w1", proposal(1, Some(src("w1", "nope", 1))));
    assert_eq!(rejected(&l), Some(Reject::UnknownItem));
    assert!(state(&l).features[&id("f1")].proposals.is_empty());
}

#[test]
fn only_an_item_under_the_feature_speaks_for_it() {
    let mut l = held(1);
    l.person(proposed("free", None, "free", WorkKind::Test));
    l.agent("w1", claimed("free", 1));
    l.agent("w1", proposal(1, Some(src("w1", "free", 1))));
    assert_eq!(rejected(&l), Some(Reject::NotAFeature));
    // The feature itself is never held.
    l.agent("w1", proposal(1, Some(src("w1", "f1", 1))));
    assert_eq!(rejected(&l), Some(Reject::NotAFeature));
}

#[test]
fn a_released_claim_no_longer_speaks_but_its_proposal_stays_decidable() {
    let mut l = held(1);
    l.agent("w1", proposal(1, Some(src("w1", "t1", 1))));
    l.agent(
        "w1",
        WorkRecord::Released {
            item: id("t1"),
            attempt: 1,
            reason: None,
            why: None,
            usage: vec![],
            cost_micros: 0,
            floor_micros: 0,
        },
    );
    assert_eq!(rejected(&l), None, "the release folds");
    l.agent("w1", proposal(2, Some(src("w1", "t1", 1))));
    assert_eq!(rejected(&l), Some(Reject::NotHolder));
    // A decider can still turn it down, and the feature is not stuck.
    l.person(reject(1));
    assert_eq!(rejected(&l), Some(Reject::NotHolder));
    assert_eq!(open_of(&l), 0);
}

#[test]
fn an_agent_has_at_most_three_open_and_a_reject_frees_a_slot() {
    let mut l = held(1);
    for p in 1..=MAX_OPEN_PER_AGENT as u32 {
        l.agent("w1", proposal(p, Some(src("w1", "t1", 1))));
    }
    assert_eq!(rejected(&l), None);
    l.agent("w1", proposal(4, Some(src("w1", "t1", 1))));
    assert_eq!(rejected(&l), Some(Reject::LimitReached));
    l.person(reject(1));
    l.agent("w1", proposal(4, Some(src("w1", "t1", 1))));
    assert_eq!(open_of(&l), 3);
    assert_eq!(state(&l).features[&id("f1")].proposals.len(), 4);
}

#[test]
fn all_agents_together_cannot_fill_the_deciders_queue() {
    let agents = MAX_OPEN_AGENT_PROPOSALS / MAX_OPEN_PER_AGENT + 1;
    let mut l = held(agents);
    for i in 1..=agents {
        for _ in 0..MAX_OPEN_PER_AGENT {
            let p = state(&l).features[&id("f1")].proposals.len() as u32 + 1;
            let who = format!("w{i}");
            l.agent(&who, proposal(p, Some(src(&who, &format!("t{i}"), 1))));
        }
    }
    assert_eq!(open_of(&l), MAX_OPEN_AGENT_PROPOSALS);
    assert_eq!(rejected(&l), Some(Reject::LimitReached));
    // A person is not held back by it.
    let p = state(&l).features[&id("f1")].proposals.len() as u32 + 1;
    l.person(proposal(p, None));
    assert_eq!(open_of(&l), MAX_OPEN_AGENT_PROPOSALS + 1);
}

#[test]
fn an_agents_share_holds_after_its_proposals_are_rejected() {
    let mut l = held(1);
    let mut p = 0;
    for _ in 0..MAX_PROPOSALS_PER_AGENT {
        p += 1;
        l.agent("w1", proposal(p, Some(src("w1", "t1", 1))));
        l.person(reject(p));
    }
    assert_eq!(rejected(&l), None);
    l.agent("w1", proposal(p + 1, Some(src("w1", "t1", 1))));
    assert_eq!(rejected(&l), Some(Reject::LimitReached));
    // A person still proposes.
    l.person(proposal(p + 1, None));
    assert_eq!(open_of(&l), 1);
}

#[test]
fn one_agent_at_its_share_does_not_stop_another() {
    let mut l = held(2);
    let mut p = 0;
    for _ in 0..MAX_PROPOSALS_PER_AGENT {
        p += 1;
        l.agent("w1", proposal(p, Some(src("w1", "t1", 1))));
        l.person(reject(p));
    }
    l.agent("w2", proposal(p + 1, Some(src("w2", "t2", 1))));
    assert_eq!(rejected(&l), None);
    assert_eq!(open_of(&l), 1);
}

#[test]
fn a_reject_frees_room_in_the_feature_wide_open_count() {
    let agents = MAX_OPEN_AGENT_PROPOSALS / MAX_OPEN_PER_AGENT + 1;
    let mut l = held(agents);
    for i in 1..agents {
        for _ in 0..MAX_OPEN_PER_AGENT {
            let p = state(&l).features[&id("f1")].proposals.len() as u32 + 1;
            let who = format!("w{i}");
            l.agent(&who, proposal(p, Some(src(&who, &format!("t{i}"), 1))));
        }
    }
    assert_eq!(open_of(&l), MAX_OPEN_AGENT_PROPOSALS);
    let last = format!("w{agents}");
    let s = src(&last, &format!("t{agents}"), 1);
    let p = MAX_OPEN_AGENT_PROPOSALS as u32 + 1;
    l.agent(&last, proposal(p, Some(s.clone())));
    assert_eq!(rejected(&l), Some(Reject::LimitReached));
    l.person(reject(1));
    l.agent(&last, proposal(p, Some(s)));
    assert_eq!(open_of(&l), MAX_OPEN_AGENT_PROPOSALS);
}

#[test]
fn agents_cannot_use_up_the_proposal_list_a_person_may_still_use() {
    // 25 agents at their share fill the list; a person is held back only by the list bound.
    let agents = MAX_PROPOSALS / MAX_PROPOSALS_PER_AGENT;
    let mut l = held(agents);
    let mut p = 0;
    for i in 1..=agents {
        let who = format!("w{i}");
        for _ in 0..MAX_PROPOSALS_PER_AGENT {
            p += 1;
            l.agent(&who, proposal(p, Some(src(&who, &format!("t{i}"), 1))));
            l.person(reject(p));
        }
    }
    assert_eq!(state(&l).features[&id("f1")].proposals.len(), MAX_PROPOSALS);
    assert_eq!(rejected(&l), None);
    let refused = state(&l).rejections.len();
    l.person(proposal(p + 1, None));
    assert_eq!(state(&l).rejections.len(), refused + 1);
    assert_eq!(rejected(&l), Some(Reject::LimitReached));
}

#[test]
fn an_agent_writes_no_other_feature_record() {
    let mut l = held(1);
    let v = state(&l).features[&id("f1")].version;
    l.agent("w1", proposal(1, Some(src("w1", "t1", 1))));
    let others = [
        WorkRecord::RulingCommitted {
            edges: Vec::new(),
            item: id("f1"),
            n: 1,
            title: "D1".into(),
            text: "d".into(),
            supersedes: None,
            from_proposal: None,
            expected_version: v,
            affects: vec![],
        },
        WorkRecord::ProposalAccepted {
            item: id("f1"),
            p: 1,
            ruling: 1,
        },
        reject(1),
        WorkRecord::ThreadResolved {
            item: id("f1"),
            entry: 1,
        },
        WorkRecord::SpecLinked {
            item: id("f1"),
            repo: "o/r".into(),
            path: "p.md".into(),
        },
        WorkRecord::FeatureOwnerSet {
            item: id("f1"),
            owner: key("w1"),
        },
        WorkRecord::FeatureClosed {
            item: id("f1"),
            reason: "x".into(),
        },
        note(1, ThreadKind::Comment, None),
        note(1, ThreadKind::Question, None),
        // A comment dressed as a finding's source.
        note(1, ThreadKind::Comment, Some(src("w1", "t1", 1))),
    ];
    for r in others {
        let kind = r.kind();
        l.agent("w1", r);
        assert_eq!(rejected(&l), Some(Reject::ActorNotAllowed), "{kind}");
    }
    let s = state(&l);
    let f = &s.features[&id("f1")];
    assert!(f.rulings.is_empty() && f.thread.is_empty() && f.closed.is_none());
    assert_eq!(f.proposals[0].state, ProposalState::Open);
    // Ingest has no part in it at this format either.
    l.tracker(proposal(2, Some(src("w1", "t1", 1))));
    assert_eq!(rejected(&l), Some(Reject::ActorNotAllowed));
}

#[test]
fn a_closed_feature_takes_no_agent_proposal_or_finding_and_a_reopen_releases_none() {
    let mut l = held(1);
    l.person(WorkRecord::FeatureClosed {
        item: id("f1"),
        reason: "paused".into(),
    });
    l.agent("w1", proposal(1, Some(src("w1", "t1", 1))));
    assert_eq!(rejected(&l), Some(Reject::FeatureClosed));
    l.agent("w1", finding(1, Some(src("w1", "t1", 1))));
    assert_eq!(rejected(&l), Some(Reject::FeatureClosed));
    l.person(WorkRecord::FeatureReopened {
        item: id("f1"),
        reason: "back".into(),
    });
    let s = state(&l);
    assert!(s.features[&id("f1")].proposals.is_empty());
    assert!(s.features[&id("f1")].thread.is_empty());
}

#[test]
fn an_oversized_agent_proposal_is_refused_whole() {
    let mut l = held(1);
    l.agent(
        "w1",
        WorkRecord::RulingProposed {
            edges: Vec::new(),
            section: None,
            item: id("f1"),
            p: 1,
            title: "t".repeat(121),
            text: "x".into(),
            source: Some(src("w1", "t1", 1)),
        },
    );
    assert_eq!(rejected(&l), Some(Reject::TooLong));
    assert!(state(&l).features[&id("f1")].proposals.is_empty());
}

#[test]
fn a_finding_lands_with_its_source_and_never_holds_the_light() {
    let mut l = held(1);
    l.agent("w1", finding(1, Some(src("w1", "t1", 1))));
    assert_eq!(rejected(&l), None);
    let s = state(&l);
    let n = &s.features[&id("f1")].thread[0];
    assert_eq!(
        (n.kind, n.source.clone()),
        (ThreadKind::Finding, Some(src("w1", "t1", 1)))
    );
    assert!(
        s.feature_light(&id("f1"))
            .unwrap()
            .open_questions
            .is_empty()
    );
    // A decider may resolve it like any entry.
    l.person(WorkRecord::ThreadResolved {
        item: id("f1"),
        entry: 1,
    });
    assert_eq!(rejected(&l), None);
}

#[test]
fn a_person_writes_no_finding_and_a_finding_needs_its_source() {
    let mut l = held(1);
    l.person(finding(1, None));
    assert_eq!(rejected(&l), Some(Reject::ActorNotAllowed));
    l.person(finding(1, Some(src("w1", "t1", 1))));
    assert_eq!(rejected(&l), Some(Reject::ActorNotAllowed));
    l.person(note(1, ThreadKind::Comment, Some(src("w1", "t1", 1))));
    assert_eq!(rejected(&l), Some(Reject::ActorNotAllowed));
    l.agent("w1", finding(1, None));
    assert_eq!(rejected(&l), Some(Reject::ActorNotAllowed));
    l.agent("w1", finding(1, Some(src("w2", "t1", 1))));
    assert_eq!(rejected(&l), Some(Reject::ActorNotAllowed));
    assert!(state(&l).features[&id("f1")].thread.is_empty());
}

#[test]
fn a_finding_answers_no_entry() {
    let mut l = held(1);
    l.person(note(1, ThreadKind::Comment, None));
    let mut r = finding(2, Some(src("w1", "t1", 1)));
    if let WorkRecord::ThreadEntry { reply_to, .. } = &mut r {
        *reply_to = Some(1);
    }
    l.agent("w1", r);
    assert_eq!(rejected(&l), Some(Reject::UnknownEntry));
}

#[test]
fn an_attempt_writes_at_most_five_findings() {
    let mut l = held(1);
    for n in 1..=MAX_THREAD_FINDINGS_PER_ATTEMPT as u32 {
        l.agent("w1", finding(n, Some(src("w1", "t1", 1))));
    }
    assert_eq!(rejected(&l), None);
    let next = MAX_THREAD_FINDINGS_PER_ATTEMPT as u32 + 1;
    l.agent("w1", finding(next, Some(src("w1", "t1", 1))));
    assert_eq!(rejected(&l), Some(Reject::LimitReached));
}

fn resolve(n: u32) -> WorkRecord {
    WorkRecord::ThreadResolved {
        item: id("f1"),
        entry: n,
    }
}

#[test]
fn unresolved_findings_are_capped_feature_wide_and_resolving_frees_room() {
    let items = MAX_THREAD_FINDINGS / MAX_THREAD_FINDINGS_PER_ATTEMPT + 1;
    let mut l = held(items);
    for i in 1..items {
        for _ in 0..MAX_THREAD_FINDINGS_PER_ATTEMPT {
            let n = state(&l).features[&id("f1")].thread.len() as u32 + 1;
            let s = src(&format!("w{i}"), &format!("t{i}"), 1);
            l.agent(&format!("w{i}"), finding(n, Some(s)));
        }
    }
    assert_eq!(
        state(&l).features[&id("f1")].thread.len(),
        MAX_THREAD_FINDINGS
    );
    assert_eq!(rejected(&l), None);
    let last = format!("w{items}");
    let s = src(&last, &format!("t{items}"), 1);
    l.agent(
        &last,
        finding(MAX_THREAD_FINDINGS as u32 + 1, Some(s.clone())),
    );
    assert_eq!(rejected(&l), Some(Reject::LimitReached));
    // A decider resolving one frees the room.
    l.person(resolve(1));
    l.agent(&last, finding(MAX_THREAD_FINDINGS as u32 + 1, Some(s)));
    assert_eq!(
        state(&l).features[&id("f1")].thread.len(),
        MAX_THREAD_FINDINGS + 1
    );
}

#[test]
fn an_agents_finding_share_holds_after_its_findings_are_resolved() {
    let items = MAX_FINDINGS_PER_AGENT / MAX_THREAD_FINDINGS_PER_ATTEMPT + 1;
    let mut l = held_by_one(items);
    let mut n = 0;
    for i in 1..=items - 1 {
        for _ in 0..MAX_THREAD_FINDINGS_PER_ATTEMPT {
            n += 1;
            l.agent("w1", finding(n, Some(src("w1", &format!("t{i}"), 1))));
            l.person(resolve(n));
        }
    }
    assert_eq!(rejected(&l), None);
    l.agent(
        "w1",
        finding(n + 1, Some(src("w1", &format!("t{items}"), 1))),
    );
    assert_eq!(rejected(&l), Some(Reject::LimitReached));
}

#[test]
fn one_agent_at_its_finding_share_does_not_stop_another() {
    let items = MAX_FINDINGS_PER_AGENT / MAX_THREAD_FINDINGS_PER_ATTEMPT;
    let mut l = held_by_one(items);
    l.person(proposed("t99", Some("f1"), "k99", WorkKind::Test));
    l.agent("w2", claimed("t99", 1));
    let mut n = 0;
    for i in 1..=items {
        for _ in 0..MAX_THREAD_FINDINGS_PER_ATTEMPT {
            n += 1;
            l.agent("w1", finding(n, Some(src("w1", &format!("t{i}"), 1))));
        }
    }
    assert_eq!(rejected(&l), None);
    l.agent("w2", finding(n + 1, Some(src("w2", "t99", 1))));
    assert_eq!(rejected(&l), None);
}

#[test]
fn a_person_proposal_serializes_as_before_and_a_source_round_trips() {
    let plain = serde_json::to_string(&proposal(1, None)).unwrap();
    assert!(!plain.contains("source"), "{plain}");
    let with = proposal(1, Some(src("w1", "t1", 1)));
    let json = serde_json::to_string(&with).unwrap();
    assert!(json.contains(r#""source":{"kind":"agent","agent":"w1","item":"t1","attempt":1}"#));
    assert_eq!(serde_json::from_str::<WorkRecord>(&json).unwrap(), with);
    assert_eq!(with.format(), FORMAT_V30);
    assert_eq!(finding(1, None).format(), FORMAT_V30);
}

fn by_person(l: &mut Log, who: &str) {
    let p = state(l).features[&id("f1")].proposals.len() as u32 + 1;
    l.push(who, Actor::Person, proposal(p, None));
}

#[test]
fn a_person_has_at_most_five_open_and_a_reject_frees_a_slot() {
    let mut l = held(0);
    for _ in 0..MAX_OPEN_PER_PERSON {
        by_person(&mut l, "ana");
    }
    assert_eq!(rejected(&l), None);
    by_person(&mut l, "ana");
    assert_eq!(rejected(&l), Some(Reject::LimitReached));
    l.person(reject(1));
    by_person(&mut l, "ana");
    assert_eq!(open_of(&l), MAX_OPEN_PER_PERSON);
    // Another person is not held back by it.
    by_person(&mut l, "ben");
    assert_eq!(open_of(&l), MAX_OPEN_PER_PERSON + 1);
}

#[test]
fn all_people_together_cannot_fill_the_deciders_queue() {
    let people = MAX_OPEN_PERSON_PROPOSALS / MAX_OPEN_PER_PERSON + 1;
    let mut l = held(1);
    for i in 1..=people {
        for _ in 0..MAX_OPEN_PER_PERSON {
            by_person(&mut l, &format!("p{i}"));
        }
    }
    assert_eq!(open_of(&l), MAX_OPEN_PERSON_PROPOSALS);
    assert_eq!(rejected(&l), Some(Reject::LimitReached));
    // An agent is not held back by it.
    let p = state(&l).features[&id("f1")].proposals.len() as u32 + 1;
    l.agent("w1", proposal(p, Some(src("w1", "t1", 1))));
    assert_eq!(open_of(&l), MAX_OPEN_PERSON_PROPOSALS + 1);
}

#[test]
fn a_persons_share_holds_after_its_proposals_are_rejected() {
    let mut l = held(0);
    for p in 1..=MAX_PROPOSALS_PER_PERSON as u32 {
        by_person(&mut l, "ana");
        l.person(reject(p));
    }
    assert_eq!(rejected(&l), None);
    by_person(&mut l, "ana");
    assert_eq!(rejected(&l), Some(Reject::LimitReached));
    by_person(&mut l, "ben");
    assert_eq!(open_of(&l), 1);
}
