//! What happened on an item, read from records the fold already applied, and the sentences the
//! panel builds from it: the Now line, the timeline and the attempt history. Ported from the
//! TypeScript page's `activity.ts`.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::logic::card::{beat, block_text, needs_line, pr_text};
use crate::logic::stages::stage_label;
use crate::model::{BlockedRow, ItemRow};

/// Who a reassignment named.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum To {
    Person { person: String },
    Agent { agent: String },
}

/// One record on an item, as the fold's `activity_json` has it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ActivityEvent {
    pub offset: f64,
    pub at_ms: f64,
    pub by: String,
    pub kind: String,
    pub attempt: Option<u32>,
    /// What the fold charged the item for this record, in micro-dollars.
    pub cost_micros: Option<f64>,
    pub text: Option<String>,
    pub command: Option<String>,
    pub exit_code: Option<i64>,
    /// The tail of a step's output; None when it lives in an artifact.
    pub output: Option<String>,
    pub file: Option<String>,
    pub chosen: Option<String>,
    pub why: Option<String>,
    pub reason: Option<String>,
    pub phase: Option<String>,
    pub accurate: Option<bool>,
    /// The triage policy rule that wrote an `accepted`.
    pub rule: Option<String>,
    pub tier: Option<u32>,
    pub steered: bool,
    pub to: Option<To>,
    /// Why the fold refused the record. A refused record changed nothing.
    pub refused: Option<String>,
}

/// Each item's events, for the open item and its children.
pub type Activities = BTreeMap<String, Vec<ActivityEvent>>;

/// The events the fold took. Everything the panel counts, sums or states as fact reads these.
pub fn accepted(events: &[ActivityEvent]) -> impl DoubleEndedIterator<Item = &ActivityEvent> {
    events.iter().filter(|e| e.refused.is_none())
}

/// `40 s ago`, `3 min ago`, or `in 50 s` for a time ahead. Exact enough to judge whether an
/// agent is stuck.
pub fn since(ms: f64, now: f64) -> String {
    let diff = ((now - ms) / 1000.0).round() as i64;
    let s = diff.abs();
    let span = if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{} min", (s as f64 / 60.0).round() as i64)
    } else if s < 86_400 {
        format!("{} h", (s as f64 / 3600.0).round() as i64)
    } else {
        format!("{} d", (s as f64 / 86_400.0).round() as i64)
    };
    if s < 5 && diff >= 0 {
        return "just now".into();
    }
    if diff >= 0 {
        format!("{span} ago")
    } else {
        format!("in {span}")
    }
}

/// A time as `2025-12-16 08:00:00 UTC`, for the title beside a relative time.
pub fn abs_time(ms: f64) -> String {
    let secs = (ms / 1000.0).floor() as i64;
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Days since 1970 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// The newest event of an attempt that the agent itself wrote.
fn last_write(events: &[ActivityEvent], attempt: u32) -> Option<&ActivityEvent> {
    accepted(events).rev().find(|e| {
        e.attempt == Some(attempt)
            && !matches!(e.kind.as_str(), "note" | "rated" | "attempt_closed")
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ok,
    /// A person has to act, or the agent looks stuck.
    Warn,
    Plain,
}

impl Tone {
    pub fn key(self) -> &'static str {
        match self {
            Tone::Ok => "ok",
            Tone::Warn => "warn",
            Tone::Plain => "plain",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NowLine {
    pub text: String,
    pub tone: Tone,
}

/// What an item waits on besides a person: the items it is blocked by, or its pull request's checks.
pub fn waits_text(item: &ItemRow, blocked: &[BlockedRow]) -> Option<String> {
    if let Some(row) = blocked.iter().find(|b| b.id == item.id)
        && !row.waits_on.is_empty()
    {
        let ids: Vec<&str> = row.waits_on.iter().map(|b| b.id.as_str()).collect();
        return Some(format!("waiting on {}", ids.join(", ")));
    }
    if item.pr_checks.as_deref() == Some("pending") {
        let pr = pr_text(item)
            .and_then(|t| t.split(',').next().map(str::to_string))
            .unwrap_or_else(|| "its pull request".into());
        return Some(format!("waiting on the checks of {pr}"));
    }
    None
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().chain(c).collect(),
        None => String::new(),
    }
}

/// One plain sentence for the top of the panel: who holds the item and how recently it moved,
/// or why it is not moving and who must act. `now` is the page clock.
pub fn now_line(
    item: &ItemRow,
    blocked: &[BlockedRow],
    events: &[ActivityEvent],
    now: f64,
) -> NowLine {
    // A hold can outlive the reason to wait on a person: while the item is in Needs you,
    // nobody is working it.
    if let (Some(holder), Some(attempt)) = (&item.holder, item.held_attempt)
        && item.stage != "needs_you"
    {
        let last = item
            .active_ms
            .or_else(|| last_write(events, attempt).map(|e| e.at_ms));
        let quiet = match last {
            None => "no activity recorded yet".to_string(),
            Some(l) => format!("last tracker write {}", since(l, now)),
        };
        // Renewals are not recorded, so a passed claim-time deadline says nothing about a live agent.
        let lapse = match item.hold_deadline_ms {
            Some(d) if d > now => format!(". Claimed with a deadline {}", since(d, now)),
            _ => String::new(),
        };
        let alive = beat(item.holder_alive_ms, now);
        let process = alive
            .as_ref()
            .map(|b| format!(", {}", b.text))
            .unwrap_or_default();
        return NowLine {
            text: format!(
                "{holder} is working on this, attempt {attempt}, {quiet}{process}{lapse}."
            ),
            tone: if alive.is_some_and(|b| b.silent) {
                Tone::Warn
            } else {
                Tone::Ok
            },
        };
    }
    let waits = waits_text(item, blocked)
        .map(|w| format!(", {w}"))
        .unwrap_or_default();
    let plain = |text: String| NowLine {
        text,
        tone: Tone::Plain,
    };
    match item.stage.as_str() {
        "needs_you" => {
            let why = needs_line(item);
            let why = why.strip_suffix('.').unwrap_or(&why);
            NowLine {
                text: format!("Waiting for a person: {}.", lower_first(why)),
                tone: Tone::Warn,
            }
        }
        "blocked" => NowLine {
            text: format!("Blocked{waits}."),
            tone: Tone::Warn,
        },
        "ready" => {
            if let Some(held) = block_text(item, now) {
                return NowLine {
                    text: format!("{held}. No agent will take it until then."),
                    tone: Tone::Warn,
                };
            }
            plain(match item.assignee_person() {
                Some(who) => format!("Assigned to {who}; no agent will take it."),
                None => "Ready. No agent has claimed it yet.".into(),
            })
        }
        "in_review" => plain(format!(
            "Finished, in review{waits}. A person decides next."
        )),
        "done" | "closed" => plain(format!("{}.", stage_label(&item.stage))),
        other => plain(format!("{}{waits}.", stage_label(other))),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TimelineEntry {
    pub offset: f64,
    pub at_ms: f64,
    /// What happened, in a few words.
    pub title: String,
    /// Who did it, with the attempt when there is one.
    pub who: String,
    /// Recorded text that goes with it, such as a note or a release reason.
    pub detail: Option<String>,
    /// A step's command output tail, shown folded.
    pub output: Option<String>,
    pub failed: bool,
    /// Why the fold refused the record. A refused entry changed nothing.
    pub refused: Option<String>,
    pub attempt: Option<u32>,
}

/// Plain words for the refusals a person is likely to meet; any other shows its code.
fn refused_words(code: &str) -> String {
    match code {
        "bad_usage" => "the usage it reported is not allowed",
        "not_holder" => "the writer does not hold the item",
        "wrong_attempt" => "it names an attempt that is not the held one",
        "actor_not_allowed" => "the writer may not do this",
        "closed" => "the item is closed",
        "not_ready" => "the item is not ready for it",
        other => return other.replace('_', " "),
    }
    .into()
}

fn why_words(why: &str) -> String {
    match why {
        "failed" => "it failed",
        "waits_on_person" => "it waits on a person",
        "waits_on_outside" => "it waits on something outside",
        other => other,
    }
    .into()
}

fn joined(parts: &[Option<String>], sep: &str) -> Option<String> {
    let parts: Vec<&str> = parts
        .iter()
        .flatten()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(sep))
}

struct Described {
    title: String,
    detail: Option<String>,
    output: Option<String>,
    failed: bool,
}

fn describe(e: &ActivityEvent) -> Described {
    let d = |title: String, detail: Option<String>| Described {
        title,
        detail,
        output: None,
        failed: false,
    };
    let released_why = || why_words(e.why.as_deref().unwrap_or("failed"));
    match e.kind.as_str() {
        "claimed" => d("Claimed".into(), None),
        "progress" => d("Progress note".into(), e.text.clone()),
        "step" => Described {
            title: format!("Ran {}", e.command.as_deref().unwrap_or("a command")),
            detail: Some(format!(
                "exit {}",
                e.exit_code.map_or("?".to_string(), |c| c.to_string())
            )),
            output: e.output.clone(),
            failed: e.exit_code.unwrap_or(0) != 0,
        },
        "edit" => d(
            format!("Edited {}", e.file.as_deref().unwrap_or("a file")),
            None,
        ),
        "decision" => d(
            format!("Decided: {}", e.chosen.as_deref().unwrap_or("")),
            joined(&[e.phase.clone(), e.why.clone()], ": "),
        ),
        "question" => d("Asked a question".into(), e.text.clone()),
        "answer" => d(
            "Answered".into(),
            e.chosen.clone().or_else(|| e.text.clone()),
        ),
        "note" => d(
            if e.steered { "Steered" } else { "Note" }.into(),
            e.text.clone(),
        ),
        "done" => d("Finished the attempt".into(), None),
        "released" => Described {
            failed: e.why.as_deref().is_none_or(|w| w == "failed"),
            ..d(
                "Released the item".into(),
                Some(joined(&[Some(released_why()), e.reason.clone()], ": ").unwrap_or_default()),
            )
        },
        "gave_up" => Described {
            failed: true,
            ..d("Gave up".into(), e.reason.clone())
        },
        "attempt_closed" => d("Attempt closed by a person".into(), None),
        "rated" => Described {
            failed: e.accurate == Some(false),
            ..d(
                if e.accurate == Some(true) {
                    "Summary marked accurate"
                } else {
                    "Summary marked not accurate"
                }
                .into(),
                None,
            )
        },
        "accepted" => {
            let tier = e.tier.map(|t| format!(" at tier {t}")).unwrap_or_default();
            d(
                match &e.rule {
                    Some(rule) => format!("Admitted by policy {rule}{tier}"),
                    None => format!("Accepted{tier}"),
                },
                None,
            )
        }
        "admission_undone" => d(
            "Policy acceptance taken back".into(),
            Some("Back in Triage; the policy leaves it alone now".into()),
        ),
        "tier" => d(
            format!(
                "Tier set to {}",
                e.tier.map_or("?".into(), |t| t.to_string())
            ),
            None,
        ),
        "taken" => d("Taken".into(), None),
        "reassigned" => d(
            match &e.to {
                Some(To::Person { person }) => format!("Assigned to {person}"),
                Some(To::Agent { agent }) => format!("Assigned to {agent}"),
                None => "Unassigned".into(),
            },
            None,
        ),
        "closed" => d("Closed".into(), e.reason.clone().or_else(|| e.why.clone())),
        "reopened" => d("Reopened".into(), None),
        other => d(other.replace('_', " "), None),
    }
}

/// The item's events newest first, as the timeline shows them.
pub fn timeline(events: &[ActivityEvent]) -> Vec<TimelineEntry> {
    events
        .iter()
        .rev()
        .map(|e| {
            let d = describe(e);
            let who = match e.attempt {
                Some(a) => format!("{}, attempt {a}", e.by),
                None => e.by.clone(),
            };
            match &e.refused {
                Some(code) => TimelineEntry {
                    offset: e.offset,
                    at_ms: e.at_ms,
                    who,
                    attempt: e.attempt,
                    title: format!("Refused: {}", d.title),
                    detail: joined(
                        &[
                            Some(format!(
                                "Refused, {}. It did not take effect",
                                refused_words(code)
                            )),
                            d.detail,
                        ],
                        ". ",
                    ),
                    output: None,
                    failed: true,
                    refused: Some(code.clone()),
                },
                None => TimelineEntry {
                    offset: e.offset,
                    at_ms: e.at_ms,
                    who,
                    attempt: e.attempt,
                    title: d.title,
                    detail: d.detail,
                    output: d.output,
                    failed: d.failed,
                    refused: None,
                },
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct AttemptHistory {
    pub attempt: u32,
    pub by: String,
    pub started_ms: f64,
    /// `Working`, `Finished`, `Released: ...`, `Gave up: ...`, `Closed by a person`, or `Waiting on a person`.
    pub outcome: String,
    /// The last progress note of the attempt, which is what it handed off.
    pub summary: Option<String>,
    /// A person's latest mark of the summary, or None if nobody marked it.
    pub accurate: Option<bool>,
    pub cost_micros: f64,
    pub steps: u32,
    pub failed_steps: u32,
}

/// One row per attempt, oldest first. A held attempt shows as working.
pub fn history(events: &[ActivityEvent], item: &ItemRow) -> Vec<AttemptHistory> {
    let mut by: BTreeMap<u32, AttemptHistory> = BTreeMap::new();
    for e in accepted(events) {
        let Some(n) = e.attempt else { continue };
        let a = by.entry(n).or_insert_with(|| AttemptHistory {
            attempt: n,
            by: e.by.clone(),
            started_ms: e.at_ms,
            outcome: "Working".into(),
            summary: None,
            accurate: None,
            cost_micros: 0.0,
            steps: 0,
            failed_steps: 0,
        });
        a.cost_micros += e.cost_micros.unwrap_or(0.0);
        match e.kind.as_str() {
            "claimed" => {
                a.by = e.by.clone();
                a.started_ms = e.at_ms;
            }
            "progress" => {
                if let Some(t) = e.text.as_ref().filter(|t| !t.is_empty()) {
                    a.summary = Some(t.clone());
                }
            }
            "step" => {
                a.steps += 1;
                if e.exit_code.unwrap_or(0) != 0 {
                    a.failed_steps += 1;
                }
            }
            "done" => a.outcome = "Finished".into(),
            "released" => {
                a.outcome = format!(
                    "Released: {}",
                    joined(
                        &[
                            Some(why_words(e.why.as_deref().unwrap_or("failed"))),
                            e.reason.clone()
                        ],
                        ", "
                    )
                    .unwrap_or_default()
                )
            }
            "gave_up" => {
                a.outcome = format!("Gave up: {}", e.reason.as_deref().unwrap_or(""))
                    .trim()
                    .to_string()
            }
            "attempt_closed" => a.outcome = "Closed by a person".into(),
            "question" => a.outcome = "Waiting on a person".into(),
            "rated" => a.accurate = e.accurate,
            _ => {}
        }
    }
    let held = item.holder.as_ref().and(item.held_attempt);
    // A hold that outlives a question still waits on the person while the item is in Needs you.
    let waiting = item.stage == "needs_you";
    by.into_values()
        .map(|mut a| {
            if Some(a.attempt) == held {
                if waiting && a.outcome == "Working" {
                    a.outcome = "Waiting on a person".into();
                } else if !waiting && a.outcome == "Waiting on a person" {
                    a.outcome = "Working".into();
                }
            }
            a
        })
        .collect()
}

/// Micro-dollars as `$1.25`, or `under $0.01` for a charge that rounds to nothing.
pub fn money(micros: f64) -> String {
    if micros <= 0.0 {
        "$0.00".into()
    } else if micros < 5_000.0 {
        "under $0.01".into()
    } else {
        format!("${:.2}", micros / 1_000_000.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LinkedChild {
    pub id: String,
    pub work: String,
    pub title: String,
    pub stage: String,
    /// The answer the child recorded, when it has one.
    pub answer: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Linked {
    pub children: Vec<LinkedChild>,
    /// Items held back by this one.
    pub blocks: Vec<(String, String)>,
}

/// The work linked to `item`: children with the answer each recorded, and what it holds back.
pub fn linked(
    item: &ItemRow,
    items: &[ItemRow],
    blocked: &[BlockedRow],
    acts: &Activities,
) -> Linked {
    let answer_of = |id: &str| {
        let ev = acts.get(id).map(Vec::as_slice).unwrap_or(&[]);
        accepted(ev)
            .rev()
            .find(|e| {
                e.kind == "answer"
                    && (e.chosen.as_ref().is_some_and(|c| !c.is_empty())
                        || e.text.as_ref().is_some_and(|t| !t.is_empty()))
            })
            .and_then(|e| e.chosen.clone().or_else(|| e.text.clone()))
    };
    Linked {
        children: items
            .iter()
            .filter(|i| i.parent.as_deref() == Some(item.id.as_str()))
            .map(|i| LinkedChild {
                id: i.id.clone(),
                work: i.work.clone().unwrap_or_else(|| "work".into()),
                title: i.title.clone(),
                stage: i.stage.clone(),
                answer: answer_of(&i.id),
            })
            .collect(),
        blocks: blocked
            .iter()
            .filter(|b| b.waits_on.iter().any(|w| w.id == item.id))
            .map(|b| (b.id.clone(), b.title.clone()))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Blocker;

    const NOW: f64 = 1_000_000.0;

    fn item() -> ItemRow {
        ItemRow {
            id: "a".into(),
            title: "A".into(),
            stage: "ready".into(),
            ..ItemRow::default()
        }
    }

    fn ev(offset: f64, kind: &str) -> ActivityEvent {
        ActivityEvent {
            offset,
            by: "w1".into(),
            kind: kind.into(),
            ..ActivityEvent::default()
        }
    }

    fn at(e: ActivityEvent, attempt: u32) -> ActivityEvent {
        ActivityEvent {
            attempt: Some(attempt),
            ..e
        }
    }

    #[test]
    fn an_absolute_time_reads_in_utc() {
        assert_eq!(abs_time(0.0), "1970-01-01 00:00:00 UTC");
        assert_eq!(abs_time(1_765_900_000_000.0), "2025-12-16 15:46:40 UTC");
    }

    #[test]
    fn since_says_how_long_ago_and_how_far_ahead() {
        assert_eq!(since(NOW - 2000.0, NOW), "just now");
        assert_eq!(since(NOW - 40_000.0, NOW), "40 s ago");
        assert_eq!(since(NOW - 180_000.0, NOW), "3 min ago");
        assert_eq!(since(NOW + 50_000.0, NOW), "in 50 s");
        assert_eq!(since(NOW + 3_000.0, NOW), "in 3 s");
    }

    #[test]
    fn the_now_line_names_the_holder_the_attempt_the_last_activity_and_the_deadline() {
        let held = ItemRow {
            stage: "held".into(),
            holder: Some("agent1".into()),
            held_attempt: Some(2),
            active_ms: Some(NOW - 40_000.0),
            hold_deadline_ms: Some(NOW + 50_000.0),
            ..item()
        };
        let n = now_line(&held, &[], &[], NOW);
        assert_eq!(
            n.text,
            "agent1 is working on this, attempt 2, last tracker write 40 s ago. Claimed with a deadline in 50 s."
        );
        assert_eq!(n.tone, Tone::Ok);
        let late = now_line(
            &ItemRow {
                hold_deadline_ms: Some(NOW - 5_000.0),
                ..held
            },
            &[],
            &[],
            NOW,
        );
        assert_eq!(
            late.text,
            "agent1 is working on this, attempt 2, last tracker write 40 s ago."
        );
    }

    #[test]
    fn the_now_line_adds_the_heartbeat_and_warns_when_it_went_quiet() {
        let held = ItemRow {
            stage: "held".into(),
            holder: Some("agent1".into()),
            held_attempt: Some(2),
            active_ms: Some(NOW - 6.0 * 60_000.0),
            ..item()
        };
        let busy = now_line(
            &ItemRow {
                holder_alive_ms: Some(NOW - 20_000.0),
                ..held.clone()
            },
            &[],
            &[],
            NOW,
        );
        assert_eq!(
            busy.text,
            "agent1 is working on this, attempt 2, last tracker write 6 min ago, process running."
        );
        assert_eq!(busy.tone, Tone::Ok);
        let stuck = now_line(
            &ItemRow {
                holder_alive_ms: Some(NOW - 9.0 * 60_000.0),
                ..held
            },
            &[],
            &[],
            NOW,
        );
        assert_eq!(
            stuck.text,
            "agent1 is working on this, attempt 2, last tracker write 6 min ago, no heartbeat for 9 min."
        );
        assert_eq!(stuck.tone, Tone::Warn);
    }

    #[test]
    fn the_now_line_says_what_a_waiting_item_waits_on() {
        let asks = ItemRow {
            stage: "needs_you".into(),
            needs: Some("question".into()),
            ..item()
        };
        assert!(
            now_line(&asks, &[], &[], NOW)
                .text
                .starts_with("Waiting for a person: ")
        );
        let row = BlockedRow {
            id: "a".into(),
            title: "A".into(),
            waits_on: vec![Blocker {
                id: "b".into(),
                title: Some("B".into()),
                ..Blocker::default()
            }],
            ..BlockedRow::default()
        };
        let blocked = ItemRow {
            stage: "blocked".into(),
            ..item()
        };
        assert_eq!(
            now_line(&blocked, &[row], &[], NOW).text,
            "Blocked, waiting on b."
        );
        let review = ItemRow {
            stage: "in_review".into(),
            pr: Some("o/r#3".into()),
            pr_checks: Some("pending".into()),
            ..item()
        };
        assert_eq!(now_line(&review, &[], &[], NOW).tone, Tone::Plain);
        assert_eq!(
            now_line(&item(), &[], &[], NOW).text,
            "Ready. No agent has claimed it yet."
        );
    }

    #[test]
    fn the_timeline_is_newest_first_and_marks_a_failed_step() {
        let step = ActivityEvent {
            command: Some("cargo test".into()),
            exit_code: Some(101),
            output: Some("boom".into()),
            ..at(ev(2.0, "step"), 1)
        };
        let t = timeline(&[ev(1.0, "claimed"), step, at(ev(3.0, "done"), 1)]);
        assert_eq!(
            t.iter().map(|e| e.offset).collect::<Vec<_>>(),
            [3.0, 2.0, 1.0]
        );
        assert_eq!(t[1].title, "Ran cargo test");
        assert!(t[1].failed);
        assert_eq!(t[1].output.as_deref(), Some("boom"));
        assert_eq!(t[1].who, "w1, attempt 1");
    }

    #[test]
    fn history_gives_each_attempt_its_outcome_summary_mark_and_cost() {
        let rows = history(
            &[
                at(ev(1.0, "claimed"), 1),
                ActivityEvent {
                    text: Some("cache fill moved".into()),
                    ..at(ev(2.0, "progress"), 1)
                },
                ActivityEvent {
                    exit_code: Some(1),
                    ..at(ev(3.0, "step"), 1)
                },
                ActivityEvent {
                    why: Some("failed".into()),
                    reason: Some("tests red".into()),
                    cost_micros: Some(300_000.0),
                    ..at(ev(4.0, "released"), 1)
                },
                at(ev(5.0, "claimed"), 2),
                ActivityEvent {
                    cost_micros: Some(1_250_000.0),
                    ..at(ev(6.0, "done"), 2)
                },
                ActivityEvent {
                    accurate: Some(true),
                    ..at(ev(7.0, "rated"), 2)
                },
            ],
            &item(),
        );
        let got: Vec<_> = rows
            .iter()
            .map(|r| {
                (
                    r.attempt,
                    r.outcome.as_str(),
                    r.accurate,
                    r.cost_micros,
                    r.failed_steps,
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (1, "Released: it failed, tests red", None, 300_000.0, 1),
                (2, "Finished", Some(true), 1_250_000.0, 0),
            ]
        );
        assert_eq!(rows[0].summary.as_deref(), Some("cache fill moved"));
        assert_eq!(money(1_250_000.0), "$1.25");
        assert_eq!(money(1_000.0), "under $0.01");
    }

    #[test]
    fn a_question_parks_the_attempt_but_the_held_attempt_reads_as_working() {
        let events = [at(ev(1.0, "claimed"), 1), at(ev(2.0, "question"), 1)];
        assert_eq!(history(&events, &item())[0].outcome, "Waiting on a person");
        let held = ItemRow {
            holder: Some("w1".into()),
            held_attempt: Some(1),
            ..item()
        };
        assert_eq!(history(&events, &held)[0].outcome, "Working");
    }

    #[test]
    fn linked_work_lists_children_with_their_answers_and_what_the_item_blocks() {
        let kid = ItemRow {
            id: "k".into(),
            parent: Some("a".into()),
            work: Some("triage".into()),
            stage: "done".into(),
            title: "Triage".into(),
            ..ItemRow::default()
        };
        let blocked_by = BlockedRow {
            id: "z".into(),
            title: "Z".into(),
            waits_on: vec![Blocker {
                id: "a".into(),
                ..Blocker::default()
            }],
            ..BlockedRow::default()
        };
        let acts: Activities = [(
            "k".to_string(),
            vec![ActivityEvent {
                chosen: Some("Rust client".into()),
                ..ev(1.0, "answer")
            }],
        )]
        .into();
        let l = linked(&item(), &[item(), kid], &[blocked_by], &acts);
        assert_eq!(
            l.children,
            [LinkedChild {
                id: "k".into(),
                work: "triage".into(),
                title: "Triage".into(),
                stage: "done".into(),
                answer: Some("Rust client".into()),
            }]
        );
        assert_eq!(l.blocks, [("z".to_string(), "Z".to_string())]);
    }

    #[test]
    fn a_refused_record_is_shown_as_refused_and_counts_for_nothing() {
        let refused = |e: ActivityEvent, why: &str| ActivityEvent {
            refused: Some(why.into()),
            ..e
        };
        let events = [
            ActivityEvent {
                at_ms: NOW - 600_000.0,
                ..at(ev(1.0, "claimed"), 1)
            },
            refused(
                ActivityEvent {
                    at_ms: NOW - 1000.0,
                    ..at(ev(2.0, "done"), 1)
                },
                "bad_usage",
            ),
            refused(
                ActivityEvent {
                    text: Some("never took".into()),
                    ..at(ev(3.0, "progress"), 1)
                },
                "not_holder",
            ),
            refused(
                ActivityEvent {
                    exit_code: Some(1),
                    ..at(ev(4.0, "step"), 1)
                },
                "closed",
            ),
            refused(at(ev(5.0, "attempt_closed"), 9), "closed"),
        ];
        let held = ItemRow {
            stage: "held".into(),
            holder: Some("w1".into()),
            held_attempt: Some(1),
            ..item()
        };
        let rows = history(&events, &held);
        let got: Vec<_> = rows
            .iter()
            .map(|r| (r.attempt, r.outcome.as_str(), r.summary.clone(), r.steps))
            .collect();
        assert_eq!(got, [(1, "Working", None, 0)]);
        let t = timeline(&events);
        assert_eq!(t[4].refused, None);
        assert_eq!(t[3].refused.as_deref(), Some("bad_usage"));
        assert_eq!(t[3].title, "Refused: Finished the attempt");
        assert!(
            t[3].detail
                .as_deref()
                .unwrap()
                .contains("did not take effect")
        );
        assert!(t[3].failed);
        let n = now_line(&held, &[], &events, NOW);
        assert!(
            n.text.contains("last tracker write 10 min ago"),
            "a refused write is not activity: {}",
            n.text
        );
        let acts: Activities = [(
            "k".to_string(),
            vec![refused(
                ActivityEvent {
                    chosen: Some("nope".into()),
                    ..ev(1.0, "answer")
                },
                "not_open_question",
            )],
        )]
        .into();
        let kid = ItemRow {
            id: "k".into(),
            parent: Some("a".into()),
            work: Some("triage".into()),
            ..item()
        };
        assert_eq!(
            linked(&item(), &[item(), kid], &[], &acts).children[0].answer,
            None
        );
    }

    #[test]
    fn a_held_item_waiting_on_a_person_never_reads_as_working() {
        let asked = [at(ev(1.0, "claimed"), 1), at(ev(2.0, "question"), 1)];
        let waiting = ItemRow {
            stage: "needs_you".into(),
            needs: Some("question".into()),
            holder: Some("w1".into()),
            held_attempt: Some(1),
            ..item()
        };
        let n = now_line(&waiting, &[], &asked, NOW);
        assert!(n.text.starts_with("Waiting for a person: "));
        assert_eq!(n.tone, Tone::Warn);
        assert_eq!(history(&asked, &waiting)[0].outcome, "Waiting on a person");
        let answered = ItemRow {
            stage: "held".into(),
            ..waiting
        };
        assert_eq!(history(&asked, &answered)[0].outcome, "Working");
    }

    #[test]
    fn the_timeline_names_the_policy_rule_and_the_take_back() {
        let acc = |offset: f64, by: &str, kind: &str| ActivityEvent {
            by: by.into(),
            ..ev(offset, kind)
        };
        let t = timeline(&[
            ActivityEvent {
                tier: Some(2),
                rule: Some("routine".into()),
                ..acc(1.0, "tracker", "accepted")
            },
            acc(2.0, "gab", "admission_undone"),
            ActivityEvent {
                tier: Some(1),
                ..acc(3.0, "gab", "accepted")
            },
        ]);
        assert_eq!(t[0].title, "Accepted at tier 1");
        assert_eq!(t[1].title, "Policy acceptance taken back");
        assert_eq!(t[2].title, "Admitted by policy routine at tier 2");
    }

    #[test]
    fn the_fold_answers_in_the_shape_this_reads() {
        let mut b = crate::board::Board::new();
        let put = |b: &mut crate::board::Board, o: u64, v: serde_json::Value| {
            assert_eq!(
                b.apply(o, &serde_json::to_vec(&v).unwrap()),
                Ok(true),
                "{v}"
            );
        };
        put(
            &mut b,
            0,
            serde_json::json!({"actor":"tracker","by":"ingest","at_ms":1000,"kind":"imported","item":"r1","source":"github","title":"t","upstream_id":"o/r#1"}),
        );
        put(
            &mut b,
            1,
            serde_json::json!({"actor":"person","by":"ana","at_ms":2000,"kind":"accepted","item":"r1","tier":2}),
        );
        let ev = b.activity("r1");
        // The import is the item's start, not something that happened on it.
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert_eq!(ev[0].kind, "accepted");
        assert_eq!(ev[0].tier, Some(2));
        assert_eq!(timeline(&ev)[0].title, "Accepted at tier 2");
    }
}
