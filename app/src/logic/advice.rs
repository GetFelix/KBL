//! A person's adjustment of triage's advice on a proposal: what it waits on and how it should be
//! split. From the TypeScript page's `advice.ts`. Pure: the Needs-you strip draws the form and `app`
//! sends the write.

use crate::model::{ItemRow, Proposal};

/// The log format from which the tracker takes `depends_on` and `split` on a proposal edit.
pub const ADVICE_FORMAT: u32 = 17;
/// The most dependencies and split titles the tracker takes, and the longest title in bytes.
pub const MAX_ADVICE_LIST: usize = 8;
pub const MAX_SPLIT_TITLE: usize = 256;

/// Whether the item holds triage's answer that a person may adjust: unaccepted, answered, and
/// a log that takes the edit.
pub fn can_advise(i: &ItemRow) -> bool {
    i.format >= ADVICE_FORMAT
        && i.stage == "triage"
        && !i.accepted
        && i.proposal.as_ref().is_some_and(|p| p.at.is_some())
}

/// The ids in a field: separated by commas or spaces, each once, in the order typed.
pub fn parse_deps(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for d in text.split(|c: char| c == ',' || c.is_whitespace()) {
        if !d.is_empty() && !out.iter().any(|x| x == d) {
            out.push(d.to_string());
        }
    }
    out
}

/// One split title per line.
pub fn parse_split(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// The fields as the editor opens on them: the ids joined by commas, one title per line.
pub fn advice_text(p: &Proposal) -> (String, String) {
    (p.depends_on.join(", "), p.split.join("\n"))
}

/// Whether the fields differ from what triage said, so a save that changes nothing is not sent.
pub fn advice_changed(p: &Proposal, deps: &[String], split: &[String]) -> bool {
    deps != p.depends_on.as_slice() || split != p.split.as_slice()
}

/// What is wrong with the advice, in the tracker's terms, or None. The tracker and the fold
/// still decide.
pub fn check_advice(
    item: &ItemRow,
    deps: &[String],
    split: &[String],
    items: &[ItemRow],
) -> Option<String> {
    if deps.len() > MAX_ADVICE_LIST || split.len() > MAX_ADVICE_LIST {
        return Some(format!(
            "At most {MAX_ADVICE_LIST} dependencies and {MAX_ADVICE_LIST} split titles."
        ));
    }
    for d in deps {
        if *d == item.id {
            return Some(format!("{d} cannot wait on itself."));
        }
        if items
            .iter()
            .any(|i| &i.id == d && i.parent.as_deref() == Some(item.id.as_str()))
        {
            return Some(format!(
                "{d} is this item\u{2019}s own triage work, not another item."
            ));
        }
        if !items.iter().any(|i| &i.id == d) {
            return Some(format!("{d} is not an item in the log."));
        }
    }
    split
        .iter()
        .find(|t| t.len() > MAX_SPLIT_TITLE)
        .map(|long| {
            let head: String = long.chars().take(40).collect();
            format!(
                "A split title is over {MAX_SPLIT_TITLE} bytes: \u{201c}{head}\u{2026}\u{201d}."
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proposal(deps: &[&str], split: &[&str]) -> Proposal {
        Proposal {
            at: Some(40.0),
            depends_on: deps.iter().map(|s| s.to_string()).collect(),
            split: split.iter().map(|s| s.to_string()).collect(),
            ..Proposal::default()
        }
    }

    fn item(id: &str, parent: Option<&str>) -> ItemRow {
        ItemRow {
            id: id.into(),
            stage: "triage".into(),
            format: ADVICE_FORMAT,
            parent: parent.map(str::to_string),
            proposal: Some(proposal(&[], &[])),
            ..ItemRow::default()
        }
    }

    #[test]
    fn only_an_answered_unaccepted_triage_item_takes_advice() {
        let i = item("a", None);
        assert!(can_advise(&i));
        assert!(!can_advise(&ItemRow {
            accepted: true,
            ..i.clone()
        }));
        assert!(!can_advise(&ItemRow {
            format: 16,
            ..i.clone()
        }));
        assert!(!can_advise(&ItemRow {
            stage: "ready".into(),
            ..i.clone()
        }));
        assert!(!can_advise(&ItemRow {
            proposal: Some(Proposal::default()),
            ..i
        }));
    }

    #[test]
    fn the_fields_parse_each_once_and_compare_to_triage() {
        assert_eq!(parse_deps(" a, b  a,,c\n"), ["a", "b", "c"]);
        assert_eq!(parse_split("One\n\n  Two  \n"), ["One", "Two"]);
        let p = proposal(&["a", "b"], &["One", "Two"]);
        assert_eq!(
            advice_text(&p),
            ("a, b".to_string(), "One\nTwo".to_string())
        );
        let (d, s) = advice_text(&p);
        assert!(!advice_changed(&p, &parse_deps(&d), &parse_split(&s)));
        assert!(advice_changed(&p, &parse_deps("b, a"), &parse_split(&s)));
    }

    #[test]
    fn the_check_names_the_first_problem() {
        let items = vec![
            item("a", None),
            item("b", None),
            item("a-triage", Some("a")),
        ];
        let me = &items[0];
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(check_advice(me, &s(&["b"]), &s(&["One"]), &items), None);
        assert_eq!(
            check_advice(me, &s(&["a"]), &[], &items).as_deref(),
            Some("a cannot wait on itself.")
        );
        assert_eq!(
            check_advice(me, &s(&["a-triage"]), &[], &items).as_deref(),
            Some("a-triage is this item\u{2019}s own triage work, not another item.")
        );
        assert_eq!(
            check_advice(me, &s(&["zz"]), &[], &items).as_deref(),
            Some("zz is not an item in the log.")
        );
        let nine: Vec<String> = (0..9).map(|n| n.to_string()).collect();
        assert!(
            check_advice(me, &[], &nine, &items)
                .unwrap()
                .starts_with("At most 8")
        );
        let long = "x".repeat(257);
        assert!(
            check_advice(me, &[], &[long], &items)
                .unwrap()
                .starts_with("A split title is over 256 bytes")
        );
    }
}
