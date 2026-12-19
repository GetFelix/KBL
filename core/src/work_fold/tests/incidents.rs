//! Incidents (format 60): who may record one, its suspects from deploys,
//! a person's attribution and what it counts in the lane metrics.

use super::*;
use crate::work::{FORMAT_V60, IncidentSource, Lane, LaneRule, MAX_INCIDENT_ROOTS};

const A: &str = "1111111111111111111111111111111111111111";
const B: &str = "2222222222222222222222222222222222222222";
const C: &str = "3333333333333333333333333333333333333333";
const HOUR: u64 = 3_600_000;

/// `root` imported in felix, worked by w1 on its own request, merged.
fn merge(l: &mut Log, root: &str) {
    let pr = format!("GetFelix/felix#{root}");
    l.tracker(imported_in_felix(root));
    l.person(WorkRecord::Accepted {
        item: id(root),
        tier: Some(1),
        triage_skipped: None,
        admitted_by: None,
    });
    l.agent("w1", claimed(root, 1));
    l.agent(
        "w1",
        WorkRecord::Progress {
            item: id(root),
            attempt: 1,
            note: text("opened"),
            branch: None,
            pr: Some(pr.clone()),
        },
    );
    l.agent("w1", done(root, 1, 0));
    let mut s = snapshot(&pr, PrChecks::Green, PrReview::Approved);
    s.phase = PrPhase::Merged;
    l.tracker(pr_status(root, s));
    l.tracker(WorkRecord::Closed {
        item: id(root),
        why: CloseWhy::Merged,
    });
}

fn deployed(root: &str, env: &str, sha: &str) -> WorkRecord {
    WorkRecord::Deployed {
        item: id(root),
        env: env.into(),
        sha: sha.into(),
    }
}

fn incident(id: &str, started_ms: u64) -> WorkRecord {
    WorkRecord::Incident {
        source: IncidentSource::Pagerduty,
        id: id.into(),
        env: "production".into(),
        repos: vec![felix()],
        started_ms,
        resolved_ms: None,
        url: Some(format!("https://example.pagerduty.com/incidents/{id}")),
        title: None,
    }
}

fn attributed(inc: &str, roots: &[&str]) -> WorkRecord {
    WorkRecord::IncidentAttributed {
        source: IncidentSource::Pagerduty,
        id: inc.into(),
        roots: roots.iter().map(|r| id(r)).collect(),
    }
}

/// r1 and r2 merged and deployed to production; r2 also to staging.
fn two_deployed() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V60 });
    merge(&mut l, "r1");
    merge(&mut l, "r2");
    l.tracker(deployed("r1", "production", A));
    l.tracker(deployed("r2", "production", B));
    l.tracker(deployed("r2", "staging", B));
    l
}

fn whys(s: &State) -> Vec<Reject> {
    s.rejections.iter().map(|r| r.why).collect()
}

#[test]
fn an_incident_lists_the_merges_deployed_before_it_newest_first() {
    let mut l = two_deployed();
    l.tracker(incident("P1", 10 * HOUR));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let inc = s.incident(IncidentSource::Pagerduty, "P1").unwrap();
    let sus = s.incident_suspects(inc);
    assert_eq!(sus.window_hours, DEFAULT_WINDOW_HOURS);
    let ids: Vec<&str> = sus.roots.iter().map(|r| r.item.as_str()).collect();
    assert_eq!(ids, ["r2", "r1"]);
    assert_eq!(sus.roots[0].sha, B);
    assert_eq!(sus.roots[0].pr.as_deref(), Some("GetFelix/felix#r2"));
    assert_eq!(sus.left_out, 0);
    // Another environment has none.
    let mut l = two_deployed();
    let mut rec = incident("P2", 10 * HOUR);
    if let WorkRecord::Incident { env, .. } = &mut rec {
        *env = "eu-west".into();
    }
    l.tracker(rec);
    let s = fold(&l.0);
    let inc = s.incident(IncidentSource::Pagerduty, "P2").unwrap();
    assert!(s.incident_suspects(inc).roots.is_empty());
}

#[test]
fn a_deploy_outside_the_window_or_rolled_back_before_is_no_suspect() {
    let mut l = two_deployed();
    // A window of one hour, and an incident two hours after the deploys.
    l.person(WorkRecord::IncidentSettingsSet {
        target: felix(),
        window_hours: 1,
    });
    l.tracker(incident("P1", 2 * HOUR));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let inc = s.incident(IncidentSource::Pagerduty, "P1").unwrap();
    let sus = s.incident_suspects(inc);
    assert_eq!((sus.window_hours, sus.roots.len()), (1, 0));
    // A deploy before the incident that a rollback took away before it.
    let mut l = two_deployed();
    l.tracker(WorkRecord::RolledBack {
        item: id("r2"),
        env: "production".into(),
        sha: C.into(),
    });
    l.tracker(incident("P1", 10 * HOUR));
    let s = fold(&l.0);
    let inc = s.incident(IncidentSource::Pagerduty, "P1").unwrap();
    let ids: Vec<String> = s
        .incident_suspects(inc)
        .roots
        .iter()
        .map(|r| r.item.to_string())
        .collect();
    assert_eq!(ids, ["r1"]);
}

#[test]
fn a_deploy_recorded_after_the_incident_still_joins_its_suspects() {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V60 });
    merge(&mut l, "r1");
    l.tracker(incident("P1", 10 * HOUR));
    let s = fold(&l.0);
    let inc = s.incident(IncidentSource::Pagerduty, "P1").unwrap();
    assert!(s.incident_suspects(inc).roots.is_empty());
    // The deploy's record comes later, though the deploy was before.
    l.tracker(deployed("r1", "production", A));
    let s = fold(&l.0);
    let inc = s.incident(IncidentSource::Pagerduty, "P1").unwrap();
    assert_eq!(s.incident_suspects(inc).roots.len(), 1);
}

#[test]
fn an_agent_records_and_attributes_no_incident() {
    let mut l = two_deployed();
    l.agent("w1", incident("P1", 10 * HOUR));
    l.tracker(incident("P1", 10 * HOUR));
    l.tracker(attributed("P1", &["r1"]));
    l.agent("w1", attributed("P1", &["r1"]));
    l.agent(
        "w1",
        WorkRecord::IncidentSettingsSet {
            target: felix(),
            window_hours: 4,
        },
    );
    let s = fold(&l.0);
    assert_eq!(whys(&s), [Reject::ActorNotAllowed; 4]);
    assert!(s.items[&id("r1")].incidents.is_empty());
}

#[test]
fn a_second_record_of_an_incident_only_moves_its_resolution() {
    let mut l = two_deployed();
    l.tracker(incident("P1", 10 * HOUR));
    l.tracker(incident("P1", 10 * HOUR));
    let mut later = incident("P1", 5 * HOUR);
    if let WorkRecord::Incident {
        resolved_ms, title, ..
    } = &mut later
    {
        *resolved_ms = Some(11 * HOUR);
        *title = Some("other".into());
    }
    l.tracker(later);
    let s = fold(&l.0);
    assert_eq!(whys(&s), [Reject::NoChange]);
    let inc = s.incident(IncidentSource::Pagerduty, "P1").unwrap();
    assert_eq!(
        (inc.started_ms, inc.resolved_ms, inc.title.as_deref()),
        (10 * HOUR, Some(11 * HOUR), None)
    );
    assert_eq!(s.incidents.len(), 1);
}

#[test]
fn incident_fields_are_checked() {
    type Change = fn(&mut WorkRecord);
    let cases: [(Change, Reject); 7] = [
        (
            |r| {
                if let WorkRecord::Incident { id, .. } = r {
                    id.clear();
                }
            },
            Reject::MissingField,
        ),
        (
            |r| {
                if let WorkRecord::Incident { started_ms, .. } = r {
                    *started_ms = 0;
                }
            },
            Reject::BadIncident,
        ),
        (
            |r| {
                if let WorkRecord::Incident { resolved_ms, .. } = r {
                    *resolved_ms = Some(1);
                }
            },
            Reject::BadIncident,
        ),
        (
            |r| {
                if let WorkRecord::Incident { url, .. } = r {
                    *url = Some("http://example.com/x".into());
                }
            },
            Reject::BadIncident,
        ),
        (
            |r| {
                if let WorkRecord::Incident { repos, .. } = r {
                    repos.clear();
                }
            },
            Reject::MissingField,
        ),
        (
            |r| {
                if let WorkRecord::Incident { repos, .. } = r {
                    repos.push(felix());
                }
            },
            Reject::Duplicate,
        ),
        (
            |r| {
                if let WorkRecord::Incident { env, .. } = r {
                    *env = "prod east".into();
                }
            },
            Reject::BadDeploy,
        ),
    ];
    for (n, (change, why)) in cases.into_iter().enumerate() {
        let mut l = two_deployed();
        let mut rec = incident("P1", 10 * HOUR);
        change(&mut rec);
        l.tracker(rec);
        assert_eq!(whys(&fold(&l.0)), [why], "case {n}");
    }
    // Before the raise the records are refused.
    let mut l = Log::default();
    l.tracker(incident("P1", 10 * HOUR));
    assert_eq!(whys(&fold(&l.0)), [Reject::Format]);
}

#[test]
fn a_person_attributes_and_replaces_and_the_lanes_count_it_escaped() {
    let mut l = two_deployed();
    l.tracker(incident("P1", 10 * HOUR));
    // Unknown incident, a root of another repo is not merged here, an open
    // item, too many roots, a duplicate.
    l.person(attributed("P9", &["r1"]));
    l.person(attributed("P1", &["r1", "r1"]));
    let many: Vec<String> = (0..=MAX_INCIDENT_ROOTS).map(|n| format!("r{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    l.person(attributed("P1", &many));
    l.tracker(imported_in_felix("r3"));
    l.person(attributed("P1", &["r3"]));
    l.person(attributed("P1", &["r1"]));
    l.person(attributed("P1", &["r1"]));
    let s = fold(&l.0);
    assert_eq!(
        whys(&s),
        [
            Reject::UnknownEntry,
            Reject::Duplicate,
            Reject::LimitReached,
            Reject::NotMerged,
            Reject::NoChange,
        ]
    );
    let key = IncidentKey {
        source: IncidentSource::Pagerduty,
        id: "P1".into(),
    };
    assert_eq!(s.items[&id("r1")].incidents, std::slice::from_ref(&key));
    // A later attribution replaces it; none of these clears it.
    l.person(attributed("P1", &["r2"]));
    let s = fold(&l.0);
    assert!(s.items[&id("r1")].incidents.is_empty());
    assert_eq!(s.items[&id("r2")].incidents, std::slice::from_ref(&key));
    l.person(attributed("P1", &[]));
    let s = fold(&l.0);
    assert!(s.items[&id("r2")].incidents.is_empty());
    let a = s.incidents[0].attributed.as_ref().unwrap();
    assert!(a.roots.is_empty());
    // The snapshot keeps it.
    l.person(attributed("P1", &["r2"]));
    let s = fold(&l.0);
    let back: State = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert_eq!(back.items[&id("r2")].incidents, [key]);
}

#[test]
fn an_attributed_merge_counts_as_escaped_in_its_lane() {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V60 });
    l.person(WorkRecord::LanesSet {
        target: felix(),
        rules: vec![LaneRule {
            paths: vec!["docs/".into()],
            labels: vec![],
            elements: vec![],
            lane: Lane::Low,
        }],
        default: Some(Lane::High),
    });
    merge(&mut l, "r1");
    merge(&mut l, "r2");
    l.tracker(deployed("r1", "production", A));
    l.tracker(deployed("r2", "production", B));
    l.tracker(incident("P1", 10 * HOUR));
    l.person(attributed("P1", &["r1"]));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let high = &s.lane_stats(0, u64::MAX).lanes[Lane::High as usize];
    assert_eq!((high.merged, high.escaped), (2, 1));
    assert_eq!(high.disagreed.incident, 1);
    assert!(s.disagreement(&id("r1")).unwrap().incident);
}

#[test]
fn a_window_is_one_to_720_hours_and_set_by_a_person() {
    let mut l = two_deployed();
    for hours in [0, 721, 24, 24] {
        l.person(WorkRecord::IncidentSettingsSet {
            target: felix(),
            window_hours: hours,
        });
    }
    let s = fold(&l.0);
    assert_eq!(
        whys(&s),
        [Reject::BadIncident, Reject::BadIncident, Reject::NoChange]
    );
    assert_eq!(s.incident_window(&felix()), 24);
}

#[test]
fn suspects_stop_at_twenty_and_count_the_rest() {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V60 });
    for n in 0..(MAX_SUSPECTS + 3) {
        let r = format!("r{n}");
        merge(&mut l, &r);
        l.tracker(deployed(&r, "production", A));
    }
    l.tracker(incident("P1", 10 * HOUR));
    let s = fold(&l.0);
    let inc = s.incident(IncidentSource::Pagerduty, "P1").unwrap();
    let sus = s.incident_suspects(inc);
    assert_eq!((sus.roots.len(), sus.left_out), (MAX_SUSPECTS, 3));
}

#[test]
fn the_oldest_incident_goes_and_takes_its_attribution_with_it() {
    let mut l = two_deployed();
    l.tracker(incident("P0", 10 * HOUR));
    l.person(attributed("P0", &["r1"]));
    for n in 1..=MAX_INCIDENTS {
        l.tracker(incident(&format!("P{n}"), 10 * HOUR));
    }
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.incidents.len(), MAX_INCIDENTS);
    assert!(s.incident(IncidentSource::Pagerduty, "P0").is_none());
    assert!(s.items[&id("r1")].incidents.is_empty());
}
