//! File overlaps between open items, shaped for the row flag and the panel. From
//! the TypeScript page's `overlap.ts`; see docs/work-tracker.md "Files that overlap".

use std::collections::BTreeMap;

use crate::model::Overlap;

/// At most this many overlap notes on one card, and this many paths in one note.
pub const MAX_NOTES: usize = 5;
pub const MAX_FILES: usize = 10;

/// What a card shows for one overlap: the other item, the shared files, and the suggested link.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlapNote {
    pub other: String,
    pub files: Vec<String>,
    pub more_files: usize,
    /// The suggested dependency, written as `<item> waits on <item>`.
    pub suggest: String,
}

/// The overlap notes on one card, at most `MAX_NOTES` of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CardOverlaps {
    pub notes: Vec<OverlapNote>,
    pub more: usize,
}

/// Overlap notes by item id. An item with no overlaps has no entry.
pub type Overlaps = BTreeMap<String, CardOverlaps>;

/// The overlap notes for each item. Both items of a pair get a note.
pub fn overlap_notes(pairs: &[Overlap]) -> Overlaps {
    let mut cards = Overlaps::new();
    for o in pairs {
        let suggest = format!("{} waits on {}", o.then, o.first);
        let files: Vec<String> = o.files.iter().take(MAX_FILES).cloned().collect();
        let more_files = o.files.len() - files.len();
        for (id, other) in [(&o.first, &o.then), (&o.then, &o.first)] {
            let card = cards.entry(id.clone()).or_default();
            if card.notes.len() < MAX_NOTES {
                card.notes.push(OverlapNote {
                    other: other.clone(),
                    files: files.clone(),
                    more_files,
                    suggest: suggest.clone(),
                });
            } else {
                card.more += 1;
            }
        }
    }
    cards
}

/// How many items a card overlaps with, counting the notes it leaves out.
pub fn overlap_count(card: Option<&CardOverlaps>) -> usize {
    card.map_or(0, |c| c.notes.len() + c.more)
}

/// The row flag's text, or empty for an item with no overlaps.
pub fn flag_text(card: Option<&CardOverlaps>) -> String {
    match overlap_count(card) {
        0 => String::new(),
        1 => "1 file overlap".into(),
        n => format!("{n} file overlaps"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(pairs: usize) -> Option<CardOverlaps> {
        let pairs: Vec<Overlap> = (0..pairs)
            .map(|i| Overlap {
                first: "r0".into(),
                then: format!("r{}", i + 1),
                files: vec!["a.rs".into()],
            })
            .collect();
        overlap_notes(&pairs).remove("r0")
    }

    #[test]
    fn the_row_flag_counts_every_overlap_including_the_notes_a_card_leaves_out() {
        assert_eq!(flag_text(None), "");
        assert_eq!(flag_text(card(1).as_ref()), "1 file overlap");
        assert_eq!(overlap_count(card(MAX_NOTES + 2).as_ref()), MAX_NOTES + 2);
        assert_eq!(
            flag_text(card(MAX_NOTES + 2).as_ref()),
            format!("{} file overlaps", MAX_NOTES + 2)
        );
    }

    #[test]
    fn both_items_of_a_pair_get_a_note_naming_the_other() {
        let cards = overlap_notes(&[Overlap {
            first: "a".into(),
            then: "b".into(),
            files: (0..12).map(|i| format!("f{i}")).collect(),
        }]);
        assert_eq!(cards["a"].notes[0].other, "b");
        assert_eq!(cards["b"].notes[0].other, "a");
        assert_eq!(cards["b"].notes[0].suggest, "b waits on a");
        assert_eq!(cards["a"].notes[0].files.len(), MAX_FILES);
        assert_eq!(cards["a"].notes[0].more_files, 2);
    }
}
