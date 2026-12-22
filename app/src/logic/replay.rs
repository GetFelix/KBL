//! Decision replay: the item as it was at one recorded step
//! (`docs/decision-replay.md#reading-it-back`). Everything shown comes from a record at or
//! before that step; a later one is never read, so there is no hindsight.

use crate::logic::activity::{ActivityEvent, TimelineEntry, accepted, timeline};
use crate::logic::story::{Cited, DecisionLine, Story};

/// The offsets the scrubber stops at, oldest first: the item's events the fold took, and
/// every decision, since the page keeps only an item's newest events.
pub fn steps(events: &[ActivityEvent], story: &Story) -> Vec<f64> {
    let mut at: Vec<f64> = accepted(events)
        .map(|e| e.offset)
        .chain(decisions(story).map(|(_, d)| d.offset))
        .collect();
    at.sort_by(f64::total_cmp);
    at.dedup();
    at
}

fn decisions(story: &Story) -> impl Iterator<Item = (&str, &DecisionLine)> {
    story
        .groups
        .iter()
        .flat_map(|g| g.decisions.iter().map(|d| (g.phase.as_str(), d)))
}

/// What had been recorded by one step.
#[derive(Clone, Debug, PartialEq)]
pub struct Moment {
    /// The latest decision at or before the step, with its phase. None before the first.
    pub decision: Option<(String, DecisionLine)>,
    /// The evidence that decision cites, none of it later than the step.
    pub evidence: Vec<Cited>,
    /// The record at the step. None for a decision whose event the page no longer keeps.
    pub event: Option<TimelineEntry>,
}

pub fn moment(events: &[ActivityEvent], story: &Story, at: f64) -> Moment {
    let decision = decisions(story)
        .filter(|(_, d)| d.offset <= at)
        .max_by(|a, b| a.1.offset.total_cmp(&b.1.offset))
        .map(|(phase, d)| {
            // Edits are recorded after the decision they carry out, so they stay out.
            let line = DecisionLine {
                edits: Vec::new(),
                evidence: Vec::new(),
                ..d.clone()
            };
            let evidence: Vec<Cited> = d
                .evidence
                .iter()
                .filter(|c| c.offset <= at)
                .cloned()
                .collect();
            (phase.to_owned(), line, evidence)
        });
    let event = accepted(events)
        .find(|e| e.offset == at)
        .and_then(|e| timeline(std::slice::from_ref(e)).pop());
    let (decision, evidence) = match decision {
        Some((phase, line, evidence)) => (Some((phase, line)), evidence),
        None => (None, Vec::new()),
    };
    Moment {
        decision,
        evidence,
        event,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::story::{EditLine, Group};

    fn event(offset: f64, kind: &str) -> ActivityEvent {
        ActivityEvent {
            offset,
            kind: kind.into(),
            ..ActivityEvent::default()
        }
    }

    fn decision(offset: f64) -> DecisionLine {
        DecisionLine {
            offset,
            so_far: format!("so far {offset}"),
            ..DecisionLine::default()
        }
    }

    fn story(decisions: Vec<DecisionLine>) -> Story {
        Story {
            item: "i".into(),
            rev: 0,
            attempts: Vec::new(),
            groups: vec![Group {
                phase: "fix".into(),
                decisions,
            }],
            people: Vec::new(),
            flags: Vec::new(),
        }
    }

    #[test]
    fn a_step_shows_nothing_recorded_after_it() {
        let mut first = decision(2.0);
        first.edits = vec![EditLine {
            offset: 4.0,
            file: "a.rs".into(),
            hunk: crate::logic::story::Content::Text { text: "+x".into() },
        }];
        let story = story(vec![first, decision(5.0)]);
        let events = [
            event(1.0, "claimed"),
            event(3.0, "step"),
            event(4.0, "edit"),
        ];

        let before = moment(&events, &story, 1.0);
        assert_eq!(before.decision, None);
        assert_eq!(before.event.map(|e| e.offset), Some(1.0));

        let between = moment(&events, &story, 3.0);
        let (_, d) = between.decision.expect("a decision by then");
        assert_eq!(d.so_far, "so far 2");
        assert!(d.edits.is_empty());
        assert_eq!(between.event.map(|e| e.offset), Some(3.0));
    }

    #[test]
    fn every_decision_is_a_step_and_refused_records_are_not() {
        let mut refused = event(3.0, "step");
        refused.refused = Some("not_holder".into());
        let events = [event(4.0, "claimed"), refused, event(5.0, "decision")];
        let story = story(vec![decision(2.0), decision(5.0)]);
        assert_eq!(steps(&events, &story), [2.0, 4.0, 5.0]);
        assert_eq!(moment(&events, &story, 2.0).event, None);
    }

    #[test]
    fn a_seek_in_a_50_000_record_history_takes_under_a_second() {
        let events: Vec<ActivityEvent> = (0..50_000).map(|n| event(f64::from(n), "step")).collect();
        let story = story(
            (0..50_000)
                .step_by(10)
                .map(|n| decision(f64::from(n)))
                .collect(),
        );
        let started = std::time::Instant::now();
        let at = steps(&events, &story);
        let m = moment(&events, &story, at[25_005]);
        assert!(started.elapsed().as_secs_f64() < 1.0);
        assert_eq!(m.decision.map(|(_, d)| d.offset), Some(25_000.0));
    }
}
