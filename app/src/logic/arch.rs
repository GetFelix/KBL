//! The architecture map: a repo's `architecture/` files as boxes you drill into, from the system
//! through its containers and components down to the types and methods. The tracker serves each
//! repo's files as one tree (as `kbl-tool arch show` prints it); kbl-core cuts one level out of
//! it (`kbl_wasm::architecture_level`); this file reads that level, keeps the map's place in the
//! address and lays the level out. ui/arch.rs draws it.

use serde::Deserialize;

use crate::logic::feature_graph::geometry::{GAP_X, GAP_Y, H, PAD, W};
use crate::logic::feature_graph::{clip, plural};
use crate::logic::views::{parse_query, write_query};
use crate::logic::work_map::MapMode;

/// The address parameters the map owns; other views drop them.
pub const KEYS: [&str; 8] = [
    "arepo", "aat", "apart", "aview", "aitem", "atarget", "aheat", "awin",
];

/// What the map shows of the target the files describe: only what is built, built and planned
/// together, or the target with what it does not name faded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TargetMode {
    Actual,
    #[default]
    Both,
    Target,
}

impl TargetMode {
    pub fn key(self) -> &'static str {
        match self {
            Self::Actual => "actual",
            Self::Both => "both",
            Self::Target => "target",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Actual => "Actual",
            Self::Both => "Both",
            Self::Target => "Target",
        }
    }

    pub const ALL: [TargetMode; 3] = [Self::Actual, Self::Both, Self::Target];
}

/// Planned or retiring, as the files mark a part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartState {
    Planned,
    Retiring,
}

/// A rule as the level carries it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct LevelRule {
    pub deny: Vec<String>,
    pub uses: Vec<String>,
    pub about: Option<String>,
    pub here: bool,
}

/// A rule in words: its own `about`, or what it forbids.
pub fn rule_text(r: &LevelRule) -> String {
    r.about
        .clone()
        .unwrap_or_else(|| format!("{} must not use {}", r.deny.join(", "), r.uses.join(", ")))
}

/// Where the map is: which repo, the element it shows the inside of, the part selected in it,
/// and whether it is drawn, listed or left to the window's width.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArchView {
    pub repo: Option<String>,
    /// An element's full id; None is the system, at the top.
    pub at: Option<String>,
    pub part: Option<String>,
    pub mode: MapMode,
    /// An open item whose places the map marks at every level.
    pub item: Option<String>,
    pub target: TargetMode,
    /// What the heat overlay counts, when it is on.
    pub heat: Option<heat::Measure>,
    /// The heat's window in days: one of [`heat::WINDOWS`], 0 for the first.
    pub window: u32,
}

pub fn decode_arch(search: &str) -> ArchView {
    let q = parse_query(search);
    let get = |k: &str| {
        q.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    if get("view").as_deref() != Some("arch") {
        return ArchView::default();
    }
    ArchView {
        repo: get("arepo"),
        at: get("aat"),
        part: get("apart"),
        item: get("aitem"),
        mode: match get("aview").as_deref() {
            Some("graph") => MapMode::Graph,
            Some("list") => MapMode::List,
            _ => MapMode::Auto,
        },
        target: match get("atarget").as_deref() {
            Some("actual") => TargetMode::Actual,
            Some("target") => TargetMode::Target,
            _ => TargetMode::Both,
        },
        heat: get("aheat").as_deref().and_then(heat::Measure::from_key),
        window: get("awin")
            .and_then(|w| w.parse().ok())
            .filter(|w| heat::WINDOWS[1..].contains(w))
            .unwrap_or(0),
    }
}

pub fn encode_arch(search: &str, v: &ArchView) -> String {
    let mut q = parse_query(&without_arch(search));
    for (k, val) in [
        ("arepo", &v.repo),
        ("aat", &v.at),
        ("apart", &v.part),
        ("aitem", &v.item),
    ] {
        if let Some(val) = val {
            q.push((k.into(), val.clone()));
        }
    }
    match v.mode {
        MapMode::Graph => q.push(("aview".into(), "graph".into())),
        MapMode::List => q.push(("aview".into(), "list".into())),
        MapMode::Auto => {}
    }
    if v.target != TargetMode::Both {
        q.push(("atarget".into(), v.target.key().into()));
    }
    if let Some(m) = v.heat {
        q.push(("aheat".into(), m.key().into()));
    }
    if heat::WINDOWS[1..].contains(&v.window) {
        q.push(("awin".into(), v.window.to_string()));
    }
    write_query(&q)
}

pub fn without_arch(search: &str) -> String {
    let mut q = parse_query(search);
    q.retain(|(k, _)| !KEYS.contains(&k.as_str()));
    write_query(&q)
}

/// One repo the tracker has architecture files for.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ArchRepo {
    pub repo: String,
    #[serde(default)]
    pub commit: Option<String>,
    /// How many problems the check found in its files.
    #[serde(default)]
    pub problems: usize,
}

/// The repos in the tracker's answer to a read with no repo.
pub fn parse_repos(v: &serde_json::Value) -> Vec<ArchRepo> {
    v["repos"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| serde_json::from_value(r.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// One problem the check found in a repo's files, in words.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ArchProblem {
    pub file: String,
    #[serde(default)]
    pub element: Option<String>,
    pub message: String,
}

impl ArchProblem {
    pub fn line(&self) -> String {
        match &self.element {
            Some(e) if !e.is_empty() => format!("{}, {e}: {}", self.file, self.message),
            _ => format!("{}: {}", self.file, self.message),
        }
    }
}

/// A repo's tree as the tracker serves it: the commit it was read at, the tree as JSON text
/// (what `kbl_wasm::architecture_level` reads), and what the check found wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchTree {
    pub repo: String,
    /// The source ingest read the repo from, such as `github`.
    pub source: Option<String>,
    pub commit: Option<String>,
    /// None when the repo has no architecture files the tracker could read.
    pub tree: Option<String>,
    pub problems: Vec<ArchProblem>,
    /// The architecture station's state for the repo; None before it has opened a pass.
    pub station: Option<Station>,
    /// What the files leave out, as the tracker last counted it; None before it has.
    pub drift: Option<Drift>,
}

/// A repo's drift as the tracker last counted it (docs/architecture.md#drift).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Drift {
    /// The commit it was counted at.
    pub commit: String,
    /// Links between parts with calls and no `uses`.
    pub unlinked: u32,
    /// Files with code no part describes.
    pub undescribed: u32,
    /// Each outermost part's links and files to add, for its box's badge.
    pub parts: Vec<(String, u32)>,
    /// The links and files to add at each recent count, oldest first.
    pub points: Vec<u32>,
    /// The same when the station's last pass closed, if one has.
    pub swept: Option<u32>,
}

impl Drift {
    /// What the gate counts now: links and files to add.
    pub fn gate(&self) -> u32 {
        self.unlinked.saturating_add(self.undescribed)
    }
}

fn count(v: &serde_json::Value, k: &str) -> u32 {
    v[k].as_u64().unwrap_or(0).min(u64::from(u32::MAX)) as u32
}

fn gate_of(v: &serde_json::Value) -> u32 {
    count(v, "unlinked").saturating_add(count(v, "undescribed"))
}

fn parse_drift(v: &serde_json::Value) -> Option<Drift> {
    let commit = v["commit"].as_str()?.to_string();
    let totals = &v["totals"];
    Some(Drift {
        commit,
        unlinked: count(totals, "unlinked"),
        undescribed: count(totals, "undescribed"),
        parts: v["parts"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|p| Some((p["part"].as_str()?.to_string(), gate_of(p))))
                    .filter(|(_, g)| *g > 0)
                    .collect()
            })
            .unwrap_or_default(),
        points: v["points"]
            .as_array()
            .map(|a| a.iter().map(|p| gate_of(&p["totals"])).collect())
            .unwrap_or_default(),
        swept: v["swept"]
            .as_u64()
            .map(|g| g.min(u64::from(u32::MAX)) as u32),
    })
}

fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// The drift line under the station's: what the files leave out at the commit counted.
pub fn drift_line(d: &Drift) -> String {
    if d.gate() == 0 {
        return format!(
            "No drift at {}: every call between parts has a link and every file a part.",
            short(&d.commit)
        );
    }
    let mut bits = Vec::new();
    if d.unlinked > 0 {
        bits.push(format!(
            "{} {}",
            d.unlinked,
            if d.unlinked == 1 { "link" } else { "links" }
        ));
    }
    if d.undescribed > 0 {
        bits.push(format!(
            "{} {}",
            d.undescribed,
            if d.undescribed == 1 { "file" } else { "files" }
        ));
    }
    format!(
        "Drift at {}: {} to add.",
        short(&d.commit),
        bits.join(" and ")
    )
}

/// How the drift moved, in words: since the station's last pass when one has closed, else over
/// the recent counts. None with a single count and no pass.
pub fn drift_trend(d: &Drift) -> Option<String> {
    let now = i64::from(d.gate());
    let (from, since) = match (d.swept, d.points.first()) {
        (Some(s), _) => (i64::from(s), "since the last pass".to_string()),
        (None, Some(first)) if d.points.len() > 1 => (
            i64::from(*first),
            format!("over the last {} counts", d.points.len()),
        ),
        _ => return None,
    };
    Some(match now - from {
        0 => format!("Level {since}."),
        n if n > 0 => format!("Up {n} {since}."),
        n => format!("Down {} {since}.", -n),
    })
}

/// The points of a sparkline over `points`, `w` by `h`, oldest on the left; empty under two.
pub fn sparkline(points: &[u32], w: f64, h: f64) -> String {
    if points.len() < 2 {
        return String::new();
    }
    let top = f64::from(*points.iter().max().unwrap_or(&0)).max(1.0);
    let step = w / (points.len() - 1) as f64;
    points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let x = step * i as f64;
            let y = h - h * f64::from(*p) / top;
            format!("{x:.1},{y:.1}")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A box's drift badge in words, for its label: what the `+n` means.
pub fn drift_badge_text(gate: u32) -> String {
    format!(
        "{gate} {} for the architecture files to add",
        if gate == 1 {
            "link or file"
        } else {
            "links or files"
        }
    )
}

/// A box's drift badge: its links and files to add, for an outermost part with any.
pub fn drift_badge(d: Option<&Drift>, part: &str) -> Option<u32> {
    d?.parts
        .iter()
        .find(|(p, _)| p == part)
        .map(|(_, g)| *g)
        .filter(|g| *g > 0)
}

/// One pass the architecture station opened, as the tree read names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StationPass {
    /// The pass's item; none when the read named a pass without one, which still counts as open.
    pub item: Option<String>,
    pub title: String,
    /// `missing`, `sweep` or `asked`.
    pub reason: Option<String>,
    pub closed: bool,
}

/// The architecture station for one repo: how often it sweeps, whether it is off, the pass open
/// now and the last one, and when the next sweep may open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Station {
    /// Days between sweeps; none when the read did not say.
    pub every_days: Option<u32>,
    pub off: bool,
    pub open: Option<StationPass>,
    pub last: Option<StationPass>,
    pub next_sweep_ms: Option<u64>,
}

fn parse_pass(v: &serde_json::Value) -> Option<StationPass> {
    v.is_object().then(|| StationPass {
        item: v["item"].as_str().map(str::to_string),
        title: v["title"].as_str().unwrap_or_default().to_string(),
        reason: v["reason"].as_str().map(str::to_string),
        closed: v["closed"].as_bool().unwrap_or(false),
    })
}

fn parse_station(v: &serde_json::Value) -> Option<Station> {
    v.is_object().then(|| Station {
        every_days: v["every_days"]
            .as_u64()
            .and_then(|d| u32::try_from(d).ok())
            .filter(|d| *d > 0),
        off: v["off"].as_bool().unwrap_or(false),
        open: parse_pass(&v["open"]),
        last: parse_pass(&v["last"]),
        next_sweep_ms: v["next_sweep_ms"].as_u64(),
    })
}

/// What a pass is doing, in words.
pub fn pass_doing(p: &StationPass) -> &'static str {
    match p.reason.as_deref() {
        Some("missing") => "drafting the files",
        Some("sweep") => "checking the files against the code",
        Some("drift") => "catching the files up with new calls and files",
        _ => "reviewing the files",
    }
}

/// How long until `ms`, coarse: in hours under a day, else in days.
fn until(ms: u64, now_ms: f64) -> String {
    let h = ((ms as f64 - now_ms) / 3_600_000.0).ceil().max(1.0) as u64;
    if h < 24 {
        format!("{h} h")
    } else {
        let d = h.div_ceil(24);
        format!("{d} {}", if d == 1 { "day" } else { "days" })
    }
}

/// The station's line under the map's bar, for a repo with or without files. The open pass, if
/// any, is linked beside it.
pub fn station_line(s: Option<&Station>, has_files: bool, now_ms: f64) -> String {
    let Some(s) = s else {
        return if has_files {
            "The architecture station sweeps these files once the code moves on. It has not opened a pass here yet.".into()
        } else {
            "The architecture station opens a first draft when it next reads this repo.".into()
        };
    };
    if let Some(p) = &s.open {
        return format!("A pass is open, {}:", pass_doing(p));
    }
    if s.off {
        return "The station is off for this repo, so the files are reviewed only when someone asks.".into();
    }
    let swept = match s.every_days {
        Some(1) => "Swept every day when the code moves.".to_string(),
        Some(d) => format!("Swept every {d} days when the code moves."),
        None => "Swept when the code moves.".to_string(),
    };
    match s.next_sweep_ms {
        Some(due) if (due as f64) > now_ms => {
            format!("{swept} The next sweep can open in {}.", until(due, now_ms))
        }
        _ => format!("{swept} The next sweep opens on the next push."),
    }
}

/// Whether the page offers the ask: a signed-in person on a real tracker (the built-in log has
/// none to write to), the repo's source is known, and no pass is open.
pub fn can_ask(t: &ArchTree, signed_in: bool, fixture: bool) -> bool {
    signed_in && !fixture && t.source.is_some() && !pass_open(t)
}

/// Whether the read shows a pass open for the repo.
pub fn pass_open(t: &ArchTree) -> bool {
    t.station.as_ref().is_some_and(|s| s.open.is_some())
}

/// The waits, in milliseconds, before the page reads again after an ask the tracker took, while no
/// pass shows as open: the pass is opened by the fold a moment after the record lands.
pub const REREAD_WAITS_MS: [u32; 2] = [2_000, 4_000];

/// Whether a failed ask may still have been written: the tracker did not say why it refused, so
/// the page reads again to see.
pub fn ask_may_have_landed(body: &serde_json::Value) -> bool {
    body["why"].as_str().is_none()
}

/// A person's ask for a review of `t`'s architecture files, or for a first draft when it has none.
pub fn review_request(t: &ArchTree) -> Option<crate::logic::features::Request> {
    Some(crate::logic::features::Request {
        path: "/v1/work/architecture".into(),
        body: serde_json::json!({ "source": t.source.as_deref()?, "repo": t.repo }),
    })
}

/// A refused ask in words: the station's own refusals plainly, anything else as the tracker said it.
pub fn review_refusal(why: Option<&str>, said: &str) -> String {
    match why {
        Some("duplicate") => "A pass on these files is already open.".into(),
        Some("limit_reached") => {
            "Too many architecture passes are open across the team. Ask again once one closes."
                .into()
        }
        _ => said.to_string(),
    }
}

pub fn parse_tree(v: &serde_json::Value) -> ArchTree {
    ArchTree {
        repo: v["repo"].as_str().unwrap_or_default().to_string(),
        source: v["source"].as_str().map(str::to_string),
        commit: v["commit"].as_str().map(str::to_string),
        tree: Some(&v["tree"])
            .filter(|t| t.is_object())
            .map(|t| t.to_string()),
        problems: v["problems"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|p| serde_json::from_value(p.clone()).ok())
                    .collect()
            })
            .unwrap_or_default(),
        station: parse_station(&v["station"]),
        drift: parse_drift(&v["drift"]),
    }
}

/// Where an element's code is on GitHub at the commit the files were read
/// at: a file's page, or a directory's. None for another source, no commit,
/// or a path that leaves the repo.
pub fn code_href(t: &ArchTree, path: &str) -> Option<String> {
    let commit = t.commit.as_deref()?;
    let clean = !path.is_empty()
        && path != "./"
        && !path.starts_with('/')
        && path
            .trim_end_matches('/')
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..");
    if !clean || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let href = crate::logic::features::spec_href(
        t.source.as_deref(),
        &t.repo,
        path.trim_end_matches('/'),
        Some(commit),
    )?;
    Some(if path.ends_with('/') {
        href.replacen("/blob/", "/tree/", 1)
    } else {
        href
    })
}

/// One step of the trail from the system down.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Crumb {
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    In,
    Users,
    Used,
}

/// One box on a level.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Part {
    pub id: String,
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub about: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub signature: Option<String>,
    pub inside: usize,
    pub side: Side,
    pub col: u32,
    #[serde(default)]
    pub state: Option<PartState>,
    /// Declared uses that break a rule, from it or anything in it.
    #[serde(default)]
    pub violations: usize,
    /// The level's rules, by index, that say what it must not use.
    #[serde(default)]
    pub rules: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct LevelLink {
    pub from: String,
    pub to: String,
    pub count: usize,
    #[serde(default)]
    pub about: Vec<String>,
    /// A link an open request adds that no person has covered yet: not in the files on the
    /// default branch, drawn apart.
    #[serde(default)]
    pub pending: bool,
    /// Every use it stands for is planned.
    #[serde(default)]
    pub planned: bool,
    /// The level's rules, by index, that a use it stands for breaks.
    #[serde(default)]
    pub violates: Vec<usize>,
}

/// What the map shows at one element: kbl-core's `Level`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Level {
    pub at: Crumb,
    #[serde(default)]
    pub about: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub signature: Option<String>,
    pub trail: Vec<Crumb>,
    pub parts: Vec<Part>,
    pub links: Vec<LevelLink>,
    pub uses: Vec<Crumb>,
    pub used_by: Vec<Crumb>,
    pub omitted: usize,
    #[serde(default)]
    pub rules: Vec<LevelRule>,
}

/// The level at `at` (None for the top) in `tree`, or why there is none.
pub fn level_of(tree: &str, at: Option<&str>) -> Result<Level, String> {
    let text = kbl_wasm::architecture_level(tree, at.unwrap_or(""));
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|_| "The tree could not be read.".to_string())?;
    match v["error"].as_str() {
        Some("not_found") => Err("Nothing in the architecture files has that id now.".into()),
        Some(_) => Err("The tree could not be read.".into()),
        None => serde_json::from_value(v).map_err(|_| "The tree could not be read.".to_string()),
    }
}

/// A kind as a word with a capital: "container" reads "Container".
pub fn kind_label(kind: &str) -> String {
    let mut c = kind.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// What the parts of an element of `kind` are called, for "Inside …" headings.
pub fn parts_word(kind: &str) -> &'static str {
    match kind {
        "system" => "Containers",
        "container" => "Components",
        "component" | "module" => "Modules and types",
        "interface" | "model" | "type" => "Methods",
        _ => "Parts",
    }
}

/// The two lines a part's box shows: its name, then its kind with what it holds or its
/// signature.
pub fn part_lines(p: &Part) -> (String, String) {
    let second = if p.inside > 0 {
        format!("{} \u{b7} {} inside", kind_label(&p.kind), p.inside)
    } else if let Some(s) = &p.signature {
        clip(s, 30)
    } else {
        kind_label(&p.kind)
    };
    (clip(&p.name, 26), second)
}

/// What a screen reader says for a part.
pub fn part_text(level: &Level, p: &Part) -> String {
    let mut out = match p.state {
        Some(PartState::Planned) => format!("Planned: {}, {}", p.name, p.kind),
        Some(PartState::Retiring) => format!("Retiring: {}, {}", p.name, p.kind),
        None => format!("{}, {}", p.name, p.kind),
    };
    match p.side {
        Side::In => {}
        Side::Users => out.push_str(&format!(", outside {}, uses it", level.at.name)),
        Side::Used => out.push_str(&format!(", outside {}, used by it", level.at.name)),
    }
    if p.inside > 0 {
        out.push_str(&format!(", {} inside", plural(p.inside, "element")));
    }
    let (uses, used) = link_counts(level, &p.id);
    if uses > 0 {
        out.push_str(&format!(", uses {uses}"));
    }
    if used > 0 {
        out.push_str(&format!(", used by {used}"));
    }
    if p.violations > 0 {
        out.push_str(&format!(", breaks {}", plural(p.violations, "rule")));
    }
    out
}

/// The word a part's state puts before its name in a list and on its box.
pub fn state_tag(p: &Part) -> Option<&'static str> {
    match p.state {
        Some(PartState::Planned) => Some("Planned"),
        Some(PartState::Retiring) => Some("Retiring"),
        None => None,
    }
}

/// What a link breaks, in words: "Breaks rule: core never depends on a service".
pub fn breaks_text(level: &Level, l: &LevelLink) -> Option<String> {
    let texts: Vec<String> = l
        .violates
        .iter()
        .filter_map(|i| level.rules.get(*i))
        .map(rule_text)
        .collect();
    match texts.len() {
        0 => None,
        1 => Some(format!("Breaks rule: {}", texts[0])),
        _ => Some(format!("Breaks rules: {}", texts.join("; "))),
    }
}

/// The level as `mode` shows it: Actual leaves out planned parts and planned links; the other
/// two keep everything, and Target only fades what the target does not name.
pub fn for_target(level: &Level, mode: TargetMode) -> Level {
    if mode != TargetMode::Actual {
        return level.clone();
    }
    let mut out = level.clone();
    out.parts.retain(|p| p.state != Some(PartState::Planned));
    let kept: std::collections::BTreeSet<&str> = out
        .parts
        .iter()
        .map(|p| p.id.as_str())
        .chain([level.at.id.as_str()])
        .collect();
    let links: Vec<LevelLink> = out
        .links
        .iter()
        .filter(|l| !l.planned && kept.contains(l.from.as_str()) && kept.contains(l.to.as_str()))
        .cloned()
        .collect();
    out.links = links;
    out
}

/// Whether Target mode fades a part: a built part that is neither planned nor retiring.
pub fn faded_in_target(p: &Part) -> bool {
    p.state.is_none()
}

/// "2 planned · 1 retiring · 1 rule broken", or None when the level has none of these.
pub fn target_line(level: &Level) -> Option<String> {
    let planned = level
        .parts
        .iter()
        .filter(|p| p.state == Some(PartState::Planned))
        .count();
    let retiring = level
        .parts
        .iter()
        .filter(|p| p.state == Some(PartState::Retiring))
        .count();
    let broken = level
        .links
        .iter()
        .filter(|l| !l.violates.is_empty())
        .count();
    let mut out = Vec::new();
    if planned > 0 {
        out.push(format!("{planned} planned"));
    }
    if retiring > 0 {
        out.push(format!("{retiring} retiring"));
    }
    if broken > 0 {
        out.push(if broken == 1 {
            "1 link breaks a rule".to_owned()
        } else {
            format!("{broken} links break a rule")
        });
    }
    (!out.is_empty()).then(|| out.join(" \u{b7} "))
}

/// How many boxes a part's links go to and come from on this level.
pub fn link_counts(level: &Level, id: &str) -> (usize, usize) {
    let out = level.links.iter().filter(|l| l.from == id).count();
    let inn = level.links.iter().filter(|l| l.to == id).count();
    (out, inn)
}

/// The name a link end has on this level: a part's, or the level's own element's.
pub fn name_of<'a>(level: &'a Level, id: &'a str) -> &'a str {
    if id == level.at.id {
        return &level.at.name;
    }
    level
        .parts
        .iter()
        .find(|p| p.id == id)
        .map_or(id, |p| p.name.as_str())
}

/// A link in words: "kbl-app uses kbl-tracker: reads the log over HTTP".
pub fn link_text(level: &Level, l: &LevelLink) -> String {
    let mut out = format!("{} uses {}", name_of(level, &l.from), name_of(level, &l.to));
    if !l.about.is_empty() {
        out.push_str(": ");
        out.push_str(&l.about.join("; "));
    }
    if l.count > 1 {
        out.push_str(&format!(" ({} links)", l.count));
    }
    out
}

/// A box's place and size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    fn mid_y(&self) -> f64 {
        self.y + self.h / 2.0
    }
    fn right(&self) -> f64 {
        self.x + self.w
    }
}

/// One drawn link: every link between the same two boxes is one line, with their count.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnLink {
    pub from: String,
    pub to: String,
    pub path: String,
    pub count: usize,
    /// About the middle of the line, where its count is drawn.
    pub mid: (f64, f64),
    /// A link waiting on a person's ruling.
    pub pending: bool,
}

/// The level with only the links that touch `id`, or with none for None. The map draws a box's
/// links only while it is selected or pointed at, so the boxes read first and the lines are
/// laid out for the few that show.
pub fn links_of(level: &Level, id: Option<&str>) -> Level {
    let mut out = level.clone();
    out.links
        .retain(|l| id.is_some_and(|id| l.from == id || l.to == id));
    out
}

/// A level laid out: the frame around the element's own parts, a column of what uses it on the
/// left and one of what it uses on the right.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    pub width: f64,
    pub height: f64,
    pub frame: Rect,
    pub boxes: Vec<(Part, Rect)>,
    pub links: Vec<DrawnLink>,
    /// The element's own signature, cut to fit, when it has no parts to draw.
    pub signature: Option<String>,
}

/// About how wide one character of the frame's monospace signature is.
const MONO_CHAR: f64 = 7.4;
/// The widest a frame gets to fit a signature.
const SIG_MAX_W: f64 = 720.0;

/// The space above the frame's parts, for its title.
pub const FRAME_TOP: f64 = 52.0;
const FRAME_PAD: f64 = 24.0;
const FRAME_MIN_W: f64 = 320.0;
const FRAME_MIN_H: f64 = 96.0;
/// The space above a side column's boxes, for its heading.
pub const SIDE_TOP: f64 = 28.0;

pub fn layout(level: &Level) -> Drawing {
    layout_around(level, None)
}

/// The level laid out with the links of `focus` meeting it at one point on each of its edges,
/// so lines into or out of the box in focus fan in to a single arrowhead rather than stacking
/// many along a crowded edge.
pub fn layout_around(level: &Level, focus: Option<&str>) -> Drawing {
    let users: Vec<&Part> = level
        .parts
        .iter()
        .filter(|p| p.side == Side::Users)
        .collect();
    let used: Vec<&Part> = level
        .parts
        .iter()
        .filter(|p| p.side == Side::Used)
        .collect();
    let inside: Vec<&Part> = level.parts.iter().filter(|p| p.side == Side::In).collect();

    // Parts in each column, in the order the level lists them.
    let cols = inside.iter().map(|p| p.col + 1).max().unwrap_or(0);
    let mut rows_in: Vec<u32> = vec![0; cols as usize];
    let mut cells = Vec::with_capacity(inside.len());
    for p in &inside {
        let row = rows_in[p.col as usize];
        rows_in[p.col as usize] += 1;
        cells.push((*p, p.col, row));
    }
    let rows = rows_in.iter().copied().max().unwrap_or(0);

    let left = if users.is_empty() {
        PAD
    } else {
        PAD + W + GAP_X
    };
    let top = PAD + SIDE_TOP;
    let span = |n: u32, size: f64, gap: f64| {
        if n == 0 {
            0.0
        } else {
            f64::from(n) * size + f64::from(n - 1) * gap
        }
    };
    // A method has no parts; its frame widens for its signature instead.
    let sig_w = match (&level.signature, inside.is_empty()) {
        (Some(sig), true) => {
            (sig.chars().count() as f64 * MONO_CHAR + FRAME_PAD * 2.0).min(SIG_MAX_W)
        }
        _ => 0.0,
    };
    let frame = Rect {
        x: left,
        y: top,
        w: (FRAME_PAD * 2.0 + span(cols, W, GAP_X))
            .max(FRAME_MIN_W)
            .max(sig_w),
        h: (FRAME_TOP + span(rows, H, GAP_Y) + FRAME_PAD).max(FRAME_MIN_H),
    };

    let mut boxes = Vec::with_capacity(level.parts.len());
    for (p, col, row) in cells {
        let r = Rect {
            x: frame.x + FRAME_PAD + f64::from(col) * (W + GAP_X),
            y: frame.y + FRAME_TOP + f64::from(row) * (H + GAP_Y),
            w: W,
            h: H,
        };
        boxes.push((p.clone(), r));
    }
    let side_box = |x: f64, i: usize| Rect {
        x,
        y: frame.y + FRAME_TOP + i as f64 * (H + GAP_Y),
        w: W,
        h: H,
    };
    for (i, p) in users.iter().enumerate() {
        boxes.push(((*p).clone(), side_box(PAD, i)));
    }
    let right = frame.right() + GAP_X;
    for (i, p) in used.iter().enumerate() {
        boxes.push(((*p).clone(), side_box(right, i)));
    }

    let rect_of = |id: &str| -> Option<Rect> {
        if id == level.at.id {
            Some(frame)
        } else {
            boxes.iter().find(|(p, _)| p.id == id).map(|(_, r)| *r)
        }
    };
    // Which edge each end leaves from, so ends on one edge can be spread along it in the order
    // of the boxes they lead to, which keeps lines from crossing at the box.
    #[derive(Clone, Copy, PartialEq)]
    enum Route {
        Right,
        Left,
        Down,
        Up,
    }
    let mut routes = Vec::with_capacity(level.links.len());
    for l in &level.links {
        let (Some(a), Some(b)) = (rect_of(&l.from), rect_of(&l.to)) else {
            continue;
        };
        let route = if b.x >= a.right() {
            Route::Right
        } else if b.right() <= a.x {
            Route::Left
        } else if b.y >= a.y + a.h {
            Route::Down
        } else {
            Route::Up
        };
        routes.push((l, a, b, route));
    }
    let on_frame = |id: &str| id == level.at.id;
    // (box, edge is the right one) -> the y of each link's other end, by link.
    let mut ports: std::collections::BTreeMap<(String, bool), Vec<(f64, usize)>> =
        std::collections::BTreeMap::new();
    for (i, (l, a, b, route)) in routes.iter().enumerate() {
        let out_right = match route {
            Route::Right => true,
            Route::Left => false,
            _ => continue,
        };
        if !on_frame(&l.from) {
            ports
                .entry((l.from.clone(), out_right))
                .or_default()
                .push((b.mid_y(), i));
        }
        if !on_frame(&l.to) {
            ports
                .entry((l.to.clone(), !out_right))
                .or_default()
                .push((a.mid_y(), i));
        }
    }
    let mut end_y: std::collections::BTreeMap<(usize, bool), f64> =
        std::collections::BTreeMap::new();
    for ((id, _), mut ends) in ports {
        let Some(r) = rect_of(&id) else { continue };
        ends.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        let n = ends.len() as f64;
        for (k, (_, i)) in ends.iter().enumerate() {
            let y = if focus == Some(id.as_str()) {
                r.mid_y()
            } else {
                r.y + r.h * (k as f64 + 1.0) / (n + 1.0)
            };
            let from = routes[*i].0.from == id;
            end_y.insert((*i, from), y);
        }
    }
    // Links that go down or up a column meet a box's top or bottom, spread along it the same
    // way, in the order of the boxes they lead to.
    let mut tops: std::collections::BTreeMap<(String, bool), Vec<(f64, usize)>> =
        std::collections::BTreeMap::new();
    for (i, (l, a, b, route)) in routes.iter().enumerate() {
        let down = match route {
            Route::Down => true,
            Route::Up => false,
            _ => continue,
        };
        let mid_x = |r: &Rect| r.x + r.w / 2.0;
        if !on_frame(&l.from) {
            tops.entry((l.from.clone(), down))
                .or_default()
                .push((mid_x(b), i));
        }
        if !on_frame(&l.to) {
            tops.entry((l.to.clone(), !down))
                .or_default()
                .push((mid_x(a), i));
        }
    }
    let mut end_x: std::collections::BTreeMap<(usize, bool), f64> =
        std::collections::BTreeMap::new();
    for ((id, _), mut ends) in tops {
        let Some(r) = rect_of(&id) else { continue };
        ends.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        let n = ends.len() as f64;
        for (k, (_, i)) in ends.iter().enumerate() {
            let x = if focus == Some(id.as_str()) {
                r.x + r.w / 2.0
            } else {
                r.x + r.w * (k as f64 + 1.0) / (n + 1.0)
            };
            let from = routes[*i].0.from == id;
            end_x.insert((*i, from), x);
        }
    }
    // A link that would run straight through other boxes goes along the gap between two rows
    // instead: out of its box, down or up into the gap, across, and into the far box. Links in
    // one gap are spread across it.
    let inner: Vec<Rect> = boxes
        .iter()
        .filter(|(p, _)| p.side == Side::In)
        .map(|(_, r)| *r)
        .collect();
    let row_top = frame.y + FRAME_TOP;
    let gaps: Vec<f64> = (0..=rows)
        .map(|r| row_top + f64::from(r) * (H + GAP_Y) - GAP_Y / 2.0)
        .collect();
    let blocked = |x1: f64, x2: f64, y1: f64, y2: f64, a: &Rect, b: &Rect| {
        let (lo, hi) = (y1.min(y2) - 2.0, y1.max(y2) + 2.0);
        inner
            .iter()
            .any(|r| r != a && r != b && r.x < x2 && r.right() > x1 && r.y < hi && r.y + r.h > lo)
    };
    let mut in_gap: std::collections::BTreeMap<usize, Vec<usize>> =
        std::collections::BTreeMap::new();
    let mut channel: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
    for (i, (_, a, b, route)) in routes.iter().enumerate() {
        let (x1, x2) = match route {
            Route::Right => (a.right(), b.x),
            Route::Left => (b.right(), a.x),
            _ => continue,
        };
        let ay = end_y.get(&(i, true)).copied().unwrap_or(a.mid_y());
        let by = end_y.get(&(i, false)).copied().unwrap_or(b.mid_y());
        if gaps.is_empty() || !blocked(x1, x2, ay, by, a, b) {
            continue;
        }
        let want = (ay + by) / 2.0;
        let g = (0..gaps.len())
            .min_by(|x, y| (gaps[*x] - want).abs().total_cmp(&(gaps[*y] - want).abs()))
            .unwrap_or(0);
        in_gap.entry(g).or_default().push(i);
        channel.insert(i, g);
    }
    let mut lane: std::collections::BTreeMap<usize, f64> = std::collections::BTreeMap::new();
    for (g, ids) in &in_gap {
        let n = ids.len() as f64;
        let step = ((GAP_Y - 4.0) / n).min(3.0);
        for (k, i) in ids.iter().enumerate() {
            lane.insert(*i, gaps[*g] + (k as f64 - (n - 1.0) / 2.0) * step);
        }
    }

    let mut links = Vec::new();
    for (i, (l, a, b, route)) in routes.iter().enumerate() {
        let ay = end_y.get(&(i, true)).copied();
        let by = end_y.get(&(i, false)).copied();
        // An end on the frame meets it level with the other end, kept on the frame's side when
        // the other end sits above or below the frame, as a tall side column's can.
        let (ay, by) = match (ay, by) {
            (Some(x), Some(y)) => (x, y),
            (Some(x), None) => (x, x),
            (None, Some(y)) => (y, y),
            (None, None) => (a.mid_y(), b.mid_y()),
        };
        let on_side = |y: f64| y.clamp(frame.y + FRAME_TOP, frame.y + frame.h - FRAME_PAD);
        let ay = if on_frame(&l.from) { on_side(ay) } else { ay };
        let by = if on_frame(&l.to) { on_side(by) } else { by };
        let ax = end_x.get(&(i, true)).copied().unwrap_or(a.x + a.w / 2.0);
        let bx = end_x.get(&(i, false)).copied().unwrap_or(b.x + b.w / 2.0);
        let mid = match (route, lane.get(&i)) {
            (Route::Right, Some(&y)) => ((a.right() + b.x) / 2.0, y),
            (Route::Left, Some(&y)) => ((a.x + b.right()) / 2.0, y),
            (Route::Right, None) => ((a.right() + b.x) / 2.0, (ay + by) / 2.0),
            (Route::Left, None) => ((a.x + b.right()) / 2.0, (ay + by) / 2.0),
            (Route::Down, _) => ((ax + bx) / 2.0, (a.y + a.h + b.y) / 2.0),
            (Route::Up, _) => ((ax + bx) / 2.0, (a.y + b.y + b.h) / 2.0),
        };
        let path = match (route, lane.get(&i)) {
            (Route::Right, Some(&y)) => along(a.right(), ay, b.x, by, y),
            (Route::Left, Some(&y)) => along(a.x, ay, b.right(), by, y),
            (Route::Right, None) => curve(a.right(), ay, b.x, by),
            (Route::Left, None) => curve(a.x, ay, b.right(), by),
            (Route::Down, _) => format!("M{ax:.1} {:.1}L{bx:.1} {:.1}", a.y + a.h, b.y),
            (Route::Up, _) => format!("M{ax:.1} {:.1}L{bx:.1} {:.1}", a.y, b.y + b.h),
        };
        links.push(DrawnLink {
            from: l.from.clone(),
            to: l.to.clone(),
            path,
            count: l.count,
            mid,
            pending: l.pending,
        });
    }

    let side_h = |n: usize| frame.y + FRAME_TOP + span(n as u32, H, GAP_Y) + FRAME_PAD;
    let width = if used.is_empty() {
        frame.right() + PAD
    } else {
        right + W + PAD
    };
    let height = (frame.y + frame.h)
        .max(side_h(users.len()))
        .max(side_h(used.len()))
        + PAD;
    let signature = level
        .signature
        .as_deref()
        .filter(|_| inside.is_empty())
        .map(|sig| clip(sig, ((frame.w - FRAME_PAD * 2.0) / MONO_CHAR) as usize));
    Drawing {
        width,
        height,
        frame,
        boxes,
        links,
        signature,
    }
}

/// From (x1, y1) into the gap at `y` halfway into the column gap, along it, and out into
/// (x2, y2), for a link that would otherwise cross boxes.
fn along(x1: f64, y1: f64, x2: f64, y2: f64, y: f64) -> String {
    let dir = if x2 >= x1 { 1.0 } else { -1.0 };
    let turn = GAP_X / 2.0;
    let (ax, bx) = (x1 + dir * turn, x2 - dir * turn);
    let (am, bm) = ((x1 + ax) / 2.0, (bx + x2) / 2.0);
    format!(
        "M{x1:.1} {y1:.1}C{am:.1} {y1:.1} {am:.1} {y:.1} {ax:.1} {y:.1}L{bx:.1} {y:.1}C{bm:.1} {y:.1} {bm:.1} {y2:.1} {x2:.1} {y2:.1}"
    )
}

fn curve(x1: f64, y1: f64, x2: f64, y2: f64) -> String {
    let mid = (x1 + x2) / 2.0;
    format!("M{x1:.1} {y1:.1}C{mid:.1} {y1:.1} {mid:.1} {y2:.1} {x2:.1} {y2:.1}")
}

/// The parts a selected part is linked to, and the links themselves, by index.
pub fn near(level: &Level, id: &str) -> (Vec<String>, Vec<usize>) {
    let mut parts = vec![];
    let mut links = vec![];
    for (i, l) in level.links.iter().enumerate() {
        if l.from == id {
            parts.push(l.to.clone());
            links.push(i);
        } else if l.to == id {
            parts.push(l.from.clone());
            links.push(i);
        }
    }
    (parts, links)
}

/// The line under the map's heading.
pub fn summary(level: &Level) -> String {
    let inside = level.parts.iter().filter(|p| p.side == Side::In).count();
    let outside = level.parts.len() - inside;
    let mut out = if inside == 0 {
        format!("{} has no parts in the files.", level.at.name)
    } else {
        format!(
            "{} holds {}",
            level.at.name,
            plural(inside, "part").replace("part", &singular(parts_word(&level.at.kind)))
        )
    };
    if inside > 0 {
        if outside > 0 {
            out.push_str(&format!(
                " and touches {} outside it",
                plural(outside, "element")
            ));
        }
        out.push('.');
    }
    if level.omitted > 0 {
        out.push_str(&format!(" {} more are not drawn.", level.omitted));
    }
    out
}

fn singular(word: &str) -> String {
    match word {
        "Containers" => "container".into(),
        "Components" => "component".into(),
        "Methods" => "method".into(),
        _ => "part".into(),
    }
}

/// One place an open item sits, and what put it there: paths from its files entry, or the code
/// symbols it is linked to.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Spot {
    pub element: String,
    pub by: String,
    #[serde(default)]
    pub from: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Placed {
    pub item: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub stage: Option<String>,
    pub spots: Vec<Spot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Unplaced {
    pub item: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub stage: Option<String>,
    pub why: String,
    #[serde(default)]
    pub from: Vec<String>,
}

/// Where a repo's open work sits on its architecture, as the fold places it
/// (`Folder::architecture_places_json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Places {
    #[serde(default)]
    pub placed: Vec<Placed>,
    #[serde(default)]
    pub unplaced: Vec<Unplaced>,
    #[serde(default)]
    pub omitted: usize,
}

pub fn parse_places(text: &str) -> Result<Places, String> {
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|_| "The placement did not read.".to_string())?;
    if v["error"].is_string() {
        return Err("The architecture files did not read.".into());
    }
    serde_json::from_value(v).map_err(|_| "The placement did not read.".to_string())
}

/// Whether the element `id` is `element` or holds it. The system, with the empty id, holds
/// everything.
pub fn holds(id: &str, element: &str) -> bool {
    id.is_empty()
        || id == element
        || element
            .strip_prefix(id)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// The open items with a place in or under `id`, by item id.
pub fn work_in<'a>(places: &'a Places, id: &str) -> Vec<&'a Placed> {
    places
        .placed
        .iter()
        .filter(|p| p.spots.iter().any(|s| holds(id, &s.element)))
        .collect()
}

/// The item's places, or None when the map has not placed it.
pub fn spots_of<'a>(places: &'a Places, item: &str) -> Option<&'a Placed> {
    places.placed.iter().find(|p| p.item == item)
}

/// The parts of the level holding one of `item`'s places.
pub fn parts_holding(level: &Level, places: &Places, item: &str) -> Vec<String> {
    let Some(p) = spots_of(places, item) else {
        return vec![];
    };
    level
        .parts
        .iter()
        .filter(|part| p.spots.iter().any(|s| holds(&part.id, &s.element)))
        .map(|part| part.id.clone())
        .collect()
}

/// Why one place was given, in words: "files core/src/graph.rs" or "code State::work_map".
pub fn spot_reason(s: &Spot) -> String {
    let how = if s.by == "code" {
        "linked to"
    } else {
        "files name"
    };
    format!("{how} {}", s.from.join(", "))
}

/// Why an item has no place, in words.
pub fn unplaced_reason(u: &Unplaced) -> String {
    if u.why == "undeclared" {
        "No files entry and no code links.".into()
    } else {
        format!("Nothing in the files holds {}.", u.from.join(", "))
    }
}

/// One element of the slice an agent is given (`kbl_core::architecture::SliceElement`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SliceElement {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub role: String,
    #[serde(default)]
    pub about: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub uses: Vec<SliceLink>,
    #[serde(default)]
    pub used_by: Vec<SliceLink>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SliceLink {
    pub other: String,
    #[serde(default)]
    pub about: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct SliceCut {
    #[serde(default)]
    pub elements: usize,
    #[serde(default)]
    pub links: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SliceUnplaced {
    pub why: String,
    #[serde(default)]
    pub from: Vec<String>,
}

/// The part of the map an agent holding the item is given with its work, as the fold builds it
/// (`Folder::architecture_slice_json`): the same slice `work_context` answers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct AgentSlice {
    #[serde(default)]
    pub spots: Vec<Spot>,
    #[serde(default)]
    pub elements: Vec<SliceElement>,
    #[serde(default)]
    pub unplaced: Option<SliceUnplaced>,
    #[serde(default)]
    pub cut: SliceCut,
}

pub fn parse_slice(text: &str) -> Result<Option<AgentSlice>, String> {
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|_| "The slice did not read.".to_string())?;
    if v.is_null() {
        return Ok(None);
    }
    if v["error"].is_string() {
        return Err("The architecture files did not read.".into());
    }
    serde_json::from_value(v)
        .map(Some)
        .map_err(|_| "The slice did not read.".to_string())
}

impl AgentSlice {
    /// The elements in one role (`spot`, `parent`, `child`, `neighbour`), nearest first.
    pub fn in_role<'a>(&'a self, role: &'a str) -> impl Iterator<Item = &'a SliceElement> + 'a {
        self.elements.iter().filter(move |e| e.role == role)
    }

    /// An element's name, or its id when the slice does not hold it.
    pub fn name_of<'a>(&'a self, id: &'a str) -> &'a str {
        self.elements
            .iter()
            .find(|e| e.id == id)
            .map_or(id, |e| e.name.as_str())
    }

    /// What the bounds left out, in words: "12 more parts and 3 links not sent". None when
    /// nothing was cut.
    pub fn cut_text(&self) -> Option<String> {
        let SliceCut { elements, links } = self.cut;
        let parts = (elements > 0).then(|| plural(elements, "more part"));
        let links = (links > 0).then(|| plural(links, "link"));
        match (parts, links) {
            (None, None) => None,
            (Some(p), None) => Some(format!("{p} not sent")),
            (None, Some(l)) => Some(format!("{l} not sent")),
            (Some(p), Some(l)) => Some(format!("{p} and {l} not sent")),
        }
    }

    /// Why the item sits on no part, in words, for the panel.
    pub fn unplaced_text(&self) -> Option<String> {
        let u = self.unplaced.as_ref()?;
        Some(if u.why == "undeclared" {
            "The agent was told its work sits on no part: the item has no files entry and no code links.".into()
        } else {
            format!(
                "The agent was told its work sits on no part: nothing on the map holds {}.",
                u.from.join(", ")
            )
        })
    }
}

/// The class of a spot's box: it pulses while an agent holds the item, and the stylesheet turns
/// the pulse into a steady outline where the reader asked for less motion.
pub fn spot_class(held: bool) -> &'static str {
    if held {
        "slice-box slice-spot held"
    } else {
        "slice-box slice-spot"
    }
}

/// The badge on a box: how many open items sit inside it.
pub fn work_badge(count: usize) -> Option<String> {
    match count {
        0 => None,
        n if n > 99 => Some("99+".into()),
        n => Some(n.to_string()),
    }
}

pub mod heat;

#[cfg(test)]
mod tests;
