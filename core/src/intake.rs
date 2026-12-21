//! Intake rules: which upstream issues ingest takes and what it does with
//! them. One schema for `ingest.json` and for the rules a team saves on the
//! tracker (`rules_set`, `rules_template_set` in [`crate::org`]), so ingest,
//! the tracker's fold and the dashboard all parse and check them alike.
//!
//! The checks here need only the rules and the vendor. Checks that need the
//! worker's own settings (a Jira site, a GitLab subgroup map) or its
//! credential stay in ingest.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::work::TIERS;

/// The longest rule name that can skip triage: the tracker keeps the name as
/// the reason triage was skipped and refuses a longer one.
pub const MAX_SKIP_NAME_BYTES: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// A matching issue becomes a root at once.
    Admit,
    /// A matching issue waits in Triage until a person accepts it.
    Propose,
}

/// What an admitted root does before it can be fixed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Triage {
    /// The root starts with a triage item and an augment item.
    #[default]
    Run,
    /// The issue is already specified: the root goes straight to Ready to fix
    /// with no children.
    Skip,
}

/// One intake rule: the vendor's filter, combined with AND, plus what to do with a match.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub name: String,
    pub repo: String,
    /// Every one of these labels.
    #[serde(default)]
    pub labels_all: Vec<String>,
    /// At least one of these, when any are listed.
    #[serde(default)]
    pub labels_any: Vec<String>,
    #[serde(default)]
    pub labels_excluded: Vec<String>,
    pub milestone: Option<String>,
    pub assignee: Option<String>,
    #[serde(rename = "type")]
    pub issue_type: Option<String>,
    pub mode: Mode,
    /// What an `admit` rule does with an issue whose author has no write
    /// access to the repo. Unset or `propose`: it waits in Triage as a
    /// proposal, and only a person accepts it. `admit` turns the gate off.
    /// GitHub only.
    #[serde(default)]
    pub outside_authors: Option<Mode>,
    /// `skip` admits a match with no triage or augment item. Only with `admit`.
    #[serde(default)]
    pub triage: Triage,
    /// Jira: the JQL filter, combined with the project in `repo`
    /// (`site/PROJ`).
    pub jql: Option<String>,
    /// Jira: component name to the repository agents work in. The first
    /// listed component with a mapping wins; `target_repo` is the fallback.
    #[serde(default)]
    pub components: BTreeMap<String, String>,
    /// Azure DevOps: a saved query, by id or path (`Shared Queries/Agent`),
    /// that picks the work items. Without it the tag filters above decide.
    pub ado_query: Option<String>,
    /// Azure DevOps: area path to the repository agents work in. An item
    /// takes the longest listed path that is its area or an ancestor of it;
    /// `target_repo` is the fallback.
    #[serde(default)]
    pub area_paths: BTreeMap<String, String>,
    /// Set when the worker's source is Azure DevOps.
    #[serde(skip)]
    pub ado: bool,
    /// Set when the worker's source is GitLab.
    #[serde(skip)]
    pub gitlab: bool,
    /// Jira, Azure DevOps and GitLab: comment on the issue when an agent's pull
    /// request is linked.
    #[serde(default)]
    pub comment: bool,
    /// Jira and Azure DevOps: add the pull request as a link on the issue.
    #[serde(default)]
    pub link_pr: bool,
    /// Jira: the workflow transition to apply when a pull request is linked
    /// (for example "In Review") and when it merges (for example "Done").
    /// Skipped when the workflow does not offer it. Azure DevOps: the state
    /// to set, skipped when the work item's process refuses it.
    pub transition_on_pr: Option<String>,
    pub transition_on_merge: Option<String>,
    /// Open roots this rule may have at once.
    pub cap: Option<u32>,
    #[serde(default = "default_tier")]
    pub default_tier: u8,
    /// Label to tier. The lowest tier among an issue's labels wins.
    #[serde(default)]
    pub priority_labels: BTreeMap<String, u8>,
    /// Milestone (fix version, iteration) to tier. With `priority_labels`
    /// the lowest tier wins.
    #[serde(default)]
    pub milestone_tiers: BTreeMap<String, u8>,
    /// Label (tag) to the item's type or area, set when the issue is taken
    /// and again when its labels change. The value must be in the team's
    /// vocabulary or the tracker refuses it. A person's or triage's choice is kept.
    #[serde(default)]
    pub label_types: BTreeMap<String, String>,
    #[serde(default)]
    pub label_areas: BTreeMap<String, String>,
    /// Label (tag) to something the work needs, such as `azure` or `gpu`. An
    /// issue with several mapped labels needs all of them. The values must be
    /// in the team's vocabulary's `needs`, or the tracker refuses the set.
    #[serde(default)]
    pub label_needs: BTreeMap<String, String>,
    /// The repository agents work in; the issue's own when unset.
    pub target_repo: Option<String>,
    /// Ingest opens an issue in `repo` for a prerequisite that targets it,
    /// once a person accepts the prerequisite. Needs issues: write there.
    #[serde(default)]
    pub open_prerequisites: bool,
    /// The opened issue names the issue waiting on it. Off by default, so a
    /// private repo's issue is never named in a public one.
    #[serde(default)]
    pub link_waiter: bool,
    /// GitHub: ingest comments on the issue when its item, or one under it,
    /// waits on a person: an agent's question, an unclear triage or used up
    /// tries. The comment carries the agent's question, so everyone who reads
    /// the issue reads it. Needs issues: write.
    #[serde(default)]
    pub ask_on_issue: bool,
    /// GitHub: the deployment environments ingest watches for this repo's
    /// merged roots (`production`, `staging`). Unset, it watches up to 8,
    /// production environments first and transient (per-pull-request)
    /// ones never. A name must be a valid environment name; at most 8.
    #[serde(default)]
    pub deploy_environments: Vec<String>,
}

fn default_tier() -> u8 {
    2
}

impl Rule {
    /// Whether the rule writes to its source: a comment, a link, a
    /// transition, or an opened prerequisite issue.
    pub fn writes_back(&self) -> bool {
        self.comment
            || self.link_pr
            || self.transition_on_pr.is_some()
            || self.transition_on_merge.is_some()
            || self.open_prerequisites
            || self.ask_on_issue
    }
}

/// Whether JQL has an ORDER BY outside its quoted strings. Ingest appends
/// its own, and Jira rejects a search with two.
pub fn has_order_by(jql: &str) -> bool {
    let mut quote = None;
    let mut out = String::new();
    for c in jql.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None => out.push(c),
        }
    }
    let words: Vec<String> = out
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    words.windows(2).any(|w| w[0] == "order" && w[1] == "by")
}

/// The checks every rule list passes for a worker of `vendor` (`github`,
/// `jira`, `ado`, `gitlab`), whoever saved it. The message names the rule.
pub fn check_rules(vendor: &str, rules: &[Rule]) -> Result<(), String> {
    let mut seen = HashSet::new();
    for r in rules {
        if !seen.insert(&r.name) {
            return Err(format!("rule {:?} is listed twice", r.name));
        }
        check_rule(vendor, r)?;
    }
    Ok(())
}

/// One rule's checks for a worker of `vendor`.
pub fn check_rule(vendor: &str, r: &Rule) -> Result<(), String> {
    let fail = |why: &str| Err(format!("rule {:?}: {why}", r.name));
    if r.deploy_environments.len() > crate::work::MAX_DEPLOY_ENVS
        || r.deploy_environments
            .iter()
            .any(|e| !crate::work_fold::env_ok(e))
    {
        return fail("deploy_environments takes at most 8 valid environment names");
    }
    if r.name.is_empty() || r.name.chars().any(char::is_control) {
        return fail("a name is not empty and has no control characters");
    }
    if r.triage == Triage::Skip && r.name.len() > MAX_SKIP_NAME_BYTES {
        return fail("a name over 120 bytes cannot be used with triage \"skip\"");
    }
    if r.triage == Triage::Skip && r.mode != Mode::Admit {
        return fail("triage \"skip\" is for mode \"admit\"; a proposed issue waits for a person");
    }
    let write_back =
        r.comment || r.link_pr || r.transition_on_pr.is_some() || r.transition_on_merge.is_some();
    if vendor != "jira" && (r.jql.is_some() || !r.components.is_empty()) {
        return fail("jql and components are for jira");
    }
    if vendor != "ado" && (r.ado_query.is_some() || !r.area_paths.is_empty()) {
        return fail("ado_query and area_paths are for ado");
    }
    if vendor != "github" && r.outside_authors.is_some() {
        return fail("outside_authors is for github, the source that reads a login's access");
    }
    if vendor == "github" && write_back {
        return fail("comment, link_pr and transitions are for jira, ado and gitlab");
    }
    if vendor != "github" && r.ask_on_issue {
        return fail("ask_on_issue is for github");
    }
    if vendor == "gitlab" {
        if r.link_pr {
            return fail("link_pr is not for gitlab; the comment names the merge request");
        }
        if ![&r.transition_on_pr, &r.transition_on_merge]
            .into_iter()
            .flatten()
            .all(|t| matches!(t.as_str(), "close" | "reopen"))
        {
            return fail("a gitlab transition is close or reopen");
        }
    }
    if vendor == "jira" {
        match &r.jql {
            None => return fail("a jira rule needs a jql filter"),
            Some(jql) if has_order_by(jql) => {
                return fail("jql must not have ORDER BY; ingest orders the search itself");
            }
            Some(_) => {}
        }
    }
    if vendor == "ado" {
        if let Some(q) = &r.ado_query
            && (q.trim().is_empty()
                || q.chars().any(char::is_control)
                || q.split('/').any(|seg| seg == ".." || seg == "."))
        {
            return fail("ado_query is a query id or a path such as Shared Queries/Agent");
        }
        if !r
            .area_paths
            .keys()
            .all(|k| !k.trim().is_empty() && !k.chars().any(char::is_control))
        {
            return fail("an area path is not empty");
        }
    }
    if !r.repo.contains('/') {
        return fail("repo is owner/name");
    }
    let tiers_ok = r.default_tier < TIERS
        && r.priority_labels
            .values()
            .chain(r.milestone_tiers.values())
            .all(|t| *t < TIERS);
    if !tiers_ok {
        return fail("a tier is 0 to 3");
    }
    Ok(())
}

/// The vendors a source can be connected for.
pub const VENDORS: [&str; 4] = ["github", "gitlab", "jira", "ado"];

/// The repo part of a source id (`github:owner/name`, `gitlab:group/sub/project`,
/// `jira:site/PROJ`, `ado:organization/Project`), checked for its vendor's shape.
/// Whether a Jira site, Azure DevOps organization or GitLab group is the one
/// a worker serves is checked by that worker, which knows its own settings.
pub fn source_repo<'a>(vendor: &str, source: &'a str) -> Result<&'a str, String> {
    if !VENDORS.contains(&vendor) {
        return Err(format!(
            "{vendor:?} is not a vendor: github, gitlab, jira or ado"
        ));
    }
    let Some(repo) = source
        .strip_prefix(vendor)
        .and_then(|r| r.strip_prefix(':'))
    else {
        return Err(format!("source {source:?} is not {vendor}:..."));
    };
    let segments: Vec<&str> = repo.split('/').collect();
    let plain = |s: &str| {
        !s.is_empty()
            && s.trim() == s
            && !s.chars().any(|c| c.is_control() || c == '#' || c == '\\')
            && s != "."
            && s != ".."
    };
    let (shape, ok) = match vendor {
        "gitlab" => (
            "group/project, or group/subgroup/project",
            segments.len() >= 2,
        ),
        "jira" => ("site/PROJECT", segments.len() == 2),
        "ado" => ("organization/project", segments.len() == 2),
        _ => ("owner/name", segments.len() == 2),
    };
    if !ok || !segments.iter().all(|s| plain(s)) {
        return Err(format!(
            "source {source:?}: a {vendor} source is {vendor}:{shape}"
        ));
    }
    Ok(repo)
}

/// A rule list saved as a template: each rule a full rule but for `repo`,
/// which is the repo of each source that names the template. Its vendor's
/// checks run when a source names it.
pub fn check_template(rules: &[serde_json::Value]) -> Result<(), String> {
    let mut names = HashSet::new();
    for (i, r) in rules.iter().enumerate() {
        let serde_json::Value::Object(map) = r else {
            return Err(format!("rule {i} is not an object"));
        };
        let name = map.get("name").and_then(|n| n.as_str()).unwrap_or("");
        if map.contains_key("repo") {
            return Err(format!(
                "rule {name:?}: a template names no repo; each source fills in its own"
            ));
        }
        let mut placed = map.clone();
        placed.insert("repo".into(), "template/rules".into());
        let rule: Rule = serde_json::from_value(serde_json::Value::Object(placed))
            .map_err(|e| format!("rule {name:?}: {e}"))?;
        if !names.insert(rule.name) {
            return Err(format!("rule {name:?} is listed twice"));
        }
    }
    Ok(())
}

/// A source's rules as its worker reads them: `template` (the saved
/// template's rules) with `overrides` set on each rule, or `rules` whole.
/// `repo` is filled in with the source's own and may not name another,
/// and each name gets `@repo` so the rules of many sources on one worker
/// stay apart. Every rule then passes [`check_rules`] for `vendor`.
pub fn resolve_rules(
    vendor: &str,
    source: &str,
    template: Option<&[serde_json::Value]>,
    overrides: &serde_json::Map<String, serde_json::Value>,
    rules: &[serde_json::Value],
) -> Result<(Vec<serde_json::Value>, Vec<Rule>), String> {
    use serde_json::Value;
    let repo = source_repo(vendor, source)?;
    let base = match template {
        Some(_) if !rules.is_empty() => {
            return Err("a source takes a template or a rule list, not both".into());
        }
        Some(t) => t,
        None if !overrides.is_empty() => {
            return Err("overrides apply to a template's rules".into());
        }
        None => rules,
    };
    if overrides.contains_key("name") || overrides.contains_key("repo") {
        return Err("overrides do not set name or repo".into());
    }
    let mut out = Vec::with_capacity(base.len());
    for (i, rule) in base.iter().enumerate() {
        let Value::Object(map) = rule else {
            return Err(format!("rule {i} is not an object"));
        };
        let Some(Value::String(name)) = map.get("name") else {
            return Err(format!("rule {i} has no name"));
        };
        let same_repo = |r: &str| match vendor {
            "jira" => r == repo,
            _ => r.eq_ignore_ascii_case(repo),
        };
        match map.get("repo") {
            None => {}
            Some(Value::String(r)) if same_repo(r) => {}
            Some(_) => {
                return Err(format!(
                    "rule {name:?}: repo is the source's own, {repo}, or left out"
                ));
            }
        }
        let mut map = map.clone();
        for (k, v) in overrides {
            map.insert(k.clone(), v.clone());
        }
        map.insert("name".into(), Value::String(format!("{name}@{repo}")));
        map.insert("repo".into(), Value::String(repo.to_owned()));
        out.push(Value::Object(map));
    }
    let parsed: Vec<Rule> = out
        .iter()
        .map(|v| {
            serde_json::from_value(v.clone())
                .map_err(|e| format!("rule {:?}: {e}", v["name"].as_str().unwrap_or("")))
        })
        .collect::<Result<_, _>>()?;
    check_rules(vendor, &parsed)?;
    Ok((out, parsed))
}

/// Why rules may not run on a source proven read only: the first rule
/// that writes back.
pub fn read_only_problem(rules: &[Rule]) -> Option<String> {
    rules.iter().find(|r| r.writes_back()).map(|r| {
        format!(
            "rule {:?} writes back (a comment, link, transition or opened issue), and the source is connected read only",
            r.name
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Ok,
    Warn,
    Error,
}

/// One line of a config check.
#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub level: Level,
    /// What was checked: `config`, `tracker`, `github`, `repo owner/name`, `rule name`.
    pub scope: String,
    pub message: String,
}

impl Finding {
    pub fn new(level: Level, scope: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            level,
            scope: scope.into(),
            message: message.into(),
        }
    }
}

/// Rules that parse but will do something surprising.
pub fn rule_findings(vendor: &str, rules: &[Rule]) -> Vec<Finding> {
    let mut out = Vec::new();
    for r in rules {
        let scope = format!("rule {}", r.name);
        if r.cap == Some(0) {
            out.push(Finding::new(
                Level::Warn,
                &scope,
                "cap is 0: nothing will be imported",
            ));
        }
        // Under `propose` an open filter is the first-run setup: every issue waits in Triage for a
        // person, and no agent reads one before it is accepted. Only `admit` hands them to agents.
        if vendor == "github" && is_open_filter(r) && r.mode == Mode::Admit {
            out.push(Finding::new(
                Level::Warn,
                &scope,
                format!(
                    "no label, milestone, assignee or type filter: it takes every open issue in {}",
                    r.repo
                ),
            ));
        }
        if r.transition_on_merge.is_some() {
            out.push(Finding::new(
                Level::Warn,
                &scope,
                "transition_on_merge fires only when a merged pr_status comes from elsewhere; a Jira worker records no merges",
            ));
        }
    }
    out
}

fn is_open_filter(r: &Rule) -> bool {
    r.labels_all.is_empty()
        && r.labels_any.is_empty()
        && r.milestone.is_none()
        && r.assignee.is_none()
        && r.issue_type.is_none()
}

#[cfg(test)]
mod tests;
