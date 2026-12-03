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
    if vendor == "github" && write_back {
        return fail("comment, link_pr and transitions are for jira, ado and gitlab");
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
        if vendor == "github" && is_open_filter(r) {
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
