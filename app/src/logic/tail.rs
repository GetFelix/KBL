//! Home's live tail as lines: each templated from a record's time, kind, item and actor.
//! Nothing is summarised or rewritten.

use super::activity::abs_time;
use super::card::lead;
use super::features::FeatureRow;
use crate::model::{ItemRow, TailRow};

#[derive(Clone, Debug, PartialEq)]
pub struct TailLine {
    /// The record's place in the log, which names the line.
    pub offset: u64,
    /// `12-16 08:00 UTC`. Not relative: a line that changed with the clock would be read out again.
    pub time: String,
    pub actor: String,
    pub verb: String,
    pub item: String,
    pub reference: String,
    pub title: String,
    /// The line links to a feature's page rather than an item.
    pub feature: bool,
}

fn verb(kind: &str) -> String {
    match kind {
        "claimed" => "claimed",
        "done" => "finished",
        "released" => "released",
        "gave_up" => "gave up on",
        "question" => "asked about",
        "answer" => "answered",
        "review_verdict" => "gave a verdict on",
        "accepted" => "accepted",
        "taken" => "took",
        "reassigned" => "reassigned",
        "closed" => "closed",
        "reopened" => "reopened",
        "merge_marked" => "marked merged",
        "merged" => "saw the merge of",
        "ruling_proposed" => "proposed a ruling on",
        "ruling_committed" => "committed a ruling on",
        "proposal_accepted" => "accepted a proposal on",
        "proposal_rejected" => "rejected a proposal on",
        other => return other.replace('_', " "),
    }
    .into()
}

/// The `n` newest of `events` (oldest first, as the fold keeps them), newest first. An event
/// whose item is neither in `items` nor in `features`, as one outside the shown project, is
/// left out.
pub fn tail(
    events: &[TailRow],
    items: &[ItemRow],
    features: &[FeatureRow],
    n: usize,
) -> Vec<TailLine> {
    events
        .iter()
        .rev()
        .filter_map(|e| {
            let feature = e.kind.starts_with("ruling_") || e.kind.starts_with("proposal_");
            let row = items.iter().find(|i| i.id == e.item);
            let (reference, title) = if feature {
                let title = features
                    .iter()
                    .find(|f| f.id == e.item)
                    .and_then(|f| f.title.clone())
                    .or_else(|| row.map(|i| i.title.clone()))?;
                ("feature".to_string(), title)
            } else {
                let i = row?;
                (lead(i), i.title.clone())
            };
            Some(TailLine {
                offset: e.offset,
                time: format!("{} UTC", &abs_time(e.at_ms)[5..16]),
                actor: e.by.clone(),
                verb: verb(&e.kind),
                item: e.item.clone(),
                reference,
                title,
                feature,
            })
        })
        .take(n)
        .collect()
}

/// What the page shows: `live`, or while `paused` the lines it showed when the pause began,
/// kept in `held`.
pub fn shown(held: &mut Option<Vec<TailLine>>, live: Vec<TailLine>, paused: bool) -> Vec<TailLine> {
    if !paused {
        *held = None;
        return live;
    }
    held.get_or_insert(live).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(offset: u64, kind: &str, item: &str) -> TailRow {
        TailRow {
            offset,
            at_ms: 1_765_872_000_000.0,
            by: "w1".into(),
            kind: kind.into(),
            item: item.into(),
        }
    }

    fn item(id: &str) -> ItemRow {
        ItemRow {
            id: id.into(),
            title: format!("title of {id}"),
            ..Default::default()
        }
    }

    #[test]
    fn lines_are_newest_first_and_templated_from_the_record() {
        let events = [event(1, "claimed", "a"), event(2, "gave_up", "b")];
        let lines = tail(&events, &[item("a"), item("b")], &[], 20);
        assert_eq!(lines.iter().map(|l| l.offset).collect::<Vec<_>>(), [2, 1]);
        let l = &lines[1];
        assert_eq!(
            (l.time.as_str(), l.actor.as_str(), l.verb.as_str()),
            ("12-16 08:00 UTC", "w1", "claimed")
        );
        assert_eq!(
            (l.reference.as_str(), l.title.as_str(), l.feature),
            ("a", "title of a", false)
        );
        assert_eq!(tail(&events, &[item("a"), item("b")], &[], 1).len(), 1);
    }

    #[test]
    fn an_item_out_of_scope_has_no_line_and_a_ruling_links_to_its_feature() {
        let events = [
            event(1, "claimed", "elsewhere"),
            event(2, "ruling_committed", "f"),
        ];
        let lines = tail(&events, &[item("f")], &[], 20);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].feature);
        assert_eq!(lines[0].title, "title of f");
    }

    #[test]
    fn a_pause_holds_the_lines_until_it_ends() {
        let items = [item("a")];
        let one = tail(&[event(1, "claimed", "a")], &items, &[], 20);
        let two = tail(
            &[event(1, "claimed", "a"), event(2, "done", "a")],
            &items,
            &[],
            20,
        );
        let mut held = None;
        assert_eq!(shown(&mut held, one.clone(), false), one);
        assert_eq!(shown(&mut held, one.clone(), true), one);
        assert_eq!(shown(&mut held, two.clone(), true), one);
        assert_eq!(shown(&mut held, two.clone(), false), two);
    }
}
