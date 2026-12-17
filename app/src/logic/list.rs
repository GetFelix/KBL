//! What the list view groups, nests and walks. From the TypeScript page's `list.ts`.

use std::collections::{BTreeMap, BTreeSet};

use crate::logic::group_by::{NO_GROUP, collapse_key, effective_group, group_items};
use crate::logic::inbox::{InboxKind, Waiting, inbox_for, oldest_first};
use crate::logic::palette::score;
use crate::logic::stages::{STAGES, stage_label};
use crate::logic::views::{Filters, Layout, View, apply_filters};
use crate::model::{BlockedRow, ItemRow};

/// The rows shown under their parent rather than on their own: a child whose parent is
/// shown too, unless it needs a person.
pub fn nested_ids(shown: &[&ItemRow]) -> BTreeSet<String> {
    let ids: BTreeSet<&str> = shown.iter().map(|i| i.id.as_str()).collect();
    shown
        .iter()
        .filter(|i| i.parent.as_deref().is_some_and(|p| ids.contains(p)) && i.stage != "needs_you")
        .map(|i| i.id.clone())
        .collect()
}

// The rest of the TypeScript page's `list.ts`: grouping, the search, the board's columns and
// swimlanes, and how j, k, h and l walk them.

/// A run of rows under one heading, or one board column (or swimlane cell).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub stage: String,
    pub label: String,
    pub items: Vec<ItemRow>,
    /// Set on a group the list can fold away: the key its collapsed state is kept under.
    pub toggle: Option<String>,
    /// Folded away: the header and count show, its rows do not, and j and k walk past them.
    pub collapsed: bool,
    /// Set on a board swimlane's cell: the stage id of its column.
    pub column: Option<String>,
}

/// One board row: the items sharing a Group by value, split into the board's stage columns.
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    pub value: String,
    pub label: String,
    pub toggle: String,
    pub collapsed: bool,
    /// One cell per board column, empty ones included so the columns line up lane to lane.
    pub cells: Vec<Group>,
}

/// Whether the search matches the item's id, title or upstream reference.
pub fn matches(i: &ItemRow, query: &str) -> bool {
    score(&i.title, query) >= 0
        || score(&i.id, query) >= 0
        || i.upstream.as_deref().is_some_and(|u| score(u, query) >= 0)
}

fn stage_order(s: &str) -> usize {
    STAGES
        .iter()
        .position(|(k, _)| *k == s)
        .unwrap_or(STAGES.len())
}

/// Items matching `query`, grouped by stage in board order, empty groups left out.
pub fn group(items: &[ItemRow], query: &str) -> Vec<Group> {
    let mut by: Vec<(String, Vec<ItemRow>)> = Vec::new();
    for i in items
        .iter()
        .filter(|i| query.trim().is_empty() || matches(i, query))
    {
        match by.iter_mut().find(|(s, _)| *s == i.stage) {
            Some((_, rows)) => rows.push(i.clone()),
            None => by.push((i.stage.clone(), vec![i.clone()])),
        }
    }
    by.sort_by(|(a, _), (b, _)| stage_order(a).cmp(&stage_order(b)).then_with(|| a.cmp(b)));
    by.into_iter()
        .map(|(stage, items)| Group {
            label: stage_label(&stage),
            stage,
            items,
            ..Group::default()
        })
        .collect()
}

/// The rows in display order, which is the order j and k walk. A collapsed group has none.
pub fn flatten(groups: &[Group]) -> Vec<ItemRow> {
    groups
        .iter()
        .filter(|g| !g.collapsed)
        .flat_map(|g| g.items.iter().cloned())
        .collect()
}

/// The id `step` rows from `current`, clamped to the ends. No current row starts at an end.
pub fn move_by(rows: &[ItemRow], current: Option<&str>, step: i64) -> Option<String> {
    if rows.is_empty() {
        return None;
    }
    let Some(at) = rows.iter().position(|r| Some(r.id.as_str()) == current) else {
        return Some(if step < 0 {
            rows[rows.len() - 1].id.clone()
        } else {
            rows[0].id.clone()
        });
    };
    let to = (at as i64 + step).clamp(0, rows.len() as i64 - 1) as usize;
    Some(rows[to].id.clone())
}

/// What the page shows, and what it shows it from.
#[derive(Clone, Copy)]
pub struct Shown<'a> {
    pub items: &'a [ItemRow],
    pub blocked: &'a [BlockedRow],
    pub view: View,
    pub query: &'a str,
    pub filters: &'a Filters,
    pub viewer: Option<&'a str>,
    pub kind: Option<InboxKind>,
    pub waiting: Option<&'a BTreeMap<String, Waiting>>,
    /// Every item is a card, so no sub-task nests under its root.
    pub child_cards: bool,
    pub layout: Layout,
    pub group: Option<&'a str>,
    pub collapsed: &'a [String],
}

impl<'a> Shown<'a> {
    pub fn new(items: &'a [ItemRow], view: View, filters: &'a Filters) -> Self {
        Shown {
            items,
            blocked: &[],
            view,
            query: "",
            filters,
            viewer: None,
            kind: None,
            waiting: None,
            child_cards: false,
            layout: Layout::List,
            group: None,
            collapsed: &[],
        }
    }
}

/// The items the view covers, before filters and search.
pub fn in_scope(s: &Shown) -> Vec<ItemRow> {
    match s.view {
        View::All
        | View::Home
        | View::Features
        | View::Map
        | View::Arch
        | View::Metrics
        | View::Spend
        | View::Prices
        | View::Workers
        | View::Sources => s.items.to_vec(),
        View::Inbox => inbox_for(s.items, s.viewer, s.kind)
            .into_iter()
            .cloned()
            .collect(),
        View::Blocked => s
            .items
            .iter()
            .filter(|i| s.blocked.iter().any(|b| b.id == i.id))
            .cloned()
            .collect(),
    }
}

/// What a sidebar count says: what the list shows with no filters, and the sub-tasks nested
/// under those roots.
pub fn scope_counts(s: &Shown) -> (usize, usize) {
    let rows = in_scope(s);
    let nested = if s.child_cards || s.view == View::Inbox {
        0
    } else {
        nested_ids(&rows.iter().collect::<Vec<_>>()).len()
    };
    (rows.len() - nested, nested)
}

/// The items the page shows, in order, with the grouping that applies and whether it is a board.
fn placed(s: &Shown) -> (Vec<ItemRow>, String, bool) {
    let rows = apply_filters(&in_scope(s), s.filters);
    let board = s.layout == Layout::Board && s.view != View::Inbox;
    let by = effective_group(s.view, s.group);
    let found: Vec<&ItemRow> = rows
        .iter()
        .filter(|i| s.query.trim().is_empty() || matches(i, s.query))
        .collect();
    let ordered = if s.view == View::Inbox {
        oldest_first(&found, s.waiting.unwrap_or(&BTreeMap::new()))
    } else {
        found.clone()
    };
    let nested = if s.child_cards || s.view == View::Inbox {
        BTreeSet::new()
    } else {
        nested_ids(&found)
    };
    let shown = ordered
        .into_iter()
        .filter(|i| !nested.contains(&i.id))
        .cloned()
        .collect();
    (shown, by, board)
}

/// What the page shows: the view's items, filtered, searched and grouped. On the board the
/// groups are stage columns, or each swimlane's cells lane after lane. A collapsed group stays,
/// with its items, marked `collapsed`.
pub fn visible(s: &Shown) -> Vec<Group> {
    if matches!(
        s.view,
        View::Home
            | View::Features
            | View::Map
            | View::Arch
            | View::Metrics
            | View::Spend
            | View::Prices
            | View::Workers
            | View::Sources
    ) {
        return Vec::new();
    }
    let (shown, by, board) = placed(s);
    let one = |stage: &str, label: &str| {
        if shown.is_empty() {
            Vec::new()
        } else {
            vec![Group {
                stage: stage.into(),
                label: label.into(),
                items: shown.clone(),
                ..Group::default()
            }]
        }
    };
    if s.view == View::Inbox && by == NO_GROUP {
        return one("inbox", "Waiting on you");
    }
    if by == NO_GROUP && !board {
        return one(NO_GROUP, "");
    }
    if board {
        return swimlanes(s).map_or_else(
            || group(&shown, ""),
            |l| l.into_iter().flat_map(|l| l.cells).collect(),
        );
    }
    group_items(&shown, &by)
        .into_iter()
        .map(|g| {
            let toggle = collapse_key(s.view, &by, &g.value);
            Group {
                stage: if g.value.is_empty() {
                    format!("no-{by}")
                } else {
                    g.value
                },
                label: g.label,
                items: g.items,
                collapsed: s.collapsed.contains(&toggle),
                toggle: Some(toggle),
                column: None,
            }
        })
        .collect()
}

/// The board's rows when it is grouped by something other than stage. None when the columns
/// stand alone.
pub fn swimlanes(s: &Shown) -> Option<Vec<Lane>> {
    if matches!(
        s.view,
        View::Home
            | View::Features
            | View::Map
            | View::Arch
            | View::Metrics
            | View::Spend
            | View::Prices
            | View::Workers
            | View::Sources
    ) {
        return None;
    }
    let (shown, by, board) = placed(s);
    if !board || by == NO_GROUP || by == "stage" {
        return None;
    }
    let columns = group(&shown, "");
    Some(
        group_items(&shown, &by)
            .into_iter()
            .map(|g| {
                let toggle = collapse_key(s.view, &by, &g.value);
                let collapsed = s.collapsed.contains(&toggle);
                let lane = if g.value.is_empty() {
                    format!("no-{by}")
                } else {
                    g.value.clone()
                };
                // The lane's toggle rides on its first cell, so folding every group counts each lane once.
                let cells = columns
                    .iter()
                    .enumerate()
                    .map(|(at, c)| Group {
                        stage: format!("{lane}|{}", c.stage),
                        column: Some(c.stage.clone()),
                        label: format!("{}, {}", c.label, g.label),
                        items: g
                            .items
                            .iter()
                            .filter(|i| i.stage == c.stage)
                            .cloned()
                            .collect(),
                        collapsed,
                        toggle: (at == 0).then(|| toggle.clone()),
                    })
                    .collect();
                Lane {
                    value: lane,
                    label: g.label,
                    toggle,
                    collapsed,
                    cells,
                }
            })
            .collect(),
    )
}

/// The rows the list shows, in the order j and k walk.
pub fn shown_rows(s: &Shown) -> Vec<ItemRow> {
    flatten(&visible(s))
}

/// The marked items the view shows now. A bulk action never reaches an item a search, a
/// filter or a folded group hides.
pub fn marked_shown(s: &Shown, marked: &[String]) -> Vec<ItemRow> {
    shown_rows(s)
        .into_iter()
        .filter(|i| marked.contains(&i.id))
        .collect()
}

/// What the selection should be after `id` is opened: the nearest shown root of a nested child.
pub fn selection_for(s: &Shown, id: &str) -> String {
    let shown: BTreeSet<String> = shown_rows(s).into_iter().map(|r| r.id).collect();
    let mut seen = BTreeSet::new();
    let mut at = s.items.iter().find(|i| i.id == id);
    while let Some(i) = at {
        if shown.contains(&i.id) {
            return i.id.clone();
        }
        if !seen.insert(i.id.clone()) {
            break;
        }
        at = i
            .parent
            .as_deref()
            .and_then(|p| s.items.iter().find(|x| x.id == p));
    }
    id.to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    First,
    Last,
}

fn holds(g: &Group, current: Option<&str>) -> bool {
    g.items.iter().any(|i| Some(i.id.as_str()) == current)
}

/// The id one step from `current` on the board, where each group is a column. Up and down stay
/// in the column; left and right keep the row, or the column's last card. The edges stop.
pub fn move_board(columns: &[Group], current: Option<&str>, dir: Direction) -> Option<String> {
    let Some(col) = columns.iter().position(|g| holds(g, current)) else {
        return columns
            .first()
            .and_then(|g| g.items.first())
            .map(|i| i.id.clone());
    };
    let items = &columns[col].items;
    let row = items
        .iter()
        .position(|i| Some(i.id.as_str()) == current)
        .unwrap_or(0);
    match dir {
        Direction::Up | Direction::Down => {
            let step = if dir == Direction::Down { 1 } else { -1 };
            let to = (row as i64 + step).clamp(0, items.len() as i64 - 1) as usize;
            Some(items[to].id.clone())
        }
        Direction::Left | Direction::Right => {
            let step = if dir == Direction::Right { 1 } else { -1 };
            let next =
                &columns[(col as i64 + step).clamp(0, columns.len() as i64 - 1) as usize].items;
            next.get(row.min(next.len().saturating_sub(1)))
                .map(|i| i.id.clone())
        }
    }
}

/// The first or last card of `current`'s column, so Home and End stay in the column.
pub fn board_edge(columns: &[Group], current: Option<&str>, edge: Edge) -> Option<String> {
    let items = columns
        .iter()
        .find(|g| holds(g, current))
        .or(columns.first())
        .map(|g| &g.items)?;
    match edge {
        Edge::First => items.first(),
        Edge::Last => items.last(),
    }
    .map(|i| i.id.clone())
}

/// Where the focus goes when `gone` leaves: the nearest id after it still shown, else before it.
pub fn neighbour(before: &[String], gone: &str, shown: impl Fn(&str) -> bool) -> Option<String> {
    let at = before.iter().position(|x| x == gone)?;
    before[at + 1..]
        .iter()
        .chain(before[..at].iter().rev())
        .find(|id| shown(id))
        .cloned()
}

/// The selection after the groups change: one in a collapsed group moves to the nearest drawn
/// row, else none. A selection the view never listed is left alone.
pub fn settle_selection(s: &Shown, selected: Option<&str>) -> Option<String> {
    let sel = selected?;
    let groups = visible(s);
    let all: Vec<String> = groups
        .iter()
        .flat_map(|g| g.items.iter().map(|i| i.id.clone()))
        .collect();
    if !all.iter().any(|x| x == sel) {
        return Some(sel.to_string());
    }
    let shown: BTreeSet<String> = flatten(&groups).into_iter().map(|i| i.id).collect();
    if shown.contains(sel) {
        return Some(sel.to_string());
    }
    neighbour(&all, sel, |id| shown.contains(id))
}

fn column_cards(lanes: &[Lane], column: &str) -> Vec<String> {
    lanes
        .iter()
        .filter(|l| !l.collapsed)
        .flat_map(|l| {
            l.cells
                .iter()
                .filter(|c| c.column.as_deref() == Some(column))
        })
        .flat_map(|c| c.items.iter().map(|i| i.id.clone()))
        .collect()
}

/// `move_board` for swimlanes. Up and down walk the column through every open lane; left and
/// right stay in the lane and skip columns it has no card in. The edges stop.
pub fn move_lanes(lanes: &[Lane], current: Option<&str>, dir: Direction) -> Option<String> {
    let open: Vec<&Lane> = lanes.iter().filter(|l| !l.collapsed).collect();
    let first = open
        .iter()
        .flat_map(|l| l.cells.iter())
        .find(|c| !c.items.is_empty());
    let Some(lane) = open
        .iter()
        .find(|l| l.cells.iter().any(|c| holds(c, current)))
    else {
        return first.map(|c| c.items[0].id.clone());
    };
    let at = lane
        .cells
        .iter()
        .position(|c| holds(c, current))
        .unwrap_or(0);
    let cell = &lane.cells[at];
    let cur = current.unwrap_or_default();
    match dir {
        Direction::Up | Direction::Down => {
            let cards = column_cards(lanes, cell.column.as_deref().unwrap_or_default());
            let here = cards.iter().position(|c| c == cur).unwrap_or(0) as i64;
            let step = if dir == Direction::Down { 1 } else { -1 };
            cards
                .get((here + step).clamp(0, cards.len() as i64 - 1) as usize)
                .cloned()
        }
        Direction::Left | Direction::Right => {
            let row = cell.items.iter().position(|i| i.id == cur).unwrap_or(0);
            let step: i64 = if dir == Direction::Right { 1 } else { -1 };
            let mut k = at as i64 + step;
            while k >= 0 && (k as usize) < lane.cells.len() {
                let next = &lane.cells[k as usize].items;
                if !next.is_empty() {
                    return Some(next[row.min(next.len() - 1)].id.clone());
                }
                k += step;
            }
            Some(cur.to_string())
        }
    }
}

/// The first or last card of `current`'s column across the open lanes.
pub fn lane_edge(lanes: &[Lane], current: Option<&str>, edge: Edge) -> Option<String> {
    let cells: Vec<&Group> = lanes
        .iter()
        .filter(|l| !l.collapsed)
        .flat_map(|l| l.cells.iter())
        .collect();
    let column = cells
        .iter()
        .find(|c| holds(c, current))
        .or_else(|| cells.iter().find(|c| !c.items.is_empty()))
        .and_then(|c| c.column.clone())?;
    let cards = column_cards(lanes, &column);
    match edge {
        Edge::First => cards.first(),
        Edge::Last => cards.last(),
    }
    .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::group_by::tests_support::item;
    use crate::logic::views::Facet;

    fn row(id: &str, title: &str, stage: &str) -> ItemRow {
        ItemRow {
            title: title.into(),
            stage: stage.into(),
            ..item(id)
        }
    }
    fn rows() -> Vec<ItemRow> {
        vec![
            row("a", "ship the release", "done"),
            row("b", "which client?", "needs_you"),
            row("c", "reads miss a write", "triage"),
            row("d", "new kind", "parked"),
            row("e", "answer it", "needs_you"),
        ]
    }
    fn ids(v: &[ItemRow]) -> Vec<&str> {
        v.iter().map(|i| i.id.as_str()).collect()
    }
    fn blocked(ids: &[&str]) -> Vec<BlockedRow> {
        ids.iter()
            .map(|id| BlockedRow {
                id: id.to_string(),
                ..BlockedRow::default()
            })
            .collect()
    }
    static NONE: Filters = BTreeMap::new();

    #[test]
    fn a_bulk_action_reaches_only_marked_items_the_list_shows() {
        let items = rows();
        let mut s = Shown::new(&items, View::All, &NONE);
        s.query = "re";
        let marked = vec!["a".to_string(), "d".to_string(), "c".to_string()];
        // "new kind" does not match the search, so its mark is left out; the order is the list's.
        assert_eq!(ids(&marked_shown(&s, &marked)), ["c", "a"]);
    }

    #[test]
    fn groups_follow_board_order_unknown_stages_last() {
        let g = group(&rows(), "");
        assert_eq!(
            g.iter().map(|x| x.stage.as_str()).collect::<Vec<_>>(),
            ["needs_you", "triage", "done", "parked"]
        );
        assert_eq!(ids(&g[0].items), ["b", "e"]);
        assert_eq!(g[3].label, "Parked");
    }

    #[test]
    fn search_matches_ids_and_titles() {
        assert_eq!(ids(&flatten(&group(&rows(), "client"))), ["b"]);
        assert!(ids(&flatten(&group(&rows(), "d"))).contains(&"d"));
        assert!(group(&rows(), "zzz").is_empty());
    }

    #[test]
    fn j_and_k_walk_display_order_and_stop_at_the_ends() {
        let order = flatten(&group(&rows(), ""));
        assert_eq!(ids(&order), ["b", "e", "c", "a", "d"]);
        assert_eq!(move_by(&order, None, 1).as_deref(), Some("b"));
        assert_eq!(move_by(&order, None, -1).as_deref(), Some("d"));
        assert_eq!(move_by(&order, Some("b"), 1).as_deref(), Some("e"));
        assert_eq!(move_by(&order, Some("b"), -1).as_deref(), Some("b"));
        assert_eq!(move_by(&order, Some("d"), 1).as_deref(), Some("d"));
        assert_eq!(move_by(&[], Some("b"), 1), None);
    }

    #[test]
    fn the_board_moves_within_and_across_columns_keeping_the_row() {
        let cols = group(&rows(), "");
        let m = |c: Option<&str>, d| move_board(&cols, c, d);
        assert_eq!(m(None, Direction::Down).as_deref(), Some("b"));
        assert_eq!(m(Some("b"), Direction::Down).as_deref(), Some("e"));
        assert_eq!(m(Some("e"), Direction::Down).as_deref(), Some("e"));
        assert_eq!(m(Some("e"), Direction::Up).as_deref(), Some("b"));
        assert_eq!(m(Some("e"), Direction::Right).as_deref(), Some("c"));
        assert_eq!(m(Some("c"), Direction::Left).as_deref(), Some("b"));
        assert_eq!(m(Some("b"), Direction::Left).as_deref(), Some("b"));
        assert_eq!(m(Some("d"), Direction::Right).as_deref(), Some("d"));
        assert_eq!(m(Some("gone"), Direction::Left).as_deref(), Some("b"));
        assert_eq!(move_board(&[], None, Direction::Down), None);
        assert_eq!(
            board_edge(&cols, Some("e"), Edge::First).as_deref(),
            Some("b")
        );
        assert_eq!(
            board_edge(&cols, Some("b"), Edge::Last).as_deref(),
            Some("e")
        );
        assert_eq!(
            board_edge(&cols, Some("c"), Edge::Last).as_deref(),
            Some("c")
        );
        assert_eq!(board_edge(&cols, None, Edge::Last).as_deref(), Some("e"));
        assert_eq!(board_edge(&[], None, Edge::First), None);
    }

    #[test]
    fn visible_applies_the_filters_before_the_search() {
        let tiered: Vec<ItemRow> = rows()
            .into_iter()
            .enumerate()
            .map(|(n, r)| ItemRow {
                tier: Some(if n % 2 == 1 { 1 } else { 2 }),
                source: Some("github".into()),
                ..r
            })
            .collect();
        let tier1: Filters = [(Facet::Tier, "1".to_string())].into();
        let s = Shown::new(&tiered, View::All, &tier1);
        assert_eq!(ids(&flatten(&visible(&s))), ["b", "d"]);
        assert_eq!(
            ids(&flatten(&visible(&Shown {
                query: "which",
                ..s
            }))),
            ["b"]
        );
        let jira: Filters = [(Facet::Source, "jira".to_string())].into();
        assert!(visible(&Shown::new(&tiered, View::All, &jira)).is_empty());
    }

    #[test]
    fn a_focused_item_that_leaves_hands_the_focus_on() {
        let before: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        assert_eq!(
            neighbour(&before, "b", |id| id != "b").as_deref(),
            Some("c")
        );
        assert_eq!(
            neighbour(&before, "b", |id| id == "a" || id == "d").as_deref(),
            Some("d")
        );
        assert_eq!(
            neighbour(&before, "d", |id| id != "d").as_deref(),
            Some("c")
        );
        assert_eq!(neighbour(&before, "b", |_| false), None);
        assert_eq!(neighbour(&before, "x", |_| true), None);
    }

    #[test]
    fn the_blocked_view_lists_only_blocked_items_and_composes_with_filters() {
        let items = vec![
            ItemRow {
                tier: Some(1),
                ..row("a", "one", "blocked")
            },
            ItemRow {
                tier: Some(2),
                ..row("b", "two", "blocked")
            },
            ItemRow {
                tier: Some(1),
                ..row("c", "three", "ready")
            },
        ];
        let b = blocked(&["a", "b"]);
        let s = Shown {
            blocked: &b,
            ..Shown::new(&items, View::Blocked, &NONE)
        };
        assert_eq!(
            in_scope(&Shown {
                view: View::All,
                ..s
            })
            .len(),
            3
        );
        assert_eq!(ids(&in_scope(&s)), ["a", "b"]);
        assert_eq!(ids(&shown_rows(&Shown { query: "two", ..s })), ["b"]);
        let tier1: Filters = [(Facet::Tier, "1".to_string())].into();
        assert_eq!(
            ids(&shown_rows(&Shown {
                filters: &tier1,
                ..s
            })),
            ["a"]
        );
        let all_rows = shown_rows(&Shown {
            filters: &tier1,
            view: View::All,
            ..s
        });
        let mut all = ids(&all_rows);

        all.sort();
        assert_eq!(all, ["a", "c"]);
    }

    #[test]
    fn child_work_nests_under_its_root_unless_it_needs_a_person() {
        let items = vec![
            ItemRow {
                root: true,
                ..row("r", "root", "ready")
            },
            ItemRow {
                parent: Some("r".into()),
                ..row("r-t", "triage", "done")
            },
            ItemRow {
                parent: Some("r".into()),
                ..row("r-q", "asks", "needs_you")
            },
            ItemRow {
                parent: Some("gone".into()),
                ..row("orphan", "child of a hidden parent", "ready")
            },
        ];
        let base = Shown::new(&items, View::All, &NONE);
        let sorted = |s: &Shown| {
            let mut v: Vec<String> = shown_rows(s).into_iter().map(|i| i.id).collect();
            v.sort();
            v
        };
        assert_eq!(sorted(&base), ["orphan", "r", "r-q"]);
        assert_eq!(
            sorted(&Shown {
                child_cards: true,
                ..base
            }),
            ["orphan", "r", "r-q", "r-t"]
        );
        assert_eq!(
            ids(&shown_rows(&Shown {
                query: "triage",
                ..base
            })),
            ["r-t"]
        );
        assert_eq!(selection_for(&base, "r-t"), "r");
        assert_eq!(selection_for(&base, "nope"), "nope");
    }

    #[test]
    fn the_sidebar_count_is_what_the_list_shows_with_sub_tasks_beside_it() {
        let items = vec![
            row("r", "root", "ready"),
            ItemRow {
                parent: Some("r".into()),
                ..row("r-t", "triage", "done")
            },
            ItemRow {
                parent: Some("r".into()),
                ..row("r-a", "augment", "ready")
            },
            ItemRow {
                parent: Some("r".into()),
                ..row("r-q", "asks", "needs_you")
            },
            row("o", "other", "ready"),
        ];
        let base = Shown::new(&items, View::All, &NONE);
        assert_eq!(scope_counts(&base), (3, 2));
        assert_eq!(shown_rows(&base).len(), 3);
        assert_eq!(
            scope_counts(&Shown {
                child_cards: true,
                ..base
            }),
            (5, 0)
        );
    }

    fn grouped_items() -> Vec<ItemRow> {
        use crate::model::Assignee;
        let ana = || {
            Some(Assignee::Person {
                person: "ana".into(),
            })
        };
        vec![
            ItemRow {
                tier: Some(2),
                repo: Some("x/one".into()),
                work: Some("fix".into()),
                assignee: ana(),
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
                assignee: ana(),
                ..item("e")
            },
        ]
    }

    fn labels(groups: &[Group]) -> Vec<(String, String)> {
        groups
            .iter()
            .map(|g| {
                (
                    g.label.clone(),
                    g.items.iter().map(|i| i.id.as_str()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn every_key_groups_by_its_field_and_none_is_one_list() {
        let items = grouped_items();
        let s = Shown::new(&items, View::All, &NONE);
        let l = |by: &str| {
            labels(&visible(&Shown {
                group: Some(by),
                ..s
            }))
        };
        let p = |v: &[(&str, &str)]| {
            v.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            l("tier"),
            p(&[("Tier 1", "bc"), ("Tier 2", "ae"), ("Tier 10", "d")])
        );
        assert_eq!(
            l("repo"),
            p(&[("x/one", "ace"), ("x/two", "b"), ("No repo", "d")])
        );
        assert_eq!(
            l("assignee"),
            p(&[("ana", "ae"), ("Agent bot", "c"), ("Unassigned", "bd")])
        );
        assert_eq!(labels(&visible(&s)), l("stage"));
        let none = visible(&Shown {
            group: Some("none"),
            ..s
        });
        assert_eq!(none.len(), 1);
        assert_eq!(none[0].toggle, None);
        assert_eq!(ids(&flatten(&none)), ["a", "b", "c", "d", "e"]);
    }

    #[test]
    fn j_and_k_skip_a_collapsed_group() {
        let items = grouped_items();
        let folded = vec![collapse_key(View::All, "tier", "2")];
        let s = Shown {
            group: Some("tier"),
            collapsed: &folded,
            ..Shown::new(&items, View::All, &NONE)
        };
        assert_eq!(ids(&shown_rows(&s)), ["b", "c", "d"]);
        assert_eq!(move_by(&shown_rows(&s), Some("c"), 1).as_deref(), Some("d"));
        let v: Vec<(String, usize, bool)> = visible(&s)
            .iter()
            .map(|g| (g.label.clone(), g.items.len(), g.collapsed))
            .collect();
        assert_eq!(
            v,
            [
                ("Tier 1".to_string(), 2, false),
                ("Tier 2".to_string(), 2, true),
                ("Tier 10".to_string(), 1, false)
            ]
        );
        assert_eq!(
            shown_rows(&Shown {
                group: Some("repo"),
                ..s
            })
            .len(),
            5
        );
        assert_eq!(settle_selection(&s, Some("a")).as_deref(), Some("d"));
        assert_eq!(settle_selection(&s, Some("nope")).as_deref(), Some("nope"));
    }

    #[test]
    fn the_board_keeps_stage_columns_when_grouped() {
        let items = grouped_items();
        let s = Shown {
            layout: Layout::Board,
            ..Shown::new(&items, View::All, &NONE)
        };
        let cols: BTreeSet<String> = visible(&Shown {
            group: Some("tier"),
            ..s
        })
        .into_iter()
        .filter_map(|g| g.column)
        .collect();
        assert_eq!(
            cols,
            ["needs_you", "ready", "triage"].map(String::from).into()
        );
        let st: Vec<String> = visible(&Shown {
            group: Some("stage"),
            ..s
        })
        .into_iter()
        .map(|g| g.stage)
        .collect();
        assert_eq!(st, ["needs_you", "triage", "ready"]);
        assert_eq!(
            visible(&Shown {
                group: Some("none"),
                ..s
            })
            .len(),
            3
        );
    }

    fn lanes_items() -> Vec<ItemRow> {
        let m = |id: &str, stage: &str, ms: Option<&str>| ItemRow {
            stage: stage.into(),
            milestone: ms.map(String::from),
            ..item(id)
        };
        vec![
            m("a", "ready", Some("m1")),
            m("b", "ready", Some("m1")),
            m("c", "done", Some("m1")),
            m("d", "ready", Some("m2")),
            m("e", "triage", Some("m2")),
            m("f", "triage", None),
        ]
    }

    #[test]
    fn a_board_grouped_by_a_key_becomes_lanes_of_the_same_columns() {
        let items = lanes_items();
        let base = Shown {
            layout: Layout::Board,
            group: Some("milestone"),
            ..Shown::new(&items, View::All, &NONE)
        };
        let lanes = swimlanes(&base).unwrap();
        assert_eq!(
            lanes.iter().map(|l| l.label.as_str()).collect::<Vec<_>>(),
            ["m1", "m2", "No milestone"]
        );
        for l in &lanes {
            assert_eq!(
                l.cells
                    .iter()
                    .map(|c| c.column.clone().unwrap())
                    .collect::<Vec<_>>(),
                ["triage", "ready", "done"]
            );
        }
        assert_eq!(
            lanes[0]
                .cells
                .iter()
                .map(|c| ids(&c.items).concat())
                .collect::<Vec<_>>(),
            ["", "ab", "c"]
        );
        assert!(
            swimlanes(&Shown {
                group: None,
                ..base
            })
            .is_none()
        );
        assert!(
            swimlanes(&Shown {
                group: Some("none"),
                ..base
            })
            .is_none()
        );
        assert!(
            swimlanes(&Shown {
                layout: Layout::List,
                ..base
            })
            .is_none()
        );
        let g = visible(&base);
        assert_eq!(g.len(), 9);
        assert_eq!(
            g.iter()
                .filter_map(|c| c.toggle.clone())
                .collect::<Vec<_>>(),
            ["all|milestone|m1", "all|milestone|m2", "all|milestone|"]
        );

        let m = |l: &[Lane], c: &str, d| move_lanes(l, Some(c), d);
        assert_eq!(m(&lanes, "a", Direction::Down).as_deref(), Some("b"));
        assert_eq!(m(&lanes, "b", Direction::Down).as_deref(), Some("d"));
        assert_eq!(m(&lanes, "d", Direction::Up).as_deref(), Some("b"));
        assert_eq!(m(&lanes, "d", Direction::Down).as_deref(), Some("d"));
        assert_eq!(m(&lanes, "a", Direction::Up).as_deref(), Some("a"));
        assert_eq!(m(&lanes, "a", Direction::Right).as_deref(), Some("c"));
        assert_eq!(m(&lanes, "b", Direction::Right).as_deref(), Some("c"));
        assert_eq!(m(&lanes, "c", Direction::Left).as_deref(), Some("a"));
        assert_eq!(m(&lanes, "a", Direction::Left).as_deref(), Some("a"));
        assert_eq!(m(&lanes, "e", Direction::Right).as_deref(), Some("d"));
        assert_eq!(m(&lanes, "d", Direction::Right).as_deref(), Some("d"));
        assert_eq!(
            move_lanes(&lanes, None, Direction::Down).as_deref(),
            Some("a")
        );
        assert_eq!(move_lanes(&[], None, Direction::Down), None);
        assert_eq!(
            lane_edge(&lanes, Some("d"), Edge::First).as_deref(),
            Some("a")
        );
        assert_eq!(
            lane_edge(&lanes, Some("a"), Edge::Last).as_deref(),
            Some("d")
        );
        assert_eq!(
            lane_edge(&lanes, Some("e"), Edge::First).as_deref(),
            Some("e")
        );
        assert_eq!(lane_edge(&[], None, Edge::First), None);

        let f1 = vec![collapse_key(View::All, "milestone", "m1")];
        let folded = Shown {
            collapsed: &f1,
            ..base
        };
        let fl = swimlanes(&folded).unwrap();
        assert!(fl[0].collapsed);
        assert_eq!(ids(&shown_rows(&folded)), ["e", "d", "f"]);
        assert_eq!(m(&fl, "e", Direction::Down).as_deref(), Some("f"));
        assert_eq!(m(&fl, "d", Direction::Up).as_deref(), Some("d"));
        assert_eq!(m(&fl, "a", Direction::Down).as_deref(), Some("e"));
        assert_eq!(settle_selection(&folded, Some("b")).as_deref(), Some("e"));
        let f2 = vec![collapse_key(View::All, "milestone", "m2")];
        assert_eq!(
            lane_edge(
                &swimlanes(&Shown {
                    collapsed: &f2,
                    ..base
                })
                .unwrap(),
                Some("a"),
                Edge::Last
            )
            .as_deref(),
            Some("b")
        );
    }
}
