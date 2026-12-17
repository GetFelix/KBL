//! Feature spaces on the page (docs/design/feature-spaces.md#the-dashboard), ported from
//! `features.ts`: the list, one feature's page, what each button does and when it is enabled,
//! and the request each button sends. Everything shown is a field the log recorded; the light is
//! the fold's own `feature_light`, read through kbl-wasm. Nothing here recomputes it or ranks a
//! person.

use serde::Deserialize;
use serde_json::{Value, json};

use super::plain::plain;
use crate::tracker::Outcome;

/// Reads `null` as the type's default, as the fold writes a light it has none for.
fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// The caps the fold enforces (core/src/work.rs), so a form refuses what the tracker would.
pub const LIMIT_TITLE: usize = 120;
pub const LIMIT_RULING: usize = 2048;
pub const LIMIT_THREAD: usize = 4096;
pub const LIMIT_REASON: usize = 1024;
pub const LIMIT_RULINGS: usize = 40;
pub const LIMIT_ENTRIES: usize = 500;
pub const LIMIT_PROPOSALS: usize = 500;
pub const LIMIT_RETRIES: u32 = 5;

/// The fold's `FeatureLight`: the colour and every count behind it. `light` is one of green,
/// amber, red, gray and closed.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FeatureLight {
    pub light: String,
    pub open: bool,
    pub spec_published: bool,
    pub open_proposals: Vec<u32>,
    pub reserved: Option<u32>,
    pub open_questions: Vec<u32>,
    pub uncovered: Vec<u32>,
    pub needs_you: Vec<String>,
    pub budget_spent: bool,
    pub not_done: Vec<String>,
    pub stale: Vec<String>,
    pub open_rework: Vec<String>,
    pub items: u32,
    pub work_items: u32,
}

/// The spec part of a row. `copied` is about the newest published commit; `fetched_ms` is the
/// latest copy of any.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RowSpec {
    pub repo: String,
    pub path: String,
    pub commit: Option<String>,
    pub published_ms: Option<f64>,
    pub copied: Option<bool>,
    pub fetched_ms: Option<f64>,
}

/// One feature's row (`Folder.features_json`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FeatureRow {
    pub id: String,
    pub title: Option<String>,
    pub owner: String,
    pub source: Option<String>,
    pub repo: Option<String>,
    pub upstream: Option<String>,
    pub spec: Option<RowSpec>,
    pub version: u64,
    pub closed: bool,
    pub rulings: u32,
    #[serde(deserialize_with = "null_default")]
    pub light: FeatureLight,
    /// The people assigned unfinished work under the feature.
    pub holders: Vec<String>,
}

impl FeatureRow {
    /// The name a person reads: the title, or the id when it has none.
    pub fn name(&self) -> String {
        plain(self.title.as_deref().unwrap_or(&self.id))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Ruling {
    pub n: u32,
    pub title: String,
    pub text: String,
    pub by: String,
    pub at: f64,
    pub spec_commit: Option<String>,
    pub supersedes: Option<u32>,
    pub superseded_by: Option<u32>,
    pub from_proposal: Option<u32>,
}

/// Who a proposal or a thread entry speaks for.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProposalSource {
    Agent {
        agent: String,
        item: String,
        #[serde(default)]
        attempt: u32,
    },
    Upstream {
        #[serde(default)]
        source: String,
        repo: String,
        issue: String,
        #[serde(default)]
        comment: String,
        author: String,
        #[serde(default)]
        url: String,
        #[serde(default)]
        digest: String,
        #[serde(default)]
        marked_by: Option<String>,
    },
}

/// `"open"`, `"rejected"` or `{"accepted": {"ruling": n}}`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum ProposalState {
    Accepted { accepted: Became },
    Word(String),
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Became {
    pub ruling: u32,
}

impl Default for ProposalState {
    fn default() -> Self {
        ProposalState::Word("open".into())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SourceChange {
    pub state: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Proposal {
    pub p: u32,
    pub title: String,
    pub text: String,
    pub by: String,
    pub at: f64,
    pub source: Option<ProposalSource>,
    /// The heading slug of the spec section it is about.
    pub section: Option<String>,
    pub state: ProposalState,
    pub decided_at: Option<f64>,
    pub source_change: Option<SourceChange>,
}

impl Proposal {
    pub fn is_open(&self) -> bool {
        self.state == ProposalState::Word("open".into())
    }

    /// The decision an accepted proposal became.
    pub fn accepted_as(&self) -> Option<u32> {
        match &self.state {
            ProposalState::Accepted { accepted } => Some(accepted.ruling),
            ProposalState::Word(_) => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ThreadEntry {
    pub n: u32,
    /// comment, question or finding.
    pub kind: String,
    pub by: String,
    pub at: f64,
    pub reply_to: Option<u32>,
    pub source: Option<ProposalSource>,
    pub resolved: Option<f64>,
    pub text: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SpecCommit {
    pub commit: String,
    pub covers: Vec<u32>,
    pub by: String,
    pub at: f64,
    pub digest: Option<String>,
    pub fetched_ms: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum WriteBackState {
    Queued,
    Posted {
        url: String,
        #[serde(default)]
        at: f64,
    },
    Failed {
        why: String,
        #[serde(default)]
        at: f64,
    },
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct WriteBack {
    pub ruling: u32,
    pub state: WriteBackState,
    #[serde(default)]
    pub retries: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Stale {
    pub rework: String,
    pub at: f64,
    pub ruling: Option<u32>,
    pub replaced: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FeatureItem {
    pub id: String,
    pub title: String,
    pub work: String,
    pub stage: Option<String>,
    pub holder: Option<String>,
    pub needs: Option<String>,
    pub stale: Option<Stale>,
    pub rework_of: Option<String>,
    pub built_on: Option<u32>,
}

/// A split's plan waiting for approval: the items its agent posted, in order, each with what
/// it runs after, and the feature's budget after them (format 44).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PagePlan {
    pub split: String,
    pub title: String,
    /// The agent has finished: the plan waits on a decider. False while it is still posting.
    pub waiting: bool,
    pub items: Vec<PlanItem>,
    pub budget: Option<PlanBudget>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PlanItem {
    pub id: String,
    pub title: String,
    pub work: String,
    pub after: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PlanBudget {
    pub items_left: u32,
    pub max_depth: u8,
    pub cost_left_micros: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PageSpec {
    pub repo: String,
    pub path: String,
    pub at: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Closed {
    pub by: String,
    pub at: f64,
}

/// One feature as the log holds it (`Folder.feature_json`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FeaturePage {
    pub id: String,
    pub title: Option<String>,
    pub owner: String,
    pub source: Option<String>,
    pub repo: Option<String>,
    pub upstream: Option<String>,
    pub spec: Option<PageSpec>,
    pub published: Vec<SpecCommit>,
    pub thread: Vec<ThreadEntry>,
    pub rulings: Vec<Ruling>,
    pub current: Vec<u32>,
    pub proposals: Vec<Proposal>,
    pub writebacks: Vec<WriteBack>,
    pub reserved: Option<u32>,
    pub version: u64,
    pub closed: Option<Closed>,
    #[serde(deserialize_with = "null_default")]
    pub light: FeatureLight,
    pub items: Vec<FeatureItem>,
    /// The open analysis item under the feature, if any.
    pub analysis: Option<String>,
    /// The spec commit ingest last read and the decisions its markers name.
    pub spec_read: Option<SpecRead>,
    /// The link queue as the page's own fold holds it, so the Artifacts tab reads the tracker
    /// again when an agent proposes or someone decides.
    #[serde(deserialize_with = "link_rows")]
    pub links: Vec<crate::logic::feature_docs::LinkRow>,
    /// The linked flow docs and their bound steps, from the fold, so a step's status moves as
    /// soon as a record lands.
    #[serde(deserialize_with = "flow_rows")]
    pub flows: Vec<crate::logic::flow::FlowOverlay>,
    /// Each split's plan that waits for a decider to approve it, oldest first.
    pub plans: Vec<PagePlan>,
}

fn flow_rows<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<crate::logic::flow::FlowOverlay>, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(crate::logic::flow::parse_flows(Some(&v)))
}

fn link_rows<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<crate::logic::feature_docs::LinkRow>, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(crate::logic::feature_docs::parse_links(Some(&v)))
}

/// What ingest read of the spec file: the commit, the decisions its `kbl:` markers name, and
/// what its markers name as proof.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SpecRead {
    pub commit: String,
    pub covers: Vec<u32>,
    /// The sections that state a requirement and name no proof; `top` is the text above the
    /// first heading.
    pub unproven: Vec<String>,
    /// The sections with a requirement in no EARS shape, when the spec asks for the shapes.
    pub unshaped: Vec<String>,
    pub proofs: Vec<SpecProof>,
    /// Read after the log took format 43, so the publish gate goes by it.
    pub gated: bool,
}

/// A proof the spec's markers name, by section.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SpecProof {
    pub section: String,
    pub kind: String,
    pub name: String,
}

/// Whether the read spec commit passes the readiness gate, in one sentence, or None for a read
/// from before the gate.
pub fn read_readiness(r: &SpecRead) -> Option<String> {
    if !r.gated {
        return None;
    }
    let short = short_commit(&r.commit);
    let name = |u: &String| -> String {
        if u == "top" {
            "the text above the first heading".into()
        } else {
            plain(u)
        }
    };
    if r.unproven.is_empty() && !r.unshaped.is_empty() {
        let parts: Vec<String> = r.unshaped.iter().map(name).collect();
        return Some(format!(
            "At {short}, publishing is refused: these have a requirement in no EARS shape: {}.",
            parts.join(", ")
        ));
    }
    Some(if r.unproven.is_empty() {
        let n = r.proofs.len();
        format!(
            "At {short}, every requirement names its proof ({n} {}).",
            if n == 1 { "proof" } else { "proofs" }
        )
    } else {
        let parts: Vec<String> = r
            .unproven
            .iter()
            .map(|u| {
                if u == "top" {
                    "the text above the first heading".into()
                } else {
                    plain(u)
                }
            })
            .collect();
        format!(
            "At {short}, publishing is refused: these state a requirement and name no proof: {}.",
            parts.join(", ")
        )
    })
}

impl FeaturePage {
    pub fn name(&self) -> String {
        plain(self.title.as_deref().unwrap_or(&self.id))
    }
}

/// What the tracker says the caller may do on the page, from the checks its routes run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Viewer {
    pub person: String,
    pub role: String,
    pub owner: bool,
    pub decide: bool,
    pub comment: bool,
    pub propose: bool,
    pub close: bool,
    pub retry: bool,
}

/// A built item the commit panel offers to mark stale.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BuiltItem {
    pub id: String,
    pub title: String,
    pub work: String,
    pub stage: Option<String>,
    pub built_on: Option<u32>,
}

/// What the tracker's page read adds to the log's: the viewer's permissions and the built list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackerPage {
    pub viewer: Viewer,
    pub built: Vec<BuiltItem>,
    pub version: u64,
}

/// The light's word. A colour is never the only signal.
pub fn light_word(l: &str) -> &str {
    match l {
        "green" => "Green",
        "amber" => "Amber",
        "red" => "Red",
        "gray" => "Gray",
        "closed" => "Closed",
        other => other,
    }
}

/// A shape per light, so two lights differ without their colours.
pub fn light_glyph(l: &str) -> &'static str {
    match l {
        "green" => "●",
        "amber" => "▲",
        "red" => "■",
        "gray" => "○",
        "closed" => "✕",
        _ => "?",
    }
}

fn urgency(l: &str) -> u8 {
    match l {
        "red" => 0,
        "amber" => 1,
        "gray" => 2,
        "green" => 3,
        "closed" => 4,
        _ => 5,
    }
}

pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn s(n: usize, one: &str) -> String {
    plural(n, one, &format!("{one}s"))
}

/// Every recorded reason a red light is red, in the fold's check order.
pub fn red_reasons(f: &FeatureLight) -> Vec<String> {
    let mut out = Vec::new();
    if !f.open_proposals.is_empty() {
        out.push(s(f.open_proposals.len(), "open proposal"));
    }
    if f.reserved.is_some_and(|r| r > 0) {
        out.push("an accepted proposal waits for its decision".into());
    }
    if !f.open_questions.is_empty() {
        out.push(s(f.open_questions.len(), "open question"));
    }
    if !f.uncovered.is_empty() {
        out.push(format!(
            "{} not in the spec",
            s(f.uncovered.len(), "decision")
        ));
    }
    if !f.stale.is_empty() {
        out.push(s(f.stale.len(), "stale item"));
    }
    if !f.open_rework.is_empty() {
        out.push(format!("{} open", s(f.open_rework.len(), "rework item")));
    }
    if !f.needs_you.is_empty() {
        out.push(format!(
            "{} waiting on a person",
            s(f.needs_you.len(), "item")
        ));
    }
    if f.budget_spent {
        out.push("budget spent".into());
    }
    out
}

/// The first reason the light is not green, in words, for a list row.
pub fn light_reason(f: &FeatureLight) -> String {
    match f.light.as_str() {
        "closed" => "closed by a person".into(),
        "gray" => "no spec commit published".into(),
        "green" => "every condition holds".into(),
        "red" => red_reasons(f).join(", "),
        _ if f.work_items == 0 => "no work yet".into(),
        _ => format!("{} of {} items not done", f.not_done.len(), f.items),
    }
}

/// A list row's second line: who owns it, where, which spec commit and how many decisions.
pub fn row_meta(r: &FeatureRow) -> String {
    let mut parts = vec![format!("owner {}", plain(&r.owner))];
    if let Some(repo) = &r.repo {
        parts.push(plain(repo));
    }
    parts.push(match r.spec.as_ref().and_then(|s| s.commit.as_deref()) {
        Some(c) => format!("spec @ {}", short_commit(c)),
        None => "no spec commit".into(),
    });
    parts.push(s(r.rulings as usize, "decision"));
    parts.join(" \u{b7} ")
}

/// The page's line under the title: owner, target, upstream and who closed it.
pub fn page_meta(p: &FeaturePage) -> String {
    let mut out = format!("owner {}", plain(&p.owner));
    if let Some(repo) = &p.repo {
        out += &format!(
            " \u{b7} {}:{}",
            p.source.as_deref().unwrap_or_default(),
            plain(repo)
        );
    }
    if let Some(u) = &p.upstream {
        out += &format!(" \u{b7} upstream {}", plain(u));
    }
    if let Some(c) = &p.closed {
        out += &format!(" \u{b7} closed by {}", plain(&c.by));
    }
    out
}

/// A ruling's line under its text.
pub fn ruling_meta(r: &Ruling) -> String {
    let mut out = format!("committed by {}", plain(&r.by));
    out += &match &r.spec_commit {
        Some(c) => format!(" \u{b7} spec {}", short_commit(c)),
        None => " \u{b7} before any spec commit".into(),
    };
    if let Some(n) = r.supersedes {
        out += &format!(" \u{b7} replaces D{n}");
    }
    if let Some(n) = r.from_proposal {
        out += &format!(" \u{b7} from P{n}");
    }
    out
}

/// A published commit's line: who published it, what it covers and whether ingest copied it.
pub fn commit_meta(c: &SpecCommit, now: f64) -> String {
    let covers = if c.covers.is_empty() {
        "covers no decision".to_string()
    } else {
        let d: Vec<String> = c.covers.iter().map(|n| format!("D{n}")).collect();
        format!("covers {}", d.join(", "))
    };
    let copy = match (&c.digest, c.fetched_ms) {
        (Some(_), Some(ms)) => format!(
            " \u{b7} copy fetched {}",
            crate::logic::activity::since(ms, now)
        ),
        (Some(_), None) => " \u{b7} copy stored".into(),
        (None, _) => " \u{b7} no copy fetched yet".into(),
    };
    format!("published by {}, {covers}{copy}", plain(&c.by))
}

/// A thread entry's heading line.
pub fn entry_meta(e: &ThreadEntry) -> String {
    let kind = if e.kind == "finding" {
        "finding (agent)"
    } else {
        e.kind.as_str()
    };
    let mut out = format!("#{} {kind}", e.n);
    if let Some(r) = e.reply_to.filter(|&r| r > 0) {
        out += &format!(" \u{b7} reply to #{r}");
    }
    if e.kind == "question" {
        out += if e.resolved.is_some() {
            " \u{b7} resolved"
        } else {
            " \u{b7} open"
        };
    }
    out
}

/// Rows in the order a decider reads them: lights that need a person first, then by title.
pub fn sort_rows(rows: &[FeatureRow]) -> Vec<FeatureRow> {
    let mut v = rows.to_vec();
    v.sort_by(|a, b| {
        urgency(&a.light.light)
            .cmp(&urgency(&b.light.light))
            .then_with(|| {
                let (x, y) = (
                    a.title.as_deref().unwrap_or(&a.id),
                    b.title.as_deref().unwrap_or(&b.id),
                );
                x.to_lowercase().cmp(&y.to_lowercase())
            })
            .then_with(|| a.id.cmp(&b.id))
    });
    v
}

/// What a checklist line names, as links on the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ref {
    Item(String),
    Proposal(u32),
    Entry(u32),
    Ruling(u32),
}

impl Ref {
    pub fn label(&self) -> String {
        match self {
            Ref::Item(id) => id.clone(),
            Ref::Proposal(n) => format!("P{n}"),
            Ref::Entry(n) => format!("#{n}"),
            Ref::Ruling(n) => format!("D{n}"),
        }
    }

    /// The label a person reads: an item by its title, cut to a few words, since its id is a
    /// hash nobody remembers. The id stays the label when the page does not list the item.
    pub fn label_in(&self, items: &[FeatureItem]) -> String {
        match self {
            Ref::Item(id) => items
                .iter()
                .find(|i| &i.id == id)
                .map(|i| i.title.trim())
                .filter(|t| !t.is_empty())
                .map(|t| short_title(t, 40))
                .unwrap_or_else(|| id.clone()),
            _ => self.label(),
        }
    }
}

/// A title cut at a word to at most `max` characters, with an ellipsis when cut.
pub fn short_title(t: &str, max: usize) -> String {
    if t.chars().count() <= max {
        return t.to_string();
    }
    let cut: String = t.chars().take(max).collect();
    let at = cut.rfind(' ').filter(|&i| i > max / 2).unwrap_or(cut.len());
    format!("{}…", cut[..at].trim_end())
}

/// One line of the page's checklist: a tick or a cross, what it counts, and the records it names.
#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    pub key: &'static str,
    pub ok: bool,
    pub text: String,
    pub refs: Vec<Ref>,
}

/// The design's conditions in its order, each with the count behind it.
pub fn conditions(f: &FeatureLight) -> Vec<Condition> {
    let done = f.items as usize - f.not_done.len().min(f.items as usize);
    let c = |key, ok, text: String, refs| Condition {
        key,
        ok,
        text,
        refs,
    };
    let reserved = f.reserved.is_some_and(|r| r > 0);
    let stale_n = f.stale.len() + f.open_rework.len();
    vec![
        c(
            "open",
            f.open,
            if f.open {
                "feature is open"
            } else {
                "feature is closed"
            }
            .into(),
            vec![],
        ),
        c(
            "spec",
            f.spec_published,
            if f.spec_published {
                "spec published"
            } else {
                "no spec commit published"
            }
            .into(),
            vec![],
        ),
        c(
            "proposals",
            f.open_proposals.is_empty() && !reserved,
            if !f.open_proposals.is_empty() {
                format!("no open proposals ({})", f.open_proposals.len())
            } else if reserved {
                "an accepted proposal waits for its decision".into()
            } else {
                "no open proposals".into()
            },
            f.open_proposals.iter().map(|&n| Ref::Proposal(n)).collect(),
        ),
        c(
            "questions",
            f.open_questions.is_empty(),
            if f.open_questions.is_empty() {
                "no open questions".into()
            } else {
                format!("no open questions ({})", f.open_questions.len())
            },
            f.open_questions.iter().map(|&n| Ref::Entry(n)).collect(),
        ),
        c(
            "covered",
            f.uncovered.is_empty(),
            if f.uncovered.is_empty() {
                "decisions in the spec".into()
            } else {
                format!(
                    "decisions in the spec ({} missing)",
                    s(f.uncovered.len(), "decision")
                )
            },
            f.uncovered.iter().map(|&n| Ref::Ruling(n)).collect(),
        ),
        c(
            "stale",
            stale_n == 0,
            if stale_n == 0 {
                "nothing stale".into()
            } else {
                format!(
                    "nothing stale ({} stale, {} rework open)",
                    f.stale.len(),
                    f.open_rework.len()
                )
            },
            f.stale
                .iter()
                .chain(&f.open_rework)
                .map(|i| Ref::Item(i.clone()))
                .collect(),
        ),
        c(
            "needs",
            f.needs_you.is_empty() && !f.budget_spent,
            if f.budget_spent {
                "work budget spent".into()
            } else if f.needs_you.is_empty() {
                "no item waits on a person".into()
            } else {
                format!("no item waits on a person ({})", f.needs_you.len())
            },
            f.needs_you.iter().map(|i| Ref::Item(i.clone())).collect(),
        ),
        c(
            "work",
            f.not_done.is_empty() && f.work_items > 0,
            if f.work_items == 0 {
                "no work yet".into()
            } else if f.not_done.is_empty() {
                format!("work done ({} of {})", f.items, f.items)
            } else {
                format!("work done ({done} of {})", f.items)
            },
            f.not_done.iter().map(|i| Ref::Item(i.clone())).collect(),
        ),
    ]
}

/// `7c1e9a4` from a commit id.
pub fn short_commit(c: &str) -> &str {
    c.get(..7).unwrap_or(c)
}

fn repo_like(r: &str) -> bool {
    let mut parts = r.split('/');
    let ok = |p: Option<&str>| {
        p.is_some_and(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        })
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

/// The commit on GitHub, when the feature's source is GitHub; no other host is guessed.
pub fn spec_href(
    source: Option<&str>,
    repo: &str,
    path: &str,
    commit: Option<&str>,
) -> Option<String> {
    if source != Some("github") || !repo_like(repo) {
        return None;
    }
    let path: Vec<String> = path
        .split('/')
        .map(crate::logic::signin::encode_component)
        .collect();
    Some(format!(
        "https://github.com/{repo}/blob/{}/{}",
        commit.unwrap_or("HEAD"),
        path.join("/")
    ))
}

/// The address, only when it is a plain https link.
pub fn safe_url(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let fine = !host.is_empty()
        && !host.contains('@')
        && url
            .chars()
            .all(|c| c.is_ascii_graphic() && c != '"' && c != '<' && c != '>' && c != '\\');
    fine.then(|| url.to_string())
}

/// Why `text` is not a valid field of at most `max` bytes, or None. The fold's caps count bytes.
pub fn field_problem(label: &str, text: &str, max: usize) -> Option<String> {
    if text.trim().is_empty() {
        return Some(format!("Write the {label}."));
    }
    let n = text.len();
    (n > max).then(|| format!("The {label} is {n} bytes; at most {max} fit."))
}

/// A decision or proposal form's first problem.
pub fn ruling_problem(title: &str, text: &str) -> Option<String> {
    field_problem("title", title, LIMIT_TITLE).or_else(|| field_problem("text", text, LIMIT_RULING))
}

/// What a field's counter says.
pub fn bytes_left_text(text: &str, max: usize) -> (String, bool) {
    let n = text.len();
    if n <= max {
        (format!("{} of {max} bytes left", max - n), false)
    } else {
        (format!("{} bytes over the {max} allowed", n - max), true)
    }
}

/// The 40-hex commit a person typed or pasted as a link, lowercased.
pub fn commit_from(input: &str) -> Option<String> {
    let t = input.trim();
    let hex40 = |s: &str| s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit());
    if hex40(t) {
        return Some(t.to_ascii_lowercase());
    }
    for key in ["/commit/", "/blob/", "/tree/"] {
        if let Some(at) = t.find(key) {
            let rest = &t[at + key.len()..];
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            if hex40(&rest[..end]) {
                return Some(rest[..end].to_ascii_lowercase());
            }
        }
    }
    None
}

/// Whether a button is enabled and, when not, the reason in words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    pub enabled: bool,
    pub reason: String,
}

impl Control {
    pub(crate) fn on() -> Self {
        Control {
            enabled: true,
            reason: String::new(),
        }
    }
    pub(crate) fn no(reason: &str) -> Self {
        Control {
            enabled: false,
            reason: reason.into(),
        }
    }
}

pub const SIGNED_OUT: &str = "Sign in to act.";
pub const CHECKING: &str = "Checking what you may do.";
const DECIDER: &str = "Only the owner or a decider can commit a decision.";
pub const DECIDER_GENERAL: &str = "Only the owner or a decider can do this.";
pub const CLOSED: &str = "This feature is closed.";
const REVIEWER: &str = "Only a reviewer or above can do this.";
pub const OWNER_OR_ADMIN: &str = "Only the owner or an admin can do this.";
const RESERVED: &str = "An accepted proposal is waiting for its decision. Commit that first.";
pub const NO_VIEWER: &str = "The tracker did not say what you may do. Reload the page.";

fn ruling_cap() -> String {
    format!("This feature already holds {LIMIT_RULINGS} current decisions. Supersede one instead.")
}

/// What the signed-in person's tracker read allows. `viewer` is None when signed out or before
/// the read answers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ControlContext {
    pub signed_in: bool,
    pub checking: bool,
    pub viewer: Option<Viewer>,
}

/// Every button on a feature page.
#[derive(Clone, Debug, PartialEq)]
pub struct Controls {
    pub commit: Control,
    pub supersede: Control,
    pub accept: Control,
    pub reject: Control,
    pub publish: Control,
    pub propose: Control,
    pub comment: Control,
    pub resolve: Control,
    pub close: Control,
    pub reopen: Control,
    pub retry: Control,
    /// Starts the work a split planned.
    pub approve: Control,
}

/// Whether each button is enabled, from the checks the tracker's routes run. The fold's own
/// refusals that the page can see (closed, a reserved number, a cap) disable the same buttons.
/// The server still decides: a button enabled here can be refused.
pub fn controls(page: &FeaturePage, ctx: &ControlContext) -> Controls {
    let open = page.closed.is_none();
    let base = |allowed: fn(&Viewer) -> bool, why: &str| -> Control {
        if !ctx.signed_in {
            return Control::no(SIGNED_OUT);
        }
        match &ctx.viewer {
            None => Control::no(if ctx.checking { CHECKING } else { NO_VIEWER }),
            Some(v) if allowed(v) => Control::on(),
            Some(_) => Control::no(why),
        }
    };
    let live = |c: Control| {
        if c.enabled && !open {
            Control::no(CLOSED)
        } else {
            c
        }
    };
    let decide = |why: &str| live(base(|v| v.decide, why));
    let reserved = page.reserved.is_some();
    let full = page.current.len() >= LIMIT_RULINGS;
    let commit = {
        let c = decide(DECIDER);
        if c.enabled && !reserved && full {
            Control::no(&ruling_cap())
        } else {
            c
        }
    };
    let supersede = {
        let c = decide(DECIDER);
        if c.enabled && reserved {
            Control::no(RESERVED)
        } else {
            c
        }
    };
    let accept = {
        let c = decide(DECIDER_GENERAL);
        if c.enabled && reserved {
            Control::no(RESERVED)
        } else if c.enabled && full {
            Control::no(&ruling_cap())
        } else {
            c
        }
    };
    let propose = {
        let c = live(base(|v| v.propose, REVIEWER));
        if c.enabled && page.proposals.len() >= LIMIT_PROPOSALS {
            Control::no(&format!(
                "This feature holds its most proposals, {LIMIT_PROPOSALS}."
            ))
        } else {
            c
        }
    };
    let comment = {
        let c = live(base(|v| v.comment, REVIEWER));
        if c.enabled && page.thread.len() >= LIMIT_ENTRIES {
            Control::no(&format!(
                "The thread holds its most, {LIMIT_ENTRIES} entries."
            ))
        } else {
            c
        }
    };
    Controls {
        commit,
        supersede,
        accept,
        reject: decide(DECIDER_GENERAL),
        publish: decide(DECIDER_GENERAL),
        resolve: decide(DECIDER_GENERAL),
        propose,
        comment,
        // Closing is refused on a closed feature; reopening is the one record a closed one takes.
        close: live(base(|v| v.close, OWNER_OR_ADMIN)),
        reopen: base(|v| v.close, OWNER_OR_ADMIN),
        retry: live(base(|v| v.retry, OWNER_OR_ADMIN)),
        approve: decide(DECIDER_GENERAL),
    }
}

/// The Approve button for one plan: off, with the reason, while its agent is still posting it.
pub fn approve_control(c: &Control, plan: &PagePlan) -> Control {
    if c.enabled && !plan.waiting {
        Control::no("The agent is still writing this plan. It can be approved once it finishes.")
    } else {
        c.clone()
    }
}

/// What a plan holds, in a line: how many items, and what the budget has left after them.
pub fn plan_summary(p: &PagePlan) -> String {
    let n = p.items.len();
    let items = match n {
        0 => "No items yet".to_string(),
        1 => "1 item".to_string(),
        n => format!("{n} items"),
    };
    let state = if p.waiting {
        "waiting for approval"
    } else {
        "the agent is still writing it"
    };
    match &p.budget {
        Some(b) => format!(
            "{items}, {state}. The budget has {} items and {} left after them.",
            b.items_left,
            crate::logic::numbers::dollars(b.cost_left_micros)
        ),
        None => format!("{items}, {state}."),
    }
}

/// What a planned item runs after, by the titles of the plan's items where it names them.
pub fn plan_after(p: &PagePlan, i: &PlanItem) -> String {
    if i.after.is_empty() {
        return "Can start first".into();
    }
    let name = |id: &String| {
        p.items
            .iter()
            .find(|o| o.id == *id)
            .map_or_else(|| plain(id), |o| plain(&o.title))
    };
    format!(
        "After {}",
        i.after.iter().map(name).collect::<Vec<_>>().join(", ")
    )
}

/// The approve request for the plan of `split`.
pub fn approve_plan_request(feature: &str, split: &str) -> Request {
    req(
        "/plan/approve",
        json!({ "feature": feature, "split": split }),
    )
}

/// The Retry button for a ruling's write-back: None unless it failed and the viewer is the
/// owner or an admin.
pub fn retry_control(
    page: &FeaturePage,
    w: Option<&WriteBack>,
    ctx: &ControlContext,
) -> Option<Control> {
    let w = w?;
    if !matches!(w.state, WriteBackState::Failed { .. })
        || !ctx.viewer.as_ref().is_some_and(|v| v.retry)
    {
        return None;
    }
    let c = controls(page, ctx).retry;
    if c.enabled && w.retries >= LIMIT_RETRIES {
        return Some(Control::no(&format!(
            "Already retried {LIMIT_RETRIES} times."
        )));
    }
    Some(c)
}

/// The write-back line for a ruling: what happened to the upstream comment, in words.
pub fn writeback_text(w: Option<&WriteBack>) -> String {
    match w.map(|w| (&w.state, w.retries)) {
        None => String::new(),
        Some((WriteBackState::Posted { .. }, _)) => "Posted to the upstream issue".into(),
        Some((WriteBackState::Queued, _)) => "Waiting to be posted upstream".into(),
        Some((WriteBackState::Failed { why, .. }, r)) => format!(
            "Not posted upstream: {}{}",
            plain(why),
            if r > 0 {
                format!(" (retried {r} of {LIMIT_RETRIES})")
            } else {
                String::new()
            }
        ),
    }
}

/// The ruling that finally replaced `r`, following `superseded_by` to the current one.
pub fn replaced_by<'a>(rulings: &'a [Ruling], r: &Ruling) -> Option<&'a Ruling> {
    let mut at = rulings.iter().find(|x| x.n == r.n)?;
    for _ in 0..=rulings.len() {
        match at
            .superseded_by
            .and_then(|n| rulings.iter().find(|x| x.n == n))
        {
            Some(next) => at = next,
            None => break,
        }
    }
    (at.n != r.n).then_some(at)
}

pub struct RulingRow<'a> {
    pub ruling: &'a Ruling,
    pub current: bool,
    pub replacement: Option<&'a Ruling>,
    /// The Supersede button of a current decision.
    pub supersede: Option<Control>,
    pub writeback: Option<&'a WriteBack>,
    pub retry: Option<Control>,
}

/// Every decision with its buttons, current ones first in number order, then the replaced ones.
pub fn ruling_rows<'a>(page: &'a FeaturePage, ctx: &ControlContext) -> Vec<RulingRow<'a>> {
    let c = controls(page, ctx);
    let rows = page.rulings.iter().map(|ruling| {
        let current = ruling.superseded_by.is_none();
        let wb = page.writebacks.iter().find(|w| w.ruling == ruling.n);
        RulingRow {
            ruling,
            current,
            replacement: if current {
                None
            } else {
                replaced_by(&page.rulings, ruling)
            },
            supersede: current.then(|| c.supersede.clone()),
            writeback: wb,
            retry: retry_control(page, wb, ctx),
        }
    });
    let (mut cur, old): (Vec<_>, Vec<_>) = rows.partition(|r| r.current);
    cur.extend(old);
    cur
}

/// An open proposal as the page words its source.
pub fn proposal_source(p: &Proposal) -> String {
    match &p.source {
        None => format!("proposed by {}", plain(&p.by)),
        Some(ProposalSource::Agent { agent, item, .. }) => {
            format!("proposed by agent {} while working {item}", plain(agent))
        }
        Some(ProposalSource::Upstream {
            repo,
            issue,
            author,
            marked_by,
            ..
        }) => format!(
            "from a comment by {} on {repo}#{issue}{}",
            plain(author),
            marked_by
                .as_ref()
                .map(|m| format!(", marked by {}", plain(m)))
                .unwrap_or_default()
        ),
    }
}

/// A flag on an upstream proposal whose source changed since it was read.
pub fn source_flag(p: &Proposal) -> &'static str {
    match p.source_change.as_ref().map(|c| c.state.as_str()) {
        Some("removed") => "Source removed. The text below is the copy read.",
        Some("edited") => "Source edited since it was read. The text below is the copy read.",
        _ => "",
    }
}

pub struct ProposalRow<'a> {
    pub proposal: &'a Proposal,
    pub open: bool,
    pub accept: Control,
    pub reject: Control,
    pub source: String,
    pub flag: &'static str,
    pub became: Option<u32>,
}

/// Open proposals first, oldest first, then the decided ones.
pub fn proposal_rows<'a>(page: &'a FeaturePage, ctx: &ControlContext) -> Vec<ProposalRow<'a>> {
    let c = controls(page, ctx);
    let rows = page.proposals.iter().map(|proposal| ProposalRow {
        proposal,
        open: proposal.is_open(),
        accept: c.accept.clone(),
        reject: c.reject.clone(),
        source: proposal_source(proposal),
        flag: source_flag(proposal),
        became: proposal.accepted_as(),
    });
    let (mut open, decided): (Vec<_>, Vec<_>) = rows.partition(|r| r.open);
    open.extend(decided);
    open
}

/// Thread entries in order with replies under what they answer, as a flat list with a depth.
pub fn thread_rows(thread: &[ThreadEntry]) -> Vec<(&ThreadEntry, u8)> {
    let mut depth: std::collections::HashMap<u32, u8> = Default::default();
    thread
        .iter()
        .map(|e| {
            let d = e
                .reply_to
                .filter(|&r| r > 0)
                .map(|r| (depth.get(&r).copied().unwrap_or(0) + 1).min(3))
                .unwrap_or(0);
            depth.insert(e.n, d);
            (e, d)
        })
        .collect()
}

/// What a feature's work looks like: counts only, for the summary line.
pub fn work_summary(items: &[FeatureItem], light: &FeatureLight) -> String {
    let work: Vec<&FeatureItem> = items
        .iter()
        .filter(|i| {
            !matches!(
                i.work.as_str(),
                "split" | "spec_update" | "rework" | "analysis"
            )
        })
        .collect();
    if work.is_empty() {
        return "No work yet".into();
    }
    let done = work
        .iter()
        .filter(|i| !light.not_done.contains(&i.id))
        .count();
    format!("{done} of {} done", work.len())
}

/// The stale label an item carries: which decision made it stale and the rework that redoes it.
pub fn stale_text(i: &FeatureItem) -> String {
    let Some(st) = &i.stale else {
        return String::new();
    };
    let by = match st.ruling {
        Some(n) if n > 0 => format!("by D{n}"),
        _ => "by hand".into(),
    };
    format!("STALE ({by}), rework {}", st.rework)
}

/// A request to the tracker: a path and its JSON body.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub path: String,
    pub body: Value,
}

const PATH: &str = "/v1/work/features";

fn req(path: &str, body: Value) -> Request {
    Request {
        path: format!("{PATH}{path}"),
        body,
    }
}

pub fn feature_get(feature: &str) -> Request {
    req("/get", json!({ "feature": feature }))
}

/// The open features the caller owns, holds work under or may decide.
pub fn feature_mine() -> Request {
    req("/mine", json!({}))
}

/// The ids and whether the tracker cut the list short.
pub fn parse_mine(body: &Value) -> Option<(Vec<String>, bool)> {
    let ids = body.get("features")?.as_array()?;
    let ids: Option<Vec<String>> = ids.iter().map(|v| v.as_str().map(str::to_string)).collect();
    Some((ids?, body.get("truncated") == Some(&Value::Bool(true))))
}

pub fn propose_request(feature: &str, title: &str, text: &str) -> Request {
    req(
        "/rulings/propose",
        json!({ "feature": feature, "title": title.trim(), "text": text.trim() }),
    )
}

pub fn thread_request(feature: &str, question: bool, text: &str, reply_to: Option<u32>) -> Request {
    let mut body = json!({
        "feature": feature,
        "kind": if question { "question" } else { "comment" },
        "text": text.trim(),
    });
    if let Some(n) = reply_to.filter(|&n| n > 0) {
        body["reply_to"] = json!(n);
    }
    req("/thread", body)
}

pub fn resolve_request(feature: &str, entry: u32) -> Request {
    req(
        "/thread/resolve",
        json!({ "feature": feature, "entry": entry }),
    )
}

pub fn retry_request(feature: &str, ruling: u32) -> Request {
    req(
        "/rulings/writeback/retry",
        json!({ "feature": feature, "ruling": ruling }),
    )
}

/// The tracker's words for the refusals a feature button meets, by the `why` it sends.
fn why_text(why: &str) -> Option<String> {
    Some(match why {
        "rulings_moved" => {
            "Decisions changed while you were writing. Review and commit again.".into()
        }
        "not_current" => {
            "That decision was already replaced. The list shows what is current now.".into()
        }
        "proposal_closed" => "Someone already accepted or rejected that proposal.".into(),
        "feature_closed" => CLOSED.into(),
        "decider_required" => DECIDER_GENERAL.into(),
        "reviewer_required" => REVIEWER.into(),
        "owner_or_admin_required" => OWNER_OR_ADMIN.into(),
        "too_many_rulings" => {
            format!("This feature already holds {LIMIT_RULINGS} current decisions.")
        }
        "limit_reached" => "A limit on this feature is reached.".into(),
        "bad_spec" => "The tracker would not take that commit or the decisions it covers.".into(),
        "bad_affects" => "One of the items to mark stale is not one this feature has built.".into(),
        "no_change" => "That changes nothing.".into(),
        "bad_number" => "The decision numbers moved. Review and try again.".into(),
        "unknown_entry" => "That entry is no longer there.".into(),
        "triager_required" => "Only a triager or above can create a feature.".into(),
        "admin_required" => "Only an admin can change the owner.".into(),
        "over_ceiling" => "That is over what a feature may hold: 200 items, depth 6.".into(),
        "budget_not_raised" => {
            "The budget only goes up. Give a number above the current one.".into()
        }
        "unknown_repo" => "That repo is not one this team works in.".into(),
        "bad_path" => {
            "A path is plain folders and a file name: no .., no leading slash, no backslash.".into()
        }
        "duplicate" => "That is already there.".into(),
        "cycle" => "That would make two items wait for each other.".into(),
        "outside_feature" => "That item is not under this feature.".into(),
        "unknown_doc" => "That artifact is no longer linked.".into(),
        "feature_item" => "The feature itself cannot be linked. Pick one of its items.".into(),
        "unknown_commit" => "That commit is not one this feature published.".into(),
        "no_copy" => "Ingest has not stored a copy of that commit yet.".into(),
        "not_a_feature" => "That is not a feature.".into(),
        "missing_field" => "Something the tracker needs is missing.".into(),
        "over_budget" => "The feature’s budget cannot pay for it.".into(),
        "format" => "The log is at an older format. A person raises it first.".into(),
        "too_long" => "A field is longer than the tracker takes.".into(),
        "spec_unread" => "Ingest has not read that commit of the spec since the readiness gate came in. Publish the commit it read last, or wait for it to read this one.".into(),
        "unproven" => "A section of the spec states a requirement and names no proof. Name a check, a holdout scenario or a property test in its kbl marker.".into(),
        "unshaped" => "The spec asks for the EARS shapes and a requirement in it is in none. Write it as \u{201c}When \u{2026}, the system SHALL \u{2026}\u{201d} or another EARS shape.".into(),
        "unknown_proof" => "The spec names a holdout scenario this feature does not have. Add the scenario or fix the name.".into(),
        "no_plan" => "That is not a plan waiting for approval. Read the page again.".into(),
        _ => return None,
    })
}

/// What a person reads for a refused or failed write: the plain sentence for a known `why`,
/// then the tracker's own words.
pub fn refusal_text(o: &Outcome) -> String {
    match o {
        Outcome::Ok { .. } => String::new(),
        Outcome::Failed { reason } => plain(reason),
        Outcome::Refused { why, reason, .. } => plain(&match why_text(why) {
            Some(known) if !reason.contains(&known) => format!("{known} ({reason})"),
            _ => reason.clone(),
        }),
    }
}

/// The outcome of a call, with a 403 that names a role read as a refusal, not a bad token.
pub fn feature_outcome(status: Option<u16>, body: &Value, network: &str) -> Outcome {
    let o = crate::tracker::outcome(status, body, network);
    match o {
        Outcome::Refused { reason, .. } if status == Some(403) => {
            match body.get("why").and_then(Value::as_str) {
                Some(why) => Outcome::Refused {
                    why: why.to_string(),
                    reason,
                    signed_out: false,
                },
                None => Outcome::Refused {
                    why: "forbidden".into(),
                    reason,
                    signed_out: true,
                },
            }
        }
        o => o,
    }
}

/// Reads the tracker's page read: the viewer, the built items and the version.
pub fn parse_tracker_page(body: &Value) -> Option<TrackerPage> {
    let v = body.get("viewer")?;
    let text = |k: &str| v.get(k).and_then(Value::as_str).map(plain);
    let flag = |k: &str| v.get(k) == Some(&Value::Bool(true));
    let viewer = Viewer {
        person: text("person")?,
        role: text("role")?,
        owner: flag("owner"),
        decide: flag("decide"),
        comment: flag("comment"),
        propose: flag("propose"),
        close: flag("close"),
        retry: flag("retry"),
    };
    let version = body.get("version")?.as_u64()?;
    let built = body
        .get("built")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|b| b.get("id").and_then(Value::as_str).is_some())
                .filter_map(|b| serde_json::from_value(b.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    Some(TrackerPage {
        viewer,
        built,
        version,
    })
}

/// What the viewer's permissions on a feature depend on in the log: who owns it and whether it is
/// closed. When another person's record changes either, the tracker is asked again.
pub fn viewer_stamp(page: &FeaturePage) -> String {
    format!(
        "{}|{}|{}",
        page.id,
        page.owner,
        if page.closed.is_some() {
            "closed"
        } else {
            "open"
        }
    )
}

/// Whether a feature needs this person: they own it, hold work under it, or the tracker said
/// they may decide it.
pub fn needs_person(f: &FeatureRow, viewer: &str, tied: &[String]) -> bool {
    f.owner == viewer || f.holders.iter().any(|h| h == viewer) || tied.contains(&f.id)
}

/// A red feature on Home: its name and every reason.
#[derive(Clone, Debug, PartialEq)]
pub struct LightLine {
    pub id: String,
    pub title: String,
    pub reasons: Vec<String>,
}

/// Home's feature lights: the viewer's red features and why, and how many others of theirs are
/// not red.
pub fn feature_lights(
    rows: &[FeatureRow],
    viewer: &str,
    tied: &[String],
) -> (Vec<LightLine>, usize) {
    let mine: Vec<&FeatureRow> = rows
        .iter()
        .filter(|f| !f.closed && f.light.light != "closed" && needs_person(f, viewer, tied))
        .collect();
    let mut red: Vec<LightLine> = mine
        .iter()
        .filter(|f| f.light.light == "red")
        .map(|f| {
            let mut reasons = red_reasons(&f.light);
            if !f.light.not_done.is_empty() {
                reasons.push(format!(
                    "{} of {} items not done",
                    f.light.not_done.len(),
                    f.light.items
                ));
            }
            LightLine {
                id: f.id.clone(),
                title: f.name(),
                reasons,
            }
        })
        .collect();
    red.sort_by(|a, b| a.title.cmp(&b.title).then_with(|| a.id.cmp(&b.id)));
    let calm = mine.len() - red.len();
    (red, calm)
}

// The dialogs (9b) ---------------------------------------------------------------------------

/// What the commit panel is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelMode {
    Commit,
    Supersede,
    Accept,
    /// Writing the decision for an accepted proposal whose number is reserved.
    Finish,
}

pub fn commit_request(
    feature: &str,
    title: &str,
    text: &str,
    version: u64,
    affects: &[String],
    from_proposal: Option<u32>,
) -> Request {
    let mut body = json!({ "feature": feature, "title": title.trim(), "text": text.trim(), "expected_version": version });
    if !affects.is_empty() {
        body["affects"] = json!(affects);
    }
    if let Some(p) = from_proposal {
        body["from_proposal"] = json!(p);
    }
    req("/rulings/commit", body)
}

pub fn supersede_request(
    feature: &str,
    supersedes: u32,
    title: &str,
    text: &str,
    version: u64,
    affects: &[String],
) -> Request {
    let mut body = json!({ "feature": feature, "supersedes": supersedes, "title": title.trim(), "text": text.trim(), "expected_version": version });
    if !affects.is_empty() {
        body["affects"] = json!(affects);
    }
    req("/rulings/supersede", body)
}

/// Accepting a proposal. `text` is sent only when the person changed the proposal's wording.
pub fn accept_request(
    feature: &str,
    proposal: u32,
    version: u64,
    text: Option<&str>,
    affects: &[String],
) -> Request {
    let mut body = json!({ "feature": feature, "proposal": proposal, "expected_version": version });
    if let Some(t) = text {
        body["text"] = json!(t.trim());
    }
    if !affects.is_empty() {
        body["affects"] = json!(affects);
    }
    req("/proposals/accept", body)
}

pub fn reject_request(feature: &str, proposal: u32, reason: &str) -> Request {
    req(
        "/proposals/reject",
        json!({ "feature": feature, "proposal": proposal, "reason": reason.trim() }),
    )
}

pub fn close_request(feature: &str, reopen: bool, reason: &str) -> Request {
    req(
        if reopen { "/reopen" } else { "/close" },
        json!({ "feature": feature, "reason": reason.trim() }),
    )
}

pub const PUBLISH_PROBLEM: &str = "Enter a 40-character commit id, or a link to a commit.";

/// The publish request, or what is wrong with the commit typed.
pub fn publish_request(
    feature: &str,
    input: &str,
    covers: &[u32],
    resplit: bool,
) -> Result<Request, String> {
    let commit = commit_from(input).ok_or_else(|| PUBLISH_PROBLEM.to_string())?;
    let mut covers = covers.to_vec();
    covers.sort_unstable();
    let mut body = json!({ "feature": feature, "commit": commit, "covers": covers });
    if resplit {
        body["resplit"] = json!(true);
    }
    Ok(req("/spec/publish", body))
}

/// Publishing needs a linked spec: when the button would be on but nothing is linked, it says
/// to link one.
pub fn publish_control(c: &Control, page: &FeaturePage) -> Control {
    if c.enabled && page.spec.is_none() {
        Control::no("Link the spec file first. Publish needs one.")
    } else {
        c.clone()
    }
}

/// The decisions `rulings_moved` carries back: the version, every decision and the current ones.
#[derive(Clone, Debug, PartialEq)]
pub struct Moved {
    pub version: u64,
    pub rulings: Vec<Ruling>,
    pub current: Vec<u32>,
}

pub fn moved_rulings(body: &Value) -> Option<Moved> {
    if body.get("why").and_then(Value::as_str) != Some("rulings_moved") {
        return None;
    }
    let version = body.get("version")?.as_u64()?;
    let rulings: Vec<Ruling> = serde_json::from_value(body.get("rulings")?.clone()).ok()?;
    let current: Vec<u32> = serde_json::from_value(body.get("current")?.clone()).ok()?;
    Some(Moved {
        version,
        rulings,
        current,
    })
}

/// `D1, D3`.
pub fn decision_list(ns: &[u32]) -> String {
    ns.iter()
        .map(|n| format!("D{n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The decisions to tick for a publish of `commit`: the ones the spec file's markers name at
/// that commit, as ingest read them, or None when ingest has not read that commit. The person
/// still confirms them.
pub fn marker_covers(page: &FeaturePage, commit: Option<&str>) -> Option<Vec<u32>> {
    let read = page.spec_read.as_ref()?;
    if commit? != read.commit {
        return None;
    }
    Some(
        read.covers
            .iter()
            .copied()
            .filter(|n| page.rulings.iter().any(|r| r.n == *n))
            .collect(),
    )
}

/// The spec commit ingest last read, when no publish has named it yet: a merged spec change
/// waiting to be published. The Spec section offers it, and the publish dialog starts on it.
pub fn unpublished_read(page: &FeaturePage) -> Option<&str> {
    let read = page.spec_read.as_ref()?;
    (super::feature_docs::is_commit(&read.commit)
        && !page.published.iter().any(|c| c.commit == read.commit))
    .then_some(read.commit.as_str())
}

/// How the publish dialog starts: the commit in its box, the decisions ticked, which commit
/// the ticks came from, and the words that say so. It starts on `typed` when there is one, and
/// otherwise on the spec commit ingest read that nothing has published, ticked from its markers.
pub fn publish_start(
    page: &FeaturePage,
    typed: &str,
) -> (String, Vec<u32>, Option<String>, String) {
    let raw = if typed.is_empty() {
        unpublished_read(page).unwrap_or_default().to_string()
    } else {
        typed.to_string()
    };
    let commit = commit_from(&raw);
    let marked = marker_covers(page, commit.as_deref());
    let ticked = marked.as_ref().and(commit.clone());
    let covers = marked.unwrap_or_else(|| page.light.uncovered.clone());
    let from = if raw.is_empty() {
        String::new()
    } else {
        ticks_from(page, commit.as_deref())
    };
    (raw, covers, ticked, from)
}

/// Where the publish dialog's ticks came from, in words, for the commit typed.
pub fn ticks_from(page: &FeaturePage, commit: Option<&str>) -> String {
    match (marker_covers(page, commit), commit) {
        (Some(m), Some(c)) => format!(
            "Ticked from the kbl markers in the spec at {}: {}. Check them before you publish; they are your statement.",
            short_commit(c),
            if m.is_empty() { "none".into() } else { decision_list(&m) }
        ),
        (None, Some(c)) if page.spec_read.is_some() => format!(
            "Ingest has not read {}, so the ticks are the decisions no published commit covers yet.",
            short_commit(c)
        ),
        (None, Some(_)) => "Ingest has not read the spec file yet, so the ticks are the decisions no published commit covers yet.".into(),
        _ => String::new(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BudgetLeft {
    pub items_left: u64,
    pub max_depth: u64,
    pub cost_left_micros: u64,
}

/// What publishing would do, by the tracker's publish run on the page's own fold
/// (`Folder.publish_preview`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PublishPreview {
    pub refused: Option<String>,
    pub split_due: bool,
    pub split: Option<String>,
    pub title: Option<String>,
    pub depth: Option<u32>,
    pub split_refused: Option<String>,
    pub analysis: Option<String>,
    pub budget: Option<BudgetLeft>,
    pub after: Option<BudgetLeft>,
}

pub fn parse_preview(json: &str) -> Option<PublishPreview> {
    let v: Value = serde_json::from_str(json).ok()?;
    v.get("split_due")?.as_bool()?;
    serde_json::from_value(v).ok()
}

fn dollars(micros: u64) -> String {
    format!("${:.2}", micros as f64 / 1e6)
}

/// What the preview says, in sentences: the refusal, or the split, its depth and what it costs
/// of the budget. The first line is the one that matters.
pub fn preview_lines(p: &PublishPreview) -> Vec<String> {
    if let Some(why) = &p.refused {
        let o = Outcome::Refused {
            why: why.clone(),
            reason: why.clone(),
            signed_out: false,
        };
        return vec![format!("Publish would be refused: {}", refusal_text(&o))];
    }
    if !p.split_due {
        return vec!["Publishing opens no split: the work is split already. Tick \u{201c}Split the work again\u{201d} to open one.".into()];
    }
    if p.split_refused.is_some() {
        let mut v = vec!["Publishing lands, but the split is refused as over_budget: the feature\u{2019}s budget cannot pay for it.".to_string()];
        if let Some(b) = &p.budget {
            v.push(format!(
                "Left now: {} items, depth {}, {}. The owner or an admin can raise it.",
                b.items_left,
                b.max_depth,
                dollars(b.cost_left_micros)
            ));
        }
        return v;
    }
    let mut v = vec![format!(
        "Publishing opens the split item {}{}, at depth {}.",
        p.split.as_deref().unwrap_or(""),
        p.title
            .as_ref()
            .map(|t| format!(", \u{201c}{}\u{201d}", plain(t)))
            .unwrap_or_default(),
        p.depth.unwrap_or(1)
    )];
    if let Some(a) = &p.analysis {
        v.push(format!("It also opens the analysis item {a}: an agent maps the artifacts and proposes links for you to accept."));
    }
    if let (Some(b), Some(a)) = (&p.budget, &p.after) {
        v.push(format!(
            "Budget: {} items left before, {} after; {} of cost left.",
            b.items_left,
            a.items_left,
            dollars(b.cost_left_micros)
        ));
    }
    v.push("The id is the one it would get now. If another record lands first, the item gets the next one.".into());
    v
}

/// What a landed publish says: the commit, and the split it opened or why not.
pub fn published_said(body: &Value, commit: &str) -> String {
    let split = match (
        body.get("split").and_then(Value::as_str),
        body.get("split_refused").and_then(Value::as_str),
    ) {
        (Some(s), _) => format!(" It opened {}.", plain(s)),
        (None, Some("over_budget")) => " The split was refused as over_budget.".into(),
        _ => String::new(),
    };
    format!("Published {}.{split}", short_commit(commit))
}

/// What reject, close and reopen ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReasonKind {
    Reject,
    Close,
    Reopen,
}

pub struct ReasonCopy {
    pub title: String,
    pub label: &'static str,
    pub send: &'static str,
    pub danger: bool,
    pub does: &'static str,
    pub said: String,
}

pub fn reason_copy(kind: ReasonKind, feature: &str, proposal: Option<u32>) -> ReasonCopy {
    let p = proposal.unwrap_or_default();
    match kind {
        ReasonKind::Reject => ReasonCopy {
            title: format!("Reject P{p}"),
            label: "Why is it rejected?",
            send: "Reject",
            danger: true,
            does: "The proposal is closed and commits nothing. It cannot be accepted afterwards.",
            said: format!("Rejected P{p}."),
        },
        ReasonKind::Close => ReasonCopy {
            title: format!("Close {feature}"),
            label: "Why is the feature closed?",
            send: "Close feature",
            danger: true,
            does: "A closed feature takes no more decisions, proposals or thread entries until it is reopened.",
            said: "Closed the feature.".into(),
        },
        ReasonKind::Reopen => ReasonCopy {
            title: format!("Reopen {feature}"),
            label: "Why is it reopened?",
            send: "Reopen",
            danger: false,
            does: "What was refused while it was closed stays refused.",
            said: "Reopened the feature.".into(),
        },
    }
}

/// The commit panel's heading and button for `mode`.
pub fn panel_copy(
    mode: PanelMode,
    ruling: Option<&Ruling>,
    proposal: Option<&Proposal>,
) -> (String, &'static str) {
    let rn = ruling.map(|r| r.n).unwrap_or_default();
    let rt = ruling.map(|r| plain(&r.title)).unwrap_or_default();
    let pn = proposal.map(|p| p.p).unwrap_or_default();
    let pt = proposal.map(|p| plain(&p.title)).unwrap_or_default();
    match mode {
        PanelMode::Commit => ("Commit a decision".into(), "Commit"),
        PanelMode::Supersede => (format!("Supersede D{rn}: {rt}"), "Supersede"),
        PanelMode::Accept => (format!("Accept P{pn}: {pt}"), "Accept and commit"),
        PanelMode::Finish => (format!("Write the decision for P{pn}"), "Commit"),
    }
}

/// What a landed panel write says.
pub fn panel_said(mode: PanelMode, ruling: Option<u32>, proposal: Option<u32>) -> String {
    match mode {
        PanelMode::Supersede => format!("Superseded D{}.", ruling.unwrap_or_default()),
        PanelMode::Accept => format!("Accepted P{}.", proposal.unwrap_or_default()),
        _ => "Committed the decision.".into(),
    }
}

/// The panel's request, or the first problem with what was typed. `rework` is None for
/// "wording only"; Some holds the built items ticked to rework.
#[allow(clippy::too_many_arguments)]
pub fn panel_request(
    mode: PanelMode,
    feature: &str,
    version: u64,
    title: &str,
    text: &str,
    rework: Option<&[String]>,
    ruling: Option<u32>,
    proposal: Option<&Proposal>,
) -> Result<Request, String> {
    if let Some(p) = ruling_problem(title, text) {
        return Err(p);
    }
    let affects: Vec<String> = rework.map(<[String]>::to_vec).unwrap_or_default();
    if rework.is_some() && affects.is_empty() {
        return Err(
            "Tick the built items to rework, or choose \u{201c}Wording only, no rework\u{201d}."
                .into(),
        );
    }
    Ok(match mode {
        PanelMode::Supersede => supersede_request(
            feature,
            ruling.unwrap_or_default(),
            title,
            text,
            version,
            &affects,
        ),
        PanelMode::Accept => {
            let p = proposal.ok_or("That proposal is no longer there.")?;
            let changed = (text.trim() != p.text.trim()).then_some(text);
            accept_request(feature, p.p, version, changed, &affects)
        }
        PanelMode::Commit | PanelMode::Finish => commit_request(
            feature,
            title,
            text,
            version,
            &affects,
            (mode == PanelMode::Finish)
                .then(|| proposal.map(|p| p.p))
                .flatten(),
        ),
    })
}

/// The proposal whose decision waits to be written, when one is reserved.
pub fn reserved_proposal(page: &FeaturePage) -> Option<&Proposal> {
    page.reserved
        .and_then(|n| page.proposals.iter().find(|p| p.p == n))
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_item_reads_by_its_title_and_keeps_its_id_only_when_the_page_does_not_list_it() {
        let items = vec![FeatureItem {
            id: "fx-3a9c0e".into(),
            title: "Read the published spec text when the editor opens".into(),
            ..Default::default()
        }];
        assert_eq!(
            Ref::Item("fx-3a9c0e".into()).label_in(&items),
            "Read the published spec text when the…"
        );
        assert_eq!(Ref::Item("fx-0".into()).label_in(&items), "fx-0");
        assert_eq!(Ref::Ruling(3).label_in(&items), "D3");
        assert_eq!(short_title("Short one", 40), "Short one");
    }

    use super::*;

    const COMMIT: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";

    fn fold(log: &[Value]) -> kbl_wasm::Folder {
        let mut f = kbl_wasm::Folder::new();
        for (i, r) in log.iter().enumerate() {
            let mut rec = json!({"v": 30, "at_ms": 1000 + i, "by": "ana", "actor": "person"});
            for (k, v) in r.as_object().unwrap() {
                rec[k] = v.clone();
            }
            assert!(
                f.apply(i as f64, rec.to_string().as_bytes()),
                "record {i}: {rec}"
            );
        }
        f
    }

    fn base() -> Vec<Value> {
        vec![
            json!({"kind": "format_raised", "to": 30, "by": "gabriel"}),
            json!({"kind": "feature_created", "item": "f1", "title": "Retention windows", "owner": "ana", "source": "github", "repo": "GetFelix/felix", "items": 60, "max_depth": 4}),
            json!({"kind": "spec_linked", "item": "f1", "repo": "GetFelix/felix", "path": "docs/design/retention.md"}),
        ]
    }

    fn full() -> Vec<Value> {
        let mut v = base();
        v.extend([
            json!({"kind": "spec_published", "item": "f1", "commit": COMMIT, "covers": []}),
            json!({"kind": "ruling_committed", "item": "f1", "n": 1, "title": "Retain by byte count", "text": "A window is a byte count.", "expected_version": 1}),
            json!({"kind": "ruling_committed", "item": "f1", "n": 2, "title": "Windows apply on rollover", "text": "Checked when a segment rolls over.", "supersedes": 1, "expected_version": 4, "by": "lee"}),
            json!({"kind": "ruling_proposed", "item": "f1", "p": 1, "title": "Per stream", "text": "Windows per stream.", "by": "lee"}),
            json!({"kind": "thread_entry", "item": "f1", "n": 1, "entry_kind": "question", "text": "Do we need overrides?"}),
            json!({"kind": "thread_entry", "item": "f1", "n": 2, "entry_kind": "comment", "text": "Not for v1.", "reply_to": 1, "by": "lee"}),
        ]);
        v
    }

    fn page(log: &[Value]) -> FeaturePage {
        serde_json::from_str(&fold(log).feature_json("f1")).unwrap()
    }

    fn viewer() -> Viewer {
        Viewer {
            person: "lee".into(),
            role: "viewer".into(),
            ..Default::default()
        }
    }

    fn ctx(v: Option<Viewer>) -> ControlContext {
        ControlContext {
            signed_in: true,
            checking: false,
            viewer: v,
        }
    }

    fn enabled(p: &FeaturePage, c: &ControlContext) -> [bool; 11] {
        let c = controls(p, c);
        [
            c.commit.enabled,
            c.supersede.enabled,
            c.accept.enabled,
            c.reject.enabled,
            c.publish.enabled,
            c.resolve.enabled,
            c.propose.enabled,
            c.comment.enabled,
            c.close.enabled,
            c.reopen.enabled,
            c.retry.enabled,
        ]
    }

    #[test]
    fn a_list_row_says_the_first_reason_and_the_checklist_counts_what_holds_the_light() {
        let mut log = base();
        log.push(json!({"kind": "thread_entry", "item": "f1", "n": 1, "entry_kind": "question", "text": "q"}));
        log.push(json!({"kind": "spec_published", "item": "f1", "commit": COMMIT, "covers": []}));
        let rows: Vec<FeatureRow> = serde_json::from_str(&fold(&log).features_json()).unwrap();
        let row = &rows[0];
        assert_eq!(row.light.light, "red");
        assert_eq!(light_reason(&row.light), "1 open question");
        let list = conditions(&row.light);
        let keys: Vec<_> = list.iter().map(|c| (c.key, c.ok)).collect();
        assert_eq!(
            keys,
            [
                ("open", true),
                ("spec", true),
                ("proposals", true),
                ("questions", false),
                ("covered", true),
                ("stale", true),
                ("needs", true),
                ("work", false)
            ]
        );
        let q = list.iter().find(|c| c.key == "questions").unwrap();
        assert_eq!(q.refs, [Ref::Entry(1)]);
        assert_eq!(q.text, "no open questions (1)");
        let gray = FeatureLight {
            light: "gray".into(),
            ..row.light.clone()
        };
        assert_eq!(light_reason(&gray), "no spec commit published");
    }

    #[test]
    fn rows_and_lines_say_who_where_and_what() {
        let rows: Vec<FeatureRow> = serde_json::from_str(&fold(&full()).features_json()).unwrap();
        assert_eq!(
            row_meta(&rows[0]),
            "owner ana \u{b7} GetFelix/felix \u{b7} spec @ 7c1e9a4 \u{b7} 1 decision"
        );
        let p = page(&full());
        assert_eq!(page_meta(&p), "owner ana \u{b7} github:GetFelix/felix");
        assert_eq!(
            ruling_meta(&p.rulings[1]),
            "committed by lee \u{b7} spec 7c1e9a4 \u{b7} replaces D1"
        );
        assert_eq!(
            commit_meta(&p.published[0], 0.0),
            "published by ana, covers no decision \u{b7} no copy fetched yet"
        );
        assert_eq!(entry_meta(&p.thread[0]), "#1 question \u{b7} open");
        assert_eq!(entry_meta(&p.thread[1]), "#2 comment \u{b7} reply to #1");
    }

    #[test]
    fn the_list_puts_what_needs_a_person_first_then_by_title() {
        let rows: Vec<FeatureRow> = ["green", "closed", "red", "gray", "amber", "red"]
            .iter()
            .enumerate()
            .map(|(i, l)| FeatureRow {
                id: format!("f{i}"),
                title: Some(format!("Feature {}", (b'F' - i as u8) as char)),
                light: FeatureLight {
                    light: (*l).into(),
                    ..Default::default()
                },
                ..Default::default()
            })
            .collect();
        let sorted = sort_rows(&rows);
        let order: Vec<_> = sorted.iter().map(|r| r.light.light.as_str()).collect();
        assert_eq!(order, ["red", "red", "amber", "gray", "green", "closed"]);
        assert_eq!(sorted[0].title.as_deref(), Some("Feature A"));
    }

    #[test]
    fn the_page_carries_the_decisions_proposals_thread_and_chain() {
        let p = page(&full());
        assert_eq!(p.current, [2]);
        assert_eq!(p.rulings[0].superseded_by, Some(2));
        assert!(p.proposals[0].is_open());
        let texts: Vec<_> = p.thread.iter().map(|e| e.text.clone().unwrap()).collect();
        assert_eq!(texts, ["Do we need overrides?", "Not for v1."]);
        assert_eq!(p.published[0].commit, COMMIT);
        assert_eq!(p.version, 5);
    }

    #[test]
    fn buttons_mirror_the_tracker() {
        let p = page(&full());
        let decide = Viewer {
            decide: true,
            ..viewer()
        };
        assert_eq!(
            enabled(&p, &ctx(Some(decide))),
            [
                true, true, true, true, true, true, false, false, false, false, false
            ]
        );
        let reviewer = Viewer {
            role: "reviewer".into(),
            comment: true,
            propose: true,
            ..viewer()
        };
        assert_eq!(
            enabled(&p, &ctx(Some(reviewer.clone()))),
            [
                false, false, false, false, false, false, true, true, false, false, false
            ]
        );
        assert_eq!(enabled(&p, &ctx(Some(viewer()))), [false; 11]);
        let c = controls(&p, &ctx(Some(reviewer)));
        assert_eq!(
            c.commit.reason,
            "Only the owner or a decider can commit a decision."
        );
        assert_eq!(c.close.reason, "Only the owner or an admin can do this.");
        assert_eq!(
            controls(&p, &ctx(Some(viewer()))).propose.reason,
            "Only a reviewer or above can do this."
        );
        let out = ControlContext::default();
        assert_eq!(controls(&p, &out).commit.reason, "Sign in to act.");
        let checking = ControlContext {
            signed_in: true,
            checking: true,
            viewer: None,
        };
        assert_eq!(
            controls(&p, &checking).commit.reason,
            "Checking what you may do."
        );
        assert!(
            controls(&p, &ctx(None))
                .commit
                .reason
                .contains("did not say")
        );
    }

    #[test]
    fn a_closed_feature_turns_writing_off_and_leaves_reopen_to_the_owner_or_admin() {
        let mut log = full();
        log.push(json!({"kind": "feature_closed", "item": "f1", "reason": "shipped"}));
        let p = page(&log);
        let admin = Viewer {
            role: "admin".into(),
            decide: true,
            comment: true,
            propose: true,
            close: true,
            retry: true,
            ..viewer()
        };
        let c = controls(&p, &ctx(Some(admin)));
        for k in [
            &c.commit,
            &c.supersede,
            &c.accept,
            &c.reject,
            &c.publish,
            &c.resolve,
            &c.propose,
            &c.comment,
            &c.close,
            &c.retry,
        ] {
            assert_eq!(
                (k.enabled, k.reason.as_str()),
                (false, "This feature is closed.")
            );
        }
        assert!(c.reopen.enabled);
    }

    #[test]
    fn a_reserved_number_and_the_caps_turn_buttons_off_before_the_tracker_refuses() {
        let mut log = full();
        log.push(json!({"kind": "proposal_accepted", "item": "f1", "p": 1, "ruling": 3}));
        let p = page(&log);
        assert_eq!(p.reserved, Some(1));
        let d = ctx(Some(Viewer {
            decide: true,
            propose: true,
            comment: true,
            ..viewer()
        }));
        let c = controls(&p, &d);
        assert!(c.commit.enabled && !c.supersede.enabled && !c.accept.enabled);
        assert!(c.accept.reason.contains("waiting for its decision"));
        let p = page(&full());
        let fullp = FeaturePage {
            current: (1..=40).collect(),
            ..p.clone()
        };
        assert!(!controls(&fullp, &d).commit.enabled);
        assert!(
            controls(&fullp, &d)
                .commit
                .reason
                .contains("40 current decisions")
        );
        assert!(controls(&fullp, &d).supersede.enabled);
        let talked = FeaturePage {
            thread: vec![p.thread[0].clone(); LIMIT_ENTRIES],
            ..p.clone()
        };
        assert!(!controls(&talked, &d).comment.enabled);
    }

    #[test]
    fn retry_shows_only_to_the_owner_or_an_admin_on_a_failed_write_back() {
        let failed = |retries: u32| FeaturePage {
            writebacks: vec![WriteBack {
                ruling: 2,
                state: WriteBackState::Failed {
                    why: "no write access".into(),
                    at: 9.0,
                },
                retries,
            }],
            ..page(&full())
        };
        let owner = ctx(Some(Viewer {
            role: "reviewer".into(),
            owner: true,
            decide: true,
            close: true,
            retry: true,
            ..viewer()
        }));
        let f0 = failed(0);
        assert_eq!(
            retry_control(&f0, f0.writebacks.first(), &owner),
            Some(Control::on())
        );
        let decider = ctx(Some(Viewer {
            decide: true,
            ..viewer()
        }));
        assert_eq!(retry_control(&f0, f0.writebacks.first(), &decider), None);
        let spent = failed(LIMIT_RETRIES);
        let c = retry_control(&spent, spent.writebacks.first(), &owner).unwrap();
        assert!(!c.enabled && c.reason.contains("5 times"));
        assert_eq!(
            writeback_text(failed(2).writebacks.first()),
            "Not posted upstream: no write access (retried 2 of 5)"
        );
    }

    #[test]
    fn rows_put_current_decisions_and_open_proposals_first() {
        let mut p = page(&full());
        let d = ctx(Some(Viewer {
            decide: true,
            ..viewer()
        }));
        let rows = ruling_rows(&p, &d);
        let order: Vec<_> = rows.iter().map(|r| (r.ruling.n, r.current)).collect();
        assert_eq!(order, [(2, true), (1, false)]);
        assert!(rows[0].supersede.as_ref().unwrap().enabled);
        assert!(rows[1].supersede.is_none());
        assert_eq!(rows[1].replacement.map(|r| r.n), Some(2));
        p.proposals.push(Proposal {
            p: 2,
            title: "Upstream".into(),
            text: "From GitHub.".into(),
            by: "ingest".into(),
            source: Some(ProposalSource::Upstream {
                source: "github".into(),
                repo: "o/r".into(),
                issue: "12".into(),
                comment: "c1".into(),
                author: "kim".into(),
                url: "https://github.com/o/r/issues/12#issuecomment-1".into(),
                digest: "x".into(),
                marked_by: Some("ana".into()),
            }),
            state: ProposalState::Accepted {
                accepted: Became { ruling: 2 },
            },
            source_change: Some(SourceChange {
                state: "removed".into(),
            }),
            ..Default::default()
        });
        let rows = proposal_rows(&p, &d);
        let order: Vec<_> = rows.iter().map(|r| (r.proposal.p, r.open)).collect();
        assert_eq!(order, [(1, true), (2, false)]);
        assert_eq!(rows[0].source, "proposed by lee");
        assert_eq!(
            rows[1].source,
            "from a comment by kim on o/r#12, marked by ana"
        );
        assert!(rows[1].flag.starts_with("Source removed"));
        assert_eq!(rows[1].became, Some(2));
    }

    #[test]
    fn a_thread_nests_replies_and_a_stale_item_names_its_decision() {
        let p = page(&full());
        let depths: Vec<_> = thread_rows(&p.thread)
            .iter()
            .map(|(e, d)| (e.n, *d))
            .collect();
        assert_eq!(depths, [(1, 0), (2, 1)]);
        let item = FeatureItem {
            id: "gh-1204".into(),
            work: "fix".into(),
            stale: Some(Stale {
                rework: "gh-1210".into(),
                ruling: Some(4),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(stale_text(&item), "STALE (by D4), rework gh-1210");
        assert_eq!(work_summary(&p.items, &p.light), "No work yet");
    }

    #[test]
    fn forms_count_bytes_and_send_the_route_the_tracker_takes() {
        assert_eq!(
            ruling_problem("", "text").as_deref(),
            Some("Write the title.")
        );
        assert_eq!(
            ruling_problem("t", "   ").as_deref(),
            Some("Write the text.")
        );
        assert_eq!(ruling_problem(&"é".repeat(60), "x"), None);
        assert!(
            ruling_problem(&"é".repeat(61), "x")
                .unwrap()
                .contains("122 bytes")
        );
        assert_eq!(
            propose_request("f1", " T ", " body "),
            Request {
                path: "/v1/work/features/rulings/propose".into(),
                body: json!({"feature": "f1", "title": "T", "text": "body"})
            }
        );
        assert_eq!(
            thread_request("f1", true, " q ", Some(2)).body,
            json!({"feature": "f1", "kind": "question", "text": "q", "reply_to": 2})
        );
        assert_eq!(commit_from(&format!(" {COMMIT} ")).as_deref(), Some(COMMIT));
        assert_eq!(
            commit_from(&format!(
                "https://github.com/GetFelix/KBL/blob/{COMMIT}/docs/x.md#L3"
            ))
            .as_deref(),
            Some(COMMIT)
        );
        assert_eq!(commit_from("7c1e9a4"), None);
        assert_eq!(commit_from(&format!("{COMMIT}0")), None);
    }

    #[test]
    fn a_refusal_reads_plainly_and_a_role_refusal_keeps_the_person_signed_in() {
        let o = feature_outcome(
            Some(409),
            &json!({"error": "refused: not_current", "why": "not_current"}),
            "",
        );
        assert_eq!(
            refusal_text(&o),
            "That decision was already replaced. The list shows what is current now. (refused: not_current)"
        );
        let role = feature_outcome(
            Some(403),
            &json!({"error": "forbidden: decider_required", "why": "decider_required"}),
            "",
        );
        assert!(matches!(
            role,
            Outcome::Refused {
                signed_out: false,
                ..
            }
        ));
        let token = feature_outcome(Some(401), &json!({"error": "unknown or missing token"}), "");
        assert!(matches!(
            token,
            Outcome::Refused {
                signed_out: true,
                ..
            }
        ));
    }

    #[test]
    fn the_trackers_page_read_gives_the_viewer_and_the_built_items() {
        let read = parse_tracker_page(&json!({"version": 5, "built": [{"id": "gh-1", "title": "t", "work": "fix", "stage": "done", "built_on": 2}, {"nope": 1}], "viewer": {"person": "lee", "role": "reviewer", "decide": true, "comment": true, "propose": true}})).unwrap();
        assert!(read.viewer.decide && !read.viewer.close);
        assert_eq!(read.built.len(), 1);
        assert_eq!(parse_tracker_page(&json!({"version": 5})), None);
        let odd = parse_tracker_page(
            &json!({"version": 1, "viewer": {"person": "a", "role": "viewer", "decide": "yes"}}),
        )
        .unwrap();
        assert!(!odd.viewer.decide);
        assert_eq!(
            spec_href(Some("github"), "GetFelix/KBL", "docs/a b.md", None).as_deref(),
            Some("https://github.com/GetFelix/KBL/blob/HEAD/docs/a%20b.md")
        );
        assert_eq!(spec_href(Some("ado"), "GetFelix/KBL", "x.md", None), None);
        assert_eq!(safe_url("javascript:alert(1)"), None);
    }

    #[test]
    fn home_lights_list_the_viewers_red_features_and_count_the_rest() {
        let mut log = full();
        log.push(json!({"kind": "feature_created", "item": "f2", "title": "Other", "owner": "kim", "source": "github", "repo": "GetFelix/felix", "items": 10, "max_depth": 2}));
        let rows: Vec<FeatureRow> = serde_json::from_str(&fold(&log).features_json()).unwrap();
        let (red, calm) = feature_lights(&rows, "ana", &[]);
        assert_eq!(red.len(), 1);
        assert_eq!(red[0].reasons[0], "1 open proposal");
        assert_eq!(calm, 0);
        let (red, calm) = feature_lights(&rows, "ana", &["f2".into()]);
        assert_eq!((red.len(), calm), (1, 1));
        assert_eq!(feature_lights(&rows, "zed", &[]).0.len(), 0);
    }

    /// The format 44 corpus up to `n` records: a split's agent posts two items and finishes.
    fn planned(n: usize) -> FeaturePage {
        let log = include_str!("../../../core/tests/work_format_44.jsonl");
        let mut f = kbl_wasm::Folder::new();
        for (i, line) in log.lines().take(n).enumerate() {
            f.apply(i as f64, line.as_bytes());
        }
        serde_json::from_str(&f.feature_json("f1")).unwrap()
    }

    #[test]
    fn a_finished_plan_shows_its_items_in_order_and_a_decider_approves_it() {
        let p = planned(16);
        assert_eq!(p.plans.len(), 1);
        let plan = &p.plans[0];
        assert!(plan.waiting);
        assert_eq!(
            plan_summary(plan),
            "2 items, waiting for approval. The budget has 55 items and $10.00 left after them."
        );
        assert_eq!(plan_after(plan, &plan.items[0]), "Can start first");
        assert_eq!(
            plan_after(plan, &plan.items[1]),
            "After Keep orders 90 days"
        );
        let decider = Viewer {
            decide: true,
            ..viewer()
        };
        assert!(approve_control(&controls(&p, &ctx(Some(decider))).approve, plan).enabled);
        assert!(!approve_control(&controls(&p, &ctx(Some(viewer()))).approve, plan).enabled);
        let r = approve_plan_request("f1", &plan.split);
        assert_eq!(r.path, "/v1/work/features/plan/approve");
        assert_eq!(r.body, json!({"feature": "f1", "split": plan.split}));
        let split = p.items.iter().find(|i| i.id == plan.split).unwrap();
        assert_eq!(split.needs.as_deref(), Some("plan_waiting"));
        assert_eq!(
            crate::logic::card::needs_text(split.needs.as_deref()),
            "Its plan waits for approval"
        );
    }

    #[test]
    fn a_plan_still_being_written_cannot_be_approved_and_an_approved_one_leaves_the_page() {
        let p = planned(13);
        let plan = &p.plans[0];
        assert!(!plan.waiting);
        assert!(plan_summary(plan).starts_with("2 items, the agent is still writing it."));
        let decider = Viewer {
            decide: true,
            ..viewer()
        };
        let c = approve_control(&controls(&p, &ctx(Some(decider))).approve, plan);
        assert!(!c.enabled);
        assert!(c.reason.contains("still writing"));
        assert!(planned(17).plans.is_empty());
    }

    #[test]
    fn a_publish_takes_a_bare_commit_or_a_link_and_sorts_what_it_covers() {
        let link = format!("https://github.com/o/r/commit/{}", COMMIT.to_uppercase());
        let r = publish_request("f1", &link, &[3, 1], true).unwrap();
        assert_eq!(r.path, "/v1/work/features/spec/publish");
        assert_eq!(r.body["commit"], COMMIT);
        assert_eq!(r.body["covers"], json!([1, 3]));
        assert_eq!(r.body["resplit"], true);
        assert!(publish_request("f1", &COMMIT[..20], &[], false).is_err());
        let r = publish_request("f1", COMMIT, &[], false).unwrap();
        assert!(r.body.get("resplit").is_none());
    }

    #[test]
    fn the_panel_sends_the_accepts_text_only_when_it_was_changed() {
        let p = page(&full());
        let prop = &p.proposals[0];
        let same = panel_request(
            PanelMode::Accept,
            "f1",
            9,
            &prop.title,
            &format!(" {} ", prop.text),
            None,
            None,
            Some(prop),
        )
        .unwrap();
        assert_eq!(same.path, "/v1/work/features/proposals/accept");
        assert!(same.body.get("text").is_none());
        assert_eq!(same.body["expected_version"], 9);
        let changed = panel_request(
            PanelMode::Accept,
            "f1",
            9,
            &prop.title,
            "Per stream, capped.",
            None,
            None,
            Some(prop),
        )
        .unwrap();
        assert_eq!(changed.body["text"], "Per stream, capped.");
    }

    #[test]
    fn rework_needs_an_item_ticked_and_wording_only_sends_none() {
        let err = panel_request(
            PanelMode::Commit,
            "f1",
            1,
            "T",
            "Text",
            Some(&[]),
            None,
            None,
        );
        assert!(err.unwrap_err().starts_with("Tick the built items"));
        let r = panel_request(PanelMode::Commit, "f1", 1, "T", "Text", None, None, None).unwrap();
        assert_eq!(r.path, "/v1/work/features/rulings/commit");
        assert!(r.body.get("affects").is_none());
        let picks = vec!["i1".to_string()];
        let r = panel_request(
            PanelMode::Supersede,
            "f1",
            1,
            "T",
            "Text",
            Some(&picks),
            Some(2),
            None,
        )
        .unwrap();
        assert_eq!(r.body["supersedes"], 2);
        assert_eq!(r.body["affects"], json!(["i1"]));
        assert!(panel_request(PanelMode::Commit, "f1", 1, "", "Text", None, None, None).is_err());
    }

    #[test]
    fn a_moved_refusal_carries_the_new_set() {
        let body = json!({"why": "rulings_moved", "version": 12, "rulings": [{"n": 1, "title": "A", "text": "a"}], "current": [1]});
        let m = moved_rulings(&body).unwrap();
        assert_eq!(
            (m.version, m.current.clone(), m.rulings[0].title.as_str()),
            (12, vec![1], "A")
        );
        assert!(moved_rulings(&json!({"why": "not_current"})).is_none());
    }

    #[test]
    fn markers_tick_only_at_the_commit_ingest_read() {
        let mut p = page(&full());
        p.spec_read = Some(SpecRead {
            commit: COMMIT.into(),
            covers: vec![2, 9],
            ..Default::default()
        });
        assert_eq!(marker_covers(&p, Some(COMMIT)), Some(vec![2]));
        assert_eq!(marker_covers(&p, Some(&"b".repeat(40))), None);
        assert!(ticks_from(&p, Some(COMMIT)).contains(": D2."));
        assert!(ticks_from(&p, Some(&"b".repeat(40))).starts_with("Ingest has not read bbbbbbb"));
    }

    #[test]
    fn publish_starts_on_the_read_spec_commit_nothing_published_yet() {
        let mut p = page(&full());
        let read = "c".repeat(40);
        assert!(unpublished_read(&p).is_none());
        let (raw, covers, ticked, from) = publish_start(&p, "");
        assert_eq!((raw.as_str(), ticked, from.as_str()), ("", None, ""));
        assert_eq!(covers, p.light.uncovered);
        p.spec_read = Some(SpecRead {
            commit: read.clone(),
            covers: vec![2, 9],
            ..Default::default()
        });
        assert_eq!(unpublished_read(&p), Some(read.as_str()));
        let (raw, covers, ticked, from) = publish_start(&p, "");
        assert_eq!(raw, read);
        assert_eq!(covers, vec![2]);
        assert_eq!(ticked.as_deref(), Some(read.as_str()));
        assert!(from.contains(": D2."));
        // A commit typed in wins, and a published one is not offered again.
        assert_eq!(publish_start(&p, COMMIT).0, COMMIT);
        p.published.push(SpecCommit {
            commit: read.clone(),
            covers: vec![2],
            by: "ana".into(),
            at: 0.0,
            digest: None,
            fetched_ms: None,
        });
        assert!(unpublished_read(&p).is_none());
    }

    #[test]
    fn the_preview_says_the_refusal_or_the_split() {
        let refused = PublishPreview {
            refused: Some("bad_spec".into()),
            ..Default::default()
        };
        assert!(
            preview_lines(&refused)[0]
                .starts_with("Publish would be refused: The tracker would not take")
        );
        let split = PublishPreview {
            split_due: true,
            split: Some("gh-9".into()),
            depth: Some(2),
            budget: Some(BudgetLeft {
                items_left: 10,
                max_depth: 4,
                cost_left_micros: 1_500_000,
            }),
            after: Some(BudgetLeft {
                items_left: 9,
                max_depth: 4,
                cost_left_micros: 1_500_000,
            }),
            ..Default::default()
        };
        let l = preview_lines(&split);
        assert_eq!(l[0], "Publishing opens the split item gh-9, at depth 2.");
        assert_eq!(
            l[1],
            "Budget: 10 items left before, 9 after; $1.50 of cost left."
        );
        assert!(parse_preview(r#"{"split_due": false}"#).is_some());
        assert!(parse_preview("{}").is_none());
        assert_eq!(
            published_said(&json!({"split": "gh-9"}), COMMIT),
            format!("Published {}. It opened gh-9.", short_commit(COMMIT))
        );
    }

    #[test]
    fn publish_waits_for_a_linked_spec() {
        let mut p = page(&full());
        p.spec = None;
        assert!(!publish_control(&Control::on(), &p).enabled);
        assert!(
            close_request("f1", true, " back ")
                .path
                .ends_with("/reopen")
        );
        assert_eq!(reject_request("f1", 2, " no ").body["reason"], "no");
    }

    #[test]
    fn the_read_spec_says_whether_it_passes_the_readiness_gate() {
        let mut r = SpecRead {
            commit: COMMIT.into(),
            ..Default::default()
        };
        assert_eq!(
            read_readiness(&r),
            None,
            "a read from before the gate says nothing"
        );
        r.gated = true;
        r.proofs = vec![SpecProof {
            section: "a".into(),
            kind: "check".into(),
            name: "dev/a.mjs".into(),
        }];
        assert!(
            read_readiness(&r)
                .unwrap()
                .ends_with("every requirement names its proof (1 proof).")
        );
        r.unproven = vec!["top".into(), "limits".into()];
        assert!(read_readiness(&r).unwrap().ends_with(
            "these state a requirement and name no proof: the text above the first heading, limits."
        ));
        let o = Outcome::Refused {
            why: "unproven".into(),
            reason: "unproven".into(),
            signed_out: false,
        };
        assert!(refusal_text(&o).starts_with("A section of the spec states a requirement"));
        r.unproven.clear();
        r.unshaped = vec!["claims".into()];
        assert!(
            read_readiness(&r)
                .unwrap()
                .ends_with("these have a requirement in no EARS shape: claims.")
        );
        let o = Outcome::Refused {
            why: "unshaped".into(),
            reason: "unshaped".into(),
            signed_out: false,
        };
        assert!(refusal_text(&o).starts_with("The spec asks for the EARS shapes"));
    }
}
