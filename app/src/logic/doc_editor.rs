//! What the artifact editor decides without a page (`dashboard/src/doc-editor.ts`,
//! docs/design/spec-editor.md#the-editor): who may edit and save, the bounds on the text, the
//! problems list, the draft kept on this device, and the words for a save. The text goes to
//! the tracker only when the person saves; until then, and after, the draft lives in this
//! browser's storage, so closing the tab does not lose it. Signing out removes every draft.

use serde_json::{Value, json};

use super::feature_docs::{
    DocKind, DocRow, DocsContext, PrState, SaveState, is_commit, save_error,
};
use super::features::{Control, Request};
use super::markdown::{code_point, is_hidden};

/// The save bound of the design: 256 KiB of UTF-8, the same as a spec copy.
pub const EDIT_MAX_BYTES: usize = 256 * 1024;
/// More problems than this are summarized, so one bad file cannot fill the page.
pub const MAX_PROBLEMS: usize = 50;

/// Spec, design and component files are Markdown.
pub fn is_markdown(kind: DocKind) -> bool {
    matches!(kind, DocKind::Spec | DocKind::Design | DocKind::Component)
}

/// A Markdown file previews as a page and a flow as its steps in list form. A model and an
/// API preview with their forms.
pub fn has_preview(kind: DocKind) -> bool {
    is_markdown(kind) || matches!(kind, DocKind::Flow | DocKind::Model | DocKind::Api)
}

/// A model and an API have a form; other kinds are edited as text.
pub fn has_form(kind: DocKind) -> bool {
    matches!(kind, DocKind::Model | DocKind::Api)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Text,
    Form,
    Preview,
}

/// The mode after `now` when the mode key is pressed: text, then the form where there is one,
/// then the preview where there is one.
pub fn next_mode(now: Mode, kind: DocKind) -> Mode {
    let mut order = vec![Mode::Text];
    if has_form(kind) {
        order.push(Mode::Form);
    }
    if has_preview(kind) {
        order.push(Mode::Preview);
    }
    let i = order.iter().position(|m| *m == now).unwrap_or(0);
    order[(i + 1) % order.len()]
}

pub const R_READ_ONLY: &str = "Only a triager or above can edit and save an artifact.";
pub const R_NO_BASE: &str = "Ingest has not read this artifact yet, so there is no commit to base a pull request on. Your draft stays in this browser.";
pub const R_EMPTY: &str =
    "The text is empty. Open a copy of the file first: saving an empty text would empty the file.";
pub const R_TOO_LARGE: &str = "The text is over 256 KiB, the most a save holds.";
pub const R_PENDING: &str =
    "A save of this artifact is under way. Wait for it to end, then save again.";
/// Saving goes to GitHub and back, which the phone app cannot follow yet.
pub const R_APP: &str = "Saving as a pull request goes to GitHub and back, which the phone app cannot follow yet, so it works in the browser and the desktop app for now. Your draft stays on this device.";

/// Why Save is off, by the tracker's `save_off`.
pub fn save_off_text(code: &str) -> &'static str {
    match code {
        "not_github" => {
            "Only an artifact of a feature in a GitHub repo can be saved as a pull request. Your draft stays in this browser."
        }
        "triager_required" => "Only a triager or above can save as a pull request.",
        "feature_closed" => "This feature is closed.",
        _ => {
            "Saving as a pull request is not set up on this tracker. Your draft stays in this browser."
        }
    }
}

/// Whether this person may change the text, and whether the tracker would take a save from
/// them at all. `saves` is false in a build that cannot follow a save to GitHub and back: the
/// phone app, for now.
pub fn editor_controls(c: DocsContext, saves: bool) -> (Control, Control) {
    let p = match c.gate() {
        Err(no) => return (no.clone(), no),
        Ok(p) => p,
    };
    if !p.viewer.wire {
        return (Control::no(R_READ_ONLY), Control::no(R_READ_ONLY));
    }
    let save = if !p.viewer.save {
        Control::no(save_off_text(&p.viewer.save_off))
    } else if !saves {
        Control::no(R_APP)
    } else {
        Control::on()
    };
    (Control::on(), save)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavePlan {
    /// `new_pr` or `update_pr`.
    pub mode: &'static str,
    pub base: String,
}

/// What a save would do: add to this person's own pull request, or open a new one on the
/// commit ingest last read. A save that failed on a conflict after the pull request starts a
/// new one, and so does a save after the pull request merged or closed. None when there is no
/// commit to base it on.
pub fn save_plan(d: &DocRow, person: &str) -> Option<SavePlan> {
    let conflicted = d.save.as_ref().is_some_and(|s| {
        s.state == SaveState::Failed
            && s.code.as_deref() == Some("conflict")
            && d.pr.as_ref().is_none_or(|p| s.request > p.request)
    });
    if let Some(pr) = &d.pr
        && pr.by == person
        && pr.open()
        && !conflicted
    {
        return Some(SavePlan {
            mode: "update_pr",
            base: pr.head.clone(),
        });
    }
    let base = match d.read.as_ref().filter(|r| is_commit(&r.commit)) {
        Some(read) => read.commit.clone(),
        None => new_file_base(d)?.to_string(),
    };
    Some(SavePlan {
        mode: "new_pr",
        base,
    })
}

/// The commit ingest looked for the file at and did not find it, when nothing has been read:
/// the file is not in the repo yet. A save based on it opens the pull request that adds the
/// file. None when ingest has read the file, has not looked yet, or failed for another reason.
pub fn new_file_base(d: &DocRow) -> Option<&str> {
    if d.read.is_some() {
        return None;
    }
    let e = d.error.as_ref().filter(|e| e.code == "not_found")?;
    e.commit.as_deref().filter(|c| is_commit(c))
}

/// The text a new spec file starts from: a heading with the feature's title and the sections a
/// spec usually has. It states no requirement, so it is ready to publish as it stands; the
/// comment in Requirements says how a requirement names its proof.
pub fn spec_template(title: &str) -> String {
    let t = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let t = if t.is_empty() {
        "New feature"
    } else {
        t.as_str()
    };
    format!(
        "# {t}

What this feature is for, in a paragraph: who it serves and what changes for them.

## Goals

- What it achieves, one line each.

## Non-goals

- What it leaves out on purpose.

## Requirements

<!-- Write each requirement as a line with MUST, SHALL or REQUIRED in capitals, and name what shows it holds in a kbl marker on the line under its heading: a check (kbl: check:dev/check-it.mjs) or one of the feature's holdout scenarios (kbl: scenario:\"Its name\"). The spec publishes once every section that states a requirement names a proof. -->

## Design

How it works: the parts that change, the data they keep and how it flows between them.

## Open questions

- What is not settled yet.
"
    )
}

/// Where a save comes back to: the web page's own path, or, for an app, nowhere, since the
/// app reads the outcome from the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveBack<'a> {
    Page(&'a str),
    App,
}

/// The save request: the text goes to the tracker, which keeps it in memory until GitHub
/// sends the browser back. A page's save comes back to `back`; an app's asks for a one-time
/// start link to open in the system browser.
pub fn save_request(
    feature: &str,
    d: &DocRow,
    person: &str,
    text: &str,
    back: SaveBack,
) -> Option<Request> {
    let plan = save_plan(d, person)?;
    let mut body = json!({
        "feature": feature,
        "doc": d.a,
        "base": plan.base,
        "text": text,
        "mode": plan.mode,
    });
    match back {
        SaveBack::Page(path) => body["return"] = json!(path),
        SaveBack::App => body["app"] = json!(true),
    }
    Some(Request {
        path: "/v1/work/features/docs/save".into(),
        body,
    })
}

/// Whether Save can act on this doc and text now, with the sentence that says why not. The
/// route decides again.
pub fn save_control(c: DocsContext, saves: bool, d: &DocRow, person: &str, text: &str) -> Control {
    let (edit, save) = editor_controls(c, saves);
    if !edit.enabled {
        return edit;
    }
    if !save.enabled {
        return save;
    }
    if d.save
        .as_ref()
        .is_some_and(|s| s.state == SaveState::Pending)
    {
        return Control::no(R_PENDING);
    }
    if save_plan(d, person).is_none() {
        return Control::no(R_NO_BASE);
    }
    if text.trim().is_empty() {
        return Control::no(R_EMPTY);
    }
    if text.len() > EDIT_MAX_BYTES {
        return Control::no(R_TOO_LARGE);
    }
    Control::on()
}

/// The commit the editor opened: the doc as ingest last read it, or `none`.
pub fn base_of(d: &DocRow) -> String {
    match (&d.read, new_file_base(d)) {
        (Some(r), _) => r.commit.clone(),
        (None, Some(c)) => c.to_string(),
        (None, None) => "none".into(),
    }
}

/// The request for the text ingest stored of the doc at its newest read, or none when ingest
/// has not read it: there is no published text to start from.
pub fn text_request(feature: &str, d: &DocRow) -> Option<Request> {
    d.read.as_ref()?;
    Some(Request {
        path: "/v1/work/features/docs/text".into(),
        body: json!({ "feature": feature, "doc": d.a }),
    })
}

/// The published text from the tracker's answer, when it is the text at the commit the editor
/// is based on and within what the editor holds. A newer read since the page loaded is not
/// taken: a save is based on the page's commit, and its text must be that commit's.
pub fn published_text(body: &Value, d: &DocRow) -> Result<String, &'static str> {
    let base = d.read.as_ref().map(|r| r.commit.as_str());
    let (Some(commit), Some(text)) = (body["commit"].as_str(), body["text"].as_str()) else {
        return Err(T_NO_COPY);
    };
    if Some(commit) != base {
        return Err(T_MOVED);
    }
    if text.len() > EDIT_MAX_BYTES {
        return Err(R_TOO_LARGE);
    }
    Ok(text.to_string())
}

/// Why the published text could not be opened, by the tracker's refusal.
pub fn text_refusal(why: &str) -> &'static str {
    match why {
        "not_read" => T_NOT_READ,
        "no_copy" => T_NO_COPY,
        _ => T_FAILED,
    }
}

pub const T_NOT_READ: &str = "Ingest has not read this artifact yet, so there is no published text to start from. Open a copy from your computer instead.";
pub const T_NO_COPY: &str = "KBL has no copy of the published text yet; ingest keeps one the next time the repo moves. Open a copy from your computer meanwhile.";
pub const T_MOVED: &str = "The repo moved since this page loaded. Go back to the artifacts and open the editor again to start from the newer text.";
pub const T_FAILED: &str =
    "The published text could not be read. Open a copy from your computer instead.";

/// The line saying the editor opened the published text at `commit`.
pub fn opened_published(commit: &str) -> String {
    format!("Opened from the published text at {}.", short(commit))
}

fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// One line saying which version the buffer is based on.
pub fn opened_at(d: &DocRow) -> String {
    match &d.read {
        Some(r) => format!(
            "Based on {}, the default branch when it was last read.",
            short(&r.commit)
        ),
        None => match new_file_base(d) {
            Some(c) => format!(
                "Not in the repo yet: ingest looked for it at {} on the default branch. Saving opens a pull request that adds the file.",
                short(c)
            ),
            None => "Ingest has not read this artifact yet, so there is no published version to base the text on.".into(),
        },
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Problem {
    /// 1-based; 0 for a problem of the whole file.
    pub line: usize,
    pub message: String,
    /// The repo path of a file the text names that is not linked to the feature.
    pub link: Option<String>,
}

/// The 1-based line a byte offset falls on.
pub fn line_of(text: &str, offset: usize) -> usize {
    1 + text.as_bytes()[..offset.min(text.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

/// The byte offset where a 1-based line starts, clamped to the text.
pub fn offset_of_line(text: &str, line: usize) -> usize {
    if line <= 1 {
        return 0;
    }
    text.match_indices('\n')
        .nth(line - 2)
        .map_or(text.len(), |(i, _)| i + 1)
}

/// The UTF-16 offset of byte offset `at`, which a browser's text box counts in.
pub fn utf16_at(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].encode_utf16().count()
}

/// What is wrong with the text as a file of this kind. Only what can be said for certain:
/// this is not a full validator.
pub fn find_problems(text: &str, kind: DocKind, path: &str) -> Vec<Problem> {
    let mut out = Vec::new();
    let size = text.len();
    if size > EDIT_MAX_BYTES {
        out.push(Problem {
            link: None,
            line: 0,
            message: format!(
                "The text is {} KiB. A save holds at most {} KiB.",
                size.div_ceil(1024),
                EDIT_MAX_BYTES / 1024
            ),
        });
    }
    let mut line = 1;
    for c in text.chars() {
        if c == '\n' {
            line += 1;
        } else if is_hidden(c) && out.len() < MAX_PROBLEMS {
            out.push(Problem {
 link: None,
                line,
                message: format!(
                    "Hidden character {}. It changes how the text reads without showing. Delete it unless it belongs.",
                    code_point(c)
                ),
            });
        }
    }
    let json_file = path.to_ascii_lowercase().ends_with(".json");
    if json_file
        && matches!(kind, DocKind::Api | DocKind::Model)
        && !text.trim().is_empty()
        && let Err(e) = serde_json::from_str::<Value>(text)
    {
        let why: String = e.to_string().chars().take(160).collect();
        out.push(Problem {
            link: None,
            line: e.line(),
            message: format!("This is not valid JSON: {why}"),
        });
    }
    out.truncate(MAX_PROBLEMS);
    out
}

/// The problem after `line`, wrapping to the first. None when no problem has a line.
pub fn next_problem(problems: &[Problem], line: usize) -> Option<&Problem> {
    let mut lined = problems.iter().filter(|p| p.line > 0);
    let first = lined.clone().next();
    lined.find(|p| p.line > line).or(first)
}

/// "No problems", "1 problem" or "3 problems".
pub fn problem_count(n: usize) -> String {
    match n {
        0 => "No problems".into(),
        1 => "1 problem".into(),
        n => format!("{n} problems"),
    }
}

/// Text read from a file the person picked: UTF-8 only, within the bound, no NUL.
pub fn decode_file(bytes: &[u8]) -> Result<String, &'static str> {
    if bytes.len() > EDIT_MAX_BYTES {
        return Err("That file is over 256 KiB, the most an artifact holds here.");
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "That file is not UTF-8 text.")?;
    if text.contains('\0') {
        return Err("That file is not text.");
    }
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text).to_string())
}

/// The part of storage the drafts use, so a test needs no browser.
pub trait DraftStore {
    fn get(&self, key: &str) -> Option<String>;
    /// False when the store would not keep it.
    fn set(&mut self, key: &str, value: &str) -> bool;
    fn remove(&mut self, key: &str);
    fn keys(&self) -> Vec<String>;
}

pub const DRAFT_PREFIX: &str = "kbl-draft:";

/// A draft belongs to a tracker, a feature, a person, an artifact and the commit it was based
/// on. Artifact numbers restart in every feature, so the feature is part of the key. The same
/// key as the TypeScript page, so a draft started there opens here.
pub fn draft_key(origin: &str, feature: &str, person: &str, doc: u32, base: &str) -> String {
    format!(
        "{DRAFT_PREFIX}{}",
        json!([origin, feature, person, doc, base])
    )
}

pub fn load_draft(store: &impl DraftStore, key: &str) -> Option<String> {
    store.get(key).filter(|v| v.len() <= EDIT_MAX_BYTES)
}

/// Keeps the draft, or removes it when the text is back to what it was. False when it was
/// not kept: a text over the bound leaves the last good draft as it was.
pub fn keep_draft(store: &mut impl DraftStore, key: &str, text: &str, original: &str) -> bool {
    if text == original {
        store.remove(key);
        return true;
    }
    text.len() <= EDIT_MAX_BYTES && store.set(key, text)
}

/// Keeps the text as the draft whatever it is, before the browser leaves for GitHub, so it is
/// here when it comes back.
pub fn hold_draft(store: &mut impl DraftStore, key: &str, text: &str) -> bool {
    text.len() <= EDIT_MAX_BYTES && store.set(key, text)
}

/// Removes every kept draft, for sign-out.
pub fn clear_drafts(store: &mut impl DraftStore) {
    for k in store.keys() {
        if k.starts_with(DRAFT_PREFIX) {
            store.remove(&k);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OlderDraft {
    pub key: String,
    pub base: String,
    pub text: String,
}

/// Drafts kept for the same tracker, feature, person and artifact but another base commit:
/// kept before the file moved on. They are not restored on their own, since saving one would
/// replace the file with text based on an older commit and undo what changed since.
pub fn other_drafts(
    store: &impl DraftStore,
    origin: &str,
    feature: &str,
    person: &str,
    doc: u32,
    base: &str,
) -> Vec<OlderDraft> {
    let mut out = Vec::new();
    for k in store.keys() {
        let Some(rest) = k.strip_prefix(DRAFT_PREFIX) else {
            continue;
        };
        let Ok(Value::Array(parts)) = serde_json::from_str::<Value>(rest) else {
            continue;
        };
        let [o, f, p, a, b] = parts.as_slice() else {
            continue;
        };
        let Some(b) = b.as_str() else {
            continue;
        };
        if o.as_str() != Some(origin)
            || f.as_str() != Some(feature)
            || p.as_str() != Some(person)
            || a.as_u64() != Some(u64::from(doc))
            || b == base
        {
            continue;
        }
        if let Some(text) = load_draft(store, &k) {
            out.push(OlderDraft {
                key: k.clone(),
                base: b.into(),
                text,
            });
        }
    }
    out
}

/// The address the tracker answered to approve a save at GitHub, or None for one the page
/// will not open.
pub fn authorize_url(body: &Value) -> Option<String> {
    let raw = body.get("authorize_url")?.as_str()?;
    let ok = (raw.starts_with("https://") || raw.starts_with("http://"))
        && !raw.chars().any(|c| c.is_whitespace() || c.is_control());
    ok.then(|| raw.to_string())
}

/// Where an app's start link points on the tracker.
pub const START_PATH: &str = "/v1/docs/save/start";
/// How long a save may wait for GitHub, by the tracker's own limit: past it the tracker has
/// dropped the text, so nothing more can come of it.
pub const SAVE_WAIT_MS: f64 = 600_000.0;

/// An app's save once the tracker has kept the text: the link to open in the system browser,
/// the digest of the text that the log's save will carry, and the newest save of the doc the
/// app knew of when it asked, so an older save of the same text is not taken for this one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppSave {
    pub start_url: String,
    pub digest: String,
    pub after: u64,
}

/// Reads the tracker's answer to an app's save. None for a start link that is not the
/// tracker's start path over http(s), or a digest that is not an artifact id.
pub fn app_save(body: &Value, d: &DocRow) -> Option<AppSave> {
    let url = body.get("start_url")?.as_str()?;
    let digest = body.get("digest")?.as_str()?;
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    // The tracker's public address may carry a path of its own before the start path.
    let (before, ticket) = rest.split_once("?ticket=")?;
    let (host, _) = before.split_once('/')?;
    let tidy = |s: &str| !s.chars().any(|c| c.is_whitespace() || c.is_control());
    let start = before.ends_with(START_PATH)
        && !ticket.is_empty()
        && ticket
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let id = digest.len() == 45
        && digest.strip_prefix("b-").is_some_and(|h| {
            h.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        });
    (!host.is_empty() && !host.contains('@') && tidy(url) && start && id).then(|| AppSave {
        start_url: url.to_string(),
        digest: digest.to_string(),
        after: d.save.as_ref().map_or(0, |s| s.request),
    })
}

/// Where an app's save stands by the doc's row in the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppSaveState {
    /// Nothing in the log yet: the browser has not come back from GitHub.
    Waiting,
    /// GitHub let the save run, and the tracker is writing the pull request.
    Running,
    Saved,
    Failed(Option<String>),
}

/// This save's row, by its digest and a request number newer than the one known when it was
/// asked.
pub fn app_save_state(d: &DocRow, s: &AppSave) -> AppSaveState {
    match d
        .save
        .as_ref()
        .filter(|v| v.request > s.after && v.digest.as_deref() == Some(s.digest.as_str()))
    {
        None => AppSaveState::Waiting,
        Some(v) => match v.state {
            SaveState::Pending => AppSaveState::Running,
            SaveState::Saved => AppSaveState::Saved,
            SaveState::Failed => AppSaveState::Failed(v.code.clone()),
        },
    }
}

/// What the editor says of an app's save as it stands, and whether that is a failure.
pub fn app_save_words(state: &AppSaveState) -> (String, bool) {
    match state {
        AppSaveState::Waiting => (
            "Approve the save on GitHub in the browser that opened. KBL follows it here. Your draft stays on this device.".into(),
            false,
        ),
        AppSaveState::Running => (
            "GitHub let the save through. The tracker is making the pull request.".into(),
            false,
        ),
        AppSaveState::Saved => (SAVED.into(), false),
        AppSaveState::Failed(code) => (save_error(code.as_deref().unwrap_or("refused")).into(), true),
    }
}

/// Said when no save came back within the tracker's wait.
pub const APP_SAVE_EXPIRED: &str = "No save came back from GitHub within ten minutes, so nothing was saved. Your draft stays on this device. Save again to start over.";

const SAVED: &str = "Saved as a pull request. The artifact shows its link; ingest reads the file again once it merges.";

/// Words for a save the tracker refused before the browser left, by its `why`; None for one
/// with no words of its own.
pub fn save_refusal(why: &str) -> Option<&'static str> {
    Some(match why {
        "rate_limited" => {
            "You saved this a moment ago, or many times this hour. Wait a little and save again. Your draft stays in this browser."
        }
        "save_busy" => {
            "Too many saves are waiting on GitHub. Save again in a few minutes. Your draft stays in this browser."
        }
        "save_off" => save_off_text("not_configured"),
        "not_github" | "triager_required" | "feature_closed" => save_off_text(why),
        "conflict" => {
            "The pull request moved since this page read it. Reload the page and save again. Your draft stays in this browser."
        }
        "not_your_pull_request" => {
            "This artifact was last saved to someone else’s pull request. Reload the page and save again as a new one. Your draft stays in this browser."
        }
        "no_pull_request" => {
            "There is no pull request to add to yet. Reload the page and save again. Your draft stays in this browser."
        }
        "unknown_doc" => "That artifact is no longer linked. Your draft stays in this browser.",
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelKind {
    Draft,
    Pending,
    Pr,
    Merged,
    Closed,
    Published,
    None,
}

impl LabelKind {
    pub fn key(self) -> &'static str {
        match self {
            LabelKind::Draft => "draft",
            LabelKind::Pending => "pending",
            LabelKind::Pr => "pr",
            LabelKind::Merged => "merged",
            LabelKind::Closed => "closed",
            LabelKind::Published => "published",
            LabelKind::None => "none",
        }
    }
}

/// Where the text stands, in labels a person can tell apart: changes only here, a save under
/// way, a pull request that holds the text, one that merged before ingest read the default
/// branch again, one closed without merging, and the commit ingest last read. A pull request
/// is not the default branch: until it merges, the published commit is unchanged.
pub fn save_label(d: &DocRow, dirty: bool) -> (LabelKind, String, String) {
    if let Some(s) = d.save.as_ref().filter(|s| s.state == SaveState::Pending) {
        return (
            LabelKind::Pending,
            "Save pending".into(),
            format!(
                "{} is saving this as a pull request; it is not on GitHub until the save ends.",
                s.by
            ),
        );
    }
    if dirty {
        return (
            LabelKind::Draft,
            "Draft in this browser".into(),
            "Your changes are only here: not in the tracker, not on GitHub.".into(),
        );
    }
    if let Some(pr) = &d.pr {
        match pr.phase {
            Some(PrState::Merged) if !pr.merge_read(d.read.as_ref()) => {
                return (
                    LabelKind::Merged,
                    "PR merged".into(),
                    format!(
                        "{}'s pull request merged. The published text changes when ingest reads the default branch again.",
                        pr.by
                    ),
                );
            }
            Some(PrState::Closed) => {
                return (
                    LabelKind::Closed,
                    "PR closed".into(),
                    format!(
                        "{}'s pull request closed without merging, so the published text is unchanged. Saving opens a new one.",
                        pr.by
                    ),
                );
            }
            _ => {}
        }
    }
    if let Some(pr) = d.pr.as_ref().filter(|p| p.open())
        && d.read.as_ref().is_none_or(|r| pr.head != r.commit)
    {
        return (
            LabelKind::Pr,
            "PR open".into(),
            format!(
                "Saved to a pull request by {}. The default branch keeps the published text until it merges.",
                pr.by
            ),
        );
    }
    match &d.read {
        Some(r) => (
            LabelKind::Published,
            format!("Published at {}", short(&r.commit)),
            match &d.pr {
                Some(pr) if pr.phase == Some(PrState::Merged) && d.kind == DocKind::Spec => {
                    format!(
                        "{}'s pull request merged and ingest has read it. Until it is published, Publish in the Spec section starts on {}.",
                        pr.by,
                        short(&r.commit)
                    )
                }
                Some(pr) if pr.phase == Some(PrState::Merged) => format!(
                    "{}'s pull request merged. The default branch as ingest last read it.",
                    pr.by
                ),
                _ => "The default branch as ingest last read it.".into(),
            },
        ),
        None => (
            LabelKind::None,
            "Not read yet".into(),
            "Ingest has not read this artifact, so nothing is published.".into(),
        ),
    }
}

fn repo_name(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let ok = |s: Option<&str>| {
        s.is_some_and(|s| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
        })
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

/// GitHub's comparison of the repo between two commits, or None when either is not a full
/// commit or the repo is not owner/name.
pub fn compare_url(repo: &str, from: &str, to: &str) -> Option<String> {
    (is_commit(from) && is_commit(to) && from != to && repo_name(repo))
        .then(|| format!("https://github.com/{repo}/compare/{from}...{to}"))
}

/// The save's result that the tracker puts on the address when GitHub sends the browser back:
/// the words, whether it failed, and the address without it. Read once and dropped.
pub fn take_save_result(search: &str) -> Option<(String, bool, String)> {
    let q = search.trim_start_matches('?');
    let mut saved = false;
    let mut code = None;
    let mut rest = Vec::new();
    for pair in q.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match k {
            "saved" => saved = true,
            "save_error" => code = Some(v.to_string()),
            _ => rest.push(pair),
        }
    }
    if !saved && code.is_none() {
        return None;
    }
    let rest = if rest.is_empty() {
        String::new()
    } else {
        format!("?{}", rest.join("&"))
    };
    Some(match code {
        Some(c) => (save_error(&c).into(), true, rest),
        None => (SAVED.into(), false, rest),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::feature_docs::{DocPr, DocRead, DocSave, DocsPage};
    use std::collections::BTreeMap;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[derive(Default)]
    struct Mem(BTreeMap<String, String>);
    impl DraftStore for Mem {
        fn get(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set(&mut self, key: &str, value: &str) -> bool {
            self.0.insert(key.into(), value.into());
            true
        }
        fn remove(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn keys(&self) -> Vec<String> {
            self.0.keys().cloned().collect()
        }
    }

    fn doc() -> DocRow {
        DocRow {
            a: 1,
            kind: DocKind::Spec,
            repo: "GetFelix/KBL".into(),
            path: "docs/a.md".into(),
            title: "A".into(),
            read: Some(DocRead {
                commit: A.into(),
                found: Default::default(),
                at: Some(10),
            }),
            error: None,
            failing: false,
            save: None,
            pr: None,
        }
    }

    fn page(wire: bool, save: bool) -> DocsPage {
        let mut p = DocsPage::default();
        p.viewer.wire = wire;
        p.viewer.save = save;
        p.viewer.save_off = "not_github".into();
        p
    }

    #[test]
    fn save_needs_a_base_a_text_and_the_right_and_works_in_the_browser_only() {
        let d = doc();
        let p = page(true, true);
        let c = DocsContext {
            signed_in: true,
            checking: false,
            page: Some(&p),
        };
        assert!(save_control(c, true, &d, "ana", "x").enabled);
        assert_eq!(save_control(c, false, &d, "ana", "x").reason, R_APP);
        assert_eq!(save_control(c, true, &d, "ana", "  ").reason, R_EMPTY);
        let mut unread = doc();
        unread.read = None;
        assert_eq!(save_control(c, true, &unread, "ana", "x").reason, R_NO_BASE);
        let off = page(true, false);
        let c = DocsContext {
            page: Some(&off),
            ..c
        };
        assert!(editor_controls(c, true).0.enabled);
        assert_eq!(
            save_control(c, true, &d, "ana", "x").reason,
            save_off_text("not_github")
        );
        let ro = page(false, true);
        let c = DocsContext {
            page: Some(&ro),
            ..c
        };
        assert_eq!(editor_controls(c, true).0.reason, R_READ_ONLY);
    }

    #[test]
    fn a_save_adds_to_ones_own_pull_request_unless_it_conflicted_after_it() {
        let mut d = doc();
        assert_eq!(save_plan(&d, "ana").unwrap().mode, "new_pr");
        d.pr = Some(DocPr {
            pr: "https://github.com/x/y/pull/1".into(),
            request: 3,
            by: "ana".into(),
            head: B.into(),
            phase: None,
            merged: None,
            phase_at: None,
        });
        assert_eq!(
            save_plan(&d, "ana"),
            Some(SavePlan {
                mode: "update_pr",
                base: B.into()
            })
        );
        assert_eq!(save_plan(&d, "bo").unwrap().mode, "new_pr");
        d.save = Some(DocSave {
            request: 4,
            by: "ana".into(),
            state: SaveState::Failed,
            code: Some("conflict".into()),
            digest: None,
        });
        assert_eq!(save_plan(&d, "ana").unwrap().base, A);
        let r = save_request("f-1", &d, "ana", "text", SaveBack::Page("/?view=features")).unwrap();
        assert_eq!(r.body["mode"], "new_pr");
        assert_eq!(r.body["return"], "/?view=features");
        assert_eq!(save_label(&d, false).0, LabelKind::Pr);
        assert_eq!(save_label(&d, true).0, LabelKind::Draft);
    }

    #[test]
    fn a_merged_or_closed_pull_request_takes_no_more_and_says_so_until_the_merge_is_read() {
        const M: &str = "cccccccccccccccccccccccccccccccccccccccc";
        let mut d = doc();
        let mut pr = DocPr {
            pr: "https://github.com/x/y/pull/1".into(),
            request: 3,
            by: "ana".into(),
            head: B.into(),
            phase: Some(PrState::Open),
            merged: None,
            phase_at: Some(12),
        };
        d.pr = Some(pr.clone());
        assert_eq!(save_plan(&d, "ana").unwrap().mode, "update_pr");
        assert_eq!(save_label(&d, false).1, "PR open");

        pr.phase = Some(PrState::Closed);
        d.pr = Some(pr.clone());
        assert_eq!(
            save_plan(&d, "ana"),
            Some(SavePlan {
                mode: "new_pr",
                base: A.into()
            })
        );
        let (kind, label, detail) = save_label(&d, false);
        assert_eq!((kind, label.as_str()), (LabelKind::Closed, "PR closed"));
        assert!(detail.contains("Saving opens a new one"));

        pr.phase = Some(PrState::Merged);
        pr.merged = Some(M.into());
        d.pr = Some(pr.clone());
        assert_eq!(save_plan(&d, "ana").unwrap().mode, "new_pr");
        assert_eq!(save_label(&d, false).0, LabelKind::Merged);
        // The read at the merge commit, or any read after the merge was read, catches up.
        d.read.as_mut().unwrap().commit = M.into();
        assert_eq!(save_label(&d, false).0, LabelKind::Published);
        d.read.as_mut().unwrap().commit = A.into();
        d.read.as_mut().unwrap().at = Some(13);
        assert_eq!(save_label(&d, false).1, format!("Published at {}", &A[..7]));
    }

    #[test]
    fn an_app_save_asks_for_a_start_link_and_follows_its_digest() {
        let mut d = doc();
        let r = save_request("f-1", &d, "ana", "text", SaveBack::App).unwrap();
        assert_eq!(r.body["app"], true);
        assert!(r.body.get("return").is_none());
        let dig = format!("b-{}", "A".repeat(43));
        let good = json!({"start_url": "https://kbl.example/v1/docs/save/start?ticket=ab_C-9", "digest": dig});
        let s = app_save(&good, &d).unwrap();
        assert_eq!(s.after, 0);
        let under = json!({"start_url": "https://kbl.example/team/v1/docs/save/start?ticket=x", "digest": dig});
        assert!(app_save(&under, &d).is_some());
        for bad in [
            json!({"start_url": "javascript:alert(1)", "digest": dig}),
            json!({"start_url": "https://kbl.example/v1/docs/save/startx?ticket=a", "digest": dig}),
            json!({"start_url": "https://kbl.example/elsewhere?ticket=a", "digest": dig}),
            json!({"start_url": "https://kbl.example/v1/docs/save/start?ticket=a&x=y", "digest": dig}),
            json!({"start_url": "https://u@kbl.example/v1/docs/save/start?ticket=a", "digest": dig}),
            json!({"start_url": "https://kbl.example/v1/docs/save/start?ticket=a b", "digest": dig}),
            json!({"start_url": "https://kbl.example/v1/docs/save/start?ticket=", "digest": dig}),
            json!({"start_url": "https://kbl.example/v1/docs/save/start?ticket=a", "digest": "b-short"}),
        ] {
            assert_eq!(app_save(&bad, &d), None, "{bad}");
        }
        assert_eq!(app_save_state(&d, &s), AppSaveState::Waiting);
        let row = |request, digest: &str, state| DocSave {
            request,
            by: "ana".into(),
            state,
            code: (state == SaveState::Failed).then(|| "conflict".into()),
            digest: Some(digest.into()),
        };
        // An older save of the same text is not this one.
        d.save = Some(row(1, &dig, SaveState::Saved));
        let s = app_save(&good, &d).unwrap();
        assert_eq!(s.after, 1);
        assert_eq!(app_save_state(&d, &s), AppSaveState::Waiting);
        d.save = Some(row(2, "b-other", SaveState::Pending));
        assert_eq!(app_save_state(&d, &s), AppSaveState::Waiting);
        d.save = Some(row(2, &dig, SaveState::Pending));
        assert_eq!(app_save_state(&d, &s), AppSaveState::Running);
        d.save = Some(row(2, &dig, SaveState::Saved));
        assert_eq!(app_save_state(&d, &s), AppSaveState::Saved);
        d.save = Some(row(2, &dig, SaveState::Failed));
        assert_eq!(
            app_save_state(&d, &s),
            AppSaveState::Failed(Some("conflict".into()))
        );
    }

    #[test]
    fn problems_name_hidden_characters_by_line_and_bad_json() {
        let p = find_problems("one\ntw\u{200b}o\n", DocKind::Spec, "a.md");
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].line, 2);
        assert!(p[0].message.starts_with("Hidden character U+200B."));
        let p = find_problems("{\n\"a\": }", DocKind::Model, "m.json");
        assert_eq!(p[0].line, 2);
        assert!(p[0].message.starts_with("This is not valid JSON"));
        assert!(find_problems("{\n\"a\": }", DocKind::Model, "m.yaml").is_empty());
        let many: String = "\u{200b}\n".repeat(80);
        assert_eq!(
            find_problems(&many, DocKind::Spec, "a.md").len(),
            MAX_PROBLEMS
        );
        let probs = vec![
            Problem {
                link: None,
                line: 0,
                message: String::new(),
            },
            Problem {
                link: None,
                line: 4,
                message: String::new(),
            },
            Problem {
                link: None,
                line: 9,
                message: String::new(),
            },
        ];
        assert_eq!(next_problem(&probs, 4).unwrap().line, 9);
        assert_eq!(next_problem(&probs, 9).unwrap().line, 4);
        assert_eq!(problem_count(1), "1 problem");
    }

    #[test]
    fn lines_and_offsets_agree() {
        let t = "ab\ncd\n\nef";
        assert_eq!(offset_of_line(t, 1), 0);
        assert_eq!(offset_of_line(t, 2), 3);
        assert_eq!(offset_of_line(t, 4), 7);
        assert_eq!(offset_of_line(t, 9), t.len());
        assert_eq!(line_of(t, 7), 4);
        assert_eq!(utf16_at("é😀x", "é😀".len()), 3);
    }

    #[test]
    fn drafts_are_kept_by_base_and_older_ones_are_offered() {
        let mut s = Mem::default();
        let k = draft_key("https://t", "f-1", "ana", 1, A);
        assert!(k.starts_with("kbl-draft:[\"https://t\",\"f-1\",\"ana\",1,"));
        assert!(keep_draft(&mut s, &k, "changed", "orig"));
        assert_eq!(load_draft(&s, &k).as_deref(), Some("changed"));
        assert!(keep_draft(&mut s, &k, "orig", "orig"));
        assert_eq!(load_draft(&s, &k), None);
        keep_draft(&mut s, &k, "old text", "");
        let older = other_drafts(&s, "https://t", "f-1", "ana", 1, B);
        assert_eq!(older.len(), 1);
        assert_eq!(older[0].base, A);
        assert!(other_drafts(&s, "https://t", "f-1", "bo", 1, B).is_empty());
        assert!(!hold_draft(&mut s, "x", &"a".repeat(EDIT_MAX_BYTES + 1)));
        s.set("other", "keep");
        clear_drafts(&mut s);
        assert_eq!(s.keys(), vec!["other".to_string()]);
    }

    #[test]
    fn files_saves_and_the_return_address() {
        assert_eq!(decode_file("\u{feff}hi".as_bytes()), Ok("hi".into()));
        assert!(decode_file(&[0xff, 0xfe]).is_err());
        assert!(decode_file(b"a\0b").is_err());
        assert_eq!(
            authorize_url(&json!({"authorize_url": "https://github.com/login"})).as_deref(),
            Some("https://github.com/login")
        );
        assert_eq!(
            authorize_url(&json!({"authorize_url": "javascript:x"})),
            None
        );
        assert!(save_refusal("rate_limited").is_some());
        assert_eq!(save_refusal("other"), None);
        assert_eq!(
            compare_url("GetFelix/KBL", A, B).as_deref(),
            Some(format!("https://github.com/GetFelix/KBL/compare/{A}...{B}").as_str())
        );
        assert_eq!(compare_url("x", A, B), None);
        let (m, failed, rest) = take_save_result("?view=features&saved=1&feature=f-1").unwrap();
        assert!(m.starts_with("Saved as a pull request."));
        assert!(!failed);
        assert_eq!(rest, "?view=features&feature=f-1");
        let (_, failed, rest) = take_save_result("save_error=conflict").unwrap();
        assert!(failed);
        assert_eq!(rest, "");
        assert_eq!(take_save_result("?view=home"), None);
    }

    #[test]
    fn the_published_text_is_taken_only_at_the_commit_the_editor_is_based_on() {
        let d = doc();
        let base = d.read.as_ref().unwrap().commit.clone();
        let req = text_request("f1", &d).unwrap();
        assert_eq!(req.path, "/v1/work/features/docs/text");
        assert_eq!(req.body, json!({"feature": "f1", "doc": d.a}));
        let mut unread = d.clone();
        unread.read = None;
        assert!(text_request("f1", &unread).is_none());
        let at = |commit: &str, text: &str| json!({"commit": commit, "text": text});
        assert_eq!(
            published_text(&at(&base, "# Spec\n"), &d),
            Ok("# Spec\n".into())
        );
        // A newer read than the page's is not the text a save would be based on.
        assert_eq!(
            published_text(&at("8d2f0b5c3e4a516273849506b7c8d9e0f1a2b3c4", "x"), &d),
            Err(T_MOVED)
        );
        let big = "x".repeat(EDIT_MAX_BYTES + 1);
        assert_eq!(published_text(&at(&base, &big), &d), Err(R_TOO_LARGE));
        assert_eq!(published_text(&json!({}), &d), Err(T_NO_COPY));
        assert_eq!(text_refusal("no_copy"), T_NO_COPY);
        assert_eq!(text_refusal("not_read"), T_NOT_READ);
        assert_eq!(text_refusal("not_a_doc"), T_FAILED);
        assert_eq!(
            opened_published(&base),
            format!("Opened from the published text at {}.", &base[..7])
        );
    }

    #[test]
    fn the_mode_key_goes_text_form_preview() {
        use DocKind::*;
        assert_eq!(next_mode(Mode::Text, Model), Mode::Form);
        assert_eq!(next_mode(Mode::Form, Model), Mode::Preview);
        assert_eq!(next_mode(Mode::Preview, Model), Mode::Text);
        assert_eq!(next_mode(Mode::Text, Spec), Mode::Preview);
        assert_eq!(next_mode(Mode::Text, Api), Mode::Form);
        assert_eq!(next_mode(Mode::Form, Api), Mode::Preview);
        assert_eq!(next_mode(Mode::Text, Flow), Mode::Preview);
    }

    fn not_found_at(commit: Option<&str>) -> DocRow {
        let mut d = doc();
        d.read = None;
        d.failing = true;
        d.error = Some(crate::logic::feature_docs::DocError {
            code: "not_found".into(),
            commit: commit.map(str::to_string),
        });
        d
    }

    #[test]
    fn a_file_not_in_the_repo_yet_saves_as_a_new_pull_request_on_the_commit_ingest_looked_at() {
        let p = page(true, true);
        let c = DocsContext {
            signed_in: true,
            checking: false,
            page: Some(&p),
        };
        let new = not_found_at(Some(B));
        assert_eq!(new_file_base(&new), Some(B));
        assert_eq!(
            save_plan(&new, "ana"),
            Some(SavePlan {
                mode: "new_pr",
                base: B.into()
            })
        );
        assert!(save_control(c, true, &new, "ana", "# A").enabled);
        assert_eq!(base_of(&new), B);
        assert!(opened_at(&new).starts_with("Not in the repo yet"));
        let req = save_request("f1", &new, "ana", "# A", SaveBack::Page("/f")).unwrap();
        assert_eq!(req.body["base"], B);
        assert_eq!(req.body["mode"], "new_pr");
        // A tracker that leaves the commit out, another failure, or a file read since: no new
        // file to add.
        let old_tracker = not_found_at(None);
        assert_eq!(
            save_control(c, true, &old_tracker, "ana", "x").reason,
            R_NO_BASE
        );
        assert_eq!(base_of(&old_tracker), "none");
        let mut too_large = not_found_at(Some(B));
        too_large.error.as_mut().unwrap().code = "too_large".into();
        assert!(new_file_base(&too_large).is_none());
        let mut bad = not_found_at(Some("HEAD"));
        assert!(new_file_base(&bad).is_none());
        bad.read = doc().read;
        assert!(new_file_base(&bad).is_none());
        assert_eq!(base_of(&bad), A);
    }

    #[test]
    fn the_spec_template_names_the_feature_and_is_ready_to_publish() {
        let t = spec_template("  Old orders\n go  ");
        assert!(t.starts_with("# Old orders go\n"));
        assert!(spec_template(" ").starts_with("# New feature\n"));
        let o = crate::logic::spec_marks::read_outline(&kbl_wasm::spec_outline(&t));
        let titles: Vec<&str> = o.sections.iter().map(|s| s.title.as_str()).collect();
        assert!(titles.contains(&"Requirements"));
        assert!(o.unproven.is_empty());
        assert!(o.sections.iter().all(|s| s.reqs == 0));
    }
}
