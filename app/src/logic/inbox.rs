//! What waits on a person, sorted oldest first and sorted into kinds. The stage and the
//! reason come from the fold.

use std::collections::BTreeMap;

use crate::model::ItemRow;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InboxKind {
    Question,
    Triage,
    Review,
    Decision,
    Outside,
}

impl InboxKind {
    pub const ALL: [InboxKind; 5] = [
        InboxKind::Question,
        InboxKind::Triage,
        InboxKind::Review,
        InboxKind::Decision,
        InboxKind::Outside,
    ];

    pub fn key(self) -> &'static str {
        match self {
            InboxKind::Question => "question",
            InboxKind::Triage => "triage",
            InboxKind::Review => "review",
            InboxKind::Decision => "decision",
            InboxKind::Outside => "outside",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            InboxKind::Question => "Questions",
            InboxKind::Triage => "Triage",
            InboxKind::Review => "Review findings",
            InboxKind::Decision => "Decisions",
            InboxKind::Outside => "Waiting outside",
        }
    }
}

/// What the item waits for, or None when it waits on nobody. A question is an agent's or
/// triage's open question; triage and review are proposals to accept or reject; outside is an
/// item an agent released to wait on something outside the team; a decision is any other
/// reason the fold puts an item in Needs you.
pub fn inbox_kind(i: &ItemRow) -> Option<InboxKind> {
    match i.needs.as_deref() {
        Some("question" | "unclear") => return Some(InboxKind::Question),
        Some("flagged") if i.wait.as_ref().is_some_and(|w| w.why == "waits_on_outside") => {
            return Some(InboxKind::Outside);
        }
        Some(_) => return Some(InboxKind::Decision),
        None => {}
    }
    if i.stage == "proposed" || (i.stage == "triage" && i.proposed_tier.is_some()) {
        return Some(if i.finding.is_some() {
            InboxKind::Review
        } else {
            InboxKind::Triage
        });
    }
    None
}

/// Everything waiting on `viewer`. An item assigned to another person is theirs, as in the tracker's queue.
pub fn inbox_for<'a>(
    items: &'a [ItemRow],
    viewer: Option<&str>,
    kind: Option<InboxKind>,
) -> Vec<&'a ItemRow> {
    items
        .iter()
        .filter(|i| {
            let Some(k) = inbox_kind(i) else { return false };
            if kind.is_some_and(|want| want != k) {
                return false;
            }
            match i.assignee_person() {
                None => true,
                Some(who) => Some(who) == viewer,
            }
        })
        .collect()
}

/// The log offset at which an item began waiting for what it waits for now.
#[derive(Clone, Debug, PartialEq)]
pub struct Waiting {
    pub key: String,
    pub at: f64,
}

/// Carries each item's wait forward: it keeps its offset while the reason stays the same, and
/// starts again at `at` when the reason changes. A question's own offset is exact and wins.
pub fn track_waiting(
    prev: &BTreeMap<String, Waiting>,
    items: &[ItemRow],
    at: f64,
) -> BTreeMap<String, Waiting> {
    let mut next = BTreeMap::new();
    for i in items {
        let Some(k) = inbox_kind(i) else { continue };
        let reason = i.needs.as_deref().unwrap_or(&i.stage);
        let q = i.question.map(|q| q.to_string()).unwrap_or_default();
        let key = format!("{}|{reason}|{q}", k.key());
        let w = match prev.get(&i.id) {
            Some(old) if old.key == key => old.clone(),
            _ => Waiting {
                key,
                at: i.question.unwrap_or(at),
            },
        };
        next.insert(i.id.clone(), w);
    }
    next
}

/// Oldest first. The fold's `waiting_at` is exact and the same after a reload; the page's own
/// `waiting` only covers a log whose fold does not record it. Ties fall back to the id.
pub fn oldest_first<'a>(
    rows: &[&'a ItemRow],
    waiting: &BTreeMap<String, Waiting>,
) -> Vec<&'a ItemRow> {
    let at = |i: &ItemRow| {
        i.waiting_at
            .or(i.question)
            .or_else(|| waiting.get(&i.id).map(|w| w.at))
            .unwrap_or(f64::MAX)
    };
    let mut out = rows.to_vec();
    out.sort_by(|a, b| {
        at(a)
            .total_cmp(&at(b))
            .then_with(|| super::by_id(&a.id, &b.id))
    });
    out
}

/// What Needs you and the panel show of a question: its recorded words, or, for triage's
/// question, what it could not settle.
pub fn question_text(i: &ItemRow, questions: &BTreeMap<u64, String>) -> String {
    if let Some(t) = i.question.and_then(|q| questions.get(&(q as u64))) {
        return t.clone();
    }
    match (i.needs.as_deref(), &i.unclear) {
        (Some("unclear"), Some(u)) => super::writes::unclear_question(u),
        _ => "The question\u{2019}s text is stored outside the log. Open the item to read it."
            .to_string(),
    }
}

/// The option a digit key picks: 1 is the first option.
pub fn option_for_key<'a>(options: &'a [String], key: &str) -> Option<&'a String> {
    let n: usize = match key {
        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => key.parse().ok()?,
        _ => return None,
    };
    options.get(n - 1)
}

/// How many of each kind wait on `viewer`, in the kinds' order.
pub fn kind_counts(items: &[ItemRow], viewer: Option<&str>) -> Vec<(InboxKind, usize)> {
    let rows = inbox_for(items, viewer, None);
    InboxKind::ALL
        .iter()
        .map(|k| {
            (
                *k,
                rows.iter().filter(|i| inbox_kind(i) == Some(*k)).count(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Assignee, Wait};

    fn row(id: &str) -> ItemRow {
        ItemRow {
            id: id.into(),
            stage: "needs_you".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_question_reads_its_recorded_words_else_what_triage_could_not_settle() {
        let mut q = row("q");
        q.needs = Some("question".into());
        q.question = Some(7.0);
        let words = BTreeMap::from([(7, "Once or per attempt?".to_string())]);
        assert_eq!(question_text(&q, &words), "Once or per attempt?");
        assert!(
            question_text(&q, &BTreeMap::new())
                .starts_with("The question’s text is stored outside")
        );
        q.needs = Some("unclear".into());
        q.question = None;
        q.unclear = Some("repo".into());
        assert!(question_text(&q, &words).contains("which repository"));
    }

    #[test]
    fn a_digit_picks_an_option_counting_from_one() {
        let o = vec!["Once".to_string(), "Per attempt".to_string()];
        assert_eq!(
            option_for_key(&o, "2").map(String::as_str),
            Some("Per attempt")
        );
        assert_eq!(option_for_key(&o, "3"), None);
        assert_eq!(option_for_key(&o, "0"), None);
        assert_eq!(option_for_key(&o, "x"), None);
    }

    #[test]
    fn counts_go_per_kind_in_the_kinds_order() {
        let mut a = row("a");
        a.needs = Some("question".into());
        let mut b = row("b");
        b.needs = Some("blocked".into());
        let c = kind_counts(&[a, b], None);
        assert_eq!(c[0], (InboxKind::Question, 1));
        assert_eq!(c[3], (InboxKind::Decision, 1));
        assert_eq!(c.iter().map(|(_, n)| n).sum::<usize>(), 2);
    }

    #[test]
    fn each_wait_has_its_kind() {
        let mut q = row("q");
        q.needs = Some("unclear".into());
        assert_eq!(inbox_kind(&q), Some(InboxKind::Question));
        let mut o = row("o");
        o.needs = Some("flagged".into());
        o.wait = Some(Wait {
            why: "waits_on_outside".into(),
            reason: None,
        });
        assert_eq!(inbox_kind(&o), Some(InboxKind::Outside));
        o.wait = Some(Wait {
            why: "waits_on_person".into(),
            reason: None,
        });
        assert_eq!(inbox_kind(&o), Some(InboxKind::Decision));
        let mut p = ItemRow {
            id: "p".into(),
            stage: "triage".into(),
            proposed_tier: Some(2),
            ..Default::default()
        };
        assert_eq!(inbox_kind(&p), Some(InboxKind::Triage));
        p.finding = Some(4.0);
        assert_eq!(inbox_kind(&p), Some(InboxKind::Review));
        assert_eq!(
            inbox_kind(&ItemRow {
                id: "r".into(),
                stage: "ready".into(),
                ..Default::default()
            }),
            None
        );
    }

    #[test]
    fn an_item_taken_by_someone_else_is_theirs() {
        let mut a = row("a");
        a.needs = Some("taken".into());
        a.assignee = Some(Assignee::Person {
            person: "ana".into(),
        });
        let mut b = row("b");
        b.needs = Some("blocked".into());
        let items = vec![a, b];
        let ids = |v: Vec<&ItemRow>| v.iter().map(|i| i.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(inbox_for(&items, Some("ana"), None)), ["a", "b"]);
        assert_eq!(ids(inbox_for(&items, Some("bo"), None)), ["b"]);
        assert_eq!(
            ids(inbox_for(&items, None, Some(InboxKind::Question))),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_wait_keeps_its_offset_until_its_reason_changes() {
        let mut a = row("a");
        a.needs = Some("blocked".into());
        let w1 = track_waiting(&BTreeMap::new(), std::slice::from_ref(&a), 5.0);
        let w2 = track_waiting(&w1, std::slice::from_ref(&a), 9.0);
        assert_eq!(w2["a"].at, 5.0);
        a.needs = Some("over_budget".into());
        assert_eq!(
            track_waiting(&w2, std::slice::from_ref(&a), 12.0)["a"].at,
            12.0
        );
    }

    #[test]
    fn oldest_waits_come_first_and_ties_go_by_id() {
        let mut a = row("b");
        a.waiting_at = Some(3.0);
        let mut b = row("a");
        b.waiting_at = Some(3.0);
        let mut c = row("c");
        c.question = Some(1.0);
        let d = row("d");
        let out = oldest_first(&[&d, &a, &b, &c], &BTreeMap::new());
        assert_eq!(
            out.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["c", "a", "b", "d"]
        );
    }
}
