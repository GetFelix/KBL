//! The first import (#781): what a new source's rule starts as, why a source with nothing
//! imported has nothing, whether a rule change leaves issues waiting that agents should now
//! triage, and how a Triage selection splits into the calls the tracker takes. Pure, so the
//! words and the order of reasons are tested without a page.

use serde_json::{Map, Value, json};

use crate::logic::sources::{RuleChoice, Template};
use crate::model::{SourceSync, Stalled};

// --- The rule a new source starts with ---

/// What the add-source form offers for a source's rules, besides a template.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Import {
    /// Every open issue, each waiting in Triage for a person: `propose`, no filter.
    #[default]
    All,
    /// Only issues carrying a label, each waiting in Triage: `propose` with `labels_any`.
    Label,
    /// Every open issue, with triage and augment queued for agents: `admit`, no filter.
    Agents,
}

impl Import {
    pub const ALL: [Import; 3] = [Import::All, Import::Label, Import::Agents];

    pub fn key(self) -> &'static str {
        match self {
            Import::All => "all",
            Import::Label => "label",
            Import::Agents => "agents",
        }
    }

    pub fn parse(key: &str) -> Option<Import> {
        Import::ALL.into_iter().find(|i| i.key() == key)
    }

    pub fn text(self) -> &'static str {
        match self {
            Import::All => "Import all open issues for review",
            Import::Label => "Only issues with a label",
            Import::Agents => "Let agents triage everything",
        }
    }

    /// One line on what the choice does and what agents will do.
    pub fn hint(self) -> &'static str {
        match self {
            Import::All => {
                "Every open issue arrives in Triage. Agents do nothing until you accept an issue or choose Let agents triage on a selection."
            }
            Import::Label => {
                "Only issues that carry one of these labels arrive, in Triage. Agents do nothing until you accept one."
            }
            Import::Agents => {
                "Every open issue arrives with a triage and an augment item that agents take at once. Issues from authors without write access still wait for you."
            }
        }
    }
}

/// The labels typed, split on commas and spaces, without repeats.
pub fn labels_of(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in text
        .split(|c: char| c == ',' || c.is_whitespace())
        .map(str::trim)
        .filter(|l| !l.is_empty())
    {
        if !out.iter().any(|o| o == l) {
            out.push(l.to_string());
        }
    }
    out
}

/// The rules a source added with `import` starts with: one rule, named for what it takes.
/// `Err` is what to tell the person, for a label choice with no label.
pub fn start_rules(import: Import, label: &str) -> Result<RuleChoice, &'static str> {
    let mut r = Map::new();
    match import {
        Import::All => {
            r.insert("name".into(), json!("issues"));
            r.insert("mode".into(), json!("propose"));
        }
        Import::Label => {
            let labels = labels_of(label);
            if labels.is_empty() {
                return Err("Name the label an issue needs to be imported.");
            }
            r.insert("name".into(), json!("labelled"));
            r.insert("mode".into(), json!("propose"));
            r.insert("labels_any".into(), json!(labels));
        }
        Import::Agents => {
            r.insert("name".into(), json!("issues"));
            r.insert("mode".into(), json!("admit"));
        }
    }
    Ok(RuleChoice {
        rules: vec![r],
        ..RuleChoice::default()
    })
}

// --- Why a source has imported nothing ---

/// The first reason a source that imported nothing has none, in this order.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    Paused,
    /// The gateway reports its vendor's workers have never completed a poll.
    NoWorker,
    /// The worker's last read failed with this HTTP status.
    Failed(u32),
    /// Every rule has a filter; this names them, and nothing carried it.
    Filter(String),
    /// Every rule has a cap of 0.
    Cap,
    /// Nothing above applies, or a signal needed to say is missing; the text says which.
    Unknown(&'static str),
}

/// What the page knows of a source's reading, all of it from the tracker's answers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub paused: bool,
    /// The HTTP status of the worker's last failed read of the repository.
    pub failing: Option<u32>,
    /// What the gateway reports of the vendor's polling: per vendor, never per repository.
    pub sync: Option<SyncKnown>,
    /// Open roots from the source.
    pub open: u32,
    /// When the source's latest root arrived, 0 for never.
    pub last_import_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SyncKnown {
    /// When the vendor's last poll succeeded, None when none has.
    pub last_ms: Option<f64>,
}

/// The vendor's sync as the gateway reports it, from the per-vendor counts.
pub fn sync_of(vendor: &str, sources: &[crate::model::SourceCount]) -> Option<SyncKnown> {
    sources
        .iter()
        .find(|s| s.source == vendor)
        .and_then(|s| s.sync.as_ref())
        .map(|SourceSync { last_ms, .. }| SyncKnown { last_ms: *last_ms })
}

/// The status a failing source has: the stall the worker reported for its repository, if any.
pub fn failing_of(
    vendor: &str,
    repo: &str,
    stalled: &[Stalled],
    key: impl Fn(&str, &str) -> String,
) -> Option<u32> {
    let k = key(vendor, repo);
    stalled
        .iter()
        .find(|s| {
            s.source == vendor
                && (key(&s.source, &s.repo) == k || s.repo.eq_ignore_ascii_case(repo))
        })
        .map(|s| s.status)
}

fn has_filter(r: &Map<String, Value>) -> bool {
    let set = |k: &str| match r.get(k) {
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Null) | None => false,
        Some(_) => true,
    };
    [
        "labels_all",
        "labels_any",
        "milestone",
        "assignee",
        "issue_type",
        "jql",
        "ado_query",
    ]
    .iter()
    .any(|k| set(k))
}

/// A rule's filter in words, such as `labels_any: bug, ready`.
fn filter_text(r: &Map<String, Value>) -> String {
    let mut parts = Vec::new();
    for k in [
        "labels_all",
        "labels_any",
        "milestone",
        "assignee",
        "issue_type",
        "jql",
        "ado_query",
    ] {
        match r.get(k) {
            Some(Value::Array(a)) if !a.is_empty() => {
                let items: Vec<&str> = a.iter().filter_map(Value::as_str).collect();
                parts.push(format!("{k}: {}", items.join(", ")));
            }
            Some(Value::String(s)) if !s.is_empty() => parts.push(format!("{k}: {s}")),
            _ => {}
        }
    }
    parts.join("; ")
}

/// The first reason a source with nothing imported has none, or None when it has imported
/// something. `rules` are the source's effective rules when the page has them, else None: the
/// list does not carry them, the detail does.
pub fn zero_reason(r: &Reading, rules: Option<&[Map<String, Value>]>) -> Option<Why> {
    if r.open > 0 || r.last_import_ms > 0.0 {
        return None;
    }
    if r.paused {
        return Some(Why::Paused);
    }
    if let Some(SyncKnown { last_ms: None }) = r.sync {
        return Some(Why::NoWorker);
    }
    if let Some(code) = r.failing {
        return Some(Why::Failed(code));
    }
    if let Some(rules) = rules.filter(|r| !r.is_empty()) {
        if rules.iter().all(has_filter) {
            let list: Vec<String> = rules.iter().map(filter_text).collect();
            return Some(Why::Filter(list.join(" | ")));
        }
        if rules
            .iter()
            .all(|r| r.get("cap").and_then(Value::as_u64) == Some(0))
        {
            return Some(Why::Cap);
        }
    }
    Some(Why::Unknown(match (r.sync, rules) {
        (None, _) => {
            "The gateway reports no read times, so a worker that is not reading cannot be ruled out."
        }
        (_, None) => "Open the source to see its rules' filters.",
        _ => "A worker has read it; the next read may bring something in.",
    }))
}

pub fn why_text(w: &Why) -> String {
    match w {
        Why::Paused => "Paused: nothing is read until it is resumed.".into(),
        Why::NoWorker => {
            "No worker is reading it: none has completed a read yet. Check that ingest is running."
                .into()
        }
        Why::Failed(code) => format!(
            "The last read failed (HTTP {code}). Check the connection's token can read the repository."
        ),
        Why::Filter(f) => format!("Its filter matched no open issue ({f})."),
        Why::Cap => "Its rule's cap is 0, so nothing is imported.".into(),
        Why::Unknown(s) => (*s).to_string(),
    }
}

// --- A rule change that leaves issues waiting ---

/// How many rules take each mode, as the rules of one source read.
fn modes(rules: &[Map<String, Value>]) -> (usize, usize) {
    let n = |m: &str| {
        rules
            .iter()
            .filter(|r| r.get("mode").and_then(Value::as_str) == Some(m))
            .count()
    };
    (n("propose"), n("admit"))
}

/// The rules a choice resolves to: its own, or its template's with the overrides on each.
pub fn effective_of(c: &RuleChoice, templates: &[Template]) -> Vec<Map<String, Value>> {
    match &c.template {
        None => c.rules.clone(),
        Some(t) => templates
            .iter()
            .find(|x| &x.name == t)
            .map(|x| {
                x.rules
                    .iter()
                    .map(|r| {
                        let mut r = r.clone();
                        for (k, v) in &c.overrides {
                            r.insert(k.clone(), v.clone());
                        }
                        r
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// Whether saving `new` over `old` changes a rule from `propose` to `admit`: more rules admit
/// than did, and one proposed before. Issues imported under the old rule wait in Triage with no
/// agent work, and changing the mode re-reads nothing.
pub fn propose_to_admit(old: &[Map<String, Value>], new: &[Map<String, Value>]) -> bool {
    let (old_propose, old_admit) = modes(old);
    let (_, new_admit) = modes(new);
    old_propose > 0 && new_admit > old_admit
}

/// The offer's question, for `n` issues waiting.
pub fn offer_text(n: u64) -> String {
    format!(
        "Also queue triage for {n} issue{} already waiting?",
        if n == 1 { "" } else { "s" }
    )
}

// --- A Triage selection ---

/// The roots a bulk action takes: imported roots in Triage, with the project each belongs to.
/// The tracker takes up to 200 roots of one project in a call.
pub const CALL_ROOTS: usize = 200;

/// The calls a selection needs: roots grouped by project in the order first seen, in chunks of
/// at most `CALL_ROOTS`, and the count of roots with no project, which the tracker cannot queue.
pub fn backfill_calls(rows: &[(String, Option<String>)]) -> (Vec<(String, Vec<String>)>, usize) {
    let mut calls: Vec<(String, Vec<String>)> = Vec::new();
    let mut none = 0;
    for (id, project) in rows {
        let Some(p) = project
            .as_deref()
            .filter(|p| !p.is_empty() && *p != "unassigned")
        else {
            none += 1;
            continue;
        };
        match calls
            .iter_mut()
            .find(|(k, ids)| k == p && ids.len() < CALL_ROOTS)
        {
            Some((_, ids)) => ids.push(id.clone()),
            None => calls.push((p.to_string(), vec![id.clone()])),
        }
    }
    (calls, none)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn the_choices_start_rules_that_propose_or_admit() {
        let all = start_rules(Import::All, "").unwrap();
        assert_eq!(all.rules[0]["mode"], "propose");
        assert!(!has_filter(&all.rules[0]));
        let l = start_rules(Import::Label, " bug, ready bug ").unwrap();
        assert_eq!(l.rules[0]["labels_any"], json!(["bug", "ready"]));
        assert_eq!(l.rules[0]["mode"], "propose");
        assert!(start_rules(Import::Label, " , ").is_err());
        let a = start_rules(Import::Agents, "ignored").unwrap();
        assert_eq!(a.rules[0]["mode"], "admit");
        assert!(a.rules[0].get("labels_any").is_none());
        assert_eq!(Import::default(), Import::All);
        assert_eq!(Import::parse("agents"), Some(Import::Agents));
        assert_eq!(Import::parse("t:x"), None);
    }

    fn read() -> Reading {
        Reading {
            sync: Some(SyncKnown { last_ms: Some(5.0) }),
            ..Reading::default()
        }
    }

    #[test]
    fn a_source_with_nothing_says_the_first_reason_in_order() {
        let filtered = [rule(
            json!({ "name": "r", "labels_any": ["bug"], "cap": 0 }),
        )];
        let all_failing = Reading {
            paused: true,
            failing: Some(403),
            sync: Some(SyncKnown { last_ms: None }),
            ..read()
        };
        assert_eq!(
            zero_reason(&all_failing, Some(&filtered)),
            Some(Why::Paused)
        );
        let r = Reading {
            paused: false,
            ..all_failing
        };
        assert_eq!(zero_reason(&r, Some(&filtered)), Some(Why::NoWorker));
        let r = Reading {
            sync: Some(SyncKnown { last_ms: Some(1.0) }),
            ..r
        };
        assert_eq!(zero_reason(&r, Some(&filtered)), Some(Why::Failed(403)));
        let r = Reading { failing: None, ..r };
        assert_eq!(
            zero_reason(&r, Some(&filtered)),
            Some(Why::Filter("labels_any: bug".into()))
        );
        let capped = [rule(json!({ "name": "r", "cap": 0 }))];
        assert_eq!(zero_reason(&r, Some(&capped)), Some(Why::Cap));
        // An open rule beside a filtered one: the filter is not the reason.
        let mixed = [filtered[0].clone(), rule(json!({ "name": "o" }))];
        assert!(matches!(
            zero_reason(&r, Some(&mixed)),
            Some(Why::Unknown(_))
        ));
    }

    #[test]
    fn a_missing_signal_is_named_not_guessed() {
        let none = Reading::default();
        assert_eq!(
            why_text(&zero_reason(&none, None).unwrap()),
            "The gateway reports no read times, so a worker that is not reading cannot be ruled out."
        );
        assert_eq!(
            why_text(&zero_reason(&read(), None).unwrap()),
            "Open the source to see its rules' filters."
        );
        // Something imported: nothing to explain.
        assert_eq!(zero_reason(&Reading { open: 1, ..read() }, None), None);
        assert_eq!(
            zero_reason(
                &Reading {
                    last_import_ms: 9.0,
                    ..read()
                },
                None
            ),
            None
        );
        assert_eq!(
            why_text(&Why::Failed(404)),
            "The last read failed (HTTP 404). Check the connection's token can read the repository."
        );
    }

    #[test]
    fn the_gateways_sync_and_the_workers_stall_are_read_per_vendor_and_repository() {
        let counts = vec![crate::model::SourceCount {
            source: "github".into(),
            sync: Some(SourceSync {
                last_ms: None,
                ..SourceSync::default()
            }),
            ..Default::default()
        }];
        assert_eq!(
            sync_of("github", &counts),
            Some(SyncKnown { last_ms: None })
        );
        assert_eq!(sync_of("gitlab", &counts), None);
        let stalled = vec![Stalled {
            source: "github".into(),
            repo: "Org/Repo".into(),
            status: 404,
        }];
        let key = |v: &str, r: &str| format!("{v}:{}", r.to_lowercase());
        assert_eq!(failing_of("github", "org/repo", &stalled, key), Some(404));
        assert_eq!(failing_of("github", "org/other", &stalled, key), None);
    }

    #[test]
    fn propose_to_admit_offers_the_backfill_only_when_a_rule_starts_admitting() {
        let p = rule(json!({ "name": "a", "mode": "propose" }));
        let a = rule(json!({ "name": "a", "mode": "admit" }));
        assert!(propose_to_admit(
            std::slice::from_ref(&p),
            std::slice::from_ref(&a)
        ));
        assert!(!propose_to_admit(
            std::slice::from_ref(&a),
            std::slice::from_ref(&a)
        ));
        assert!(!propose_to_admit(
            std::slice::from_ref(&p),
            std::slice::from_ref(&p)
        ));
        assert!(!propose_to_admit(
            std::slice::from_ref(&a),
            std::slice::from_ref(&p)
        ));
        assert!(propose_to_admit(
            &[p.clone(), a.clone()],
            &[a.clone(), a.clone()]
        ));
        let t = Template {
            name: "t".into(),
            rules: vec![p],
        };
        let c = RuleChoice {
            template: Some("t".into()),
            overrides: rule(json!({ "mode": "admit" })),
            ..RuleChoice::default()
        };
        let e = effective_of(&c, &[t]);
        assert_eq!(e[0]["mode"], "admit");
        assert_eq!(
            offer_text(1),
            "Also queue triage for 1 issue already waiting?"
        );
        assert_eq!(
            offer_text(7),
            "Also queue triage for 7 issues already waiting?"
        );
    }

    #[test]
    fn a_selection_splits_by_project_in_calls_of_at_most_200() {
        let row = |i: usize, p: Option<&str>| (format!("gh-{i}"), p.map(str::to_string));
        let mut rows: Vec<_> = (0..201).map(|i| row(i, Some("github:o/a"))).collect();
        rows.push(row(900, Some("github:o/b")));
        rows.push(row(901, None));
        rows.push(row(902, Some("unassigned")));
        let (calls, none) = backfill_calls(&rows);
        assert_eq!(none, 2);
        let sizes: Vec<_> = calls
            .iter()
            .map(|(p, ids)| (p.as_str(), ids.len()))
            .collect();
        assert_eq!(
            sizes,
            [("github:o/a", 200), ("github:o/a", 1), ("github:o/b", 1)]
        );
    }
}
