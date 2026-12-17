//! A merged root's provenance as an in-toto statement (docs/work-tracker.md#provenance).
//!
//! The statement names the commit the root's request merged as and says, from
//! the fold alone, how the change came to be: the issue it answered, who let
//! it in, the agents that worked on it, the reviews and checks it passed and
//! the assumptions it rests on. Every part carries the `work.events` offset it
//! comes from, so a reader with the log can check it. It is not signed: the
//! tracker's word is the log it serves.

use serde_json::{Value, json};

use crate::names::ItemId;
use crate::work::{PrPhase, WORK_EVENTS};
use crate::work_fold::{Closure, State};

/// The in-toto statement type.
pub const STATEMENT_TYPE: &str = "https://in-toto.io/Statement/v1";

/// What the predicate is: KBL's record of how a merged change was made.
pub const PREDICATE_TYPE: &str =
    "https://github.com/GetFelix/kbl/blob/main/docs/work-tracker.md#provenance";

/// The predicate's version, raised when a field changes meaning.
pub const PREDICATE_VERSION: u32 = 1;

/// Why no statement can be given for an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoStatement {
    Unknown,
    NotARoot,
    /// The root's request has not merged, or the fold does not know it did.
    NotMerged,
    /// Merged, but neither the merge commit (format 50) nor a checked head
    /// is on record.
    NoCommit,
}

impl NoStatement {
    pub fn as_str(self) -> &'static str {
        match self {
            NoStatement::Unknown => "unknown_item",
            NoStatement::NotARoot => "not_a_root",
            NoStatement::NotMerged => "not_merged",
            NoStatement::NoCommit => "no_commit",
        }
    }
}

/// The statement for `root`, which must be a root whose request merged.
pub fn statement(s: &State, root: &ItemId) -> Result<Value, NoStatement> {
    let it = s.items.get(root).ok_or(NoStatement::Unknown)?;
    if it.parent.is_some() {
        return Err(NoStatement::NotARoot);
    }
    let status = it
        .pr_status
        .as_ref()
        .filter(|p| p.phase == PrPhase::Merged && it.pr.as_deref() == Some(p.pr.as_str()))
        .ok_or(NoStatement::NotMerged)?;
    // The merge commit when ingest recorded it; else the head CI last
    // settled on for this request, which is what was reviewed.
    let evidence = it.evidence.as_ref().filter(|e| e.pr == status.pr);
    let (commit, role) = match (&status.merged_as, evidence) {
        (Some(m), _) => (m.clone(), "merge"),
        (None, Some(e)) => (e.head.clone(), "head"),
        (None, None) => return Err(NoStatement::NoCommit),
    };
    let repo = it.target.as_ref().map(|t| t.repo.as_str());
    let upstream: Vec<String> = s
        .imported()
        .filter(|(_, _, i)| *i == root)
        .map(|(source, id, _)| format!("{source}:{id}"))
        .collect();

    // The root and everything under it, in id order.
    let mut tree = Vec::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if let Some(i) = s.items.get(id) {
            tree.push(i);
            stack.extend(i.children.iter());
        }
    }
    tree.sort_by(|a, b| a.id.cmp(&b.id));
    let cost_micros: u64 = tree.iter().map(|i| i.cost_micros).sum();
    let mut agents: Vec<&str> = tree
        .iter()
        .flat_map(|i| i.workers.iter().map(|k| k.as_str()))
        .collect();
    agents.sort_unstable();
    agents.dedup();
    let reviews: Vec<Value> = tree
        .iter()
        .filter_map(|i| {
            let spec = i.review.as_ref().filter(|r| r.pr == status.pr)?;
            Some(json!({
                "item": i.id,
                "pass": spec.pass,
                "tier": spec.tier,
                "check": i.check.as_ref().map(|c| &c.name),
                "workers": i.workers,
                "done": i.closed == Some(Closure::Completed),
            }))
        })
        .collect();
    let verdict = it
        .review_verdict
        .as_ref()
        .filter(|v| v.pr == status.pr)
        .map(|v| json!({ "verdict": v.verdict, "review": v.review, "head": v.head, "at": v.at }));
    let failures: Vec<Value> = it
        .check_failures
        .iter()
        .filter(|f| f.pr == status.pr)
        .map(|f| {
            json!({
                "check": f.check,
                "head": f.head,
                "at": f.offset,
                "fix": f.fix,
                "flipped": f.flipped,
                "inherited": f.inherited,
            })
        })
        .collect();
    let assumptions: Vec<Value> = it
        .assumptions
        .iter()
        .map(|a| json!({ "item": a.item, "question": a.question, "chosen": a.chosen, "at": a.offset }))
        .collect();
    let items: Vec<Value> = tree
        .iter()
        .map(|i| json!({ "item": i.id, "work": i.work, "closed": i.closed }))
        .collect();

    let mut subject = json!({
        "digest": { "gitCommit": commit },
        "annotations": { "kbl.commit": role },
    });
    if let Some(t) = &it.target {
        subject["name"] = json!(format!("{}:{}", t.source, t.repo));
    }
    Ok(json!({
        "_type": STATEMENT_TYPE,
        "subject": [subject],
        "predicateType": PREDICATE_TYPE,
        "predicate": {
            "version": PREDICATE_VERSION,
            "log": { "stream": WORK_EVENTS, "at": s.at, "format": s.format() },
            "root": {
                "item": it.id,
                "title": it.title,
                "repo": repo,
                "upstream": upstream,
                "tier": it.tier,
                "class": it.class,
            },
            "intake": {
                "accepted_by_person": it.accepted_by_person,
                "admitted_by": it.admitted_by,
                "triage_skipped": it.triage_skipped,
                "outside_author": it.outside_author,
            },
            "request": {
                "pr": status.pr,
                "merged_as": status.merged_as,
                "release": it.release,
            },
            "agents": agents,
            "items": items,
            "evidence": evidence.map(|e| json!({ "head": e.head, "checks": e.checks, "at": e.at })),
            "verdict": verdict,
            "selection": it.selection,
            "reviews": reviews,
            "holdouts": it.holdout_results.as_ref().filter(|h| h.pr == status.pr).map(|h| {
                json!({ "review": h.review, "head": h.head, "scenarios": h.scenarios, "results": h.results })
            }),
            "check_failures": failures,
            "assumptions": assumptions,
            "rulings_built_on": it.rulings_built_on,
            "cost_micros": cost_micros,
        },
    }))
}
