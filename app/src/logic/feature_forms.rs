//! The forms that create a feature and change one, from the TypeScript page's `feature-forms.ts`: what
//! each field takes, the request each sends, and who may. The limits are the tracker's
//! (core/src/work.rs), so a form refuses what the fold would.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::features::{
    CHECKING, CLOSED, Control, ControlContext, DECIDER_GENERAL, FeaturePage, NO_VIEWER,
    OWNER_OR_ADMIN, Request, SIGNED_OUT,
};

/// MAX_TITLE, bytes.
pub const FORM_TITLE: usize = 4096;
/// MAX_FEATURE_FIELD: source, repo, path and upstream, bytes.
pub const FORM_FIELD: usize = 256;
/// MAX_FEATURE_ITEMS and the default a feature gets.
pub const FORM_ITEMS: u32 = 200;
pub const DEFAULT_ITEMS: u32 = 60;
/// MAX_FEATURE_DEPTH and the default.
pub const FORM_DEPTH: u32 = 6;
pub const DEFAULT_DEPTH: u32 = 4;

const PATH: &str = "/v1/work/features";

/// A feature's source is the vendor word; with no connected source the tracker's own default is
/// all there is.
pub const DEFAULT_SOURCE: &str = "github";

/// What the tracker said of the caller on `features/mine`: whether they may create a feature,
/// and their role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateRight {
    pub create: bool,
    pub role: Option<String>,
}

/// Reads the `create` and `role` the tracker adds to `features/mine`. None when a tracker that
/// predates them answered.
pub fn parse_create_right(body: &Value) -> Option<CreateRight> {
    let create = body.get("create")?.as_bool()?;
    Some(CreateRight {
        create,
        role: body.get("role").and_then(Value::as_str).map(str::to_string),
    })
}

/// The connected sources the form offers: each vendor once, with the repos connected under it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceChoices {
    pub vendors: Vec<String>,
    pub repos: BTreeMap<String, Vec<String>>,
}

/// Groups `(source, vendor)` rows, ids like `github:GetFelix/felix`, by vendor.
pub fn source_choices(rows: &[(String, String)]) -> SourceChoices {
    let mut repos: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (source, vendor) in rows {
        let repo = source.split_once(':').map_or(source.as_str(), |(_, r)| r);
        repos
            .entry(vendor.clone())
            .or_default()
            .push(repo.to_string());
    }
    SourceChoices {
        vendors: repos.keys().cloned().collect(),
        repos,
    }
}

/// The create right as last read: still asking, an answer, or why there is none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RightGot {
    Asking,
    Got(CreateRight),
    Failed(String),
}

/// Whether the viewer may create a feature, and the line to show when not. `right` is None
/// before anything was asked.
pub fn create_notice(signed_in: bool, right: Option<&RightGot>) -> Option<String> {
    if !signed_in {
        return Some("Sign in as a triager or above to create a feature.".into());
    }
    match right {
        None | Some(RightGot::Asking) => Some(CHECKING.into()),
        Some(RightGot::Failed(why)) => Some(format!("Could not read what you may do: {why}")),
        Some(RightGot::Got(r)) if r.create => None,
        Some(RightGot::Got(_)) => Some(
            "Only a triager or above can create a feature. Ask one of your team to make it, or ask an admin for the triager role."
                .into(),
        ),
    }
}

fn plain_segment(s: &str) -> bool {
    !s.is_empty()
        && s.trim() == s
        && s != "."
        && s != ".."
        && !s
            .chars()
            .any(|c| c.is_control() || c == '#' || c == '\\' || c.is_whitespace())
}

/// A repo as the tracker takes it: not empty, at most 256 bytes. GitHub and GitLab repos also
/// have a known shape (OWNER/NAME, or GROUP/PROJECT with subgroups), checked here; other
/// vendors' ids are left to the tracker.
pub fn repo_problem(vendor: &str, repo: &str) -> Option<String> {
    let r = repo.trim();
    if r.is_empty() {
        return Some("Write the repo.".into());
    }
    if r.len() > FORM_FIELD {
        return Some(format!(
            "The repo is {} bytes; at most {FORM_FIELD}.",
            r.len()
        ));
    }
    if vendor != "github" && vendor != "gitlab" {
        return None;
    }
    let segments: Vec<&str> = r.split('/').collect();
    let (shape, ok) = if vendor == "gitlab" {
        ("GROUP/PROJECT", segments.len() >= 2)
    } else {
        ("OWNER/NAME", segments.len() == 2)
    };
    if ok && segments.iter().all(|s| plain_segment(s)) {
        None
    } else {
        Some(format!("The repo is {shape}, with no spaces."))
    }
}

/// An optional count: empty is "not given", else a whole number from 1 to `max`.
fn count(raw: &str, max: u32, what: &str) -> Result<Option<u32>, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let bad = || format!("{what} is a whole number from 1 to {max}.");
    if !t.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    match t.parse::<u32>() {
        Ok(n) if (1..=max).contains(&n) => Ok(Some(n)),
        _ => Err(bad()),
    }
}

/// A field of the forms, so a problem is shown next to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FormField {
    Title,
    Source,
    Repo,
    Owner,
    Upstream,
    Items,
    Depth,
    Path,
}

/// The first thing wrong with a form, and the field it is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invalid {
    pub field: FormField,
    pub problem: String,
}

fn invalid(field: FormField, problem: impl Into<String>) -> Invalid {
    Invalid {
        field,
        problem: problem.into(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewFeatureForm {
    pub title: String,
    pub source: String,
    pub repo: String,
    pub owner: String,
    pub upstream: String,
    pub items: String,
    pub depth: String,
    pub spec: SpecStart,
    /// The spec file's path in the repo. Empty with a new file means the suggested path.
    pub spec_path: String,
}

/// Where a new feature's spec comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpecStart {
    /// A file that is not in the repo yet: the editor starts it from the spec template, and the
    /// first save opens the pull request that adds it.
    #[default]
    New,
    /// A file already in the repo.
    Existing,
    /// No spec yet; it is linked later.
    Later,
}

impl SpecStart {
    pub const ALL: [SpecStart; 3] = [SpecStart::New, SpecStart::Existing, SpecStart::Later];

    pub fn key(self) -> &'static str {
        match self {
            SpecStart::New => "new",
            SpecStart::Existing => "existing",
            SpecStart::Later => "later",
        }
    }

    pub fn from_key(k: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == k)
    }

    pub fn label(self) -> &'static str {
        match self {
            SpecStart::New => "A new file, from the spec template",
            SpecStart::Existing => "A file already in the repo",
            SpecStart::Later => "None yet",
        }
    }
}

/// Where a new spec file goes unless the person says otherwise: `docs/design/` and the title
/// in lower case, words joined by `-`.
pub fn suggested_spec_path(title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= 60 {
            break;
        }
    }
    let slug = slug.trim_end_matches('-');
    let slug = if slug.is_empty() { "spec" } else { slug };
    format!("docs/design/{slug}.md")
}

/// The spec path the form would link, or None when the spec waits. Checked before the feature
/// is made, so a bad path does not leave a feature without the spec the person asked for.
pub fn new_spec_path(f: &NewFeatureForm) -> Result<Option<String>, Invalid> {
    let path = match f.spec {
        SpecStart::Later => return Ok(None),
        SpecStart::New if f.spec_path.trim().is_empty() => suggested_spec_path(&f.title),
        _ => f.spec_path.trim().to_string(),
    };
    link_spec_request("", f.source.trim(), &f.repo, &path)?;
    Ok(Some(path))
}

/// What links a new feature's spec: the spec link, then the same file as a spec artifact, which
/// ingest reads and the editor opens.
pub fn new_spec_requests(feature: &str, f: &NewFeatureForm, path: &str) -> Vec<Request> {
    let repo = f.repo.trim();
    let name = path.rsplit('/').next().unwrap_or(path);
    let mut out = Vec::new();
    if let Ok(r) = link_spec_request(feature, f.source.trim(), repo, path) {
        out.push(r);
        out.push(super::feature_docs::link_request(
            feature,
            super::feature_docs::DocKind::Spec,
            repo,
            path,
            name,
        ));
    }
    out
}

fn owner_problem(owner: &str) -> Option<String> {
    let o = owner.trim();
    if o.is_empty() {
        return Some("Name the owner.".into());
    }
    if o.len() > FORM_FIELD || o.chars().any(char::is_whitespace) {
        return Some("The owner is a person of the team, a name with no spaces.".into());
    }
    None
}

/// The create request, or what is wrong. Items and depth are left out when empty so the
/// tracker's defaults apply.
pub fn new_feature_request(
    f: &NewFeatureForm,
    request_key: Option<&str>,
) -> Result<Request, Invalid> {
    use FormField::*;
    let title = f.title.trim();
    if title.is_empty() {
        return Err(invalid(Title, "Write the title."));
    }
    if title.len() > FORM_TITLE {
        return Err(invalid(
            Title,
            format!("The title is {} bytes; at most {FORM_TITLE}.", title.len()),
        ));
    }
    let source = f.source.trim();
    if source.is_empty()
        || source.len() > FORM_FIELD
        || source
            .chars()
            .any(|c| c.is_whitespace() || c == ':' || c == '/')
    {
        return Err(invalid(Source, "Pick the source the repo is read through."));
    }
    if let Some(p) = repo_problem(source, &f.repo) {
        return Err(invalid(Repo, p));
    }
    if let Some(p) = owner_problem(&f.owner) {
        return Err(invalid(Owner, p));
    }
    let upstream = f.upstream.trim();
    if !f.upstream.is_empty() && upstream.is_empty() {
        return Err(invalid(
            Upstream,
            "Leave the upstream issue empty, or write its id.",
        ));
    }
    if upstream.len() > FORM_FIELD {
        return Err(invalid(
            Upstream,
            format!(
                "The upstream issue is {} bytes; at most {FORM_FIELD}.",
                upstream.len()
            ),
        ));
    }
    let items = count(&f.items, FORM_ITEMS, "Items").map_err(|p| invalid(Items, p))?;
    let depth = count(&f.depth, FORM_DEPTH, "Depth").map_err(|p| invalid(Depth, p))?;
    let mut body = Map::new();
    body.insert("title".into(), json!(title));
    body.insert("source".into(), json!(source));
    body.insert("repo".into(), json!(f.repo.trim()));
    body.insert("owner".into(), json!(f.owner.trim()));
    if !upstream.is_empty() {
        body.insert("upstream".into(), json!(upstream));
    }
    if let Some(n) = items {
        body.insert("items".into(), json!(n));
    }
    if let Some(n) = depth {
        body.insert("max_depth".into(), json!(n));
    }
    if let Some(k) = request_key.filter(|k| !k.is_empty()) {
        body.insert("request_key".into(), json!(k));
    }
    Ok(Request {
        path: PATH.into(),
        body: Value::Object(body),
    })
}

/// One key per opening of the dialog, kept across retries, so a create whose answer was lost is
/// not made twice: the tracker answers a repeat with the feature the first one made. Letters,
/// digits and `-`, at most 64. `a` and `b` are two random words.
pub fn request_key(a: u64, b: u64) -> String {
    format!("nf-{a:016x}-{b:016x}")
}

/// The new feature's id from the tracker's answer (`item`), or None.
pub fn created_id(body: &Value) -> Option<String> {
    body.get("item")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn link_spec_request(
    feature: &str,
    vendor: &str,
    repo: &str,
    path: &str,
) -> Result<Request, Invalid> {
    if let Some(p) = repo_problem(vendor, repo) {
        return Err(invalid(FormField::Repo, p));
    }
    let p = path.trim();
    if p.is_empty() {
        return Err(invalid(
            FormField::Path,
            "Write the path of the spec file in the repo.",
        ));
    }
    if p.len() > FORM_FIELD {
        return Err(invalid(
            FormField::Path,
            format!("The path is {} bytes; at most {FORM_FIELD}.", p.len()),
        ));
    }
    if p.starts_with('/') {
        return Err(invalid(
            FormField::Path,
            "The path is inside the repo, so it does not start with a slash.",
        ));
    }
    Ok(Request {
        path: format!("{PATH}/spec/link"),
        body: json!({ "feature": feature, "repo": repo.trim(), "path": p }),
    })
}

pub fn owner_request(feature: &str, owner: &str, current: &str) -> Result<Request, Invalid> {
    if let Some(p) = owner_problem(owner) {
        return Err(invalid(FormField::Owner, p));
    }
    let o = owner.trim();
    if o == current {
        return Err(invalid(
            FormField::Owner,
            format!("{current} already owns this feature."),
        ));
    }
    Ok(Request {
        path: format!("{PATH}/owner"),
        body: json!({ "feature": feature, "owner": o }),
    })
}

/// Raising the budget: at least one of items or depth, each within the ceiling. The tracker
/// refuses a lower number.
pub fn budget_request(feature: &str, items: &str, depth: &str) -> Result<Request, Invalid> {
    let items = count(items, FORM_ITEMS, "Items").map_err(|p| invalid(FormField::Items, p))?;
    let depth = count(depth, FORM_DEPTH, "Depth").map_err(|p| invalid(FormField::Depth, p))?;
    if items.is_none() && depth.is_none() {
        return Err(invalid(
            FormField::Items,
            "Give a new item count, a new depth, or both.",
        ));
    }
    let mut body = Map::new();
    body.insert("feature".into(), json!(feature));
    if let Some(n) = items {
        body.insert("items".into(), json!(n));
    }
    if let Some(n) = depth {
        body.insert("max_depth".into(), json!(n));
    }
    Ok(Request {
        path: format!("{PATH}/budget"),
        body: Value::Object(body),
    })
}

/// Who may use the three forms on a feature page.
#[derive(Clone, Debug, PartialEq)]
pub struct FormControls {
    pub link_spec: Control,
    pub owner: Control,
    pub budget: Control,
}

fn no(reason: &str) -> Control {
    Control {
        enabled: false,
        reason: reason.into(),
    }
}

/// Who may use the three forms, from the tracker's own checks: linking a spec is the deciders'
/// (`decide`), raising the budget is the owner's or an admin's (`close`), and changing the owner
/// is an admin's (`role`). A closed feature takes none of them.
pub fn form_controls(page: &FeaturePage, ctx: &ControlContext) -> FormControls {
    let gate = |allowed: bool, why: &str| -> Control {
        if !ctx.signed_in {
            return no(SIGNED_OUT);
        }
        if ctx.viewer.is_none() {
            return no(if ctx.checking { CHECKING } else { NO_VIEWER });
        }
        if page.closed.is_some() {
            return no(CLOSED);
        }
        if allowed {
            Control {
                enabled: true,
                reason: String::new(),
            }
        } else {
            no(why)
        }
    };
    let v = ctx.viewer.as_ref();
    let admin = v.is_some_and(|v| v.role == "admin" || v.role == "org_admin");
    FormControls {
        link_spec: gate(v.is_some_and(|v| v.decide), DECIDER_GENERAL),
        owner: gate(admin, "Only an admin can change the owner."),
        budget: gate(v.is_some_and(|v| v.close), OWNER_OR_ADMIN),
    }
}

/// The people a form can suggest as owner: the viewer, then everyone the log names, once each.
pub fn known_people<'a>(
    viewer: Option<&'a str>,
    owners: impl IntoIterator<Item = &'a str>,
    assignees: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in viewer.into_iter().chain(owners).chain(assignees) {
        if !p.is_empty() && !out.iter().any(|o| o == p) {
            out.push(p.to_string());
        }
    }
    out
}

/// The field a tracker refusal is about, when the reason names one. None means the form as a
/// whole.
pub fn refused_field(why: &str) -> Option<FormField> {
    match why {
        "not_member" => Some(FormField::Owner),
        "over_ceiling" | "budget_not_raised" => Some(FormField::Items),
        "no_change" => Some(FormField::Path),
        _ => None,
    }
}

/// What the signed-in person may do on the list, as last read. Errors are never kept for good.
#[derive(Clone, Debug, PartialEq)]
pub struct RightState {
    pub person: String,
    pub got: RightGot,
    pub at: f64,
    pub fails: u32,
}

/// A role change shows up within this long; a refusal is read again after a backoff.
pub const RIGHT_TTL_MS: f64 = 60_000.0;

pub fn right_backoff(fails: u32) -> f64 {
    let n = fails.saturating_sub(1).min(16);
    (2_000.0 * f64::from(1u32 << n)).min(60_000.0)
}

/// Whether to ask the tracker again: a new person, a stale answer, or an error whose backoff has
/// passed. A read in flight is left alone.
pub fn right_needs_read(state: Option<&RightState>, person: &str, now: f64) -> bool {
    let Some(s) = state.filter(|s| s.person == person) else {
        return true;
    };
    match s.got {
        RightGot::Asking => false,
        RightGot::Failed(_) => now >= s.at + right_backoff(s.fails),
        RightGot::Got(_) => now >= s.at + RIGHT_TTL_MS,
    }
}

/// The state after an answer `got` (never `Asking`): an error counts one more failure, an
/// answer resets them.
pub fn right_after(prev: Option<&RightState>, person: &str, got: RightGot, now: f64) -> RightState {
    let fails = match got {
        RightGot::Failed(_) => prev.filter(|p| p.person == person).map_or(0, |p| p.fails) + 1,
        _ => 0,
    };
    RightState {
        person: person.into(),
        got,
        at: now,
        fails,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::features::Viewer;

    fn form() -> NewFeatureForm {
        NewFeatureForm {
            title: "Retention windows".into(),
            source: "github".into(),
            repo: "GetFelix/felix".into(),
            owner: "ana".into(),
            ..Default::default()
        }
    }

    fn viewer() -> Viewer {
        Viewer {
            person: "lee".into(),
            role: "viewer".into(),
            ..Default::default()
        }
    }

    fn ctx(v: Option<Viewer>, signed_in: bool) -> ControlContext {
        ControlContext {
            signed_in,
            checking: false,
            viewer: v,
        }
    }

    #[test]
    fn a_new_feature_sends_only_what_was_filled_in() {
        let r = new_feature_request(&form(), None).unwrap();
        assert_eq!(r.path, "/v1/work/features");
        assert_eq!(
            r.body,
            json!({ "title": "Retention windows", "source": "github", "repo": "GetFelix/felix", "owner": "ana" })
        );
        let full = NewFeatureForm {
            title: "  Windows  ".into(),
            repo: " o/r ".into(),
            upstream: " o/r#12 ".into(),
            items: "120".into(),
            depth: "5".into(),
            ..form()
        };
        assert_eq!(
            new_feature_request(&full, None).unwrap().body,
            json!({ "title": "Windows", "source": "github", "repo": "o/r", "owner": "ana", "upstream": "o/r#12", "items": 120, "max_depth": 5 })
        );
    }

    #[test]
    fn a_new_feature_links_its_spec_at_the_suggested_path_unless_told_otherwise() {
        assert_eq!(
            suggested_spec_path("  Retention: old orders, gone!  "),
            "docs/design/retention-old-orders-gone.md"
        );
        assert_eq!(suggested_spec_path("Über ✓"), "docs/design/ber.md");
        assert_eq!(suggested_spec_path("✓"), "docs/design/spec.md");
        assert!(suggested_spec_path(&"a".repeat(500)).len() < 80);
        let f = form();
        assert_eq!(f.spec, SpecStart::New);
        let path = new_spec_path(&f).unwrap().unwrap();
        assert_eq!(path, "docs/design/retention-windows.md");
        let reqs = new_spec_requests("f9", &f, &path);
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].path, "/v1/work/features/spec/link");
        assert_eq!(
            reqs[0].body,
            json!({ "feature": "f9", "repo": "GetFelix/felix", "path": path })
        );
        assert_eq!(reqs[1].body["doc_kind"], "spec");
        assert_eq!(reqs[1].body["title"], "retention-windows.md");
        let typed = NewFeatureForm {
            spec_path: " specs/r.md ".into(),
            ..form()
        };
        assert_eq!(
            new_spec_path(&typed).unwrap().as_deref(),
            Some("specs/r.md")
        );
        let later = NewFeatureForm {
            spec: SpecStart::Later,
            spec_path: "/nope".into(),
            ..form()
        };
        assert_eq!(new_spec_path(&later).unwrap(), None);
        let existing = NewFeatureForm {
            spec: SpecStart::Existing,
            ..form()
        };
        assert_eq!(new_spec_path(&existing).unwrap_err().field, FormField::Path);
        let slash = NewFeatureForm {
            spec_path: "/docs/a.md".into(),
            ..form()
        };
        assert_eq!(new_spec_path(&slash).unwrap_err().field, FormField::Path);
        for s in SpecStart::ALL {
            assert_eq!(SpecStart::from_key(s.key()), Some(s));
        }
    }

    #[test]
    fn a_new_feature_names_the_first_bad_field() {
        use FormField::*;
        let bad = |f: NewFeatureForm| new_feature_request(&f, None).err().map(|e| e.field);
        let with = |set: &dyn Fn(&mut NewFeatureForm)| {
            let mut f = form();
            set(&mut f);
            bad(f)
        };
        assert_eq!(with(&|f| f.title = "   ".into()), Some(Title));
        assert_eq!(with(&|f| f.title = "x".repeat(4097)), Some(Title));
        assert_eq!(with(&|f| f.source = String::new()), Some(Source));
        assert_eq!(with(&|f| f.repo = "felix".into()), Some(Repo));
        assert_eq!(with(&|f| f.repo = "a/b/c".into()), Some(Repo));
        assert_eq!(with(&|f| f.repo = "a b/c".into()), Some(Repo));
        assert_eq!(with(&|f| f.owner = " ".into()), Some(Owner));
        assert_eq!(with(&|f| f.owner = "two words".into()), Some(Owner));
        assert_eq!(with(&|f| f.upstream = "  ".into()), Some(Upstream));
        assert_eq!(with(&|f| f.upstream = "x".repeat(257)), Some(Upstream));
        assert_eq!(with(&|f| f.items = "201".into()), Some(Items));
        assert_eq!(with(&|f| f.items = "0".into()), Some(Items));
        assert_eq!(with(&|f| f.items = "1.5".into()), Some(Items));
        assert_eq!(with(&|f| f.depth = "7".into()), Some(Depth));
        assert_eq!(
            with(&|f| {
                f.items = "200".into();
                f.depth = "6".into();
            }),
            None,
            "the tracker's ceilings are allowed"
        );
    }

    #[test]
    fn a_repo_is_owner_name_and_gitlab_may_nest() {
        assert_eq!(repo_problem("github", "GetFelix/felix"), None);
        assert_eq!(
            repo_problem("github", "GetFelix").as_deref(),
            Some("The repo is OWNER/NAME, with no spaces.")
        );
        assert_eq!(
            repo_problem("github", "").as_deref(),
            Some("Write the repo.")
        );
        assert!(repo_problem("github", "a/..").is_some());
        assert_eq!(repo_problem("gitlab", "group/sub/project"), None);
        assert!(
            repo_problem("github", &format!("a/{}", "b".repeat(256)))
                .unwrap()
                .contains("at most 256")
        );
        assert_eq!(repo_problem("jira", "site/PROJ/extra"), None);
        assert_eq!(repo_problem("ado", "organization"), None);
        assert_eq!(
            repo_problem("jira", " ").as_deref(),
            Some("Write the repo.")
        );
        assert_eq!(
            repo_problem("gitlab", "group").as_deref(),
            Some("The repo is GROUP/PROJECT, with no spaces.")
        );
    }

    #[test]
    fn one_key_per_opening_makes_a_retry_the_same_request() {
        let key = request_key(1, u64::MAX);
        assert!(key.len() <= 64);
        assert!(key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
        assert_ne!(request_key(2, u64::MAX), key);
        let first = new_feature_request(&form(), Some(&key)).unwrap();
        assert_eq!(first, new_feature_request(&form(), Some(&key)).unwrap());
        assert_eq!(first.body["request_key"], json!(key));
        assert!(
            new_feature_request(&form(), None)
                .unwrap()
                .body
                .get("request_key")
                .is_none()
        );
        assert_eq!(refused_field("not_member"), Some(FormField::Owner));
        assert_eq!(refused_field("budget_not_raised"), Some(FormField::Items));
        assert_eq!(refused_field("something_else"), None);
    }

    #[test]
    fn the_create_right_is_read_again_and_never_kept_as_an_error() {
        let got = || {
            RightGot::Got(CreateRight {
                create: true,
                role: Some("triager".into()),
            })
        };
        let failed = || RightGot::Failed("No answer".into());
        assert!(right_needs_read(None, "ana", 0.0));
        let ok = right_after(None, "ana", got(), 1000.0);
        assert!(!right_needs_read(
            Some(&ok),
            "ana",
            1000.0 + RIGHT_TTL_MS - 1.0
        ));
        assert!(right_needs_read(Some(&ok), "ana", 1000.0 + RIGHT_TTL_MS));
        assert!(right_needs_read(Some(&ok), "lee", 1001.0));
        let bad = right_after(None, "ana", failed(), 1000.0);
        assert!(!right_needs_read(Some(&bad), "ana", 1001.0));
        assert!(right_needs_read(
            Some(&bad),
            "ana",
            1000.0 + right_backoff(1)
        ));
        let worse = right_after(Some(&bad), "ana", failed(), 5000.0);
        assert_eq!(worse.fails, 2);
        assert!(right_backoff(2) > right_backoff(1));
        assert_eq!(right_backoff(99), 60_000.0);
        assert_eq!(right_after(Some(&worse), "ana", got(), 9000.0).fails, 0);
        let asking = RightState {
            person: "ana".into(),
            got: RightGot::Asking,
            at: 0.0,
            fails: 0,
        };
        assert!(!right_needs_read(Some(&asking), "ana", 1e9));
    }

    #[test]
    fn the_edit_requests() {
        assert_eq!(
            created_id(&json!({ "item": "ft-9", "offset": 4 })).as_deref(),
            Some("ft-9")
        );
        assert_eq!(created_id(&json!({})), None);
        let l = link_spec_request("ft-1", "github", "o/r", " docs/spec.md ").unwrap();
        assert_eq!(l.path, "/v1/work/features/spec/link");
        assert_eq!(
            l.body,
            json!({ "feature": "ft-1", "repo": "o/r", "path": "docs/spec.md" })
        );
        assert_eq!(
            link_spec_request("ft-1", "github", "o", "a.md")
                .unwrap_err()
                .field,
            FormField::Repo
        );
        assert_eq!(
            link_spec_request("ft-1", "github", "o/r", "/docs/a.md")
                .unwrap_err()
                .field,
            FormField::Path
        );
        let o = owner_request("ft-1", " lee ", "ana").unwrap();
        assert_eq!(o.body, json!({ "feature": "ft-1", "owner": "lee" }));
        assert_eq!(
            owner_request("ft-1", "ana", "ana").unwrap_err().problem,
            "ana already owns this feature."
        );
        assert_eq!(
            budget_request("ft-1", "100", "").unwrap().body,
            json!({ "feature": "ft-1", "items": 100 })
        );
        assert_eq!(
            budget_request("ft-1", "", "6").unwrap().body,
            json!({ "feature": "ft-1", "max_depth": 6 })
        );
        assert_eq!(
            budget_request("ft-1", "", "").unwrap_err().problem,
            "Give a new item count, a new depth, or both."
        );
        assert_eq!(
            budget_request("ft-1", "", "7").unwrap_err().field,
            FormField::Depth
        );
    }

    #[test]
    fn sources_and_the_create_right() {
        let rows = [
            ("github:o/a".to_string(), "github".to_string()),
            ("jira:site/OPS".to_string(), "jira".to_string()),
            ("github:o/b".to_string(), "github".to_string()),
        ];
        let c = source_choices(&rows);
        assert_eq!(c.vendors, ["github", "jira"]);
        assert_eq!(c.repos["github"], ["o/a", "o/b"]);
        assert_eq!(
            parse_create_right(&json!({ "features": [], "create": true, "role": "triager" })),
            Some(CreateRight {
                create: true,
                role: Some("triager".into())
            })
        );
        assert_eq!(parse_create_right(&json!({ "features": [] })), None);
        let yes = RightGot::Got(CreateRight {
            create: true,
            role: None,
        });
        let no = RightGot::Got(CreateRight {
            create: false,
            role: None,
        });
        assert_eq!(create_notice(true, Some(&yes)), None);
        assert!(
            create_notice(true, Some(&no))
                .unwrap()
                .contains("Only a triager or above can create a feature")
        );
        assert!(create_notice(false, None).unwrap().contains("Sign in"));
        assert_eq!(create_notice(true, None).as_deref(), Some(CHECKING));
        assert_eq!(
            create_notice(true, Some(&RightGot::Failed("No answer".into()))).as_deref(),
            Some("Could not read what you may do: No answer")
        );
    }

    #[test]
    fn the_forms_follow_the_trackers_checks() {
        let page = FeaturePage {
            id: "ft-1".into(),
            ..Default::default()
        };
        let on = |v: Option<Viewer>, signed_in: bool| {
            let c = form_controls(&page, &ctx(v, signed_in));
            [c.link_spec.enabled, c.owner.enabled, c.budget.enabled]
        };
        let decider = Viewer {
            decide: true,
            ..viewer()
        };
        assert_eq!(on(Some(decider.clone()), true), [true, false, false]);
        let owner = Viewer {
            role: "triager".into(),
            owner: true,
            decide: true,
            close: true,
            ..viewer()
        };
        assert_eq!(on(Some(owner), true), [true, false, true]);
        let admin = Viewer {
            role: "admin".into(),
            decide: true,
            close: true,
            ..viewer()
        };
        assert_eq!(on(Some(admin.clone()), true), [true, true, true]);
        let org = Viewer {
            role: "org_admin".into(),
            ..admin.clone()
        };
        assert_eq!(on(Some(org), true), [true, true, true]);
        assert_eq!(on(None, false), [false, false, false]);
        assert_eq!(
            form_controls(&page, &ctx(Some(decider), false))
                .link_spec
                .reason,
            SIGNED_OUT
        );
        let plain = form_controls(&page, &ctx(Some(viewer()), true));
        assert_eq!(plain.owner.reason, "Only an admin can change the owner.");
        assert_eq!(plain.budget.reason, OWNER_OR_ADMIN);
        let closed = FeaturePage {
            closed: Some(crate::logic::features::Closed {
                by: "ana".into(),
                at: 1.0,
            }),
            ..page.clone()
        };
        let c = form_controls(&closed, &ctx(Some(admin), true));
        assert_eq!(
            [c.link_spec.reason, c.owner.reason, c.budget.reason],
            [CLOSED, CLOSED, CLOSED]
        );
        assert_eq!(
            known_people(Some("ana"), ["lee", "ana"], ["kim", "lee", ""]),
            ["ana", "lee", "kim"]
        );
    }
}
