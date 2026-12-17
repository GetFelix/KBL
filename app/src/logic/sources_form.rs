//! The rules editor and the Add sources form of the Sources page: a rule as form fields and
//! back, the JSON tab's parsing, the sources a person typed or pasted, and the checks core runs
//! on rules (`kbl_wasm::check_source_rules` and `check_template_rules`). A port of the rules part
//! of the TypeScript page's `sources.ts`.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::sources::{Finding, Level, MAX_CONNECT, RuleChoice, Template, Vendor};

/// The fields of a rule the form edits, as text. Others in the rule are kept as they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Field {
    Name,
    Mode,
    Triage,
    LabelsAll,
    LabelsAny,
    LabelsExcluded,
    Milestone,
    Assignee,
    Type,
    Jql,
    Components,
    AdoQuery,
    AreaPaths,
    PriorityLabels,
    MilestoneTiers,
    DefaultTier,
    Cap,
    TargetRepo,
}

impl Field {
    /// Shown with every vendor, and for a template, which names none. The first three come
    /// before the vendor's own fields, the rest after.
    pub const COMMON: [Field; 8] = [
        Field::Name,
        Field::Mode,
        Field::Triage,
        Field::PriorityLabels,
        Field::MilestoneTiers,
        Field::DefaultTier,
        Field::Cap,
        Field::TargetRepo,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Field::Name => "name",
            Field::Mode => "mode",
            Field::Triage => "triage",
            Field::LabelsAll => "labels_all",
            Field::LabelsAny => "labels_any",
            Field::LabelsExcluded => "labels_excluded",
            Field::Milestone => "milestone",
            Field::Assignee => "assignee",
            Field::Type => "type",
            Field::Jql => "jql",
            Field::Components => "components",
            Field::AdoQuery => "ado_query",
            Field::AreaPaths => "area_paths",
            Field::PriorityLabels => "priority_labels",
            Field::MilestoneTiers => "milestone_tiers",
            Field::DefaultTier => "default_tier",
            Field::Cap => "cap",
            Field::TargetRepo => "target_repo",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Field::Name => "Rule name",
            Field::Mode => "Who reviews imports",
            Field::Triage => "Triage",
            Field::LabelsAll => "Labels, all of",
            Field::LabelsAny => "Labels, any of",
            Field::LabelsExcluded => "Labels excluded",
            Field::Milestone => "Milestone",
            Field::Assignee => "Assignee",
            Field::Type => "Issue type",
            Field::Jql => "JQL filter",
            Field::Components => "Components to repositories",
            Field::AdoQuery => "Saved query",
            Field::AreaPaths => "Area paths to repositories",
            Field::PriorityLabels => "Priority labels to tiers",
            Field::MilestoneTiers => "Milestones to tiers",
            Field::DefaultTier => "Default tier",
            Field::Cap => "Open roots at most",
            Field::TargetRepo => "Repository agents work in",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Field::Mode => {
                "Review imports myself queues no agent work: each issue waits in Triage for you. Let agents triage gives each issue a triage and an augment item, which agents take."
            }
            Field::Triage => {
                "Skipping triage is an advanced choice: an issue goes straight to implementation with the rule's tier."
            }
            Field::LabelsAll => "Comma separated. Tags on Azure DevOps.",
            Field::Jql => "Combined with the project. No ORDER BY.",
            Field::Components => "One per line: Component = owner/repo",
            Field::AdoQuery => "An id, or a path such as Shared Queries/Agent",
            Field::AreaPaths => "One per line: Project\\Area = owner/repo",
            Field::PriorityLabels => "One per line: label = 0. The lowest tier wins.",
            Field::MilestoneTiers => "One per line: milestone = 1",
            Field::DefaultTier => "Blank for 2.",
            Field::Cap => "Blank for no cap.",
            Field::TargetRepo => "Blank for the issue's own.",
            _ => "",
        }
    }

    /// Whether the field is a text area rather than a line.
    pub fn multiline(self) -> bool {
        matches!(
            self,
            Field::Components
                | Field::AreaPaths
                | Field::PriorityLabels
                | Field::MilestoneTiers
                | Field::Jql
        )
    }

    pub fn numeric(self) -> bool {
        matches!(self, Field::DefaultTier | Field::Cap)
    }
}

/// The form fields each vendor's rules take; a field another vendor owns is refused by core.
pub fn vendor_fields(v: Vendor) -> &'static [Field] {
    use Field::*;
    match v {
        Vendor::Github | Vendor::Gitlab => &[
            LabelsAll,
            LabelsAny,
            LabelsExcluded,
            Milestone,
            Assignee,
            Type,
        ],
        Vendor::Jira => &[
            Jql,
            Components,
            LabelsAll,
            LabelsAny,
            LabelsExcluded,
            Milestone,
            Assignee,
            Type,
        ],
        Vendor::Ado => &[
            AdoQuery,
            AreaPaths,
            LabelsAll,
            LabelsAny,
            LabelsExcluded,
            Milestone,
            Assignee,
            Type,
        ],
    }
}

/// The form's fields in order: for a source its vendor's, for a template every vendor's.
pub fn fields_for(vendor: Option<Vendor>) -> Vec<Field> {
    let mut own: Vec<Field> = Vec::new();
    for v in vendor.map_or(Vendor::ALL.to_vec(), |v| vec![v]) {
        for f in vendor_fields(v) {
            if !own.contains(f) {
                own.push(*f);
            }
        }
    }
    let mut out = Field::COMMON[..3].to_vec();
    out.extend(own);
    out.extend_from_slice(&Field::COMMON[3..]);
    out
}

const LISTS: [Field; 3] = [Field::LabelsAll, Field::LabelsAny, Field::LabelsExcluded];
const TEXTS: [Field; 6] = [
    Field::Milestone,
    Field::Assignee,
    Field::Type,
    Field::Jql,
    Field::AdoQuery,
    Field::TargetRepo,
];
const MAPS: [Field; 2] = [Field::Components, Field::AreaPaths];
const TIERS: [Field; 2] = [Field::PriorityLabels, Field::MilestoneTiers];

/// A rule as the form shows it: each field as text.
pub type RuleForm = BTreeMap<Field, String>;

fn text(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or_default().to_string()
}

fn shown(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub fn form_of(rule: &Map<String, Value>) -> RuleForm {
    let mut f = RuleForm::new();
    f.insert(Field::Name, text(rule.get("name")));
    // Core's default for a rule that names no mode is propose; only a new rule's empty mode is
    // unchosen.
    let mode = match rule.get("mode").and_then(Value::as_str) {
        Some("admit") => "admit",
        Some("") => "",
        _ => "propose",
    };
    f.insert(Field::Mode, mode.into());
    let triage = if rule.get("triage").and_then(Value::as_str) == Some("skip") {
        "skip"
    } else {
        "run"
    };
    f.insert(Field::Triage, triage.into());
    f.insert(
        Field::DefaultTier,
        rule.get("default_tier").map(shown).unwrap_or_default(),
    );
    f.insert(
        Field::Cap,
        rule.get("cap")
            .filter(|v| !v.is_null())
            .map(shown)
            .unwrap_or_default(),
    );
    for k in LISTS {
        let list = rule
            .get(k.key())
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        f.insert(k, list);
    }
    for k in TEXTS {
        f.insert(k, text(rule.get(k.key())));
    }
    for k in MAPS.into_iter().chain(TIERS) {
        let lines = rule
            .get(k.key())
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .map(|(a, b)| format!("{a} = {}", shown(b)))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        f.insert(k, lines);
    }
    f
}

/// Lines of `key = value`, split at the last `=`, so an ADO area path or Jira component may hold
/// one.
fn pairs(text: &str, label: &str) -> (Vec<(String, String)>, Vec<String>) {
    let mut out = Vec::new();
    let mut errors = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let (k, v) = t
            .rsplit_once('=')
            .map(|(k, v)| (k.trim(), v.trim()))
            .unwrap_or(("", ""));
        if k.is_empty() || v.is_empty() {
            errors.push(format!("{label}: \u{201c}{t}\u{201d} is not name = value."));
        } else {
            out.push((k.to_string(), v.to_string()));
        }
    }
    (out, errors)
}

fn tier_of(text: &str) -> Option<u64> {
    (!text.is_empty() && text.len() <= 2 && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

fn whole(text: &str) -> Option<u64> {
    (!text.is_empty() && text.len() <= 6 && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// The rule `base` with the form's fields set: an empty field is left out of the rule, so core's
/// default holds. Fields the form does not show are kept. Errors name a field the form could not
/// read; core checks the rest.
pub fn rule_of(form: &RuleForm, base: &Map<String, Value>) -> (Map<String, Value>, Vec<String>) {
    let get = |f: Field| form.get(&f).map(String::as_str).unwrap_or_default();
    let mut rule = base.clone();
    let mut errors = Vec::new();
    let set = |rule: &mut Map<String, Value>, k: &str, v: Value, empty: bool| {
        if empty {
            rule.remove(k);
        } else {
            rule.insert(k.into(), v);
        }
    };
    let name = get(Field::Name).trim();
    set(&mut rule, "name", json!(name), name.is_empty());
    let mode = get(Field::Mode);
    rule.insert("mode".into(), json!(mode));
    if mode.is_empty() {
        errors.push("Choose who reviews what this rule imports: Review imports myself, or Let agents triage.".to_string());
    }
    let triage = get(Field::Triage);
    set(
        &mut rule,
        "triage",
        json!(triage),
        triage == "run" || triage.is_empty(),
    );
    for k in LISTS {
        let list: Vec<&str> = get(k)
            .split([',', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let empty = list.is_empty();
        set(&mut rule, k.key(), json!(list), empty);
    }
    for k in TEXTS {
        let t = get(k).trim();
        set(&mut rule, k.key(), json!(t), t.is_empty());
    }
    for k in MAPS {
        let (map, e) = pairs(get(k), k.key());
        errors.extend(e);
        let m: Map<String, Value> = map.into_iter().map(|(a, b)| (a, json!(b))).collect();
        let empty = m.is_empty();
        set(&mut rule, k.key(), Value::Object(m), empty);
    }
    for k in TIERS {
        let (map, e) = pairs(get(k), k.key());
        errors.extend(e);
        let mut tiers = Map::new();
        for (label, t) in map {
            match tier_of(&t) {
                Some(n) => {
                    tiers.insert(label, json!(n));
                }
                None => errors.push(format!(
                    "{}: the tier of \u{201c}{label}\u{201d} is a number, 0 the highest.",
                    k.key()
                )),
            }
        }
        let empty = tiers.is_empty();
        set(&mut rule, k.key(), Value::Object(tiers), empty);
    }
    let tier = get(Field::DefaultTier).trim();
    let t = tier_of(tier);
    if !tier.is_empty() && t.is_none() {
        errors.push("default_tier is a number, 0 the highest.".into());
    }
    set(&mut rule, "default_tier", json!(t), t.is_none());
    let cap = get(Field::Cap).trim();
    let c = whole(cap);
    if !cap.is_empty() && c.is_none() {
        errors.push("cap is a whole number of open roots.".into());
    }
    set(&mut rule, "cap", json!(c), c.is_none());
    (rule, errors)
}

/// A new rule a person starts from, with its mode unchosen: whether agents triage what it imports
/// is the person's choice, said in the form, not a default they may not see (#596).
pub fn blank_rule(n: usize) -> Map<String, Value> {
    let name = if n == 0 {
        "issues".to_string()
    } else {
        format!("rule-{}", n + 1)
    };
    let mut m = Map::new();
    m.insert("name".into(), json!(name));
    m.insert("mode".into(), json!(""));
    m
}

/// What core said of a set of rules.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RulesCheck {
    pub ok: bool,
    pub error: String,
    pub findings: Vec<Finding>,
}

pub fn read_rules_check(text: &str) -> RulesCheck {
    let b: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let findings = b
        .get("findings")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|f| Finding {
                    level: match f.get("level").and_then(Value::as_str) {
                        Some("error") => Level::Error,
                        Some("warn") => Level::Warn,
                        _ => Level::Ok,
                    },
                    scope: text_of(f, "scope"),
                    message: text_of(f, "message"),
                })
                .collect()
        })
        .unwrap_or_default();
    RulesCheck {
        ok: b.get("ok").and_then(Value::as_bool) == Some(true),
        error: text_of(&b, "error"),
        findings,
    }
}

fn text_of(v: &Value, k: &str) -> String {
    text(v.get(k))
}

/// The rule list in a JSON tab: a list of rule objects, or why it is not one.
pub fn parse_rules_text(text: &str) -> Result<Vec<Map<String, Value>>, String> {
    let v: Value =
        serde_json::from_str(text).map_err(|e| format!("rules are not valid JSON: {e}"))?;
    match v {
        Value::Array(a) if a.iter().all(Value::is_object) => Ok(a
            .into_iter()
            .filter_map(|x| match x {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .collect()),
        _ => Err("rules are a JSON list of rule objects".into()),
    }
}

pub fn parse_overrides_text(text: &str) -> Result<Map<String, Value>, String> {
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    let v: Value =
        serde_json::from_str(text).map_err(|e| format!("overrides are not valid JSON: {e}"))?;
    match v {
        Value::Object(m) => Ok(m),
        _ => Err("overrides are a JSON object of rule fields".into()),
    }
}

/// The source a set of rules is for: its vendor, id and access. None for a template.
#[derive(Clone, Debug, PartialEq)]
pub struct ForSource {
    pub vendor: Vendor,
    pub source: String,
    pub write: bool,
}

/// What core says of `choice`: empty when the rules check out, else why not, with the warnings
/// `kbl-ingest check` would add.
pub fn check_choice(
    on: Option<&ForSource>,
    choice: &RuleChoice,
    templates: &[Template],
) -> RulesCheck {
    match on {
        None => read_rules_check(&kbl_wasm::check_template_rules(&to_json(&choice.rules))),
        Some(s) => {
            let template = choice
                .template
                .as_ref()
                .and_then(|t| templates.iter().find(|x| &x.name == t));
            if choice.template.is_some() && template.is_none() {
                return RulesCheck {
                    error: "Pick a template, or add one under Templates.".into(),
                    ..RulesCheck::default()
                };
            }
            let level = if s.write { "write" } else { "read" };
            let (t, o, r) = match template {
                Some(t) => (to_json(&t.rules), to_json(&choice.overrides), String::new()),
                None => (String::new(), String::new(), to_json(&choice.rules)),
            };
            read_rules_check(&kbl_wasm::check_source_rules(
                s.vendor.key(),
                &s.source,
                level,
                &t,
                &o,
                &r,
            ))
        }
    }
}

fn to_json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// Why `source` is not a source id for `vendor`, or an empty string when it is.
pub fn source_problem(vendor: Vendor, source: &str) -> String {
    kbl_wasm::source_id_problem(vendor.key(), source)
}

/// What a person typed or pasted, one per line or comma separated, as source ids for `v`, and
/// what could not be read. A link to the repository or project is read too.
pub fn typed_sources(
    v: Vendor,
    text: &str,
    problem: impl Fn(Vendor, &str) -> String,
) -> (Vec<String>, Vec<String>) {
    let mut ids: Vec<String> = Vec::new();
    let mut problems = Vec::new();
    for raw in text.split(['\n', ',']) {
        let t = raw.trim();
        if t.is_empty() {
            continue;
        }
        let id = format!("{}:{}", v.key(), bare(v, t));
        let why = problem(v, &id);
        if !why.is_empty() {
            problems.push(format!("{t}: {why}"));
        } else if !ids.iter().any(|x| x.eq_ignore_ascii_case(&id)) {
            ids.push(id);
        }
    }
    if ids.len() > MAX_CONNECT {
        problems.push(format!(
            "{} sources: add at most {MAX_CONNECT} at once.",
            ids.len()
        ));
    }
    (ids, problems)
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && let (Some(h), Some(l)) = (
                b.get(i + 1).and_then(|c| hex(*c)),
                b.get(i + 2).and_then(|c| hex(*c)),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn bare(v: Vendor, t: &str) -> String {
    let prefix = format!("{}:", v.key());
    let p = t.strip_prefix(&prefix).unwrap_or(t);
    let rest = p
        .strip_prefix("https://")
        .or_else(|| p.strip_prefix("http://"));
    let Some(rest) = rest else {
        return p.trim_end_matches('/').to_string();
    };
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.rsplit('@').next().unwrap_or(host).to_lowercase();
    let host = host.split(':').next().unwrap_or(&host).to_string();
    let parts: Vec<String> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(decode)
        .collect();
    match v {
        Vendor::Github => parts.iter().take(2).cloned().collect::<Vec<_>>().join("/"),
        Vendor::Gitlab => {
            let end = parts.iter().position(|s| s == "-").unwrap_or(parts.len());
            parts[..end].join("/")
        }
        Vendor::Jira => {
            // https://site/browse/PROJ-12 or https://site/jira/software/projects/PROJ/...
            let at = |w: &str| parts.iter().position(|s| s == w);
            let key = match (at("browse"), at("projects")) {
                (Some(b), _) => parts.get(b + 1).map(|k| match k.rsplit_once('-') {
                    Some((p, n)) if !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) => {
                        p.to_string()
                    }
                    _ => k.clone(),
                }),
                (None, Some(p)) => parts.get(p + 1).cloned(),
                _ => parts.first().cloned(),
            };
            format!("{host}/{}", key.unwrap_or_default())
        }
        Vendor::Ado => {
            // https://dev.azure.com/org/Project/... ; a visualstudio.com host names the
            // organization.
            match host.strip_suffix(".visualstudio.com") {
                Some(org) => format!("{org}/{}", parts.first().cloned().unwrap_or_default()),
                None => parts.iter().take(2).cloned().collect::<Vec<_>>().join("/"),
            }
        }
    }
}

// --- The editor ---

/// The rules editor as it stands: a template with overrides, or rules of the source's own shown
/// as a form, one rule at a time, or as JSON. The form keeps what was typed, so a field reads
/// back as the person wrote it until they move to another rule.
#[derive(Clone, Debug, PartialEq)]
pub struct Editor {
    /// Rules from a template, with overrides. Never for a template itself.
    pub from_template: bool,
    pub rules: Vec<Map<String, Value>>,
    /// The rule the form shows.
    pub at: usize,
    pub form: RuleForm,
    pub form_errors: Vec<String>,
    pub json: bool,
    pub json_text: String,
    pub json_error: String,
    pub template: String,
    pub overrides: String,
}

fn pretty<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

impl Editor {
    /// An editor on `initial`. A source with no rules of its own starts from one blank rule.
    pub fn new(initial: &RuleChoice, templates: &[Template], for_source: bool) -> Editor {
        let rules = if initial.rules.is_empty() {
            vec![blank_rule(0)]
        } else {
            initial.rules.clone()
        };
        let mut e = Editor {
            from_template: for_source && initial.template.is_some(),
            json_text: pretty(&rules),
            rules,
            at: 0,
            form: RuleForm::new(),
            form_errors: Vec::new(),
            json: false,
            json_error: String::new(),
            template: initial
                .template
                .clone()
                .or_else(|| templates.first().map(|t| t.name.clone()))
                .unwrap_or_default(),
            overrides: if initial.overrides.is_empty() {
                String::new()
            } else {
                pretty(&initial.overrides)
            },
        };
        e.select(0);
        e
    }

    /// Shows rule `at` in the form.
    pub fn select(&mut self, at: usize) {
        self.at = at.min(self.rules.len().saturating_sub(1));
        let base = self
            .rules
            .get(self.at)
            .cloned()
            .unwrap_or_else(|| blank_rule(self.at));
        self.form = form_of(&base);
        self.form_errors = rule_of(&self.form, &base).1;
    }

    pub fn set_field(&mut self, f: Field, v: String) {
        self.form.insert(f, v);
        let base = self.rules.get(self.at).cloned().unwrap_or_default();
        let (rule, errors) = rule_of(&self.form, &base);
        if let Some(r) = self.rules.get_mut(self.at) {
            *r = rule;
        }
        self.form_errors = errors;
        self.json_text = pretty(&self.rules);
    }

    pub fn add_rule(&mut self) {
        self.rules.push(blank_rule(self.rules.len()));
        self.json_text = pretty(&self.rules);
        self.select(self.rules.len() - 1);
    }

    pub fn delete_rule(&mut self) {
        if self.rules.len() > 1 {
            self.rules.remove(self.at);
            self.json_text = pretty(&self.rules);
            self.select(self.at.saturating_sub(1));
        }
    }

    pub fn show_json(&mut self) {
        self.json = true;
        self.json_text = pretty(&self.rules);
        self.json_error.clear();
    }

    /// Back to the form, unless the JSON cannot be read: the form cannot show it, and the JSON
    /// tab says why.
    pub fn show_form(&mut self) -> bool {
        if !self.json_error.is_empty() {
            return false;
        }
        self.json = false;
        self.select(self.at);
        true
    }

    pub fn set_json(&mut self, text: String) {
        match parse_rules_text(&text) {
            Ok(r) => {
                self.json_error.clear();
                self.rules = if r.is_empty() { vec![blank_rule(0)] } else { r };
            }
            Err(e) => self.json_error = e,
        }
        self.json_text = text;
    }

    /// The rules as they stand, or why they cannot be read.
    pub fn choice(&self) -> Result<RuleChoice, String> {
        if self.from_template {
            let overrides = parse_overrides_text(&self.overrides)?;
            return Ok(RuleChoice {
                template: Some(self.template.clone()).filter(|t| !t.is_empty()),
                overrides,
                rules: Vec::new(),
            });
        }
        let rules = if self.json {
            parse_rules_text(&self.json_text)?
        } else {
            self.rules.clone()
        };
        Ok(RuleChoice {
            template: None,
            overrides: Map::new(),
            rules,
        })
    }

    /// What the editor says of its rules: the form's or the JSON's own error first, then core's.
    pub fn verdict(&self, on: Option<&ForSource>, templates: &[Template]) -> RulesCheck {
        let refused = |error: String| RulesCheck {
            error,
            ..RulesCheck::default()
        };
        if !self.from_template && self.json && !self.json_error.is_empty() {
            return refused(self.json_error.clone());
        }
        if !self.from_template && !self.json && !self.form_errors.is_empty() {
            return refused(self.form_errors[0].clone());
        }
        if self.from_template && self.template.is_empty() {
            return refused("Pick a template, or add one under Templates.".into());
        }
        match self.choice() {
            Err(e) => refused(e),
            Ok(c) => check_choice(on, &c, templates),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn typed_sources_read_ids_and_links_and_say_what_they_cannot_read() {
        let (ids, problems) = typed_sources(
            Vendor::Github,
            "GetFelix/felix\nhttps://github.com/GetFelix/kbl/issues/3, getfelix/felix\nnot-a-repo",
            source_problem,
        );
        assert_eq!(ids, ["github:GetFelix/felix", "github:GetFelix/kbl"]);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].starts_with("not-a-repo: "), "{problems:?}");
        assert!(problems[0].contains("owner/name"), "{problems:?}");
        let one = |v, t| typed_sources(v, t, source_problem).0;
        assert_eq!(
            one(Vendor::Jira, "https://example.atlassian.net/browse/OPS-12"),
            ["jira:example.atlassian.net/OPS"]
        );
        assert_eq!(
            one(Vendor::Ado, "https://dev.azure.com/contoso/Web/_workitems"),
            ["ado:contoso/Web"]
        );
        assert_eq!(
            one(Vendor::Gitlab, "https://gitlab.com/g/sub/p/-/issues/1"),
            ["gitlab:g/sub/p"]
        );
        let many: Vec<String> = (0..101).map(|i| format!("o/r{i}")).collect();
        let (_, p) = typed_sources(Vendor::Github, &many.join("\n"), source_problem);
        assert!(p.last().unwrap().contains("at most 100"));
    }

    #[test]
    fn the_rules_form_edits_its_fields_and_keeps_the_rest_of_the_rule() {
        let base = obj(
            json!({ "name": "bugs", "mode": "admit", "labels_any": ["bug"], "comment": true, "label_types": { "bug": "fix" }, "jql": "type = Bug", "components": { "API": "o/api" }, "priority_labels": { "p0": 0 } }),
        );
        let mut form = form_of(&base);
        assert_eq!(form[&Field::LabelsAny], "bug");
        assert_eq!(form[&Field::Components], "API = o/api");
        assert_eq!(form[&Field::PriorityLabels], "p0 = 0");
        form.insert(Field::LabelsAny, "bug, crash".into());
        form.insert(Field::LabelsExcluded, String::new());
        form.insert(Field::PriorityLabels, "p0 = 0\np1 = 1".into());
        form.insert(Field::Cap, "5".into());
        form.insert(Field::AreaPaths, "Web\\UI = o/ui".into());
        let (rule, errors) = rule_of(&form, &base);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(rule["labels_any"], json!(["bug", "crash"]));
        assert_eq!(rule["priority_labels"], json!({ "p0": 0, "p1": 1 }));
        assert_eq!(rule["area_paths"], json!({ "Web\\UI": "o/ui" }));
        assert_eq!(rule["cap"], json!(5));
        assert_eq!(
            rule["comment"],
            json!(true),
            "a field the form does not show is kept"
        );
        assert_eq!(rule["label_types"], json!({ "bug": "fix" }));
        assert!(
            !rule.contains_key("labels_excluded"),
            "an empty field leaves core's default"
        );
        form.insert(Field::PriorityLabels, "p0 = high".into());
        form.insert(Field::Cap, "lots".into());
        assert_eq!(rule_of(&form, &base).1.len(), 2);
    }

    #[test]
    fn a_new_rule_leaves_who_reviews_unchosen() {
        let f = form_of(&blank_rule(0));
        assert_eq!(f[&Field::Mode], "");
        assert!(
            rule_of(&f, &Map::new()).1[0].contains("Choose who reviews what this rule imports")
        );
        let mut f2 = f.clone();
        f2.insert(Field::Mode, "admit".into());
        assert!(rule_of(&f2, &Map::new()).1.is_empty());
        assert_eq!(
            form_of(&obj(json!({ "name": "old" })))[&Field::Mode],
            "propose"
        );
        assert_eq!(blank_rule(2)["name"], json!("rule-3"));
    }

    #[test]
    fn the_json_tab_and_the_form_check_through_core() {
        let on = |v, s: &str| ForSource {
            vendor: v,
            source: s.into(),
            write: false,
        };
        let own = |rules: Value| RuleChoice {
            template: None,
            overrides: Map::new(),
            rules: rules
                .as_array()
                .unwrap()
                .iter()
                .map(|r| obj(r.clone()))
                .collect(),
        };
        let gh = on(Vendor::Github, "github:o/r");
        assert!(
            check_choice(
                Some(&gh),
                &own(json!([{ "name": "all", "mode": "propose" }])),
                &[]
            )
            .ok
        );
        let jql = check_choice(
            Some(&gh),
            &own(json!([{ "name": "all", "mode": "propose", "jql": "project = X" }])),
            &[],
        );
        assert!(!jql.ok);
        assert!(jql.error.to_lowercase().contains("jira"), "{}", jql.error);
        let jira = on(Vendor::Jira, "jira:example.atlassian.net/OPS");
        let order = check_choice(
            Some(&jira),
            &own(
                json!([{ "name": "all", "mode": "propose", "jql": "type = Bug ORDER BY created" }]),
            ),
            &[],
        );
        assert!(order.error.contains("ORDER BY"), "{}", order.error);
        assert_eq!(
            parse_rules_text("{\"name\":\"x\"}"),
            Err("rules are a JSON list of rule objects".into())
        );
        assert!(
            parse_rules_text("[{")
                .unwrap_err()
                .contains("not valid JSON")
        );
        let t = check_choice(
            None,
            &own(json!([{ "name": "a", "mode": "propose", "repo": "o/r" }])),
            &[],
        );
        assert!(t.error.contains("repo"), "{}", t.error);
        let missing = RuleChoice {
            template: Some("gone".into()),
            ..RuleChoice::default()
        };
        assert!(
            check_choice(Some(&gh), &missing, &[])
                .error
                .contains("Pick a template")
        );
        assert!(parse_overrides_text("[1]").is_err());
        assert_eq!(parse_overrides_text("  "), Ok(Map::new()));
    }

    #[test]
    fn the_editor_keeps_what_was_typed_and_moves_between_form_and_json() {
        let on = ForSource {
            vendor: Vendor::Github,
            source: "github:o/r".into(),
            write: false,
        };
        let mut e = Editor::new(&RuleChoice::default(), &[], true);
        assert!(!e.from_template);
        assert!(
            e.verdict(Some(&on), &[])
                .error
                .contains("Choose who reviews")
        );
        e.set_field(Field::Mode, "admit".into());
        e.set_field(Field::LabelsAny, "bug, ".into());
        assert_eq!(
            e.form[&Field::LabelsAny],
            "bug, ",
            "the field reads back as typed"
        );
        assert_eq!(e.rules[0]["labels_any"], json!(["bug"]));
        assert!(
            e.verdict(Some(&on), &[]).ok,
            "{:?}",
            e.verdict(Some(&on), &[])
        );
        e.add_rule();
        assert_eq!((e.at, e.rules.len()), (1, 2));
        e.delete_rule();
        assert_eq!((e.at, e.rules.len()), (0, 1));
        e.show_json();
        e.set_json("[{".into());
        assert!(e.verdict(Some(&on), &[]).error.contains("not valid JSON"));
        assert!(!e.show_form(), "the form cannot show JSON it cannot read");
        e.set_json("[{\"name\":\"x\",\"mode\":\"propose\"}]".into());
        assert!(e.show_form());
        assert_eq!(e.form[&Field::Name], "x");
        let t = Template {
            name: "std".into(),
            rules: vec![obj(json!({ "name": "a", "mode": "propose" }))],
        };
        let from = RuleChoice {
            template: Some("std".into()),
            ..RuleChoice::default()
        };
        let mut e = Editor::new(&from, std::slice::from_ref(&t), true);
        assert!(e.from_template);
        assert!(e.verdict(Some(&on), std::slice::from_ref(&t)).ok);
        e.overrides = "{".into();
        assert!(
            e.verdict(Some(&on), std::slice::from_ref(&t))
                .error
                .contains("overrides")
        );
        assert!(
            !Editor::new(&from, &[t], false).from_template,
            "a template has no template"
        );
    }

    #[test]
    fn a_template_shows_every_vendors_fields_once() {
        let all = fields_for(None);
        assert_eq!(&all[..3], &Field::COMMON[..3]);
        assert!(all.contains(&Field::Jql) && all.contains(&Field::AdoQuery));
        let mut seen = all.clone();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), all.len());
        assert!(!fields_for(Some(Vendor::Github)).contains(&Field::Jql));
    }
}
