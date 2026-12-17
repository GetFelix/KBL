//! The project scope (docs/design/kbl-builds-kbl.md, "Project identity and dashboard state"):
//! which project's work the page shows. From the TypeScript page's `projects.ts`. An item's project comes
//! from the fold (`project` on each row, the core's rule), never from the page; this file only
//! filters by it.

use crate::logic::views::{parse_query, write_query};
use crate::model::{BlockedRow, FeatureSpecRow as FeatureRow, ItemRow};

/// The address parameter, beside the view's: `?project=github:getfelix/kbl`.
pub const PROJECT_PARAM: &str = "project";

/// The scope of the items with no target anywhere in their ancestry. Every project key has a
/// `:`, so this one cannot clash.
pub const UNASSIGNED: &str = "unassigned";

/// One entry of the Projects list: its key, what to call it and how many open items it has.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectEntry {
    pub key: String,
    pub label: String,
    /// The upstream source, such as `github`, or None for Unassigned.
    pub source: Option<String>,
    pub open: usize,
}

fn key_of(i: &ItemRow) -> &str {
    i.project.as_deref().unwrap_or(UNASSIGNED)
}

fn is_open(i: &ItemRow) -> bool {
    i.stage != "done" && i.stage != "closed"
}

/// Every project the log has an item in, open or not, in key order, with Unassigned last and
/// only when it has open items. The label is the repository as the first item in it names it,
/// so a project shows in the case it is written.
pub fn project_list(items: &[ItemRow]) -> Vec<ProjectEntry> {
    let mut by: Vec<ProjectEntry> = Vec::new();
    let mut unassigned = 0;
    for i in items {
        let Some(p) = &i.project else {
            if is_open(i) {
                unassigned += 1;
            }
            continue;
        };
        let at = match by.iter().position(|e| &e.key == p) {
            Some(at) => at,
            None => {
                by.push(ProjectEntry {
                    key: p.clone(),
                    label: i
                        .repo
                        .clone()
                        .unwrap_or_else(|| p.split_once(':').map_or(p.as_str(), |x| x.1).into()),
                    source: i.source.clone(),
                    open: 0,
                });
                by.len() - 1
            }
        };
        if is_open(i) {
            by[at].open += 1;
        }
    }
    by.sort_by(|a, b| a.key.cmp(&b.key));
    if unassigned > 0 {
        by.push(ProjectEntry {
            key: UNASSIGNED.into(),
            label: "Unassigned".into(),
            source: None,
            open: unassigned,
        });
    }
    by
}

/// The items in `project`, or all of them with no project.
pub fn scope_items(items: &[ItemRow], project: Option<&str>) -> Vec<ItemRow> {
    match project {
        None => items.to_vec(),
        Some(p) => items.iter().filter(|i| key_of(i) == p).cloned().collect(),
    }
}

/// The project a feature belongs to, by the same key as its items: its source and repo, or
/// Unassigned when it has no target.
pub fn feature_project(f: &FeatureRow) -> String {
    match (&f.source, &f.repo) {
        (Some(s), Some(r)) => format!("{s}:{r}").to_lowercase(),
        _ => UNASSIGNED.to_string(),
    }
}

/// The features of `project`, or all of them with no project.
pub fn scope_features(features: &[FeatureRow], project: Option<&str>) -> Vec<FeatureRow> {
    match project {
        None => features.to_vec(),
        Some(p) => features
            .iter()
            .filter(|f| feature_project(f) == p)
            .cloned()
            .collect(),
    }
}

/// The Blocked rows of the items in scope. A row keeps every blocker, in whatever project it
/// is, so a KBL item waiting on Felix still says what it waits on; the blocker is not counted
/// as this project's work.
pub fn scope_blocked(blocked: &[BlockedRow], scoped: &[ItemRow]) -> Vec<BlockedRow> {
    blocked
        .iter()
        .filter(|b| scoped.iter().any(|i| i.id == b.id))
        .cloned()
        .collect()
}

/// Whether the page can show `project`: no scope, Unassigned, or a project the log has an item
/// in. A link to a project the log does not have shows "Project unavailable", never every
/// project's work. Before the page has read the log, nothing is unavailable yet.
pub fn project_known(items: &[ItemRow], project: Option<&str>, synced: bool) -> bool {
    match project {
        None => true,
        Some(UNASSIGNED) => true,
        Some(_) if !synced => true,
        Some(p) => items.iter().any(|i| i.project.as_deref() == Some(p)),
    }
}

/// Reads the scope from a query string: a project key, lowercased, or None for every project.
pub fn project_from_search(search: &str) -> Option<String> {
    parse_query(search)
        .into_iter()
        .find(|(k, _)| k == PROJECT_PARAM)
        .map(|(_, v)| v.to_lowercase())
        .filter(|v| !v.is_empty())
}

/// Writes the scope into a query string, keeping every other parameter.
pub fn project_to_search(search: &str, project: Option<&str>) -> String {
    let mut q = parse_query(search);
    q.retain(|(k, _)| k != PROJECT_PARAM);
    if let Some(p) = project {
        q.push((PROJECT_PARAM.into(), p.into()));
    }
    write_query(&q)
}

/// What to call the scope in a heading: the project's repository, Unassigned, or All projects.
pub fn scope_label(list: &[ProjectEntry], project: Option<&str>) -> String {
    match project {
        None => "All projects".into(),
        Some(p) => list
            .iter()
            .find(|e| e.key == p)
            .map_or_else(|| p.to_string(), |e| e.label.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, project: Option<&str>, repo: Option<&str>, stage: &str) -> ItemRow {
        ItemRow {
            id: id.into(),
            stage: stage.into(),
            project: project.map(str::to_string),
            repo: repo.map(str::to_string),
            source: project.map(|_| "github".to_string()),
            ..ItemRow::default()
        }
    }

    fn items() -> Vec<ItemRow> {
        vec![
            item(
                "a",
                Some("github:getfelix/kbl"),
                Some("GetFelix/KBL"),
                "ready",
            ),
            item(
                "b",
                Some("github:getfelix/felix"),
                Some("GetFelix/Felix"),
                "done",
            ),
            item(
                "c",
                Some("github:getfelix/kbl"),
                Some("getfelix/kbl"),
                "triage",
            ),
            item("d", None, None, "ready"),
            item("e", None, None, "closed"),
        ]
    }

    #[test]
    fn a_feature_is_in_the_project_of_its_target() {
        let f = |id: &str, source: Option<&str>, repo: Option<&str>| FeatureRow {
            id: id.into(),
            source: source.map(str::to_string),
            repo: repo.map(str::to_string),
            ..Default::default()
        };
        let rows = [
            f("a", Some("github"), Some("GetFelix/KBL")),
            f("b", Some("github"), Some("GetFelix/felix")),
            f("c", None, None),
        ];
        assert_eq!(feature_project(&rows[0]), "github:getfelix/kbl");
        let ids =
            |p| -> Vec<String> { scope_features(&rows, p).into_iter().map(|r| r.id).collect() };
        assert_eq!(ids(Some("github:getfelix/kbl")), ["a"]);
        assert_eq!(ids(Some(UNASSIGNED)), ["c"]);
        assert_eq!(ids(None), ["a", "b", "c"]);
    }

    #[test]
    fn the_list_is_in_key_order_with_open_counts_and_unassigned_last() {
        let l = project_list(&items());
        let keys: Vec<_> = l
            .iter()
            .map(|e| (e.key.as_str(), e.label.as_str(), e.open))
            .collect();
        assert_eq!(
            keys,
            [
                ("github:getfelix/felix", "GetFelix/Felix", 0),
                ("github:getfelix/kbl", "GetFelix/KBL", 2),
                (UNASSIGNED, "Unassigned", 1),
            ]
        );
        assert_eq!(l[0].source.as_deref(), Some("github"));
        assert_eq!(l[2].source, None);
        // No open unassigned item, no Unassigned entry.
        let none = project_list(&items()[..3]);
        assert!(none.iter().all(|e| e.key != UNASSIGNED));
        // A project with no repo is labelled by its key after the source.
        let bare = project_list(&[item("x", Some("ado:team/proj"), None, "ready")]);
        assert_eq!(bare[0].label, "team/proj");
    }

    #[test]
    fn scoping_keeps_the_project_and_blocked_rows_keep_their_blockers() {
        let all = items();
        let kbl = scope_items(&all, Some("github:getfelix/kbl"));
        assert_eq!(
            kbl.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["a", "c"]
        );
        let un = scope_items(&all, Some(UNASSIGNED));
        assert_eq!(
            un.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["d", "e"]
        );
        assert_eq!(scope_items(&all, None).len(), 5);
        let blocked = vec![
            BlockedRow {
                id: "a".into(),
                waits_on: vec![crate::model::Blocker {
                    id: "b".into(),
                    ..Default::default()
                }],
                ..BlockedRow::default()
            },
            BlockedRow {
                id: "b".into(),
                ..BlockedRow::default()
            },
        ];
        let b = scope_blocked(&blocked, &kbl);
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].waits_on[0].id, "b");
    }

    #[test]
    fn an_unknown_project_is_unavailable_once_the_log_is_read() {
        let all = items();
        assert!(project_known(&all, None, true));
        assert!(project_known(&all, Some(UNASSIGNED), true));
        assert!(project_known(&all, Some("github:getfelix/kbl"), true));
        assert!(!project_known(&all, Some("github:getfelix/nope"), true));
        assert!(project_known(&all, Some("github:getfelix/nope"), false));
    }

    #[test]
    fn the_scope_round_trips_through_the_address() {
        assert_eq!(
            project_from_search("?view=inbox&project=GitHub%3AGetFelix%2FKBL").as_deref(),
            Some("github:getfelix/kbl")
        );
        assert_eq!(project_from_search("?view=inbox"), None);
        assert_eq!(project_from_search("project="), None);
        let s = project_to_search("view=inbox&item=a", Some("github:getfelix/kbl"));
        assert_eq!(
            project_from_search(&s).as_deref(),
            Some("github:getfelix/kbl")
        );
        assert!(s.contains("view=inbox") && s.contains("item=a"));
        assert_eq!(project_to_search(&s, None), "view=inbox&item=a");
    }

    #[test]
    fn the_label_is_the_repository_or_the_key() {
        let l = project_list(&items());
        assert_eq!(scope_label(&l, None), "All projects");
        assert_eq!(scope_label(&l, Some("github:getfelix/kbl")), "GetFelix/KBL");
        assert_eq!(scope_label(&l, Some(UNASSIGNED)), "Unassigned");
        assert_eq!(scope_label(&l, Some("github:x/y")), "github:x/y");
    }
}
