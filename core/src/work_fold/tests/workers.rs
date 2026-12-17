//! Delegated workers: a supervisor registers worker names that act for it
//! (format 21).

use super::*;
use crate::work::FORMAT_V21;

const HASH_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HASH_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const HASH_SUP: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

fn started(worker: &str, hash: &str) -> WorkRecord {
    WorkRecord::WorkerStarted {
        worker: key(worker),
        token_sha256: hash.into(),
        supervisor_token_sha256: HASH_SUP.into(),
        vendor: Some("fake".into()),
        profile: Some("fake".into()),
        model: Some("small".into()),
        project: None,
        environment: None,
    }
}

fn stopped(worker: &str) -> WorkRecord {
    WorkRecord::WorkerStopped {
        worker: key(worker),
    }
}

/// `by` acting for `sup`, as the tracker writes a worker's record.
fn as_worker(l: &mut Log, by: &str, sup: &str, record: WorkRecord) -> u64 {
    let offset = l.0.len() as u64;
    let rec =
        WorkLogged::new(offset * 10, key(by), Actor::Agent, record).with_supervisor(Some(key(sup)));
    l.0.push((offset, rec));
    offset
}

fn raised() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V21 });
    l.tracker(imported("r1"));
    l.person(WorkRecord::Accepted {
        item: id("r1"),
        tier: None,
        triage_skipped: None,
        admitted_by: None,
    });
    l
}

#[test]
fn a_worker_record_needs_format_21_and_the_raise() {
    let mut l = Log::default();
    l.agent("sup", started("sup-w1", HASH_A));
    assert_eq!(last_rejection(&l), Some(Reject::Format));
    let rec = WorkLogged::new(0, key("sup-w1"), Actor::Agent, claimed("r1", 1))
        .with_supervisor(Some(key("sup")));
    assert_eq!(rec.v, FORMAT_V21);
    // A record that names a supervisor but claims an older format is refused.
    let mut l = raised();
    let mut old = rec.clone();
    old.v = 19;
    l.0.push((3, old));
    assert_eq!(last_rejection(&l), Some(Reject::Format));
}

#[test]
fn a_worker_claims_and_its_records_name_the_supervisor() {
    let mut l = raised();
    l.agent("sup", started("sup-w1", HASH_A));
    as_worker(&mut l, "sup-w1", "sup", claimed("r1", 1));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.workers[&key("sup-w1")].supervisor, key("sup"));
    assert_eq!(s.worker_by_token(HASH_A).unwrap().0, &key("sup-w1"));
    assert_eq!(s.live_workers(&key("sup")).count(), 1);
}

#[test]
fn a_worker_cannot_write_without_its_supervisor_or_for_another() {
    let mut l = raised();
    l.agent("sup", started("sup-w1", HASH_A));
    l.agent("sup-w1", claimed("r1", 1));
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    as_worker(&mut l, "sup-w1", "other", claimed("r1", 1));
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    // A name nobody registered cannot act for anyone.
    as_worker(&mut l, "sup-w9", "sup", claimed("r1", 1));
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
}

#[test]
fn workers_cannot_supervise_and_names_belong_to_their_supervisor() {
    let mut l = raised();
    l.agent("sup", started("sup-w1", HASH_A));
    as_worker(&mut l, "sup-w1", "sup", started("sup-w1-x", HASH_B));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    l.agent("sup", started("other-w1", HASH_B));
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    l.agent("sup", started("sup-", HASH_B));
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    l.agent("sup", started("sup-w2", "not-a-hash"));
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    l.agent("sup", started("sup-w2", HASH_A));
    assert_eq!(last_rejection(&l), Some(Reject::Duplicate));
    l.person(started("sup-w2", HASH_B));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
}

#[test]
fn a_stopped_worker_is_done_for_good() {
    let mut l = raised();
    l.agent("sup", started("sup-w1", HASH_A));
    l.agent("other", stopped("sup-w1"));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    l.agent("sup", stopped("sup-w1"));
    let s = fold(&l.0);
    assert!(s.worker_by_token(HASH_A).is_none());
    assert_eq!(s.live_workers(&key("sup")).count(), 0);
    as_worker(&mut l, "sup-w1", "sup", claimed("r1", 1));
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    // The name is never reused.
    l.agent("sup", started("sup-w1", HASH_B));
    assert_eq!(last_rejection(&l), Some(Reject::Duplicate));
    l.agent("sup", stopped("sup-w1"));
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    // A person may stop any worker.
    l.agent("sup", started("sup-w2", HASH_B));
    l.person(stopped("sup-w2"));
    assert_eq!(fold(&l.0).live_workers(&key("sup")).count(), 0);
}

#[test]
fn a_supervisor_has_at_most_the_fold_cap_of_live_workers() {
    let mut l = raised();
    for n in 0..crate::work::MAX_WORKERS_PER_SUPERVISOR {
        l.agent("sup", started(&format!("sup-w{n}"), &format!("{n:064x}")));
    }
    assert!(fold(&l.0).rejections.is_empty());
    l.agent("sup", started("sup-wx", HASH_A));
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    l.agent("sup", stopped("sup-w0"));
    l.agent("sup", started("sup-wx", HASH_A));
    assert_eq!(fold(&l.0).rejections.len(), 1);
}

fn note(item: &str) -> WorkRecord {
    WorkRecord::Progress {
        item: id(item),
        attempt: 1,
        note: text("on it"),
        branch: None,
        pr: None,
    }
}

#[test]
fn a_worker_name_is_split_at_its_first_dash_and_belongs_to_one_supervisor() {
    let mut l = raised();
    // `sup_x-w1` is a worker of `sup_x`, never of `sup`.
    l.agent("sup", started("sup_x-w1", HASH_A));
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    l.agent("sup", started("sup-w1-x", HASH_A));
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    l.agent("sup", started("sup_w1", HASH_A));
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    let mut bad_sup = started("sup-w1", HASH_A);
    if let WorkRecord::WorkerStarted {
        supervisor_token_sha256,
        ..
    } = &mut bad_sup
    {
        *supervisor_token_sha256 = "nope".into();
    }
    l.agent("sup", bad_sup);
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    l.agent("sup", started("sup-w1", HASH_A));
    let s = fold(&l.0);
    assert_eq!(s.rejections.len(), 4, "{:?}", s.rejections);
    assert_eq!(s.workers[&key("sup-w1")].supervisor_token_sha256, HASH_SUP);
}

#[test]
fn no_agent_writes_under_a_worker_name_before_or_after_the_worker() {
    // Agent first: an agent record under a worker-shaped name is refused.
    let mut l = raised();
    l.agent("sup-w1", claimed("r1", 1));
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    // Worker first: the name is the worker's, and only it writes under it.
    l.agent("sup", started("sup-w1", HASH_A));
    l.agent("sup-w1", claimed("r1", 1));
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    // Stopped, then the name comes back as an agent or a worker: refused both ways.
    l.agent("sup", stopped("sup-w1"));
    l.agent("sup-w1", claimed("r1", 1));
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    l.agent("sup", started("sup-w1", HASH_B));
    assert_eq!(last_rejection(&l), Some(Reject::Duplicate));
    assert_eq!(fold(&l.0).rejections.len(), 4);
}

#[test]
fn a_workers_hold_is_its_own() {
    let mut l = raised();
    l.agent("sup", started("sup-w1", HASH_A));
    l.agent("sup", started("sup-w2", HASH_B));
    as_worker(&mut l, "sup-w1", "sup", claimed("r1", 1));
    let clean = fold(&l.0).rejections.len();
    // Neither the supervisor nor a sibling worker acts on the worker's hold.
    l.agent("sup", note("r1"));
    as_worker(&mut l, "sup-w2", "sup", note("r1"));
    let s = fold(&l.0);
    assert_eq!(s.rejections.len(), clean + 2, "{:?}", s.rejections);
    assert_eq!(s.items[&id("r1")].hold.as_ref().unwrap().by, key("sup-w1"));
}

fn release(reason: &str) -> WorkRecord {
    WorkRecord::Released {
        item: id("r1"),
        attempt: 1,
        reason: Some(reason.into()),
        why: None,
        cost_micros: 0,
        usage: vec![],
        floor_micros: 0,
    }
}

#[test]
fn a_hold_released_because_the_supervisor_went_away_costs_no_try() {
    let tries = |reason: &str| {
        let mut l = raised();
        l.agent("sup", started("sup-w1", HASH_A));
        as_worker(&mut l, "sup-w1", "sup", claimed("r1", 1));
        l.tracker(stopped("sup-w1"));
        l.tracker(release(reason));
        let s = fold(&l.0);
        assert!(s.rejections.is_empty(), "{:?}", s.rejections);
        let it = &s.items[&id("r1")];
        assert!(it.hold.is_none());
        assert!(s.worker_by_token(HASH_A).is_none());
        it.paths[0].tries
    };
    assert_eq!(tries(crate::work::SUPERVISOR_GONE), 0);
    assert_eq!(tries("revoked"), 1);
    // Only a stopped worker's hold gets the try back.
    let mut l = raised();
    l.agent("sup", started("sup-w1", HASH_A));
    as_worker(&mut l, "sup-w1", "sup", claimed("r1", 1));
    l.tracker(release(crate::work::SUPERVISOR_GONE));
    assert_eq!(fold(&l.0).items[&id("r1")].paths[0].tries, 1);
}

fn raised_to(v: u32) -> Log {
    let mut l = raised();
    l.person(WorkRecord::FormatRaised { to: v });
    l
}

#[test]
fn a_worker_that_finishes_is_ended_like_a_stop_and_needs_format_24() {
    let mut l = raised();
    l.agent("sup", started("sup-w1", HASH_A));
    as_worker(&mut l, "sup-w1", "sup", WorkRecord::WorkerFinished);
    assert_eq!(last_rejection(&l), Some(Reject::Format));

    let mut l = raised_to(crate::work::FORMAT_V24);
    l.agent("sup", started("sup-w1", HASH_A));
    as_worker(&mut l, "sup-w1", "sup", claimed("r1", 1));
    as_worker(&mut l, "sup-w1", "sup", WorkRecord::WorkerFinished);
    l.tracker(release(crate::work::SUPERVISOR_GONE));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let w = &s.workers[&key("sup-w1")];
    assert!(w.finished && w.stopped_ms.is_some());
    assert!(s.worker_by_token(HASH_A).is_none());
    assert_eq!(s.live_workers(&key("sup")).count(), 0);
    assert_eq!(s.items[&id("r1")].paths[0].tries, 0);
    // It is over: a second finish, a stop and any further write are refused.
    let mut again = l.0.clone();
    for rec in [WorkRecord::WorkerFinished, claimed("r1", 1)] {
        let mut m = Log(again.clone());
        as_worker(&mut m, "sup-w1", "sup", rec);
        assert_eq!(last_rejection(&m), Some(Reject::BadWorker));
    }
    let mut m = Log(std::mem::take(&mut again));
    m.agent("sup", stopped("sup-w1"));
    assert_eq!(last_rejection(&m), Some(Reject::BadWorker));
}

#[test]
fn only_a_worker_writes_its_own_finish() {
    let at = |build: fn(&mut Log)| {
        let mut l = raised_to(crate::work::FORMAT_V24);
        l.agent("sup", started("sup-w1", HASH_A));
        build(&mut l);
        (
            last_rejection(&l),
            fold(&l.0).workers[&key("sup-w1")].finished,
        )
    };
    // The supervisor, a person and the tracker cannot say a worker finished.
    for build in [
        (|l: &mut Log| _ = l.agent("sup", WorkRecord::WorkerFinished)) as fn(&mut Log),
        |l| _ = l.person(WorkRecord::WorkerFinished),
        |l| _ = l.tracker(WorkRecord::WorkerFinished),
    ] {
        let (why, finished) = at(build);
        assert!(why.is_some() && !finished);
    }
    // A person whose key is the worker's name cannot finish it either.
    let mut l = raised_to(crate::work::FORMAT_V24);
    l.agent("sup", started("sup-w1", HASH_A));
    let at = l.0.len() as u64;
    let rec = WorkLogged::new(
        at * 10,
        key("sup-w1"),
        Actor::Person,
        WorkRecord::WorkerFinished,
    );
    l.0.push((at, rec));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    assert!(!fold(&l.0).workers[&key("sup-w1")].finished);
    // Another supervisor's worker cannot finish this one.
    let mut l = raised_to(crate::work::FORMAT_V24);
    l.agent("sup", started("sup-w1", HASH_A));
    as_worker(&mut l, "sup-w1", "other", WorkRecord::WorkerFinished);
    assert_eq!(last_rejection(&l), Some(Reject::BadWorker));
    assert!(!fold(&l.0).workers[&key("sup-w1")].finished);
}

fn started_in(worker: &str, hash: &str, source: &str, repo: &str) -> WorkRecord {
    match started(worker, hash) {
        WorkRecord::WorkerStarted {
            worker,
            token_sha256,
            supervisor_token_sha256,
            vendor,
            profile,
            model,
            ..
        } => WorkRecord::WorkerStarted {
            worker,
            token_sha256,
            supervisor_token_sha256,
            vendor,
            profile,
            model,
            project: Some(Target {
                source: source.into(),
                repo: repo.into(),
            }),
            environment: None,
        },
        _ => unreachable!(),
    }
}

#[test]
fn a_worker_bound_to_a_project_needs_format_32_and_keeps_its_project() {
    let mut l = raised();
    l.agent(
        "sup",
        started_in("sup-w1", HASH_A, "github", "GetFelix/KBL"),
    );
    assert_eq!(last_rejection(&l), Some(Reject::Format));
    let mut l = raised();
    l.person(WorkRecord::FormatRaised {
        to: crate::work::FORMAT_V32,
    });
    l.agent(
        "sup",
        started_in("sup-w1", HASH_A, "github", "GetFelix/KBL"),
    );
    l.agent("sup", started("sup-w2", HASH_B));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let project = s.workers[&key("sup-w1")].project.as_ref().unwrap();
    assert_eq!(
        (project.source.as_str(), project.repo.as_str()),
        ("github", "GetFelix/KBL")
    );
    assert_eq!(s.workers[&key("sup-w2")].project, None);
}

#[test]
fn a_project_that_names_no_repo_on_a_known_source_is_refused() {
    for (source, repo) in [
        ("jira", "GetFelix/KBL"),
        ("github", "KBL"),
        ("github", "GetFelix/K BL"),
        ("github", "GetFelix/"),
    ] {
        let mut l = raised();
        l.person(WorkRecord::FormatRaised {
            to: crate::work::FORMAT_V32,
        });
        l.agent("sup", started_in("sup-w1", HASH_A, source, repo));
        assert_eq!(
            last_rejection(&l),
            Some(Reject::BadWorker),
            "{source} {repo}"
        );
    }
}

const DIGEST: &str = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn started_env(
    worker: &str,
    hash: &str,
    environment: crate::work::WorkerEnvironment,
) -> WorkRecord {
    match started(worker, hash) {
        WorkRecord::WorkerStarted {
            worker,
            token_sha256,
            supervisor_token_sha256,
            vendor,
            profile,
            model,
            project,
            ..
        } => WorkRecord::WorkerStarted {
            worker,
            token_sha256,
            supervisor_token_sha256,
            vendor,
            profile,
            model,
            project,
            environment: Some(environment),
        },
        _ => unreachable!(),
    }
}

fn container(image: Option<&str>, network: Option<&str>) -> crate::work::WorkerEnvironment {
    crate::work::WorkerEnvironment {
        kind: crate::work::EnvironmentKind::Container,
        image: image.map(str::to_owned),
        network: network.map(str::to_owned),
    }
}

#[test]
fn a_worker_run_in_a_container_needs_format_39_and_keeps_its_environment() {
    let image = format!("ghcr.io/getfelix/worker:1.2@{DIGEST}");
    let mut l = raised_to(crate::work::FORMAT_V38);
    l.agent(
        "sup",
        started_env("sup-w1", HASH_A, container(Some(&image), Some("none"))),
    );
    assert_eq!(last_rejection(&l), Some(Reject::Format));
    let mut l = raised_to(crate::work::FORMAT_V39);
    l.agent(
        "sup",
        started_env("sup-w1", HASH_A, container(Some(&image), Some("none"))),
    );
    l.agent("sup", started("sup-w2", HASH_B));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let env = s.workers[&key("sup-w1")].environment.as_ref().unwrap();
    assert_eq!(env.kind, crate::work::EnvironmentKind::Container);
    assert_eq!(env.image.as_deref(), Some(image.as_str()));
    assert_eq!(env.network.as_deref(), Some("none"));
    assert_eq!(s.workers[&key("sup-w2")].environment, None);
}

#[test]
fn an_environment_that_does_not_fit_its_kind_is_refused() {
    let tagged = "ghcr.io/getfelix/worker:1.2".to_owned();
    let pinned = format!("worker@{DIGEST}");
    let long = format!("{}@{DIGEST}", "a".repeat(crate::work::MAX_ENV_IMAGE));
    let host_with_image = crate::work::WorkerEnvironment {
        kind: crate::work::EnvironmentKind::Host,
        image: Some(pinned.clone()),
        network: None,
    };
    for env in [
        container(None, Some("none")),
        container(Some(&pinned), None),
        container(Some(&tagged), Some("none")),
        container(Some(&long), Some("none")),
        container(Some(&pinned), Some("host")),
        container(Some(&pinned), Some("-x")),
        container(Some(&pinned), Some("a b")),
        host_with_image,
    ] {
        let mut l = raised_to(crate::work::FORMAT_V39);
        l.agent("sup", started_env("sup-w1", HASH_A, env.clone()));
        assert_eq!(last_rejection(&l), Some(Reject::BadWorker), "{env:?}");
    }
    // A bare host environment and a local image id are fine.
    let mut l = raised_to(crate::work::FORMAT_V39);
    let host = crate::work::WorkerEnvironment {
        kind: crate::work::EnvironmentKind::Host,
        image: None,
        network: None,
    };
    l.agent("sup", started_env("sup-w1", HASH_A, host));
    l.agent(
        "sup",
        started_env(
            "sup-w2",
            HASH_B,
            container(Some(DIGEST), Some("mirror-only")),
        ),
    );
    assert!(fold(&l.0).rejections.is_empty());
}
