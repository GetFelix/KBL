//! Needs you's facts about a waiting item, and the answers on their way to a worker
//! (docs/design/kbl-builds-kbl.md, "Decision lifecycle and failure handling"). Nothing here
//! picks an answer.

use std::collections::BTreeMap;

use super::writes::{Answered, answer_text};
use crate::model::ItemRow;

/// A wait with no owner turns overdue after a day. It is only marked: nothing is chosen for it.
pub const OVERDUE_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;

/// What Needs you says about one waiting item, beside its question or proposal.
#[derive(Clone, Debug, PartialEq)]
pub struct DecisionFacts {
    /// The person it is assigned to, or None when the whole team owns it.
    pub owner: Option<String>,
    /// How long it has waited on a person, or None when the log does not say.
    pub age_ms: Option<f64>,
    /// No owner, and it has waited longer than `OVERDUE_MS`.
    pub overdue: bool,
    /// How many open items it holds back, directly or through others.
    pub blocks: u32,
}

pub fn decision_facts(i: &ItemRow, now: f64) -> DecisionFacts {
    let owner = i.assignee_person().map(str::to_string);
    let age_ms = i.waiting_ms.map(|w| (now - w).max(0.0));
    DecisionFacts {
        overdue: owner.is_none() && age_ms.is_some_and(|a| a > OVERDUE_MS),
        owner,
        age_ms,
        blocks: i.holds_up.unwrap_or(0),
    }
}

/// `3 min`, `5 h`, `2 d`: a wait as Needs you shows it.
pub fn wait_text(ms: f64) -> String {
    let min = (ms / 60_000.0).floor() as u64;
    if min < 1 {
        return "under a minute".into();
    }
    if min < 60 {
        return format!("{min} min");
    }
    let hours = min / 60;
    if hours < 48 {
        return format!("{hours} h");
    }
    format!("{} d", hours / 24)
}

/// The line of facts under a waiting item, such as `Owner: gabriel · waiting 5 h · blocks 2 items`.
pub fn facts_line(f: &DecisionFacts) -> String {
    let mut parts = vec![match &f.owner {
        Some(o) => format!("Owner: {o}"),
        None => "No owner: anyone in the team may answer".to_string(),
    }];
    if let Some(a) = f.age_ms {
        parts.push(format!("waiting {}", wait_text(a)));
    }
    if f.blocks > 0 {
        parts.push(format!(
            "blocks {}",
            super::plural(f.blocks as usize, "item", "items")
        ));
    }
    if f.overdue {
        parts.push("overdue".into());
    }
    parts.join(" · ")
}

/// An answered item while its answer is on its way: waiting for a worker, or picked up by one.
#[derive(Clone, Debug, PartialEq)]
pub struct AnsweredRow {
    pub item: String,
    pub title: String,
    pub by: String,
    pub answer: String,
    /// None while no worker has picked the item up since the answer.
    pub holder: Option<(String, u32)>,
}

/// The answered items to show, oldest answer first: each until it finishes, asks again, or the
/// worker that picked it up lets it go.
pub fn answered_rows(items: &[ItemRow], answered: &BTreeMap<String, Answered>) -> Vec<AnsweredRow> {
    let mut rows: Vec<(u64, AnsweredRow)> = items
        .iter()
        .filter_map(|i| {
            let a = answered.get(&i.id)?;
            let finished = matches!(
                i.stage.as_str(),
                "done" | "in_review" | "closed" | "rejected"
            );
            if finished || i.question.is_some() {
                return None;
            }
            if let Some((agent, _)) = &a.picked_up
                && i.holder.as_deref() != Some(agent.as_str())
            {
                return None;
            }
            Some((
                a.at,
                AnsweredRow {
                    item: i.id.clone(),
                    title: i.title.clone(),
                    by: a.by.clone(),
                    answer: answer_text(a),
                    holder: a.picked_up.clone(),
                },
            ))
        })
        .collect();
    rows.sort_by_key(|(at, _)| *at);
    rows.into_iter().map(|(_, r)| r).collect()
}

/// What an answered row says of where its answer is.
pub fn answered_status(r: &AnsweredRow) -> String {
    match &r.holder {
        Some((agent, attempt)) => format!("Picked up by {agent}, attempt {attempt}"),
        None => "Answered, waiting for a worker".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::group_by::tests_support::item;
    use crate::model::Assignee;

    const H: f64 = 3_600_000.0;

    #[test]
    fn facts_say_who_owns_a_wait_how_long_and_what_it_holds_back() {
        let mut i = item("a");
        i.waiting_ms = Some(0.0);
        i.holds_up = Some(2);
        let f = decision_facts(&i, 30.0 * H);
        assert!(f.overdue);
        assert_eq!(
            facts_line(&f),
            "No owner: anyone in the team may answer · waiting 30 h · blocks 2 items · overdue"
        );
        i.assignee = Some(Assignee::Person {
            person: "gabriel".into(),
        });
        i.holds_up = Some(1);
        let f = decision_facts(&i, 5.0 * H);
        assert!(!f.overdue);
        assert_eq!(
            facts_line(&f),
            "Owner: gabriel · waiting 5 h · blocks 1 item"
        );
        assert_eq!(
            facts_line(&decision_facts(&item("b"), 0.0)),
            "No owner: anyone in the team may answer"
        );
    }

    #[test]
    fn a_wait_reads_in_minutes_hours_then_days() {
        assert_eq!(wait_text(30_000.0), "under a minute");
        assert_eq!(wait_text(3.0 * 60_000.0), "3 min");
        assert_eq!(wait_text(47.0 * H), "47 h");
        assert_eq!(wait_text(50.0 * H), "2 d");
    }

    #[test]
    fn an_answer_shows_until_its_worker_lets_it_go_or_the_item_asks_again() {
        let a = |at: u64, picked: Option<(&str, u32)>| Answered {
            question: 1,
            at,
            by: "ana".into(),
            text: String::new(),
            chosen: Some("Once".into()),
            picked_up: picked.map(|(w, n)| (w.to_string(), n)),
        };
        let mut items = vec![item("x"), item("y"), item("z"), item("w")];
        items[1].holder = Some("sup-a".into());
        items[2].question = Some(9.0);
        items[3].holder = Some("sup-b".into());
        let answered = BTreeMap::from([
            ("x".to_string(), a(5, None)),
            ("y".to_string(), a(3, Some(("sup-a", 2)))),
            ("z".to_string(), a(1, None)),
            // Picked up by sup-a, now held by another worker: sup-a let it go.
            ("w".to_string(), a(2, Some(("sup-a", 1)))),
        ]);
        let rows = answered_rows(&items, &answered);
        assert_eq!(
            rows.iter().map(|r| r.item.as_str()).collect::<Vec<_>>(),
            ["y", "x"]
        );
        assert_eq!(answered_status(&rows[0]), "Picked up by sup-a, attempt 2");
        assert_eq!(answered_status(&rows[1]), "Answered, waiting for a worker");
        assert_eq!(rows[1].answer, "Once");
    }
}
