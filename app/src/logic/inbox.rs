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
