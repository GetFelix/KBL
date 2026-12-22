//! Home: the flow of work through its stages, what waits on the viewer, the agents working
//! now, and what holds the most back. Presentation over the fold's rows: every count, age and
//! baseline here is one the board or the inbox already shows. Nothing ranks a person or an
//! agent, and nothing says how busy an agent is.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::by_id;
use super::card::{Beat, beat, lead};
use super::inbox::{Waiting, inbox_for, inbox_kind, oldest_first};
use super::list::nested_ids;
use super::metrics::{AgeTone, Baseline, Baselines, age_tone, dur, slowest_stage, stage_age};
use super::plural;
use super::stages::stage_label;
use super::workers::{WorkerState, state_of};
use crate::logic::writes::MAX_LINE_REASON;
use crate::model::{ItemRow, LineRow, MainRow, RepoRef, WorkerRow};

/// The stages work moves through, left to right, then the two where it waits on someone.
pub const FLOW: [&str; 5] = ["triage", "proposed", "ready", "held", "in_review"];
pub const WAITS: [&str; 2] = ["needs_you", "blocked"];

/// One stage of the flow strip.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub stage: &'static str,
    pub label: String,
    /// What All work filtered to the stage shows: children nested under a root in the same stage not counted.
    pub count: usize,
    /// How long its oldest item has sat in the stage, or None when it is empty or has no ages.
    pub oldest: Option<f64>,
    pub tone: Option<AgeTone>,
    pub base: Option<Baseline>,
    /// The oldest item's age as a share of the stage's p85, at most 1; None with no history.
    pub fill: Option<f64>,
    /// The stage whose oldest item is furthest past its p85, the same one the footer names.
    pub binding: bool,
    /// True for the stages where work waits on a person or on other work.
    pub waits: bool,
}

/// The flow strip, from the same items, baselines and slowest stage as the board and its footer.
pub fn flow_segments(items: &[ItemRow], now: f64, base: &Baselines) -> Vec<Segment> {
    let slow = slowest_stage(items, now, base).map(|s| s.stage);
    FLOW.iter()
        .chain(WAITS.iter())
        .map(|&stage| {
            let rows: Vec<&ItemRow> = items.iter().filter(|i| i.stage == stage).collect();
            let oldest = rows
                .iter()
                .filter_map(|i| stage_age(i, now))
                .reduce(f64::max);
            let b = base.get(stage);
            Segment {
                stage,
                label: stage_label(stage),
                count: rows.len() - nested_ids(&rows).len(),
                oldest,
                tone: oldest.and_then(|o| age_tone(o, b)),
                base: b,
                fill: match (oldest, b) {
                    (Some(o), Some(b)) if b.p85 > 0.0 => Some((o / b.p85).min(1.0)),
                    _ => None,
                },
                binding: slow.as_deref() == Some(stage),
                waits: WAITS.contains(&stage),
            }
        })
        .collect()
}

/// How many queue items Home shows before it sends the viewer to Needs you.
pub const QUEUE_TOP: usize = 5;

/// The top of the viewer's queue, oldest first as Needs you orders it, and how many more wait there.
pub struct QueueTop<'a> {
    pub top: Vec<&'a ItemRow>,
    pub more: usize,
    pub total: usize,
}

pub fn queue_top<'a>(
    items: &'a [ItemRow],
    viewer: Option<&str>,
    waiting: &BTreeMap<String, Waiting>,
    n: usize,
) -> QueueTop<'a> {
    let rows = oldest_first(&inbox_for(items, viewer, None), waiting);
    let total = rows.len();
    let top: Vec<&ItemRow> = rows.into_iter().take(n).collect();
    QueueTop {
        more: total - top.len(),
        total,
        top,
    }
}

const PR_WAITS: [(&str, &str); 2] = [
    ("approved_not_merged", "approved upstream and not merged"),
    ("ci_green_no_reviewer", "CI green with no reviewer"),
];

/// With nothing waiting on the viewer, what is likely to next: a pull request that waits on a
/// person, then the longest-waiting review, then triage still working out a proposal to accept.
/// Items assigned to another person are theirs. None when nothing is coming.
pub fn next_up<'a>(
    items: &'a [ItemRow],
    viewer: Option<&str>,
    now: f64,
) -> Option<(&'a ItemRow, String)> {
    let mine: Vec<&ItemRow> = items
        .iter()
        .filter(|i| {
            i.assignee_person().is_none_or(|who| Some(who) == viewer) && inbox_kind(i).is_none()
        })
        .collect();
    let age = |i: &ItemRow| stage_age(i, now).unwrap_or(0.0);
    let oldest = |rows: Vec<&'a ItemRow>| {
        rows.into_iter()
            .min_by(|a, b| age(b).total_cmp(&age(a)).then_with(|| by_id(&a.id, &b.id)))
    };
    let review: Vec<&ItemRow> = mine
        .iter()
        .copied()
        .filter(|i| i.stage == "in_review")
        .collect();
    for (waits, words) in PR_WAITS {
        if let Some(pick) = oldest(
            review
                .iter()
                .copied()
                .filter(|i| i.pr_waits.as_deref() == Some(waits))
                .collect(),
        ) {
            return Some((pick, format!("In review, {words}")));
        }
    }
    if let Some(pick) = oldest(review) {
        return Some((pick, "In review, the next to want a reviewer".into()));
    }
    oldest(mine.into_iter().filter(|i| i.stage == "triage").collect())
        .map(|p| (p, "Being triaged, then it asks for a tier".into()))
}

/// What waits on people, for a viewer who is not signed in: no one's queue, the team's.
pub struct WaitSummary<'a> {
    pub waiting: usize,
    pub oldest: Option<&'a ItemRow>,
    pub in_review: usize,
    pub no_reviewer: usize,
    pub unmerged: usize,
}

pub fn wait_summary<'a>(
    items: &'a [ItemRow],
    waiting: &BTreeMap<String, Waiting>,
) -> WaitSummary<'a> {
    let waits: Vec<&ItemRow> = items.iter().filter(|i| inbox_kind(i).is_some()).collect();
    let rows = oldest_first(&waits, waiting);
    let review: Vec<&ItemRow> = items.iter().filter(|i| i.stage == "in_review").collect();
    let count = |w: &str| {
        review
            .iter()
            .filter(|i| i.pr_waits.as_deref() == Some(w))
            .count()
    };
    WaitSummary {
        waiting: rows.len(),
        oldest: rows.first().copied(),
        in_review: review.len(),
        no_reviewer: count("ci_green_no_reviewer"),
        unmerged: count("approved_not_merged"),
    }
}

/// What a fleet line holds.
#[derive(Clone, Debug, PartialEq)]
pub struct FleetHold {
    pub item: String,
    pub attempt: u32,
    pub title: Option<String>,
    pub stage: Option<String>,
    pub active_ms: Option<f64>,
}

/// One agent on the fleet panel: what it holds and the last sign it is alive.
#[derive(Clone, Debug, PartialEq)]
pub struct FleetLine {
    pub name: String,
    /// Working holds an item; idle is running with nothing.
    pub working: bool,
    pub supervisor: Option<String>,
    pub hold: Option<FleetHold>,
    /// The supervisor's last record that the process runs, or None when none was ever kept.
    pub beat: Option<Beat>,
    /// A supervisor started it, so a person can ask the tracker to stop it.
    pub stoppable: bool,
}

/// How many agents Home lists; the Workers dialog has the rest.
pub const FLEET_TOP: usize = 8;

/// The agents working now: every live worker a supervisor recorded, and every holder of an item
/// no worker accounts for (an agent started by hand). Working first, then by name: the order
/// says nothing about who is better or busier.
pub fn fleet(rows: &[WorkerRow], items: &[ItemRow], now: f64) -> Vec<FleetLine> {
    let by_item: HashMap<&str, &ItemRow> = items.iter().map(|i| (i.id.as_str(), i)).collect();
    let hold = |item: &str, attempt: u32| {
        let i = by_item.get(item);
        FleetHold {
            item: item.to_string(),
            attempt,
            title: i.map(|i| i.title.clone()),
            stage: i.map(|i| i.stage.clone()),
            active_ms: i.and_then(|i| i.active_ms),
        }
    };
    let mut lines: Vec<FleetLine> = rows
        .iter()
        .filter(|w| matches!(state_of(w), WorkerState::Working | WorkerState::Idle))
        .map(|w| FleetLine {
            name: w.worker.clone(),
            working: w.holds.is_some(),
            supervisor: Some(w.supervisor.clone()),
            hold: w.holds.as_ref().map(|h| hold(&h.item, h.attempt)),
            beat: beat(w.alive_ms, now),
            stoppable: true,
        })
        .collect();
    // A worker that is over and still giving its hold back is ending, not working.
    let held: BTreeSet<&str> = rows
        .iter()
        .filter_map(|w| w.holds.as_ref().map(|h| h.item.as_str()))
        .collect();
    for i in items {
        let (Some(holder), Some(attempt)) = (&i.holder, i.held_attempt) else {
            continue;
        };
        if attempt == 0 || held.contains(i.id.as_str()) {
            continue;
        }
        lines.push(FleetLine {
            name: holder.clone(),
            working: true,
            supervisor: None,
            hold: Some(hold(&i.id, attempt)),
            beat: beat(i.holder_alive_ms, now),
            stoppable: false,
        });
    }
    let item_of = |l: &FleetLine| l.hold.as_ref().map(|h| h.item.clone()).unwrap_or_default();
    lines.sort_by(|a, b| {
        b.working
            .cmp(&a.working)
            .then_with(|| by_id(&a.name, &b.name))
            .then_with(|| by_id(&item_of(a), &item_of(b)))
    });
    lines
}

/// A hold on this attempt or a later one is listed.
pub const STUCK_ATTEMPT: u32 = 3;
/// How many listed items Home shows before the viewer asks for the rest.
pub const STUCK_TOP: usize = 8;

/// One item on the "Looks stuck" list. It names the item and what was recorded, never an agent.
#[derive(Clone, Debug, PartialEq)]
pub struct StuckLine {
    pub id: String,
    pub lead: String,
    pub title: String,
    pub stage: String,
    /// Every rule the item meets, in words.
    pub why: Vec<String>,
}

/// `STALE (by D12), rework redo`: a feature item's stale mark, as the feature page words it.
pub fn stale_text(i: &ItemRow) -> Option<String> {
    let s = i.stale.as_ref()?;
    let by = match s.ruling {
        Some(r) if r > 0 => format!("by D{r}"),
        _ => "by hand".into(),
    };
    Some(format!("STALE ({by}), rework {}", s.rework))
}

/// The items worth a look, from recorded fields only: held on attempt `STUCK_ATTEMPT` or later;
/// held with both the time in stage and the time since the last tracker write or heartbeat past
/// the stage's own p85; marked stale with the rework not done; or a rework item still open. A
/// quiet holder is not necessarily stuck, so the words say what was recorded. Longest in stage first.
pub fn stuck_items(items: &[ItemRow], now: f64, base: &Baselines) -> Vec<StuckLine> {
    let by_item: HashMap<&str, &ItemRow> = items.iter().map(|i| (i.id.as_str(), i)).collect();
    let since = |at: f64| dur((now - at).max(0.0));
    let mut out: Vec<(f64, StuckLine)> = vec![];
    for i in items {
        let age = stage_age(i, now);
        let mut why = vec![];
        let held = match (&i.holder, i.held_attempt) {
            (Some(_), Some(a)) if a > 0 => Some(a),
            _ => None,
        };
        if let Some(a) = held.filter(|a| *a >= STUCK_ATTEMPT) {
            why.push(format!("attempt {a}"));
        }
        let limit = base.get(&i.stage).map(|b| b.p85);
        if let (Some(_), true, Some(age), Some(limit)) = (held, i.stage == "held", age, limit)
            && age > limit
        {
            // An older record has no time of a last write, which the fold reads as 0.
            let wrote = i.active_ms.filter(|w| *w != 0.0);
            let beaten = i.holder_alive_ms;
            let seen = wrote.unwrap_or(0.0).max(beaten.unwrap_or(0.0));
            if seen == 0.0 || now - seen > limit {
                let write = wrote.map_or("no write recorded".to_string(), |w| {
                    format!("no write since {}", since(w))
                });
                let heartbeat = beaten
                    .map(|b| format!(", no heartbeat since {}", since(b)))
                    .unwrap_or_default();
                why.push(format!(
                    "held {}, {write}{heartbeat}; stage p85 is {}",
                    dur(age),
                    dur(limit)
                ));
            }
        }
        if let Some(s) = stale_text(i) {
            why.push(s);
        }
        if i.work.as_deref() == Some("rework") && i.stage != "done" && i.stage != "closed" {
            let of = i.rework_of.as_deref().and_then(|r| by_item.get(r));
            // A dropped item leaves nothing to redo, as the feature's light counts it.
            if of.is_none_or(|o| o.stage != "closed") {
                let name = match of {
                    Some(o) => lead(o),
                    None => i.rework_of.clone().unwrap_or_else(|| "a stale item".into()),
                };
                why.push(format!("rework of {name}, not done"));
            }
        }
        if !why.is_empty() {
            out.push((
                age.unwrap_or(-1.0),
                StuckLine {
                    id: i.id.clone(),
                    lead: lead(i),
                    title: i.title.clone(),
                    stage: i.stage.clone(),
                    why,
                },
            ));
        }
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| by_id(&a.1.id, &b.1.id)));
    out.into_iter().map(|(_, l)| l).collect()
}

/// The open items that hold the most back and wait on nothing themselves: the ones to finish first.
pub fn root_blockers(items: &[ItemRow], n: usize) -> Vec<&ItemRow> {
    let mut rows: Vec<&ItemRow> = items
        .iter()
        .filter(|i| {
            i.root_blocker
                && i.holds_up.unwrap_or(0) > 0
                && i.stage != "done"
                && i.stage != "closed"
        })
        .collect();
    rows.sort_by(|a, b| {
        b.holds_up
            .cmp(&a.holds_up)
            .then_with(|| by_id(&a.id, &b.id))
    });
    rows.truncate(n);
    rows
}

/// The repos whose line is stopped.
pub fn stopped_lines(rows: &[LineRow]) -> Vec<&LineRow> {
    rows.iter().filter(|l| l.stop.is_some()).collect()
}

/// A stopped line in words: why, and how much waits on it.
pub fn stopped_text(l: &LineRow) -> String {
    let Some(stop) = &l.stop else {
        return String::new();
    };
    let reason = stop.reason.trim().trim_end_matches('.');
    let why = match stop.cause.as_str() {
        "person" => format!("Stopped by a person: {reason}."),
        _ => format!("{reason}."),
    };
    let waiting = match l.waiting {
        0 => "Nothing waits on it.".to_string(),
        n => format!(
            "{} until someone restarts the line.",
            plural(n as usize, "item waits", "items wait")
        ),
    };
    format!("{why} {waiting}")
}

/// A person's restart of `l`'s line from Home.
pub fn restart_request(l: &LineRow) -> crate::logic::features::Request {
    crate::logic::features::Request {
        path: "/v1/work/line/restart".into(),
        body: serde_json::json!({
            "source": l.target.source,
            "repo": l.target.repo,
            "why": "Restarted from Home.",
        }),
    }
}

/// The request that has an agent fix the red default branch `m`.
pub fn fix_main_request(m: &MainRow, note: &str) -> crate::logic::features::Request {
    let mut body = serde_json::json!({ "source": m.source, "repo": m.repo });
    let note = note.trim();
    if !note.is_empty() {
        body["note"] = serde_json::json!({ "text": note });
    }
    crate::logic::features::Request {
        path: "/v1/work/fix-main".into(),
        body,
    }
}

/// The repos a person can stop from here: those the board shows work or a default branch for,
/// less the ones already stopped.
pub fn stoppable_repos(items: &[ItemRow], mains: &[MainRow], lines: &[LineRow]) -> Vec<RepoRef> {
    let mut out: Vec<RepoRef> = mains
        .iter()
        .map(|m| (&m.source, &m.repo))
        .chain(
            items
                .iter()
                .filter_map(|i| Some((i.source.as_ref()?, i.repo.as_ref()?))),
        )
        .map(|(source, repo)| RepoRef {
            source: source.clone(),
            repo: repo.clone(),
        })
        .filter(|r| !stopped_lines(lines).iter().any(|l| l.target == *r))
        .collect();
    out.sort_by(|a, b| (&a.repo, &a.source).cmp(&(&b.repo, &b.source)));
    out.dedup();
    out
}

/// A person's stop of `repo`'s line, or why it cannot be sent.
pub fn stop_request(
    repo: &RepoRef,
    reason: &str,
) -> Result<crate::logic::features::Request, &'static str> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err("Say why the line is stopping.");
    }
    if reason.len() > MAX_LINE_REASON {
        return Err("The reason is too long.");
    }
    Ok(crate::logic::features::Request {
        path: "/v1/work/line/stop".into(),
        body: serde_json::json!({
            "source": repo.source,
            "repo": repo.repo,
            "reason": reason,
        }),
    })
}

/// The default branches that are red: one blocks every merge into its repo.
pub fn red_mains(rows: &[MainRow]) -> Vec<&MainRow> {
    rows.iter().filter(|m| m.state == "red").collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{StageTime, Stale, WorkerHold};

    const H: f64 = 3_600_000.0;

    fn item(id: &str, stage: &str, since: f64) -> ItemRow {
        ItemRow {
            id: id.into(),
            title: format!("Title {id}"),
            stage: stage.into(),
            stage_since_ms: Some(since),
            ..Default::default()
        }
    }

    fn base(stage: &str, p50: f64, p85: f64) -> Baselines {
        super::super::metrics::baselines(&[StageTime {
            stage: stage.into(),
            n: 5,
            p50_ms: Some(p50),
            p85_ms: Some(p85),
        }])
    }

    #[test]
    fn the_strip_counts_cards_and_marks_the_slowest_stage() {
        let mut child = item("c", "ready", 0.0);
        child.parent = Some("a".into());
        let items = vec![item("a", "ready", 0.0), child, item("b", "held", 3.0 * H)];
        let segs = flow_segments(&items, 4.0 * H, &base("ready", H, 2.0 * H));
        assert_eq!(segs.len(), 7);
        let ready = &segs[2];
        assert_eq!(
            (
                ready.stage,
                ready.count,
                ready.oldest,
                ready.tone,
                ready.fill,
                ready.binding
            ),
            (
                "ready",
                1,
                Some(4.0 * H),
                Some(AgeTone::P85),
                Some(1.0),
                true
            )
        );
        let held = &segs[3];
        assert_eq!(
            (held.count, held.oldest, held.tone, held.fill, held.binding),
            (1, Some(H), None, None, false)
        );
        assert!(segs[5].waits && !segs[0].waits);
    }

    #[test]
    fn the_queue_shows_the_oldest_five() {
        let items: Vec<ItemRow> = (0..7)
            .map(|n| {
                let mut i = item(&format!("i{n}"), "needs_you", 0.0);
                i.needs = Some("blocked".into());
                i.waiting_at = Some(10.0 - n as f64);
                i
            })
            .collect();
        let q = queue_top(&items, None, &BTreeMap::new(), QUEUE_TOP);
        assert_eq!((q.top.len(), q.more, q.total), (5, 2, 7));
        assert_eq!(q.top[0].id, "i6");
    }

    #[test]
    fn next_up_prefers_a_review_that_waits_on_a_person() {
        let mut a = item("a", "in_review", 0.0);
        a.pr_waits = Some("ci_green_no_reviewer".into());
        let b = item("b", "in_review", -H);
        let both = [a, b.clone()];
        let (pick, why) = next_up(&both, None, H).unwrap();
        assert_eq!(
            (pick.id.as_str(), why.as_str()),
            ("a", "In review, CI green with no reviewer")
        );
        let (pick, why) = next_up(std::slice::from_ref(&b), None, H).unwrap();
        assert_eq!(
            (pick.id.as_str(), why.as_str()),
            ("b", "In review, the next to want a reviewer")
        );
        let t = [item("t", "triage", 0.0)];
        assert_eq!(
            next_up(&t, None, H).unwrap().1,
            "Being triaged, then it asks for a tier"
        );
        let r = [item("r", "ready", 0.0)];
        assert!(next_up(&r, None, H).is_none());
    }

    #[test]
    fn the_fleet_lists_workers_and_holders_by_hand_working_first() {
        let w = |name: &str, holds: Option<&str>| WorkerRow {
            worker: name.into(),
            supervisor: "sup".into(),
            started_ms: 0.0,
            alive_ms: Some(0.0),
            holds: holds.map(|h| WorkerHold {
                item: h.into(),
                attempt: 1,
            }),
            ..Default::default()
        };
        let mut byhand = item("x", "held", 0.0);
        byhand.holder = Some("ana-agent".into());
        byhand.held_attempt = Some(2);
        let items = vec![item("y", "held", 0.0), byhand];
        let lines = fleet(&[w("zed", None), w("bea", Some("y"))], &items, 60_000.0);
        let names: Vec<_> = lines
            .iter()
            .map(|l| (l.name.as_str(), l.working, l.stoppable))
            .collect();
        assert_eq!(
            names,
            [
                ("ana-agent", true, false),
                ("bea", true, true),
                ("zed", false, true)
            ]
        );
        assert_eq!(
            lines[1].hold.as_ref().unwrap().title.as_deref(),
            Some("Title y")
        );
    }

    #[test]
    fn stuck_items_say_what_was_recorded() {
        let mut a = item("a", "held", 0.0);
        a.holder = Some("w".into());
        a.held_attempt = Some(3);
        a.active_ms = Some(H);
        let mut s = item("s", "ready", 2.0 * H);
        s.stale = Some(Stale {
            rework: "r9".into(),
            at: 1.0,
            ruling: Some(12),
            replaced: None,
        });
        let mut r = item("r9", "ready", 3.0 * H);
        r.work = Some("rework".into());
        r.rework_of = Some("s".into());
        let lines = stuck_items(&[a, s, r], 5.0 * H, &base("held", H, 2.0 * H));
        assert_eq!(
            lines[0].why,
            ["attempt 3", "held 5h, no write since 4h; stage p85 is 2h"]
        );
        assert_eq!(lines[1].why, ["STALE (by D12), rework r9"]);
        assert_eq!(lines[2].why, ["rework of s, not done"]);
    }

    #[test]
    fn root_blockers_hold_the_most_back() {
        let mk = |id: &str, n: u32, stage: &str| {
            let mut i = item(id, stage, 0.0);
            i.root_blocker = true;
            i.holds_up = Some(n);
            i
        };
        let items = vec![
            mk("a", 1, "ready"),
            mk("b", 4, "held"),
            mk("c", 9, "done"),
            mk("d", 4, "ready"),
        ];
        assert_eq!(
            root_blockers(&items, 3)
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            ["b", "d", "a"]
        );
    }

    #[test]
    fn a_person_stops_a_running_repo_with_a_reason() {
        use crate::model::{LineStopRow, RepoRef};
        let repo = |name: &str| RepoRef {
            source: "github".into(),
            repo: name.into(),
        };
        let mut a = item("a", "ready", 0.0);
        a.source = Some("github".into());
        a.repo = Some("o/b".into());
        let main = MainRow {
            source: "github".into(),
            repo: "o/a".into(),
            ..MainRow::default()
        };
        let items = [a.clone(), a, item("local", "ready", 0.0)];
        let mains = [main];
        assert_eq!(
            stoppable_repos(&items, &mains, &[]),
            [repo("o/a"), repo("o/b")]
        );
        let stopped = LineRow {
            target: repo("o/a"),
            stop: Some(LineStopRow::default()),
            waiting: 0,
        };
        assert_eq!(stoppable_repos(&items, &mains, &[stopped]), [repo("o/b")]);

        let r = stop_request(&repo("o/b"), " main is broken ").unwrap();
        assert_eq!(r.path, "/v1/work/line/stop");
        assert_eq!(
            r.body,
            serde_json::json!({"source": "github", "repo": "o/b", "reason": "main is broken"})
        );
        assert!(stop_request(&repo("o/b"), "  ").is_err());
        assert!(stop_request(&repo("o/b"), &"x".repeat(MAX_LINE_REASON + 1)).is_err());
    }

    #[test]
    fn a_stopped_line_says_why_and_what_waits() {
        use crate::model::{LineStopRow, RepoRef};
        let mut l = LineRow {
            target: RepoRef {
                source: "github".into(),
                repo: "GetFelix/KBL".into(),
            },
            stop: Some(LineStopRow {
                cause: "main_red".into(),
                reason: "The default branch is red on ci.".into(),
                fix: None,
            }),
            waiting: 6,
        };
        assert_eq!(
            stopped_text(&l),
            "The default branch is red on ci. 6 items wait until someone restarts the line."
        );
        l.stop = Some(LineStopRow {
            cause: "person".into(),
            reason: "bad deploy".into(),
            fix: None,
        });
        l.waiting = 0;
        assert_eq!(
            stopped_text(&l),
            "Stopped by a person: bad deploy. Nothing waits on it."
        );
        assert_eq!(stopped_lines(std::slice::from_ref(&l)).len(), 1);
        let r = restart_request(&l);
        assert_eq!(r.path, "/v1/work/line/restart");
        assert_eq!(r.body["repo"], "GetFelix/KBL");
    }

    #[test]
    fn a_fix_of_a_red_default_branch_names_the_repo_and_any_note() {
        let m = MainRow {
            source: "github".into(),
            repo: "GetFelix/KBL".into(),
            ..MainRow::default()
        };
        let r = fix_main_request(&m, "  ");
        assert_eq!(r.path, "/v1/work/fix-main");
        assert_eq!(
            r.body,
            serde_json::json!({ "source": "github", "repo": "GetFelix/KBL" })
        );
        let r = fix_main_request(&m, " revert the bump ");
        assert_eq!(r.body["note"]["text"], "revert the bump");
    }
}
