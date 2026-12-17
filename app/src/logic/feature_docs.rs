//! A feature's artifacts (docs/design/spec-editor.md#routes), ported from
//! the TypeScript page's `feature-docs.ts`: the tracker's docs read, what each button may do, and the
//! request each one sends. No UI. The log holds links and bounded summaries, never a file's
//! text, so everything here is a path, a number, a role or a count. "Artifact" is the page's
//! word for a doc.

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::features::{CHECKING, Control, NO_VIEWER, Request, SIGNED_OUT};
use super::plain::plain;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocKind {
    Spec,
    Design,
    Component,
    Api,
    Model,
    Flow,
}

pub const KIND_ORDER: [DocKind; 6] = [
    DocKind::Spec,
    DocKind::Design,
    DocKind::Component,
    DocKind::Api,
    DocKind::Model,
    DocKind::Flow,
];

impl DocKind {
    pub fn key(self) -> &'static str {
        match self {
            DocKind::Spec => "spec",
            DocKind::Design => "design",
            DocKind::Component => "component",
            DocKind::Api => "api",
            DocKind::Model => "model",
            DocKind::Flow => "flow",
        }
    }
    pub fn from_key(k: &str) -> Option<Self> {
        KIND_ORDER.into_iter().find(|d| d.key() == k)
    }
    pub fn label(self) -> &'static str {
        match self {
            DocKind::Spec => "Spec",
            DocKind::Design => "Design",
            DocKind::Component => "Component",
            DocKind::Api => "API (OpenAPI)",
            DocKind::Model => "Data model (JSON Schema)",
            DocKind::Flow => "Flowchart (Mermaid)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelKind {
    Uses,
    Accepts,
    Returns,
    References,
    Covers,
}

pub const RELS: [RelKind; 5] = [
    RelKind::Uses,
    RelKind::Accepts,
    RelKind::Returns,
    RelKind::References,
    RelKind::Covers,
];

impl RelKind {
    pub fn key(self) -> &'static str {
        match self {
            RelKind::Uses => "uses",
            RelKind::Accepts => "accepts",
            RelKind::Returns => "returns",
            RelKind::References => "references",
            RelKind::Covers => "covers",
        }
    }
    pub fn from_key(k: &str) -> Option<Self> {
        RELS.into_iter().find(|r| r.key() == k)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocRole {
    Changes,
    Reads,
}

impl DocRole {
    pub fn key(self) -> &'static str {
        match self {
            DocRole::Changes => "changes",
            DocRole::Reads => "reads",
        }
    }
}

/// The caps the fold enforces (core/src/work.rs), so a form refuses what the tracker would.
pub const LIMIT_REPO: usize = 256;
pub const LIMIT_PATH: usize = 256;
pub const LIMIT_TITLE: usize = 120;
pub const LIMIT_SECTION: usize = 128;
pub const LIMIT_WHY: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Found {
    pub ops: u32,
    pub defs: u32,
    pub refs: u32,
    pub sections: u32,
    pub covers: Vec<u32>,
    pub nodes: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DocRead {
    pub commit: String,
    pub found: Found,
    /// The log offset of the read.
    pub at: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DocError {
    pub code: String,
    /// The default-branch commit the failed read was made at. A tracker before it leaves it
    /// out.
    pub commit: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveState {
    Pending,
    Saved,
    Failed,
}

/// The newest save as a pull request and how it ended.
#[derive(Clone, Debug, PartialEq)]
pub struct DocSave {
    pub request: u64,
    pub by: String,
    pub state: SaveState,
    pub code: Option<String>,
    /// The digest of the saved text, which an app's save is followed by.
    pub digest: Option<String>,
}

/// The pull request the doc was last saved to.
#[derive(Clone, Debug, PartialEq)]
pub struct DocPr {
    pub pr: String,
    pub request: u64,
    pub by: String,
    /// The pull request's head commit after the save.
    pub head: String,
    /// Where the pull request stands, as ingest last read it. None until ingest reads it,
    /// which reads the same as open.
    pub phase: Option<PrState>,
    /// The merge commit, once ingest has read the pull request merged.
    pub merged: Option<String>,
    /// The log offset of the read that set `phase`.
    pub phase_at: Option<u64>,
}

/// Where a saved doc's pull request stands upstream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrState {
    Open,
    Merged,
    Closed,
}

impl DocPr {
    /// Whether a save can still add to this pull request.
    pub fn open(&self) -> bool {
        self.phase.is_none_or(|p| p == PrState::Open)
    }

    /// Whether ingest has read the default branch since it read this pull request merged:
    /// the read is at the merge commit, or came after the merge was read.
    pub fn merge_read(&self, read: Option<&DocRead>) -> bool {
        self.phase == Some(PrState::Merged)
            && read.is_some_and(|r| {
                self.merged.as_deref() == Some(r.commit.as_str())
                    || r.at.zip(self.phase_at).is_some_and(|(r, p)| r > p)
            })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DocRow {
    pub a: u32,
    pub kind: DocKind,
    pub repo: String,
    pub path: String,
    pub title: String,
    pub read: Option<DocRead>,
    pub error: Option<DocError>,
    pub failing: bool,
    pub save: Option<DocSave>,
    pub pr: Option<DocPr>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RelRow {
    pub l: u32,
    pub from: u32,
    pub to: u32,
    pub rel: RelKind,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct DerivedRel {
    pub from: u32,
    pub to: u32,
    pub rel: RelKind,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ItemLinkRow {
    pub item: String,
    pub a: u32,
    pub role: DocRole,
    #[serde(default)]
    pub section: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    Hard,
    Derived,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct EdgeRow {
    pub kind: EdgeKind,
    pub item: String,
    pub on: String,
    #[serde(default)]
    pub why: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct NotApplied {
    pub item: String,
    pub on: String,
    #[serde(default)]
    pub cycle: bool,
    #[serde(default)]
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Pair {
    pub item: String,
    pub on: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Overlap {
    pub doc: u32,
    pub a: String,
    pub b: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Unlinked {
    pub doc: u32,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PageItem {
    pub id: String,
    #[serde(default)]
    pub title: String,
}

/// What an analysis agent proposed (core/src/work.rs `LinkProposal`). It binds nothing until a
/// person accepts it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum LinkProposal {
    Edge {
        item: String,
        on: String,
    },
    ItemDoc {
        item: String,
        a: u32,
        role: DocRole,
        #[serde(default)]
        section: Option<String>,
    },
    Doc {
        doc_kind: DocKind,
        repo: String,
        path: String,
        title: String,
    },
    DocRel {
        from: u32,
        to: u32,
        rel: RelKind,
    },
    ItemCode {
        item: String,
        repo: String,
        symbol: String,
    },
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LinkState {
    Open,
    Accepted { by: String },
    Rejected { by: String },
    Confirmed,
}

impl LinkState {
    pub fn key(&self) -> &'static str {
        match self {
            LinkState::Open => "open",
            LinkState::Accepted { .. } => "accepted",
            LinkState::Rejected { .. } => "rejected",
            LinkState::Confirmed => "confirmed",
        }
    }
}

/// One proposal in the queue, as the core's `link_queue` gives it to the tracker and to the
/// page's own fold alike.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct LinkRow {
    pub q: u32,
    pub link: LinkProposal,
    pub reason: String,
    #[serde(default)]
    pub docs: Vec<u32>,
    pub by: String,
    #[serde(default)]
    pub item: String,
    pub state: LinkState,
    /// For an open one, why an accept would be refused now, by the fold's own check.
    #[serde(default)]
    pub refused: Option<String>,
}

/// What the signed-in person may do, as the tracker's own checks say. The routes decide again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocsViewer {
    pub link: bool,
    pub wire: bool,
    pub decide_links: bool,
    pub analysis: bool,
    pub code_link: bool,
    pub code_search: bool,
    /// Whether the tracker would take a save as a pull request from this person, and why not.
    pub save: bool,
    pub save_off: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocsPage {
    pub feature: String,
    pub closed: bool,
    pub docs: Vec<DocRow>,
    pub rels: Vec<RelRow>,
    pub derived_rels: Vec<DerivedRel>,
    pub unlinked_refs: Vec<Unlinked>,
    pub item_links: Vec<ItemLinkRow>,
    pub items: Vec<PageItem>,
    pub edges: Vec<EdgeRow>,
    pub not_applied: Vec<NotApplied>,
    pub dismissed: Vec<Pair>,
    pub overlaps: Vec<Overlap>,
    pub proposals: Vec<LinkRow>,
    pub analysis: Option<String>,
    pub viewer: DocsViewer,
    /// Which code the items change, each repo's call graph and the overlaps on code.
    pub code: super::code::CodePage,
}

/// The rows of `v[key]` this build reads; the others are left out, as the TypeScript filters.
fn rows<T: DeserializeOwned>(v: &Value, key: &str) -> Vec<T> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|r| serde_json::from_value(r.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

pub fn is_commit(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Only an https address with no space is a link the page draws.
fn https_url(v: Option<&Value>) -> Option<String> {
    let u = v?.as_str()?;
    (u.starts_with("https://") && u.len() > 8 && !u.chars().any(char::is_whitespace))
        .then(|| u.to_string())
}

fn str_of(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

fn save_of(v: Option<&Value>) -> Option<DocSave> {
    let v = v?;
    let request = v.get("request")?.as_u64()?;
    let by = str_of(v, "by")?;
    let state = match v.get("state")?.as_str()? {
        "pending" => SaveState::Pending,
        "saved" => SaveState::Saved,
        "failed" => SaveState::Failed,
        _ => return None,
    };
    Some(DocSave {
        request,
        by: plain(&by),
        state,
        code: str_of(v, "code"),
        digest: str_of(v, "digest"),
    })
}

fn pr_of(v: Option<&Value>) -> Option<DocPr> {
    let v = v?;
    let pr = https_url(v.get("pr"))?;
    let request = v.get("request")?.as_u64()?;
    let by = plain(&str_of(v, "by")?);
    let head = v.get("head")?.as_str()?;
    let phase = match v.get("phase").and_then(Value::as_str) {
        Some("open") => Some(PrState::Open),
        Some("merged") => Some(PrState::Merged),
        Some("closed") => Some(PrState::Closed),
        _ => None,
    };
    let merged = v
        .get("merged")
        .and_then(Value::as_str)
        .filter(|c| phase == Some(PrState::Merged) && is_commit(c))
        .map(String::from);
    let phase_at = v.get("phase_at").and_then(Value::as_u64);
    is_commit(head).then(|| DocPr {
        pr,
        request,
        by,
        head: head.into(),
        phase,
        merged,
        phase_at,
    })
}

fn doc_of(d: &Value) -> Option<DocRow> {
    let a = u32::try_from(d.get("a")?.as_u64()?).ok()?;
    let kind = DocKind::from_key(d.get("kind")?.as_str()?)?;
    let repo = d.get("repo")?.as_str()?;
    let path = d.get("path")?.as_str()?;
    let title = d.get("title").and_then(Value::as_str).unwrap_or(path);
    Some(DocRow {
        a,
        kind,
        repo: plain(repo),
        path: plain(path),
        title: plain(title),
        read: d
            .get("read")
            .and_then(|r| serde_json::from_value(r.clone()).ok()),
        error: d
            .get("error")
            .and_then(|r| serde_json::from_value(r.clone()).ok()),
        failing: d.get("failing").and_then(Value::as_bool) == Some(true),
        save: save_of(d.get("save")),
        pr: pr_of(d.get("pr")),
    })
}

/// Reads the tracker's docs answer, or None for one this build does not read.
pub fn parse_docs(b: &Value) -> Option<DocsPage> {
    let feature = b.get("feature")?.as_str()?;
    let docs = b.get("docs")?.as_array()?;
    let v = b.get("viewer").filter(|v| v.is_object())?;
    let yes = |k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
    let mut page = DocsPage {
        feature: feature.to_string(),
        closed: b.get("closed").and_then(Value::as_bool) == Some(true),
        docs: docs.iter().filter_map(doc_of).collect(),
        rels: rows(b, "rels"),
        derived_rels: rows(b, "derived_rels"),
        unlinked_refs: rows(b, "unlinked_refs"),
        item_links: rows(b, "item_links"),
        items: rows(b, "items"),
        edges: rows(b, "edges"),
        not_applied: rows(b, "not_applied"),
        dismissed: rows(b, "dismissed"),
        overlaps: rows(b, "overlaps"),
        proposals: parse_links(b.get("proposals")),
        analysis: str_of(b, "analysis"),
        viewer: DocsViewer {
            link: yes("link"),
            wire: yes("wire"),
            decide_links: yes("decide_links"),
            analysis: yes("analysis"),
            code_link: yes("code_link"),
            code_search: yes("code_search"),
            save: yes("save"),
            save_off: str_of(v, "save_off").unwrap_or_default(),
        },
        code: super::code::parse_code(b.get("code")),
    };
    plain_page(&mut page);
    Some(page)
}

/// The queue's rows this build reads, with their text made plain.
pub fn parse_links(v: Option<&Value>) -> Vec<LinkRow> {
    let mut out: Vec<LinkRow> = v
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|r| serde_json::from_value(r.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    for l in &mut out {
        plain_link(l);
    }
    out
}

fn p(s: &mut String) {
    *s = plain(s);
}

fn po(s: &mut Option<String>) {
    if let Some(s) = s {
        p(s);
    }
}

fn plain_link(l: &mut LinkRow) {
    p(&mut l.reason);
    p(&mut l.by);
    p(&mut l.item);
    match &mut l.state {
        LinkState::Accepted { by } | LinkState::Rejected { by } => p(by),
        _ => {}
    }
    match &mut l.link {
        LinkProposal::Edge { item, on } => {
            p(item);
            p(on);
        }
        LinkProposal::ItemDoc { item, section, .. } => {
            p(item);
            po(section);
        }
        LinkProposal::Doc {
            repo, path, title, ..
        } => {
            p(repo);
            p(path);
            p(title);
        }
        LinkProposal::DocRel { .. } => {}
        LinkProposal::ItemCode { item, repo, symbol } => {
            p(item);
            p(repo);
            p(symbol);
        }
    }
}

/// Every string a person or an agent wrote, made plain: no bidi override or control character
/// reaches the page.
fn plain_page(pg: &mut DocsPage) {
    for u in &mut pg.unlinked_refs {
        p(&mut u.path);
    }
    for l in &mut pg.item_links {
        p(&mut l.item);
        po(&mut l.section);
    }
    for i in &mut pg.items {
        p(&mut i.id);
        p(&mut i.title);
    }
    for e in &mut pg.edges {
        p(&mut e.item);
        p(&mut e.on);
        po(&mut e.why);
        po(&mut e.reason);
    }
    for n in &mut pg.not_applied {
        p(&mut n.item);
        p(&mut n.on);
        p(&mut n.reason);
    }
    for d in &mut pg.dismissed {
        p(&mut d.item);
        p(&mut d.on);
    }
    for o in &mut pg.overlaps {
        p(&mut o.a);
        p(&mut o.b);
    }
    po(&mut pg.analysis);
}

const DOCS: &str = "/v1/work/features/docs";
const EDGES: &str = "/v1/work/features/edges";

fn req(path: String, body: Value) -> Request {
    Request { path, body }
}

pub fn docs_get(feature: &str) -> Request {
    req(format!("{DOCS}/get"), json!({ "feature": feature }))
}

pub fn link_request(feature: &str, kind: DocKind, repo: &str, path: &str, title: &str) -> Request {
    req(
        format!("{DOCS}/link"),
        json!({ "feature": feature, "doc_kind": kind.key(), "repo": repo.trim(), "path": path.trim(), "title": title.trim() }),
    )
}

pub fn unlink_request(feature: &str, doc: u32) -> Request {
    req(
        format!("{DOCS}/unlink"),
        json!({ "feature": feature, "doc": doc }),
    )
}

pub fn rel_request(feature: &str, from: u32, to: u32, rel: RelKind) -> Request {
    req(
        format!("{DOCS}/rel"),
        json!({ "feature": feature, "from": from, "to": to, "rel": rel.key() }),
    )
}

pub fn rel_remove_request(feature: &str, rel: u32) -> Request {
    req(
        format!("{DOCS}/rel/remove"),
        json!({ "feature": feature, "rel": rel }),
    )
}

pub fn item_doc_request(
    feature: &str,
    item: &str,
    doc: u32,
    role: DocRole,
    section: &str,
) -> Request {
    let mut body = json!({ "feature": feature, "item": item, "doc": doc, "role": role.key() });
    if !section.trim().is_empty() {
        body["section"] = json!(section.trim());
    }
    req(format!("{DOCS}/items"), body)
}

pub fn item_doc_remove_request(feature: &str, item: &str, doc: u32) -> Request {
    req(
        format!("{DOCS}/items/remove"),
        json!({ "feature": feature, "item": item, "doc": doc }),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeAct {
    Add,
    Remove,
    Dismiss,
    Restore,
}

pub fn edge_request(feature: &str, how: EdgeAct, item: &str, on: &str, why: &str) -> Request {
    let path = match how {
        EdgeAct::Add => "add",
        EdgeAct::Remove => "remove",
        EdgeAct::Dismiss => "dismiss",
        EdgeAct::Restore => "restore",
    };
    let body = if how == EdgeAct::Add && !why.trim().is_empty() {
        json!({ "feature": feature, "item": item, "on": on, "why": why.trim() })
    } else {
        json!({ "feature": feature, "item": item, "on": on })
    };
    req(format!("{EDGES}/{path}"), body)
}

pub fn link_accept_request(feature: &str, proposal: u32) -> Request {
    req(
        "/v1/work/features/analysis/accept".into(),
        json!({ "feature": feature, "proposal": proposal }),
    )
}

pub fn link_reject_request(feature: &str, proposal: u32, reason: &str) -> Request {
    req(
        "/v1/work/features/analysis/reject".into(),
        json!({ "feature": feature, "proposal": proposal, "reason": reason.trim() }),
    )
}

pub fn analysis_request(feature: &str) -> Request {
    req(
        "/v1/work/features/analysis/request".into(),
        json!({ "feature": feature }),
    )
}

fn controlish(s: &str) -> bool {
    s.chars().any(|c| (c as u32) < 32 || c == '\u{7f}')
}

/// Why a path is not one the tracker takes, in words, or "" when it is. The fold's rule.
pub fn path_problem(path: &str) -> String {
    let p = path.trim();
    if p.is_empty() {
        return "Give the file path inside the repo, such as docs/design/retention.md.".into();
    }
    if p.len() > LIMIT_PATH {
        return format!("A path holds at most {LIMIT_PATH} bytes.");
    }
    if controlish(p) || p.contains('\\') {
        return "A path has no backslash or control character.".into();
    }
    if p.split('/').any(|s| s.is_empty() || s == "." || s == "..") {
        return "A path is plain folders and a file name: no .., no leading slash, no empty folder."
            .into();
    }
    String::new()
}

pub fn repo_problem(repo: &str) -> String {
    let r = repo.trim();
    if r.is_empty() {
        return "Give the repo as owner/name.".into();
    }
    if r.len() > LIMIT_REPO {
        return format!("A repo holds at most {LIMIT_REPO} bytes.");
    }
    if r.chars().any(char::is_whitespace) || controlish(r) {
        return "A repo has no spaces.".into();
    }
    String::new()
}

pub fn title_problem(title: &str) -> String {
    let t = title.trim();
    if t.is_empty() {
        return "Give the artifact a title.".into();
    }
    if t.len() > LIMIT_TITLE {
        return format!("A title holds at most {LIMIT_TITLE} bytes.");
    }
    if controlish(t) {
        return "A title is one line.".into();
    }
    String::new()
}

/// The kind a file path suggests, so the form starts on a sensible choice.
pub fn kind_for(path: &str) -> DocKind {
    let p = path.trim().to_lowercase();
    if p.ends_with(".mmd") || p.ends_with(".mermaid") {
        return DocKind::Flow;
    }
    let data = [".json", ".yaml", ".yml"].iter().any(|e| p.ends_with(e));
    let in_dir = |d: &str| p.starts_with(&format!("{d}/")) || p.contains(&format!("/{d}/"));
    if (data && p.contains("schema")) || in_dir("model") || in_dir("models") {
        return DocKind::Model;
    }
    if p.contains("openapi") || p.contains("swagger") || (in_dir("api") && data) {
        return DocKind::Api;
    }
    DocKind::Spec
}

pub const R_CLOSED: &str = "This feature is closed.";
pub const R_LINK: &str = "Only the owner or a decider can link or unlink a file.";
pub const R_WIRE: &str = "Only a triager or above can wire work to files and to each other.";
pub const R_DECIDE_LINKS: &str = "Only a triager or above can accept or reject a proposed link.";
pub const R_DECIDED: &str = "Someone already decided this proposal.";
pub const R_ANALYSIS: &str =
    "Only a triager, the owner or a decider can ask an agent to map the artifacts.";

/// What the controls hang on: the sign-in, whether the read is under way, and the read.
#[derive(Clone, Copy, Debug)]
pub struct DocsContext<'a> {
    pub signed_in: bool,
    pub checking: bool,
    pub page: Option<&'a DocsPage>,
}

impl DocsContext<'_> {
    /// The reason every control shares, before the viewer's own rights: signed out, checking,
    /// no page, or a closed feature.
    pub fn gate(&self) -> Result<&DocsPage, Control> {
        if !self.signed_in {
            return Err(Control::no(SIGNED_OUT));
        }
        let Some(p) = self.page else {
            return Err(Control::no(if self.checking {
                CHECKING
            } else {
                NO_VIEWER
            }));
        };
        if p.closed {
            return Err(Control::no(R_CLOSED));
        }
        Ok(p)
    }
}

fn when(yes: bool, reason: &str) -> Control {
    if yes {
        Control::on()
    } else {
        Control::no(reason)
    }
}

/// Whether linking a file, and wiring items to files and to each other, are open.
pub fn doc_controls(c: DocsContext) -> (Control, Control) {
    match c.gate() {
        Err(no) => (no.clone(), no),
        Ok(p) => (when(p.viewer.link, R_LINK), when(p.viewer.wire, R_WIRE)),
    }
}

/// Whether Accept and Reject are open on proposal `l`. The route decides again.
pub fn link_controls(c: DocsContext, l: &LinkRow) -> (Control, Control) {
    let p = match c.gate() {
        Err(no) => return (no.clone(), no),
        Ok(p) => p,
    };
    if l.state != LinkState::Open {
        return (Control::no(R_DECIDED), Control::no(R_DECIDED));
    }
    if !p.viewer.decide_links {
        return (Control::no(R_DECIDE_LINKS), Control::no(R_DECIDE_LINKS));
    }
    let accept = match &l.refused {
        Some(code) => Control::no(&link_refused_text(code)),
        None => Control::on(),
    };
    (accept, Control::on())
}

/// Whether a person may ask an agent to map the artifacts now: one analysis item at a time.
pub fn analysis_control(c: DocsContext) -> Control {
    let p = match c.gate() {
        Err(no) => return no,
        Ok(p) => p,
    };
    if !p.viewer.analysis {
        return Control::no(R_ANALYSIS);
    }
    match &p.analysis {
        Some(a) => Control::no(&format!(
            "An agent is already asked to map the artifacts ({a})."
        )),
        None => Control::on(),
    }
}

/// Words for a failed read, by the code ingest wrote.
pub fn read_error(code: &str) -> String {
    match code {
        "too_large" => "the file is over 256 KiB",
        "not_text" => "the file is not text",
        "bad_syntax" => "the file does not parse",
        "too_deep" => "the file nests too deep",
        "unsupported_version" => "the file is not an OpenAPI 3 or JSON Schema 2020-12 file",
        "not_found" => "the file was not found on the default branch",
        other => return other.to_string(),
    }
    .to_string()
}

fn count(n: u32, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What the page says of a doc's state: never read, read at a commit, or read and since failing.
pub fn doc_state(d: &DocRow) -> String {
    let err = match (&d.error, d.failing) {
        (Some(e), true) => format!("Last read failed: {}.", read_error(&e.code)),
        _ => String::new(),
    };
    let Some(r) = &d.read else {
        // The commit ingest looked at is what a save adds the file on.
        if d.error
            .as_ref()
            .is_some_and(|e| e.code == "not_found" && e.commit.as_deref().is_some_and(is_commit))
        {
            return "Not in the repo yet. Open it to write it: saving opens a pull request that adds the file.".into();
        }
        return if err.is_empty() {
            "Not read yet. Ingest reads it from the default branch.".into()
        } else {
            err
        };
    };
    let f = &r.found;
    let mut found: Vec<String> = Vec::new();
    if f.ops > 0 {
        found.push(count(f.ops, "operation", "operations"));
    }
    if f.defs > 0 {
        found.push(count(f.defs, "definition", "definitions"));
    }
    if f.sections > 0 {
        found.push(count(f.sections, "section", "sections"));
    }
    if f.nodes > 0 {
        found.push(count(f.nodes, "bound step", "bound steps"));
    }
    if !f.covers.is_empty() {
        let d: Vec<String> = f.covers.iter().map(|n| format!("D{n}")).collect();
        found.push(format!("covers {}", d.join(", ")));
    }
    let short: String = r.commit.chars().take(7).collect();
    let head = if found.is_empty() {
        format!("Read at {short} on the default branch.")
    } else {
        format!(
            "Read at {short} on the default branch: {}.",
            found.join(", ")
        )
    };
    if err.is_empty() {
        head
    } else {
        format!("{head} {err}")
    }
}

/// Words for a save that failed, by the code the tracker wrote. A conflict keeps the draft.
pub fn save_error(code: &str) -> &'static str {
    match code {
        "conflict" => {
            "The file or its pull request moved on GitHub since you opened it, so nothing was saved. Your draft stays in this browser: bring your changes over to the newer version on GitHub, or save again once the branch is merged or deleted."
        }
        "no_access" => {
            "GitHub says your account or the KBL App cannot see this repo, so nothing was saved. Your draft stays in this browser."
        }
        "no_grant" => {
            "GitHub says your account or the KBL App may not write to this repo, so nothing was saved. Your draft stays in this browser."
        }
        "expired" => {
            "The save took too long or the tracker restarted, so nothing was saved. Your draft stays in this browser. Save again."
        }
        _ => {
            "GitHub did not take the save, so nothing was saved. Your draft stays in this browser. Save again, and ask an admin if it keeps failing."
        }
    }
}

/// One line on the doc's last save: under way, the pull request it made, or why it failed.
pub fn save_state(d: &DocRow) -> String {
    let Some(s) = &d.save else {
        return String::new();
    };
    match s.state {
        SaveState::Pending => format!("{} is saving this as a pull request.", s.by),
        SaveState::Saved => format!("Saved by {} as a pull request.", s.by),
        SaveState::Failed => format!(
            "The last save, by {}, failed: {}",
            s.by,
            save_error(s.code.as_deref().unwrap_or("refused"))
        ),
    }
}

/// Docs grouped by kind, in the order a person reads them, each group by path.
pub fn group_docs(docs: &[DocRow]) -> Vec<(DocKind, Vec<DocRow>)> {
    KIND_ORDER
        .into_iter()
        .filter_map(|kind| {
            let mut g: Vec<DocRow> = docs.iter().filter(|d| d.kind == kind).cloned().collect();
            g.sort_by(|a, b| a.path.cmp(&b.path));
            (!g.is_empty()).then_some((kind, g))
        })
        .collect()
}

/// The doc's path by number, for the sentences that name one.
pub fn doc_name(docs: &[DocRow], a: u32) -> String {
    docs.iter()
        .find(|d| d.a == a)
        .map_or_else(|| format!("artifact {a}"), |d| d.path.clone())
}

/// One line for a rel: "api/orders.yaml returns models/order.json".
pub fn rel_text(docs: &[DocRow], from: u32, to: u32, rel: RelKind) -> String {
    format!(
        "{} {} {}",
        doc_name(docs, from),
        rel.key(),
        doc_name(docs, to)
    )
}

/// One sentence for what a proposal would add.
pub fn link_text(docs: &[DocRow], l: &LinkProposal) -> String {
    match l {
        LinkProposal::Edge { item, on } => format!("{item} waits for {on}"),
        LinkProposal::ItemDoc {
            item,
            a,
            role,
            section,
        } => {
            let s = section
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| format!(" in {s}"))
                .unwrap_or_default();
            format!("{item} {} {}{s}", role.key(), doc_name(docs, *a))
        }
        LinkProposal::Doc {
            doc_kind,
            repo,
            path,
            title,
        } => format!(
            "link {path} in {repo} as {}, titled {title}",
            doc_kind.label()
        ),
        LinkProposal::DocRel { from, to, rel } => rel_text(docs, *from, *to, *rel),
        LinkProposal::ItemCode { item, repo, symbol } => {
            format!("{item} changes {symbol} in {repo}")
        }
    }
}

/// Words for why an accept would be refused now, by the fold's code.
pub fn link_refused_text(code: &str) -> String {
    match code {
        "cycle" => "Accepting it would make two items wait for each other.",
        "not_yet" => {
            "This tracker cannot accept a link to code yet: it is older than the code index."
        }
        "no_change" | "duplicate" => "It is already there.",
        "unknown_doc" => "An artifact it names is no longer linked.",
        "outside_feature" => "An item it names is no longer under this feature.",
        "limit_reached" => "A limit on this feature is reached.",
        "feature_item" => "It names the feature itself, not one of its items.",
        "feature_closed" => "This feature is closed.",
        "bad_path" => "Its path is not one the tracker takes.",
        "too_long" => "One of its fields is too long.",
        other => return format!("The tracker would refuse it ({}).", plain(other)),
    }
    .to_string()
}

/// Where a proposal stands, in words; "" for an open one.
pub fn link_state_text(s: &LinkState) -> String {
    match s {
        LinkState::Open => String::new(),
        LinkState::Accepted { by } => format!("Accepted by {by}."),
        LinkState::Rejected { by } => format!("Rejected by {by}."),
        LinkState::Confirmed => "Confirmed: the artifacts already make this dependency.".into(),
    }
}

/// The queue as the page shows it: open proposals first, oldest first, then the decided ones,
/// newest first.
pub fn link_queue(proposals: &[LinkRow]) -> Vec<LinkRow> {
    let mut open: Vec<LinkRow> = proposals
        .iter()
        .filter(|l| l.state == LinkState::Open)
        .cloned()
        .collect();
    open.sort_by_key(|l| l.q);
    let mut done: Vec<LinkRow> = proposals
        .iter()
        .filter(|l| l.state != LinkState::Open)
        .cloned()
        .collect();
    done.sort_by_key(|l| std::cmp::Reverse(l.q));
    open.extend(done);
    open
}

/// What the page's own fold says of the queue, for knowing when to read the tracker again: an
/// agent proposes while the tab is open, and the page's fold sees it first.
pub fn links_stamp(links: &[LinkRow]) -> String {
    links
        .iter()
        .map(|l| format!("{}:{}", l.q, l.state.key()))
        .collect::<Vec<_>>()
        .join(",")
}

/// The fold's cap on a reject's reason, in bytes.
pub const LINK_REJECT_MAX: usize = 1024;

pub fn link_reject_problem(reason: &str) -> String {
    let r = reason.trim();
    if r.is_empty() {
        return "Say why, so the agent and the next person know.".into();
    }
    if r.len() > LINK_REJECT_MAX {
        return format!("A reason holds at most {LINK_REJECT_MAX} bytes.");
    }
    String::new()
}

/// The status line over the list: how many artifacts and relations.
pub fn docs_summary(p: &DocsPage) -> String {
    let n = p.docs.len() as u32;
    let r = (p.rels.len() + p.derived_rels.len()) as u32;
    format!(
        "{}, {}.",
        count(n, "artifact", "artifacts"),
        count(r, "relation", "relations")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

    fn page_json() -> Value {
        json!({
            "feature": "f1",
            "closed": false,
            "docs": [
                {"a": 2, "kind": "api", "repo": "o/r", "path": "api/orders.yaml", "title": "Orders", "by": "ana",
                 "read": {"commit": HEAD, "digest": "x", "bytes": 10, "found": {"ops": 3, "defs": 0, "refs": 1, "sections": 0, "covers": [], "nodes": 0}},
                 "error": null, "failing": false,
                 "save": {"request": 4, "by": "ana", "mode": "new_pr", "base": HEAD, "state": "failed", "code": "conflict"},
                 "pr": {"request": 3, "by": "ana", "pr": "https://github.com/o/r/pull/9", "head": HEAD}},
                {"a": 1, "kind": "spec", "repo": "o/r", "path": "docs/spec.md", "title": "Spec \u{202e}x", "by": "ana",
                 "read": null, "error": {"code": "not_found", "at": 1}, "failing": true,
                 "pr": {"request": 1, "by": "ana", "pr": "javascript:alert(1)", "head": HEAD}},
                {"a": 3, "kind": "poster", "repo": "o/r", "path": "x.png"}
            ],
            "rels": [{"l": 1, "from": 2, "to": 1, "rel": "references", "by": "ana"}, {"l": 2, "from": 1, "to": 2, "rel": "nope", "by": "ana"}],
            "derived_rels": [{"from": 2, "to": 1, "rel": "covers"}],
            "item_links": [{"item": "t1", "title": null, "a": 2, "role": "changes", "section": "Orders", "by": "ana"}],
            "items": [{"id": "t1", "title": "One"}, {"id": "t2", "title": "Two"}],
            "edges": [{"kind": "hard", "item": "t2", "on": "t1", "by": "ana", "why": "needs it"}],
            "proposals": [
                {"q": 1, "link": {"what": "edge", "item": "t2", "on": "t1"}, "reason": "r", "docs": [2], "by": "agent", "item": "a1", "attempt": 1, "state": {"state": "accepted", "by": "ana", "at": 5}},
                {"q": 3, "link": {"what": "doc_rel", "from": 2, "to": 1, "rel": "uses"}, "reason": "r", "docs": [], "by": "agent", "item": "a1", "attempt": 1, "state": {"state": "open"}, "refused": "cycle"},
                {"q": 2, "link": {"what": "item_doc", "item": "t1", "a": 1, "role": "reads"}, "reason": "r", "by": "agent", "item": "a1", "attempt": 1, "state": {"state": "open"}},
                {"q": 4, "link": {"what": "mystery"}, "reason": "r", "by": "agent", "item": "a1", "attempt": 1, "state": {"state": "open"}}
            ],
            "analysis": null,
            "viewer": {"role": "triager", "link": true, "wire": true, "save": false, "save_off": "not_configured", "decide_links": true, "analysis": true}
        })
    }

    #[test]
    fn the_read_keeps_what_this_build_knows_and_makes_text_plain() {
        let p = parse_docs(&page_json()).unwrap();
        assert_eq!(p.docs.len(), 2, "an unknown kind is left out");
        assert_eq!(p.rels.len(), 1, "an unknown relation is left out");
        assert_eq!(p.proposals.len(), 3, "an unknown proposal is left out");
        let spec = p.docs.iter().find(|d| d.a == 1).unwrap();
        assert!(!spec.title.contains('\u{202e}'));
        assert_eq!(spec.pr, None, "only an https pull request is a link");
        let api = p.docs.iter().find(|d| d.a == 2).unwrap();
        assert_eq!(api.pr.as_ref().unwrap().pr, "https://github.com/o/r/pull/9");
        assert!(parse_docs(&json!({"feature": "f1", "docs": []})).is_none());
    }

    #[test]
    fn a_docs_state_says_what_was_read_or_why_not() {
        let p = parse_docs(&page_json()).unwrap();
        let api = p.docs.iter().find(|d| d.a == 2).unwrap();
        assert_eq!(
            doc_state(api),
            "Read at 0123456 on the default branch: 3 operations."
        );
        let spec = p.docs.iter().find(|d| d.a == 1).unwrap();
        assert_eq!(
            doc_state(spec),
            "Last read failed: the file was not found on the default branch."
        );
        let mut new = spec.clone();
        new.error.as_mut().unwrap().commit = Some("a".repeat(40));
        assert!(doc_state(&new).starts_with("Not in the repo yet."));
        assert!(save_state(api).starts_with("The last save, by ana, failed: The file or its"));
        assert_eq!(docs_summary(&p), "2 artifacts, 2 relations.");
    }

    #[test]
    fn the_queue_puts_open_proposals_first_and_says_why_accept_is_off() {
        let p = parse_docs(&page_json()).unwrap();
        let q: Vec<u32> = link_queue(&p.proposals).iter().map(|l| l.q).collect();
        assert_eq!(q, [2, 3, 1]);
        let c = DocsContext {
            signed_in: true,
            checking: false,
            page: Some(&p),
        };
        let three = p.proposals.iter().find(|l| l.q == 3).unwrap();
        let (accept, reject) = link_controls(c, three);
        assert_eq!(
            accept.reason,
            "Accepting it would make two items wait for each other."
        );
        assert!(reject.enabled);
        let one = p.proposals.iter().find(|l| l.q == 1).unwrap();
        assert_eq!(link_controls(c, one).0.reason, R_DECIDED);
        assert_eq!(
            link_text(&p.docs, &three.link),
            "api/orders.yaml uses docs/spec.md"
        );
        assert_eq!(links_stamp(&p.proposals), "1:accepted,3:open,2:open");
    }

    #[test]
    fn controls_go_by_sign_in_then_the_read_then_the_viewer() {
        let mut p = parse_docs(&page_json()).unwrap();
        let none = DocsContext {
            signed_in: false,
            checking: false,
            page: Some(&p),
        };
        assert_eq!(doc_controls(none).0.reason, SIGNED_OUT);
        let checking = DocsContext {
            signed_in: true,
            checking: true,
            page: None,
        };
        assert_eq!(doc_controls(checking).1.reason, CHECKING);
        assert!(
            analysis_control(DocsContext {
                signed_in: true,
                checking: false,
                page: Some(&p)
            })
            .enabled
        );
        p.viewer.link = false;
        p.analysis = Some("a9".into());
        let c = DocsContext {
            signed_in: true,
            checking: false,
            page: Some(&p),
        };
        assert_eq!(doc_controls(c).0.reason, R_LINK);
        assert!(doc_controls(c).1.enabled);
        assert!(analysis_control(c).reason.contains("(a9)"));
        p.closed = true;
        let c = DocsContext {
            signed_in: true,
            checking: false,
            page: Some(&p),
        };
        assert_eq!(doc_controls(c).1.reason, R_CLOSED);
    }

    #[test]
    fn forms_refuse_what_the_fold_would() {
        assert_eq!(path_problem("docs/a.md"), "");
        assert!(path_problem("/docs/a.md").contains("no leading slash"));
        assert!(path_problem("docs/../a.md").contains(".."));
        assert!(path_problem("docs\\a.md").contains("backslash"));
        assert!(repo_problem("o r").contains("no spaces"));
        assert!(title_problem(&"x".repeat(121)).contains("120 bytes"));
        assert_eq!(kind_for("flows/checkout.mmd"), DocKind::Flow);
        assert_eq!(kind_for("schemas/order.schema.json"), DocKind::Model);
        assert_eq!(kind_for("models/order.yaml"), DocKind::Model);
        assert_eq!(kind_for("openapi.yaml"), DocKind::Api);
        assert_eq!(kind_for("docs/design/retention.md"), DocKind::Spec);
        assert!(link_reject_problem(" ").starts_with("Say why"));
    }

    #[test]
    fn the_built_in_logs_artifacts_page_reads_whole() {
        let all: Value = serde_json::from_str(include_str!("../../fixtures/docs.json")).unwrap();
        let p = parse_docs(&all["f-views"]).unwrap();
        assert_eq!(p.docs.len(), 4);
        assert_eq!(p.proposals.len(), 3);
        assert_eq!(p.edges.len(), 2);
        assert_eq!(group_docs(&p.docs).len(), 4);
        assert!(p.docs.iter().any(|d| d.failing && d.pr.is_none()));
        // The code part: a repo whose graph is in force and one CI has written none for.
        assert_eq!(p.code.repos.len(), 2);
        assert_eq!(p.code.links.len(), 6);
        assert_eq!(p.code.overlaps.len(), 1);
        assert!(p.viewer.code_link && p.viewer.code_search);
        let slice = serde_json::json!({ "slice": all["f-views"]["code_slice"]["GetFelix/KBL"] });
        let v = super::super::code::slice_of(&slice).expect("the core places the built-in slice");
        assert_eq!((v.nodes.len(), v.edges.len(), v.paths.len()), (6, 5, 2));
    }

    #[test]
    fn requests_carry_only_what_the_route_takes() {
        let r = item_doc_request("f1", "t1", 2, DocRole::Reads, "  ");
        assert_eq!(r.path, "/v1/work/features/docs/items");
        assert_eq!(r.body.get("section"), None);
        let e = edge_request("f1", EdgeAct::Add, "t2", "t1", " because ");
        assert_eq!(e.path, "/v1/work/features/edges/add");
        assert_eq!(e.body["why"], "because");
        let d = edge_request("f1", EdgeAct::Dismiss, "t2", "t1", "ignored");
        assert_eq!(d.body.get("why"), None);
        let l = link_request("f1", DocKind::Model, " o/r ", " m.json ", " M ");
        assert_eq!(l.body["doc_kind"], "model");
        assert_eq!(l.body["repo"], "o/r");
    }
}
