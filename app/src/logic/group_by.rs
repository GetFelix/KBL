//! Group by: the fields an item row already has, as a table. A key adds one entry here and the
//! list, the address, saved views, the toolbar and the palette all pick it up. From
//! the TypeScript page's `group-by.ts`.

use std::cmp::Ordering;

use crate::logic::stages::{STAGES, stage_label};
use crate::logic::views::View;
use crate::model::ItemRow;

/// One way to group. `value` is the item's value, or None when the log recorded none (those
/// items group last, under `none`).
pub struct GroupKey {
    pub id: &'static str,
    /// Shown in the toolbar and the palette.
    pub label: &'static str,
    pub value: fn(&ItemRow) -> Option<String>,
    pub name: fn(&str) -> String,
    pub compare: fn(&str, &str) -> Ordering,
    /// The heading of the group of items with no value.
    pub none: &'static str,
}

/// Text order the way `localeCompare(a, b, undefined, { numeric: true })` sorts: digit runs by
/// their number, letters without regard to case first.
pub fn natural(a: &str, b: &str) -> Ordering {
    fn runs(s: &str) -> Vec<(bool, String)> {
        let mut out: Vec<(bool, String)> = Vec::new();
        for c in s.chars() {
            let digit = c.is_ascii_digit();
            match out.last_mut() {
                Some((d, run)) if *d == digit => run.push(c),
                _ => out.push((digit, c.to_string())),
            }
        }
        out
    }
    let (ra, rb) = (runs(a), runs(b));
    for (x, y) in ra.iter().zip(rb.iter()) {
        let o = match (x.0, y.0) {
            (true, true) => {
                let (p, q) = (x.1.trim_start_matches('0'), y.1.trim_start_matches('0'));
                p.len().cmp(&q.len()).then_with(|| p.cmp(q))
            }
            _ => x.1.to_lowercase().cmp(&y.1.to_lowercase()),
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    ra.len()
        .cmp(&rb.len())
        .then_with(|| b.cmp(a))
        .then(Ordering::Equal)
}

fn some(v: Option<&str>) -> Option<String> {
    v.filter(|v| !v.is_empty()).map(str::to_string)
}

fn as_is(v: &str) -> String {
    v.to_string()
}

fn stage_at(s: &str) -> usize {
    STAGES
        .iter()
        .position(|(k, _)| *k == s)
        .unwrap_or(STAGES.len())
}

fn size_rank(s: &str) -> usize {
    ["XS", "S", "M", "L", "XL"]
        .iter()
        .position(|k| k.eq_ignore_ascii_case(s))
        .unwrap_or(99)
}

fn kind_name(v: &str) -> String {
    let mut c = v.chars();
    match c.next() {
        Some(f) => f
            .to_uppercase()
            .chain(c)
            .collect::<String>()
            .replace('_', " "),
        None => String::new(),
    }
}

pub const GROUP_KEYS: &[GroupKey] = &[
    GroupKey {
        id: "stage",
        label: "Stage",
        value: |i| some(Some(&i.stage)),
        name: stage_label,
        compare: |a, b| stage_at(a).cmp(&stage_at(b)).then_with(|| natural(a, b)),
        none: "No stage",
    },
    GroupKey {
        id: "tier",
        label: "Tier",
        value: |i| i.tier.map(|t| t.to_string()),
        name: |v| format!("Tier {v}"),
        compare: natural,
        none: "No tier",
    },
    GroupKey {
        id: "repo",
        label: "Repo",
        value: |i| some(i.repo.as_deref()),
        name: as_is,
        compare: natural,
        none: "No repo",
    },
    GroupKey {
        id: "kind",
        label: "Kind",
        value: |i| some(i.work.as_deref()),
        name: kind_name,
        compare: natural,
        none: "No kind",
    },
    GroupKey {
        id: "milestone",
        label: "Milestone",
        value: |i| some(i.milestone.as_deref()),
        name: as_is,
        compare: natural,
        none: "No milestone",
    },
    // An item has several labels but sits in one group: the first in alphabetical order.
    GroupKey {
        id: "label",
        label: "Label",
        value: |i| {
            let mut labels = i.labels.clone().unwrap_or_default();
            labels.sort_by(|a, b| natural(a, b));
            some(labels.first().map(String::as_str))
        },
        name: as_is,
        compare: natural,
        none: "No label",
    },
    GroupKey {
        id: "type",
        label: "Type",
        value: |i| {
            some(
                i.class_
                    .as_ref()
                    .and_then(|c| c.item_type.as_ref())
                    .map(|t| t.value.as_str()),
            )
        },
        name: as_is,
        compare: natural,
        none: "No type",
    },
    GroupKey {
        id: "area",
        label: "Area",
        value: |i| {
            some(
                i.class_
                    .as_ref()
                    .and_then(|c| c.area.as_ref())
                    .map(|t| t.value.as_str()),
            )
        },
        name: as_is,
        compare: natural,
        none: "No area",
    },
    GroupKey {
        id: "size",
        label: "Size",
        value: |i| {
            some(
                i.class_
                    .as_ref()
                    .and_then(|c| c.size.as_ref())
                    .map(|t| t.value.as_str()),
            )
        },
        name: as_is,
        compare: |a, b| size_rank(a).cmp(&size_rank(b)).then_with(|| natural(a, b)),
        none: "No size",
    },
    GroupKey {
        id: "assignee",
        label: "Assignee",
        value: |i| match (i.assignee_person(), i.assignee_agent()) {
            (Some(p), _) => some(Some(p)),
            (_, Some(a)) => Some(format!("agent:{a}")),
            _ => None,
        },
        // People first, then agents.
        compare: |a, b| {
            a.starts_with("agent:")
                .cmp(&b.starts_with("agent:"))
                .then_with(|| natural(a, b))
        },
        name: |v| match v.strip_prefix("agent:") {
            Some(a) => format!("Agent {a}"),
            None => v.to_string(),
        },
        none: "Unassigned",
    },
];

/// The "no grouping" choice, kept apart from the keys because it groups nothing.
pub const NO_GROUP: &str = "none";

pub fn is_group_by(v: &str) -> bool {
    v == NO_GROUP || GROUP_KEYS.iter().any(|k| k.id == v)
}

/// What each view groups by until a person picks another. The inbox is cleared oldest first,
/// so it stays one list.
pub fn default_group(view: View) -> &'static str {
    if view == View::Inbox {
        NO_GROUP
    } else {
        "stage"
    }
}

pub fn effective_group(view: View, group: Option<&str>) -> String {
    match group {
        Some(g) if is_group_by(g) => g.to_string(),
        _ => default_group(view).to_string(),
    }
}

pub fn group_label(id: &str) -> String {
    if id == NO_GROUP {
        return "None".into();
    }
    GROUP_KEYS
        .iter()
        .find(|k| k.id == id)
        .map_or_else(|| id.to_string(), |k| k.label.to_string())
}

/// Names one collapsed group, per view and per grouping, so a collapse in one does not leak
/// into another.
pub fn collapse_key(view: View, by: &str, value: &str) -> String {
    format!("{}|{by}|{value}", view.key())
}

/// One group of items: its value (empty for the items with none), heading and items.
#[derive(Clone, Debug, PartialEq)]
pub struct Grouped {
    pub value: String,
    pub label: String,
    pub items: Vec<ItemRow>,
}

/// Items split by `by`, keeping their order inside each group; groups ordered by the key, the
/// empty one last.
pub fn group_items(items: &[ItemRow], by: &str) -> Vec<Grouped> {
    let Some(key) = GROUP_KEYS.iter().find(|k| k.id == by) else {
        return Vec::new();
    };
    let mut split: Vec<(String, Vec<ItemRow>)> = Vec::new();
    for item in items {
        let v = (key.value)(item).unwrap_or_default();
        match split.iter_mut().find(|(k, _)| *k == v) {
            Some((_, rows)) => rows.push(item.clone()),
            None => split.push((v, vec![item.clone()])),
        }
    }
    split.sort_by(|(a, _), (b, _)| match (a.is_empty(), b.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        _ => (key.compare)(a, b),
    });
    split
        .into_iter()
        .map(|(value, rows)| Grouped {
            label: if value.is_empty() {
                key.none.to_string()
            } else {
                (key.name)(&value)
            },
            value,
            items: rows,
        })
        .collect()
}

/// Rows for tests across the list modules.
#[cfg(test)]
pub mod tests_support {
    use crate::model::ItemRow;

    pub fn item(id: &str) -> ItemRow {
        ItemRow {
            id: id.into(),
            title: id.into(),
            stage: "ready".into(),
            ..ItemRow::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::item;
    use super::*;
    use crate::model::{Assignee, ItemClass, Tag};

    fn tag(v: &str) -> Option<Tag> {
        Some(Tag {
            value: v.into(),
            by: "person".into(),
        })
    }

    fn labels(groups: Vec<Grouped>) -> Vec<(String, String)> {
        groups
            .into_iter()
            .map(|g| (g.label, g.items.iter().map(|i| i.id.as_str()).collect()))
            .collect()
    }

    fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    pub fn sample() -> Vec<ItemRow> {
        let person = |p: &str| Some(Assignee::Person { person: p.into() });
        vec![
            ItemRow {
                tier: Some(2),
                repo: Some("x/one".into()),
                work: Some("fix".into()),
                assignee: person("ana"),
                ..item("a")
            },
            ItemRow {
                tier: Some(1),
                repo: Some("x/two".into()),
                work: Some("fix".into()),
                stage: "needs_you".into(),
                ..item("b")
            },
            ItemRow {
                tier: Some(1),
                repo: Some("x/one".into()),
                assignee: Some(Assignee::Agent {
                    agent: "bot".into(),
                }),
                ..item("c")
            },
            ItemRow {
                tier: Some(10),
                work: Some("review".into()),
                stage: "triage".into(),
                ..item("d")
            },
            ItemRow {
                tier: Some(2),
                repo: Some("x/one".into()),
                work: Some("fix".into()),
                assignee: person("ana"),
                ..item("e")
            },
        ]
    }

    #[test]
    fn every_key_groups_by_its_field_in_its_own_order_and_no_value_groups_last() {
        let items = sample();
        assert_eq!(
            labels(group_items(&items, "tier")),
            pairs(&[("Tier 1", "bc"), ("Tier 2", "ae"), ("Tier 10", "d")])
        );
        assert_eq!(
            labels(group_items(&items, "repo")),
            pairs(&[("x/one", "ace"), ("x/two", "b"), ("No repo", "d")])
        );
        assert_eq!(
            labels(group_items(&items, "kind")),
            pairs(&[("Fix", "abe"), ("Review", "d"), ("No kind", "c")])
        );
        assert_eq!(
            labels(group_items(&items, "assignee")),
            pairs(&[("ana", "ae"), ("Agent bot", "c"), ("Unassigned", "bd")])
        );
        let stages: Vec<String> = group_items(&items, "stage")
            .into_iter()
            .map(|g| g.label)
            .collect();
        assert_eq!(stages, ["Needs you", "Triage", "Ready"]);
        assert!(group_items(&items, "nope").is_empty());
    }

    #[test]
    fn milestone_label_type_area_and_size_group_by_what_the_log_recorded() {
        let a = ItemRow {
            milestone: Some("0.9".into()),
            labels: Some(vec!["perf".into(), "Docs".into()]),
            class_: Some(ItemClass {
                item_type: tag("bug"),
                size: tag("L"),
                ..ItemClass::default()
            }),
            ..item("a")
        };
        let b = ItemRow {
            milestone: Some("0.10".into()),
            class_: Some(ItemClass {
                area: tag("storage"),
                size: tag("S"),
                ..ItemClass::default()
            }),
            ..item("b")
        };
        let rows = [a, b, item("c")];
        assert_eq!(
            labels(group_items(&rows, "milestone")),
            pairs(&[("0.9", "a"), ("0.10", "b"), ("No milestone", "c")])
        );
        // An item with several labels sits under its first one alphabetically.
        assert_eq!(
            labels(group_items(&rows, "label")),
            pairs(&[("Docs", "a"), ("No label", "bc")])
        );
        assert_eq!(
            labels(group_items(&rows, "type")),
            pairs(&[("bug", "a"), ("No type", "bc")])
        );
        assert_eq!(
            labels(group_items(&rows, "area")),
            pairs(&[("storage", "b"), ("No area", "ac")])
        );
        // Sizes run small to large, not alphabetically.
        assert_eq!(
            labels(group_items(&rows, "size")),
            pairs(&[("S", "b"), ("L", "a"), ("No size", "c")])
        );
    }

    #[test]
    fn the_inbox_defaults_to_one_list_and_an_unknown_group_is_the_default() {
        assert_eq!(default_group(View::Inbox), "none");
        assert_eq!(effective_group(View::All, Some("nonsense")), "stage");
        assert_eq!(group_label("none"), "None");
        assert_eq!(group_label("assignee"), "Assignee");
    }

    #[test]
    fn natural_order_reads_numbers_as_numbers() {
        assert_eq!(natural("0.9", "0.10"), Ordering::Less);
        assert_eq!(natural("Tier 2", "Tier 10"), Ordering::Less);
        assert_eq!(natural("apple", "Banana"), Ordering::Less);
    }
}
