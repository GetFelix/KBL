//! The view in the address, filters and saved views. Links made by the TypeScript page still
//! open the same view here: a bare address is Home, `?view=inbox` is Needs you, and an address
//! that asks the list for something (a search, a filter, a layout or a grouping) opens All work.
//! Filters only offer values the log recorded, so a facet nobody recorded has nothing to pick
//! and is not shown. From the TypeScript page's `views.ts`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::logic::group_by::{default_group, is_group_by, natural};
use crate::logic::stages::stage_label;
use crate::model::ItemRow;

/// Which items are shown: the home overview, all of them, only the ones a link holds back, or
/// what needs the viewer. `Features` lists no items: it is the feature spaces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Home,
    All,
    Blocked,
    Inbox,
    Features,
    /// Every open item on one graph, with what links them.
    Map,
    /// A repo's architecture files as a map to drill into.
    Arch,
    Metrics,
    Spend,
    Prices,
    Workers,
    Sources,
}

impl View {
    pub const NAV: [View; 12] = [
        View::Home,
        View::All,
        View::Inbox,
        View::Blocked,
        View::Map,
        View::Features,
        View::Arch,
        View::Metrics,
        View::Spend,
        View::Prices,
        View::Workers,
        View::Sources,
    ];

    pub fn key(self) -> &'static str {
        match self {
            View::Home => "home",
            View::All => "all",
            View::Blocked => "blocked",
            View::Inbox => "inbox",
            View::Features => "features",
            View::Map => "map",
            View::Arch => "arch",
            View::Metrics => "metrics",
            View::Spend => "spend",
            View::Prices => "prices",
            View::Workers => "workers",
            View::Sources => "sources",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            View::Home => "Home",
            View::All => "All work",
            View::Blocked => "Blocked",
            View::Inbox => "Needs you",
            View::Features => "Features",
            View::Map => "Work map",
            View::Arch => "Architecture",
            View::Metrics => "Metrics",
            View::Spend => "Spend",
            View::Prices => "Prices",
            View::Workers => "Workers",
            View::Sources => "Sources",
        }
    }
}

/// The parameters the list reads. Any of them in an address with no view opens All work.
const LIST_PARAMS: [&str; 8] = [
    "layout", "q", "group", "source", "tier", "repo", "stage", "view",
];

/// A query string as ordered pairs, decoded the way `URLSearchParams` decodes them.
pub fn parse_query(search: &str) -> Vec<(String, String)> {
    search
        .trim_start_matches('?')
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k), decode(v))
        })
        .collect()
}

/// Pairs back into a query string, encoded the way `URLSearchParams` encodes them.
pub fn write_query(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                match u8::from_str_radix(
                    std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"),
                    16,
                ) {
                    Ok(b) => {
                        out.push(b);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn get<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
        .filter(|v| !v.is_empty())
}

/// Reads the view from a query string. A bare address is Home; an unknown view, or an address
/// with no view that asks the list for something, is All work. The board's old `view=board` is All work too.
pub fn decode_view(search: &str) -> View {
    let q = parse_query(search);
    // A feature link opens the Features view whatever else the address says.
    if get(&q, FEATURE_PARAM).is_some_and(|f| !f.is_empty()) {
        return View::Features;
    }
    match get(&q, "view") {
        Some("home") => View::Home,
        Some("blocked") => View::Blocked,
        Some("inbox") => View::Inbox,
        Some("features") => View::Features,
        Some("map") => View::Map,
        Some("arch") => View::Arch,
        Some("metrics") => View::Metrics,
        Some("spend") => View::Spend,
        Some("prices") => View::Prices,
        Some("workers") => View::Workers,
        Some("sources") => View::Sources,
        Some(_) => View::All,
        // A link to an item from before Home was the bare address opens it over All work.
        None if LIST_PARAMS.iter().any(|k| get(&q, k).is_some()) || get(&q, "item").is_some() => {
            View::All
        }
        None => View::Home,
    }
}

/// Writes `view` into `search`, keeping every parameter the list does not read. Home is the
/// bare address, and Features and the Team pages name themselves alone; the others keep the list's
/// parameters.
pub fn encode_view(search: &str, view: View) -> String {
    let mut q = parse_query(search);
    match view {
        View::Home
        | View::Features
        | View::Map
        | View::Arch
        | View::Metrics
        | View::Spend
        | View::Prices
        | View::Workers
        | View::Sources => {
            q.retain(|(k, _)| !LIST_PARAMS.contains(&k.as_str()));
            if view != View::Home {
                q.push(("view".into(), view.key().into()));
            }
        }
        _ => {
            q.retain(|(k, _)| k != "view");
            let asks = LIST_PARAMS.iter().any(|k| get(&q, k).is_some());
            if view != View::All || !asks {
                q.push(("view".into(), view.key().into()));
            }
        }
    }
    write_query(&q)
}

/// A field the list filters on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Facet {
    Source,
    Tier,
    Repo,
    Stage,
}

impl Facet {
    pub const ALL: [Facet; 4] = [Facet::Source, Facet::Tier, Facet::Repo, Facet::Stage];

    pub fn key(self) -> &'static str {
        match self {
            Facet::Source => "source",
            Facet::Tier => "tier",
            Facet::Repo => "repo",
            Facet::Stage => "stage",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Facet::Source => "Source",
            Facet::Tier => "Tier",
            Facet::Repo => "Repo",
            Facet::Stage => "Stage",
        }
    }
}

/// One value per facet; a missing facet matches everything.
pub type Filters = BTreeMap<Facet, String>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    #[default]
    List,
    Board,
}

/// Everything a link or a saved view restores.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewSpec {
    pub view: View,
    pub layout: Layout,
    pub query: String,
    pub filters: Filters,
    /// What the list groups by; None is the view's default (see `default_group`).
    pub group: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedView {
    pub name: String,
    /// The view as a query string, from `encode_spec`.
    pub search: String,
}

/// An item's recorded value for a facet, as text, or None when nothing was recorded.
pub fn value_of(item: &ItemRow, facet: Facet) -> Option<String> {
    let v = match facet {
        Facet::Source => item.source.clone(),
        Facet::Tier => item.tier.map(|t| t.to_string()),
        Facet::Repo => item.repo.clone(),
        Facet::Stage => Some(item.stage.clone()),
    };
    v.filter(|v| !v.is_empty())
}

/// One facet's recorded values with their counts.
#[derive(Clone, Debug, PartialEq)]
pub struct FacetValues {
    pub facet: Facet,
    pub values: Vec<(String, usize)>,
}

/// The recorded values of each facet, sorted, with how many items have them under the other
/// active filters (so a count is what picking that value would show). Every recorded value is
/// offered, even at 0. Facets nobody recorded are left out.
pub fn facets(items: &[ItemRow], filters: &Filters) -> Vec<FacetValues> {
    Facet::ALL
        .iter()
        .filter_map(|&facet| {
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            for i in items {
                if let Some(v) = value_of(i, facet) {
                    counts.entry(v).or_insert(0);
                }
            }
            for i in apply_filters(items, &set_filter(filters, facet, None)) {
                if let Some(v) = value_of(&i, facet) {
                    *counts.entry(v).or_insert(0) += 1;
                }
            }
            let mut values: Vec<(String, usize)> = counts.into_iter().collect();
            values.sort_by(|(a, _), (b, _)| natural(a, b));
            (!values.is_empty()).then_some(FacetValues { facet, values })
        })
        .collect()
}

pub fn apply_filters(items: &[ItemRow], f: &Filters) -> Vec<ItemRow> {
    items
        .iter()
        .filter(|i| {
            f.iter()
                .all(|(k, v)| value_of(i, *k).as_deref() == Some(v.as_str()))
        })
        .cloned()
        .collect()
}

pub fn active_count(f: &Filters) -> usize {
    f.len()
}

/// A facet value as a person reads it: a stage by its name, anything else as recorded.
pub fn facet_value_label(facet: Facet, value: &str) -> String {
    if facet == Facet::Stage {
        stage_label(value)
    } else {
        value.to_string()
    }
}

/// The active filters in words, such as `Source github, Tier 1`, or empty.
pub fn summary(f: &Filters) -> String {
    f.iter()
        .map(|(k, v)| format!("{} {}", k.label(), facet_value_label(*k, v)))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn set_filter(f: &Filters, facet: Facet, value: Option<&str>) -> Filters {
    let mut next = f.clone();
    match value {
        Some(v) => next.insert(facet, v.to_string()),
        None => next.remove(&facet),
    };
    next
}

/// Sets `key` the way `URLSearchParams.set` does: the first pair keeps its place and the rest
/// go; a new key goes at the end. None deletes every pair with the key.
fn set_param(q: &mut Vec<(String, String)>, key: &str, value: Option<&str>) {
    match value.filter(|v| !v.is_empty()) {
        None => q.retain(|(k, _)| k != key),
        Some(v) => match q.iter().position(|(k, _)| k == key) {
            Some(at) => {
                q[at].1 = v.to_string();
                let mut seen = 0;
                q.retain(|(k, _)| {
                    if k == key {
                        seen += 1;
                        seen == 1
                    } else {
                        true
                    }
                });
            }
            None => q.push((key.to_string(), v.to_string())),
        },
    }
}

/// Reads the whole view from a query string. See `decode_view` for which view; the board was
/// once `view=board`, and links and saved views from then still open it.
pub fn decode_spec(search: &str) -> ViewSpec {
    let q = parse_query(search);
    let mut filters = Filters::new();
    for f in Facet::ALL {
        if let Some(v) = get(&q, f.key()) {
            filters.insert(f, v.to_string());
        }
    }
    let board = get(&q, "layout") == Some("board") || get(&q, "view") == Some("board");
    ViewSpec {
        view: decode_view(search),
        layout: if board { Layout::Board } else { Layout::List },
        query: q
            .iter()
            .find(|(k, _)| k == "q")
            .map(|(_, v)| v.clone())
            .unwrap_or_default(),
        filters,
        // A group this build does not know reads as the default, and the next write drops it.
        group: get(&q, "group")
            .filter(|g| is_group_by(g))
            .map(str::to_string),
    }
}

/// Writes the view into `search`, keeping every other parameter. Defaults are left out, so a
/// plain view has a plain address: Home is the bare address, and All work names itself only
/// when nothing else in the address says it.
pub fn encode_spec(search: &str, v: &ViewSpec) -> String {
    let mut q = parse_query(search);
    // A view, Features' own list included, shows no feature page, and so no graph tab.
    q.retain(|(k, _)| {
        k != FEATURE_PARAM
            && !super::feature_graph::KEYS.contains(&k.as_str())
            && (v.view == View::Map || !super::work_map::KEYS.contains(&k.as_str()))
            && (v.view == View::Arch || !super::arch::KEYS.contains(&k.as_str()))
    });
    if v.view == View::Home || v.view == View::Features {
        q.retain(|(k, _)| !LIST_PARAMS.contains(&k.as_str()));
        if v.view == View::Features {
            q.push(("view".into(), "features".into()));
        }
        name_home(&mut q);
        return write_query(&q);
    }
    let group = v
        .group
        .as_deref()
        .filter(|g| is_group_by(g) && *g != default_group(v.view));
    let asks = v.layout == Layout::Board
        || !v.query.is_empty()
        || group.is_some()
        || !v.filters.is_empty();
    let view = match v.view {
        View::All if asks => None,
        other => Some(other.key()),
    };
    set_param(&mut q, "view", view);
    set_param(
        &mut q,
        "layout",
        (v.layout == Layout::Board).then_some("board"),
    );
    set_param(&mut q, "q", Some(&v.query));
    set_param(&mut q, "group", group);
    for f in Facet::ALL {
        set_param(&mut q, f.key(), v.filters.get(&f).map(String::as_str));
    }
    write_query(&q)
}

/// A bare address with an item opens All work (see `decode_view`), so Home names itself
/// while an item is open.
fn name_home(q: &mut Vec<(String, String)>) {
    if get(q, "item").is_some() && get(q, "view").is_none() {
        q.push(("view".into(), "home".into()));
    }
    if get(q, "item").is_none() && get(q, "view") == Some("home") {
        q.retain(|(k, _)| k != "view");
    }
}

/// The item the side panel shows, as the address has it.
pub fn decode_item(search: &str) -> Option<String> {
    get(&parse_query(search), "item").map(str::to_string)
}

/// Writes the open item into `search`, keeping everything else. `view` is what the page
/// shows, so Home can name itself while an item is open over it.
pub fn encode_item(search: &str, view: View, item: Option<&str>) -> String {
    let mut q = parse_query(search);
    set_param(&mut q, "item", item);
    if view == View::Home {
        name_home(&mut q);
    }
    write_query(&q)
}

/// The address parameter of the feature page: `?view=features&feature=f-views`.
pub const FEATURE_PARAM: &str = "feature";

/// The feature whose page the address opens.
pub fn decode_feature(search: &str) -> Option<String> {
    get(&parse_query(search), FEATURE_PARAM)
        .filter(|f| !f.is_empty())
        .map(str::to_string)
}

/// Opens feature `id`'s page in `search`, or the Features list for None, keeping the scope and
/// the room. The list's parameters and the open item belong to other views.
pub fn encode_feature(search: &str, id: Option<&str>) -> String {
    let mut q = parse_query(search);
    // Another feature's page starts on its overview.
    q.retain(|(k, _)| {
        !LIST_PARAMS.contains(&k.as_str())
            && k != "view"
            && k != "item"
            && k != FEATURE_PARAM
            && !super::feature_graph::KEYS.contains(&k.as_str())
            && !super::work_map::KEYS.contains(&k.as_str())
            && !super::arch::KEYS.contains(&k.as_str())
    });
    q.push(("view".into(), "features".into()));
    if let Some(id) = id {
        q.push((FEATURE_PARAM.into(), id.into()));
    }
    write_query(&q)
}

/// True when two views show the same thing, whatever order their parameters are in.
pub fn same_view(a: &ViewSpec, b: &ViewSpec) -> bool {
    encode_spec("", a) == encode_spec("", b)
}

/// Saved views from storage, each rewritten to the current address form. Parameters this build
/// does not know are kept as written, so an older tab cannot strip a newer build's. Anything
/// malformed is dropped rather than breaking the page.
pub fn parse_saved(json: Option<&str>) -> Vec<SavedView> {
    let Some(raw) = json.and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok()) else {
        return Vec::new();
    };
    let Some(list) = raw.as_array() else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|v| {
            let name = v.get("name")?.as_str()?;
            let search = v.get("search")?.as_str()?;
            (!name.trim().is_empty()).then(|| SavedView {
                name: name.to_string(),
                search: encode_spec(search, &decode_spec(search)),
            })
        })
        .collect()
}

/// Why `name` cannot name a view in `list`, or None. `editing` is the view being renamed, which
/// may keep its own name.
pub fn name_problem(list: &[SavedView], name: &str, editing: Option<&str>) -> Option<String> {
    let n = name.trim();
    if n.is_empty() {
        return Some("Give the view a name.".into());
    }
    list.iter()
        .any(|v| Some(v.name.as_str()) != editing && v.name.to_lowercase() == n.to_lowercase())
        .then(|| format!("A view is already called “{n}”. Pick another name, or edit that view."))
}

/// Adds `view` as `name`, or says why not. A name another view has (ignoring case) is refused,
/// so nothing is lost silently.
pub fn save_view(
    list: &[SavedView],
    name: &str,
    view: &ViewSpec,
) -> Result<Vec<SavedView>, String> {
    if let Some(p) = name_problem(list, name, None) {
        return Err(p);
    }
    let mut next = list.to_vec();
    next.push(SavedView {
        name: name.trim().to_string(),
        search: encode_spec("", view),
    });
    Ok(next)
}

/// Renames a view, or says why not: an empty or taken name, or a view another tab deleted.
pub fn rename_view(list: &[SavedView], from: &str, to: &str) -> Result<Vec<SavedView>, String> {
    if !list.iter().any(|v| v.name == from) {
        return Err(format!("“{from}” was deleted, perhaps in another tab."));
    }
    if let Some(p) = name_problem(list, to, Some(from)) {
        return Err(p);
    }
    Ok(list
        .iter()
        .map(|v| SavedView {
            name: if v.name == from {
                to.trim().to_string()
            } else {
                v.name.clone()
            },
            search: v.search.clone(),
        })
        .collect())
}

pub fn delete_view(list: &[SavedView], name: &str) -> Vec<SavedView> {
    list.iter().filter(|v| v.name != name).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_feature_link_opens_the_features_page_and_another_view_drops_it() {
        assert_eq!(decode_view("?feature=f-views"), View::Features);
        assert_eq!(decode_view("?view=home&feature=f-views"), View::Features);
        assert_eq!(
            decode_feature("?view=features&feature=f-views").as_deref(),
            Some("f-views")
        );
        assert_eq!(decode_feature("?feature="), None);
        assert_eq!(
            encode_feature(
                "room=kbl&project=github%3Aa%2Fb&item=r1&stage=ready",
                Some("f 1")
            ),
            "room=kbl&project=github%3Aa%2Fb&view=features&feature=f+1"
        );
        assert_eq!(
            encode_feature("view=features&feature=f1", None),
            "view=features"
        );
        let list = ViewSpec {
            view: View::Features,
            ..ViewSpec::default()
        };
        assert_eq!(
            encode_spec("view=features&feature=f1", &list),
            "view=features"
        );
        let all = ViewSpec {
            view: View::All,
            ..ViewSpec::default()
        };
        assert!(!encode_spec("view=features&feature=f1", &all).contains("feature="));
    }

    #[test]
    fn the_open_item_is_kept_in_the_address() {
        assert_eq!(decode_item("?room=kbl&item=r1"), Some("r1".into()));
        assert_eq!(decode_item("?room=kbl"), None);
        // An old item link opens over All work.
        assert_eq!(decode_view("?item=r1"), View::All);
        let home = encode_item("?room=kbl", View::Home, Some("r1"));
        assert_eq!(home, "room=kbl&item=r1&view=home");
        assert_eq!(decode_view(&home), View::Home);
        assert_eq!(
            decode_view(&encode_view("?room=kbl", View::Metrics)),
            View::Metrics
        );
        assert_eq!(
            decode_view(&encode_view("?room=kbl&q=x", View::Prices)),
            View::Prices
        );
        assert_eq!(
            decode_view(&encode_view("?room=kbl", View::Workers)),
            View::Workers
        );
        assert_eq!(
            decode_view(&encode_view("?room=kbl&q=x", View::Sources)),
            View::Sources
        );
        assert_eq!(encode_item(&home, View::Home, None), "room=kbl");
        assert_eq!(
            encode_item("?view=blocked", View::Blocked, Some("a b")),
            "view=blocked&item=a+b"
        );
        let spec = ViewSpec::default();
        assert_eq!(
            encode_spec("?item=r1&view=blocked", &spec),
            "item=r1&view=home"
        );
    }

    use crate::logic::group_by::tests_support::item;

    fn sample() -> Vec<ItemRow> {
        vec![
            ItemRow {
                tier: Some(1),
                source: Some("github".into()),
                repo: Some("GetFelix/felix".into()),
                ..item("a")
            },
            ItemRow {
                tier: Some(2),
                source: Some("github".into()),
                repo: Some("GetFelix/KBL".into()),
                ..item("b")
            },
            ItemRow {
                source: Some("jira".into()),
                stage: "triage".into(),
                ..item("c")
            },
            ItemRow {
                stage: "triage".into(),
                ..item("d")
            },
        ]
    }

    fn filters(v: &[(Facet, &str)]) -> Filters {
        v.iter().map(|(k, v)| (*k, v.to_string())).collect()
    }

    fn vals(v: &[(&str, usize)]) -> Vec<(String, usize)> {
        v.iter().map(|(a, n)| (a.to_string(), *n)).collect()
    }

    fn ids(v: Vec<ItemRow>) -> String {
        v.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn facets_offer_only_recorded_values_with_counts() {
        let f = facets(&sample(), &Filters::new());
        assert_eq!(f.iter().map(|x| x.facet).collect::<Vec<_>>(), Facet::ALL);
        assert_eq!(f[0].values, vals(&[("github", 2), ("jira", 1)]));
        assert_eq!(f[1].values, vals(&[("1", 1), ("2", 1)]));
        let d = &sample()[3..];
        assert_eq!(
            facets(d, &Filters::new())
                .iter()
                .map(|x| x.facet)
                .collect::<Vec<_>>(),
            [Facet::Stage]
        );
        let blank = [ItemRow {
            stage: String::new(),
            ..item("d")
        }];
        assert!(facets(&blank, &Filters::new()).is_empty());
    }

    #[test]
    fn option_counts_follow_the_other_active_filters() {
        let f = facets(&sample(), &filters(&[(Facet::Repo, "GetFelix/KBL")]));
        assert_eq!(f[0].values, vals(&[("github", 1), ("jira", 0)]));
        assert_eq!(
            f[2].values,
            vals(&[("GetFelix/felix", 1), ("GetFelix/KBL", 1)])
        );
    }

    #[test]
    fn filters_match_recorded_values_only_and_combine() {
        let items = sample();
        assert_eq!(ids(apply_filters(&items, &Filters::new())), "abcd");
        assert_eq!(
            ids(apply_filters(
                &items,
                &filters(&[(Facet::Source, "github")])
            )),
            "ab"
        );
        assert_eq!(
            ids(apply_filters(
                &items,
                &filters(&[(Facet::Source, "github"), (Facet::Tier, "2")])
            )),
            "b"
        );
        assert_eq!(
            ids(apply_filters(
                &items,
                &filters(&[(Facet::Repo, "GetFelix/KBL"), (Facet::Tier, "1")])
            )),
            ""
        );
        let f = set_filter(
            &set_filter(&Filters::new(), Facet::Tier, Some("1")),
            Facet::Source,
            Some("github"),
        );
        assert_eq!(summary(&f), "Source github, Tier 1");
        assert_eq!(
            summary(&filters(&[(Facet::Stage, "in_review")])),
            "Stage In review"
        );
        assert_eq!(active_count(&f), 2);
        assert_eq!(
            set_filter(&f, Facet::Tier, None),
            filters(&[(Facet::Source, "github")])
        );
    }

    fn spec(
        view: View,
        layout: Layout,
        query: &str,
        f: &[(Facet, &str)],
        group: Option<&str>,
    ) -> ViewSpec {
        ViewSpec {
            view,
            layout,
            query: query.into(),
            filters: filters(f),
            group: group.map(str::to_string),
        }
    }

    #[test]
    fn the_view_round_trips_through_the_address_and_keeps_other_parameters() {
        let v = spec(
            View::Blocked,
            Layout::Board,
            "lease",
            &[(Facet::Repo, "GetFelix/felix"), (Facet::Tier, "1")],
            None,
        );
        let search = encode_spec("room=kbl&gateway=wss%3A%2F%2Fg&item=a", &v);
        assert_eq!(decode_spec(&search), v);
        assert!(search.contains("room=kbl") && search.contains("item=a"));
        let home = spec(View::Home, Layout::List, "", &[], None);
        assert_eq!(
            encode_spec("view=blocked&layout=board&q=x&tier=1", &home),
            ""
        );
        assert_eq!(
            encode_spec("", &spec(View::All, Layout::List, "", &[], None)),
            "view=all"
        );
        assert_eq!(
            encode_spec(
                "",
                &spec(
                    View::All,
                    Layout::List,
                    "",
                    &[(Facet::Stage, "ready")],
                    None
                )
            ),
            "stage=ready"
        );
        assert_eq!(
            encode_spec(
                "",
                &spec(
                    View::Home,
                    Layout::Board,
                    "",
                    &[(Facet::Stage, "in_review")],
                    None
                )
            ),
            ""
        );
        assert_eq!(decode_spec("view=home&layout=board").view, View::Home);
        assert_eq!(decode_spec("layout=grid").layout, Layout::List);
        assert_eq!(decode_spec("view=grid").view, View::All);
        assert!(same_view(
            &decode_spec("tier=1&q=x"),
            &decode_spec("q=x&tier=1")
        ));
    }

    #[test]
    fn a_group_is_in_the_address_and_the_default_is_left_out() {
        assert_eq!(
            encode_spec("", &spec(View::All, Layout::List, "", &[], Some("tier"))),
            "group=tier"
        );
        assert_eq!(
            encode_spec("", &spec(View::All, Layout::List, "", &[], Some("stage"))),
            "view=all"
        );
        assert_eq!(
            encode_spec("", &spec(View::Inbox, Layout::List, "", &[], Some("none"))),
            "view=inbox"
        );
        assert_eq!(
            encode_spec("", &spec(View::All, Layout::List, "", &[], Some("none"))),
            "group=none"
        );
        assert_eq!(
            decode_spec("group=repo"),
            spec(View::All, Layout::List, "", &[], Some("repo"))
        );
        assert_eq!(decode_spec("").group, None);
        assert_eq!(decode_spec("group=nonsense").group, None);
        assert!(same_view(
            &decode_spec("group=tier"),
            &decode_spec("group=tier&layout=list")
        ));
        assert!(!same_view(&decode_spec("group=tier"), &decode_spec("")));
    }

    #[test]
    fn saved_views_add_refuse_a_taken_name_rename_and_delete() {
        let v = spec(
            View::All,
            Layout::List,
            "",
            &[(Facet::Source, "github")],
            None,
        );
        let list = save_view(&[], " GitHub ", &v).unwrap();
        assert_eq!(
            list,
            [SavedView {
                name: "GitHub".into(),
                search: "source=github".into()
            }]
        );
        let list = save_view(
            &list,
            "Tier 1",
            &spec(View::All, Layout::List, "", &[(Facet::Tier, "1")], None),
        )
        .unwrap();
        assert_eq!(
            save_view(&list, "github", &v).unwrap_err(),
            "A view is already called “github”. Pick another name, or edit that view."
        );
        assert_eq!(
            save_view(&list, "  ", &v).unwrap_err(),
            "Give the view a name."
        );
        assert!(
            rename_view(&list, "Tier 1", "GITHUB")
                .unwrap_err()
                .contains("already called")
        );
        assert_eq!(
            rename_view(&list, "Tier 1", "  ").unwrap_err(),
            "Give the view a name."
        );
        assert!(
            rename_view(&list, "Gone", "Other")
                .unwrap_err()
                .contains("deleted")
        );
        let names = |l: Vec<SavedView>| l.into_iter().map(|v| v.name).collect::<Vec<_>>();
        assert_eq!(
            names(rename_view(&list, "Tier 1", "Urgent").unwrap()),
            ["GitHub", "Urgent"]
        );
        assert_eq!(
            names(rename_view(&list, "GitHub", "github").unwrap()),
            ["github", "Tier 1"]
        );
        assert_eq!(names(delete_view(&list, "GitHub")), ["Tier 1"]);
    }

    #[test]
    fn saved_views_from_storage_drop_anything_malformed() {
        assert!(parse_saved(None).is_empty());
        assert!(parse_saved(Some("{")).is_empty());
        assert!(parse_saved(Some(r#"{"name":"x"}"#)).is_empty());
        let got = parse_saved(Some(
            r#"[{"name":"ok","search":"tier=1"},{"name":""},{"name":"n","search":3},null]"#,
        ));
        assert_eq!(
            got,
            [SavedView {
                name: "ok".into(),
                search: "tier=1".into()
            }]
        );
    }

    #[test]
    fn an_old_board_view_opens_the_board_and_keeps_unknown_parameters() {
        let old = parse_saved(Some(r#"[{"name":"Board","search":"view=board&tier=1"}]"#));
        assert_eq!(old[0].search, "tier=1&layout=board");
        let legacy = parse_saved(Some(
            r#"[{"name":"Legacy","search":"view=board&foo=1&q=x"}]"#,
        ));
        assert_eq!(legacy[0].search, "foo=1&q=x&layout=board");
        assert_eq!(
            decode_spec(&legacy[0].search),
            spec(View::All, Layout::Board, "x", &[], None)
        );
        assert_eq!(decode_spec("view=blocked&layout=board").view, View::Blocked);
    }

    #[test]
    fn links_from_the_typescript_page_open_the_same_view() {
        assert_eq!(decode_view(""), View::Home);
        assert_eq!(decode_view("?view=inbox"), View::Inbox);
        assert_eq!(decode_view("view=board"), View::All);
        assert_eq!(decode_view("q=login"), View::All);
        assert_eq!(decode_view("gateway=wss%3A%2F%2Fx&room=r"), View::Home);
    }

    #[test]
    fn a_plain_view_has_a_plain_address() {
        assert_eq!(encode_view("room=r&view=inbox&q=x", View::Home), "room=r");
        assert_eq!(
            encode_view("room=r", View::Features),
            "room=r&view=features"
        );
        assert_eq!(encode_view("room=r", View::All), "room=r&view=all");
        assert_eq!(encode_view("q=a+b", View::All), "q=a+b");
        assert_eq!(encode_view("", View::Blocked), "view=blocked");
    }

    #[test]
    fn values_survive_a_round_trip() {
        let q = parse_query("gateway=wss%3A%2F%2Fkbl.example%2Fws&q=a+b%25");
        assert_eq!(q[0].1, "wss://kbl.example/ws");
        assert_eq!(q[1].1, "a b%");
        assert_eq!(
            write_query(&q),
            "gateway=wss%3A%2F%2Fkbl.example%2Fws&q=a+b%25"
        );
    }
}
