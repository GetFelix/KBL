//! The login mapping and `/decide` (docs/design/feature-spaces.md#upstream):
//! who may write a mapping, and every check a command passes before it
//! commits. The fold keeps what the log can show; the grant is the tracker's.

use super::*;
use crate::work::{
    DECIDE_MAX_AGE_MS, DecideOutcome, DecideWhy, FORMAT_V30, LOGIN_CHALLENGE_TTL_MS,
    MAX_CHALLENGES_PER_PERSON, MAX_DECIDES_PER_LOGIN, MAX_LOGINS_PER_PERSON, MAX_UNMAPPED_DECIDES,
    Source,
};
use crate::work_fold::{DecideCmd, Verdict, challenge_digest, decide_digest};

const NOW: u64 = 5_000;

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

fn proposal(l: &mut Log, p: u32) {
    l.tracker(WorkRecord::RulingProposed {
        item: id("f1"),
        p,
        title: format!("P{p}"),
        text: format!("body {p}"),
        source: Some(Source::Upstream {
            source: "github".into(),
            repo: "GetFelix/felix".into(),
            issue: "GetFelix/felix#9".into(),
            comment: format!("{}", 100 + p),
            author: "lee".into(),
            url: "https://github.com/GetFelix/felix/issues/9#issuecomment-1".into(),
            digest: crate::artifact::ArtifactId::of(b"x").as_str().to_owned(),
            marked_by: "ana".into(),
        }),
    });
}

fn challenge(l: &mut Log, by: &str, login: &str, code: &str) -> u64 {
    l.push(
        by,
        Actor::Person,
        WorkRecord::LoginChallenge {
            source: "github".into(),
            login: login.into(),
            digest: challenge_digest(code),
        },
    )
}

fn proven(l: &mut Log, person: &str, login: &str) -> u64 {
    l.tracker(WorkRecord::LoginMapped {
        source: "github".into(),
        login: login.into(),
        person: key(person),
        proof: Some("55".into()),
    })
}

/// `lee` maps `leegh` after a challenge, and proposal 1 exists after that.
fn mapped() -> Log {
    let mut l = log();
    challenge(&mut l, "lee", "leegh", "code-1");
    proven(&mut l, "lee", "leegh");
    proposal(&mut l, 1);
    assert_eq!(last(&l), None);
    l
}

fn cmd(comment: &str, login: &str, p: u32, digest: &str) -> DecideCmd {
    DecideCmd {
        item: id("f1"),
        comment: comment.into(),
        login: login.into(),
        p,
        digest: digest.into(),
        created_ms: 1_000,
        edited: false,
    }
}

fn good() -> DecideCmd {
    let d = decide_digest("P1", "body 1");
    cmd("900", "leegh", 1, &d[..16])
}

fn verdict(l: &Log, c: &DecideCmd) -> Verdict {
    fold(&l.0).decide_verdict(c, NOW, |_| true)
}

fn refused(why: DecideWhy) -> Verdict {
    Verdict::Refuse {
        why,
        person: Some(key("lee")),
    }
}

fn run(l: &mut Log, c: &DecideCmd) -> Verdict {
    let v = verdict(l, c);
    write(l, c, &v);
    v
}

/// Writes what the tracker would for a verdict, as it would.
fn write(l: &mut Log, c: &DecideCmd, v: &Verdict) {
    let recs = fold(&l.0).decide_records(c, v);
    for r in recs {
        match &r {
            WorkRecord::DecideHandled { .. } => l.tracker(r),
            _ => l.push("lee", Actor::Person, r),
        };
    }
}

#[test]
fn a_login_is_mapped_only_after_its_owner_proves_it() {
    let mut l = log();
    // The tracker maps nothing it has no challenge for.
    proven(&mut l, "lee", "leegh");
    assert_eq!(last(&l), Some(Reject::NotProven));
    challenge(&mut l, "lee", "leegh", "c");
    // A challenge is one person's: another person's mapping for the same login fails.
    proven(&mut l, "kim", "leegh");
    assert_eq!(last(&l), Some(Reject::NotProven));
    proven(&mut l, "lee", "leegh");
    let s = fold(&l.0);
    assert_eq!(s.login_map("github", "leegh").unwrap().person, key("lee"));
    assert!(s.login_challenges.is_empty());
}

#[test]
fn nobody_but_the_tracker_proves_and_a_person_cannot_pass_a_proof() {
    let mut l = log();
    challenge(&mut l, "lee", "leegh", "c");
    let map = |proof: Option<&str>| WorkRecord::LoginMapped {
        source: "github".into(),
        login: "leegh".into(),
        person: key("lee"),
        proof: proof.map(Into::into),
    };
    // A person's token cannot carry a proof, and an agent or ingest-as-tracker
    // cannot vouch without one.
    l.push("lee", Actor::Person, map(Some("55")));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    l.tracker(map(None));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    l.push("w1", Actor::Agent, map(Some("55")));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    assert!(fold(&l.0).logins.is_empty());
    // The tracker's challenge is refused as well: only a person starts one.
    l.tracker(WorkRecord::LoginChallenge {
        source: "github".into(),
        login: "x".into(),
        digest: challenge_digest("c"),
    });
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    l.push(
        "w1",
        Actor::Agent,
        WorkRecord::LoginUnmapped {
            source: "github".into(),
            login: "leegh".into(),
        },
    );
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
}

#[test]
fn an_admin_vouched_mapping_stands_and_a_login_maps_once() {
    let mut l = log();
    l.push(
        "ops",
        Actor::Person,
        WorkRecord::LoginMapped {
            source: "github".into(),
            login: "leegh".into(),
            person: key("lee"),
            proof: None,
        },
    );
    assert_eq!(last(&l), None);
    let again = |person: &str| WorkRecord::LoginMapped {
        source: "github".into(),
        login: "leegh".into(),
        person: key(person),
        proof: None,
    };
    l.push("ops", Actor::Person, again("kim"));
    assert_eq!(last(&l), Some(Reject::Duplicate));
    challenge(&mut l, "kim", "leegh", "c");
    assert_eq!(last(&l), Some(Reject::Duplicate));
    assert_eq!(fold(&l.0).logins[0].by, key("ops"));
}

#[test]
fn a_mapping_is_revoked_and_the_next_command_is_refused() {
    let mut l = mapped();
    assert!(matches!(verdict(&l, &good()), Verdict::Commit { .. }));
    l.person(WorkRecord::LoginUnmapped {
        source: "github".into(),
        login: "leegh".into(),
    });
    assert!(fold(&l.0).logins.is_empty());
    assert_eq!(
        verdict(&l, &good()),
        Verdict::Refuse {
            why: DecideWhy::Unmapped,
            person: None
        }
    );
    l.person(WorkRecord::LoginUnmapped {
        source: "github".into(),
        login: "leegh".into(),
    });
    assert_eq!(last(&l), Some(Reject::NoChange));
}

#[test]
fn logins_and_challenges_are_bounded_and_spelled_plainly() {
    let mut l = log();
    for i in 0..MAX_CHALLENGES_PER_PERSON {
        challenge(&mut l, "lee", &format!("l{i}"), "c");
    }
    assert_eq!(last(&l), None);
    challenge(&mut l, "lee", "extra", "c");
    assert_eq!(last(&l), Some(Reject::LimitReached));
    // The same login again replaces its challenge and takes no new room.
    let before = fold(&l.0).rejections.len();
    challenge(&mut l, "lee", "l0", "c2");
    assert_eq!(fold(&l.0).rejections.len(), before);
    for bad in ["Lee", "", "a b", "a/b", "é"] {
        challenge(&mut l, "kim", bad, "c");
        assert_eq!(last(&l), Some(Reject::BadSpec), "{bad:?}");
    }
    let mut l = log();
    for i in 0..MAX_LOGINS_PER_PERSON {
        l.person(WorkRecord::LoginMapped {
            source: "github".into(),
            login: format!("l{i}"),
            person: key("lee"),
            proof: None,
        });
    }
    assert_eq!(last(&l), None);
    l.person(WorkRecord::LoginMapped {
        source: "github".into(),
        login: "more".into(),
        person: key("lee"),
        proof: None,
    });
    assert_eq!(last(&l), Some(Reject::LimitReached));
}

#[test]
fn an_old_challenge_proves_nothing() {
    let mut l = log();
    challenge(&mut l, "lee", "leegh", "c");
    let s = fold(&l.0);
    let at = s.login_challenges[0].at_ms;
    assert_eq!(
        s.prove_login("github", "leegh", "c", at + 5, false, at + 10),
        Some(key("lee"))
    );
    let late = at + LOGIN_CHALLENGE_TTL_MS + 1;
    assert_eq!(
        s.prove_login("github", "leegh", "c", at + 5, false, late),
        None
    );
    // A comment older than the challenge, an edited one and a wrong code fail.
    assert_eq!(
        s.prove_login("github", "leegh", "c", at, false, at + 10),
        None
    );
    assert_eq!(
        s.prove_login("github", "leegh", "c", at + 5, true, at + 10),
        None
    );
    assert_eq!(
        s.prove_login("github", "leegh", "d", at + 5, false, at + 10),
        None
    );
    // Another login's comment cannot use the code.
    assert_eq!(
        s.prove_login("github", "other", "c", at + 5, false, at + 10),
        None
    );
}

#[test]
fn a_command_commits_the_proposal_it_names_as_the_mapped_person() {
    let mut l = mapped();
    let c = good();
    assert_eq!(run(&mut l, &c), Verdict::Commit { person: key("lee") });
    assert_eq!(last(&l), None);
    let s = fold(&l.0);
    let f = &s.features[&id("f1")];
    assert_eq!(f.rulings[0].by, key("lee"));
    assert_eq!(f.rulings[0].via.as_deref(), Some("900"));
    assert_eq!(
        f.decides[0].outcome,
        DecideOutcome::Committed {
            ruling: 1,
            person: key("lee")
        }
    );
}

#[test]
fn the_same_comment_acts_once() {
    let mut l = mapped();
    let c = good();
    run(&mut l, &c);
    // A re-sync, a restart that lost ingest's state or a second worker.
    assert_eq!(verdict(&l, &c), Verdict::Seen);
    assert!(fold(&l.0).decide_records(&c, &Verdict::Seen).is_empty());
    // And the fold refuses a second note for the comment even if one is forged.
    l.tracker(WorkRecord::DecideHandled {
        item: id("f1"),
        comment: "900".into(),
        login: "leegh".into(),
        p: 1,
        digest: c.digest.clone(),
        created_ms: 1_000,
        edited: false,
        outcome: DecideOutcome::Refused {
            why: DecideWhy::AlreadyDecided,
            person: Some(key("lee")),
        },
    });
    assert_eq!(last(&l), Some(Reject::Duplicate));
    assert_eq!(fold(&l.0).features[&id("f1")].rulings.len(), 1);
}

#[test]
fn a_command_on_a_decided_proposal_is_a_noted_no_op() {
    let mut l = mapped();
    let c = good();
    run(&mut l, &c);
    let again = DecideCmd {
        comment: "901".into(),
        ..c
    };
    assert_eq!(run(&mut l, &again), refused(DecideWhy::AlreadyDecided));
    assert_eq!(last(&l), None);
    let s = fold(&l.0);
    let f = &s.features[&id("f1")];
    assert_eq!(f.rulings.len(), 1);
    assert_eq!(f.decides.len(), 2);
}

#[test]
fn every_check_refuses_with_its_reason() {
    let l = mapped();
    let g = good();
    let with = |f: &dyn Fn(&mut DecideCmd)| {
        let mut c = g.clone();
        f(&mut c);
        c
    };
    // The digest of other text, too short, or not hex.
    let other = decide_digest("P1", "body 2");
    assert_eq!(
        verdict(&l, &with(&|c| c.digest = other[..16].into())),
        refused(DecideWhy::DigestMismatch)
    );
    assert_eq!(
        verdict(&l, &with(&|c| c.digest = c.digest[..8].into())),
        refused(DecideWhy::DigestMismatch)
    );
    assert_eq!(
        verdict(&l, &with(&|c| c.digest = "zz".repeat(8))),
        refused(DecideWhy::DigestMismatch)
    );
    assert_eq!(
        verdict(&l, &with(&|c| c.edited = true)),
        refused(DecideWhy::EditedCommand)
    );
    assert_eq!(
        verdict(&l, &with(&|c| c.p = 9)),
        refused(DecideWhy::UnknownProposal)
    );
    assert_eq!(
        verdict(&l, &with(&|c| c.p = 0)),
        refused(DecideWhy::BadCommand)
    );
    assert_eq!(
        verdict(&l, &with(&|c| c.digest.clear())),
        refused(DecideWhy::BadCommand)
    );
    // Written before the login was mapped, or before the proposal existed.
    assert_eq!(
        verdict(&l, &with(&|c| c.created_ms = 1)),
        refused(DecideWhy::BeforeMapping)
    );
    let s = fold(&l.0);
    let at = s.features[&id("f1")].proposals[0].at_ms;
    let m = s.logins[0].at_ms;
    assert!(at > m);
    assert_eq!(
        verdict(&l, &with(&|c| c.created_ms = at)),
        refused(DecideWhy::BeforeProposal)
    );
    assert_eq!(
        s.decide_verdict(
            &with(&|c| c.created_ms = 1_000),
            1_000 + DECIDE_MAX_AGE_MS + 1,
            |_| true
        ),
        refused(DecideWhy::TooOld)
    );
    // The grant is the tracker's: a person who lost it, or never had it.
    assert_eq!(
        s.decide_verdict(&g, NOW, |_| false),
        refused(DecideWhy::NotDecider)
    );
    // A login nobody mapped, in any case.
    assert_eq!(
        verdict(&l, &with(&|c| c.login = "mallory".into())),
        Verdict::Refuse {
            why: DecideWhy::Unmapped,
            person: None
        }
    );
}

#[test]
fn an_edited_proposal_source_stops_the_command() {
    let mut l = mapped();
    l.tracker(WorkRecord::ProposalSourceChanged {
        item: id("f1"),
        p: 1,
        change: crate::work::SourceChange::Removed,
    });
    assert_eq!(verdict(&l, &good()), refused(DecideWhy::SourceChanged));
}

#[test]
fn a_command_is_not_valid_with_the_digest_of_an_earlier_text() {
    // The digest binds title and text: a decider who read P1 as "body 1"
    // cannot be made to commit another proposal under the same number.
    let mut l = mapped();
    proposal(&mut l, 2);
    let first = decide_digest("P1", "body 1");
    let mut c = good();
    c.p = 2;
    c.digest = first[..16].into();
    assert_eq!(verdict(&l, &c), refused(DecideWhy::DigestMismatch));
}

#[test]
fn only_the_trackers_actor_writes_a_note_and_it_must_be_backed() {
    let mut l = mapped();
    let c = good();
    let note = |outcome| WorkRecord::DecideHandled {
        item: id("f1"),
        comment: "901".into(),
        login: "leegh".into(),
        p: 1,
        digest: c.digest.clone(),
        created_ms: 1_000,
        edited: false,
        outcome,
    };
    let claim = DecideOutcome::Committed {
        ruling: 1,
        person: key("lee"),
    };
    l.person(note(claim.clone()));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    l.push("w1", Actor::Agent, note(claim.clone()));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    // A tracker note that claims a commit no ruling backs is refused too.
    l.tracker(note(claim));
    assert_eq!(last(&l), Some(Reject::NotProven));
    // A refusal naming the wrong person is.
    l.tracker(note(DecideOutcome::Refused {
        why: DecideWhy::NotDecider,
        person: Some(key("kim")),
    }));
    assert_eq!(last(&l), Some(Reject::NotProven));
    assert!(fold(&l.0).features[&id("f1")].decides.is_empty());
}

#[test]
fn a_ruling_cannot_stand_for_two_commands() {
    let mut l = mapped();
    let c = good();
    run(&mut l, &c);
    let second = DecideCmd {
        comment: "902".into(),
        ..c.clone()
    };
    l.tracker(WorkRecord::DecideHandled {
        item: id("f1"),
        comment: "902".into(),
        login: "leegh".into(),
        p: 1,
        digest: c.digest.clone(),
        created_ms: second.created_ms,
        edited: false,
        outcome: DecideOutcome::Committed {
            ruling: 1,
            person: key("lee"),
        },
    });
    assert_eq!(last(&l), Some(Reject::NotProven));
}

#[test]
fn a_command_note_needs_a_plain_comment_id_and_login() {
    let l = mapped();
    for (comment, login) in [
        ("", "leegh"),
        ("x1", "leegh"),
        ("900", "Leegh"),
        ("900", ""),
    ] {
        let mut l = mapped();
        l.tracker(WorkRecord::DecideHandled {
            item: id("f1"),
            comment: comment.into(),
            login: login.into(),
            p: 1,
            digest: String::new(),
            created_ms: 1_000,
            edited: false,
            outcome: DecideOutcome::Refused {
                why: DecideWhy::Unmapped,
                person: None,
            },
        });
        assert_eq!(last(&l), Some(Reject::BadSpec), "{comment:?} {login:?}");
    }
    drop(l);
}

#[test]
fn notes_are_bounded_per_login_and_for_strangers() {
    let mut l = mapped();
    let c = good();
    // Decide proposal 1, then every later command is a refused note.
    run(&mut l, &c);
    for i in 1..MAX_DECIDES_PER_LOGIN {
        let n = DecideCmd {
            comment: format!("{}", 1000 + i),
            ..c.clone()
        };
        assert!(matches!(run(&mut l, &n), Verdict::Refuse { .. }), "{i}");
    }
    assert_eq!(last(&l), None);
    let over = DecideCmd {
        comment: "2000".into(),
        ..c.clone()
    };
    assert_eq!(verdict(&l, &over), Verdict::Full);
    // Strangers share a smaller room, and a mapped login keeps its own.
    let mut l = mapped();
    for i in 0..MAX_UNMAPPED_DECIDES {
        let n = DecideCmd {
            comment: format!("{}", 3000 + i),
            login: format!("s{i}"),
            ..c.clone()
        };
        let v = run(&mut l, &n);
        assert!(
            matches!(
                v,
                Verdict::Refuse {
                    why: DecideWhy::Unmapped,
                    ..
                }
            ),
            "{i}"
        );
    }
    assert_eq!(last(&l), None);
    let n = DecideCmd {
        comment: "4000".into(),
        login: "late".into(),
        ..c.clone()
    };
    assert_eq!(verdict(&l, &n), Verdict::Full);
    assert!(matches!(verdict(&l, &c), Verdict::Commit { .. }));
}

#[test]
fn a_closed_feature_takes_no_command() {
    let mut l = mapped();
    l.person(WorkRecord::FeatureClosed {
        item: id("f1"),
        reason: "done".into(),
    });
    assert_eq!(verdict(&l, &good()), Verdict::Closed);
}
