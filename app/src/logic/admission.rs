//! Queue triage for existing issues (docs/design/kbl-builds-kbl.md, "First-run experience";
//! #596). From the TypeScript page's `admission.ts`. Under `propose` an imported issue waits in Triage for
//! a person and no agent work is queued, and changing the rule later re-reads nothing. The
//! tracker previews a project's waiting roots and gives each the triage and augment items
//! `admit` would have, with the same ids, rechecking each on write.

use serde_json::{Value, json};

/// The issues of one project that wait for a person with no agent work.
#[derive(Clone, Debug, PartialEq)]
pub struct Waiting {
    /// `github:getfelix/kbl`.
    pub project: String,
    pub waiting: u64,
    /// Each listed issue's id and title.
    pub items: Vec<(String, String)>,
    /// More wait than one call lists or queues.
    pub more: bool,
}

/// What a backfill did: the issues it queued triage for, and those it skipped or failed with why.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Backfill {
    pub created: Vec<String>,
    pub skipped: Vec<(String, String)>,
    pub failed: Vec<(String, String)>,
}

/// The rows of `v` that have every key as a string, as those strings in key order.
fn rows(v: Option<&Value>, keys: &[&str]) -> Vec<Vec<String>> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|r| {
                    keys.iter()
                        .map(|k| r.get(*k).and_then(Value::as_str).map(str::to_string))
                        .collect::<Option<Vec<_>>>()
                })
                .collect()
        })
        .unwrap_or_default()
}

fn pairs(v: Option<&Value>, a: &str, b: &str) -> Vec<(String, String)> {
    rows(v, &[a, b])
        .into_iter()
        .map(|mut r| {
            let second = r.pop().unwrap_or_default();
            (r.pop().unwrap_or_default(), second)
        })
        .collect()
}

/// The tracker's `POST /v1/work/admission/preview` answer, or None for a shape this page does
/// not read.
pub fn parse_waiting(body: &Value) -> Option<Waiting> {
    let project = body.get("project")?.as_str()?.to_string();
    let waiting = body.get("waiting")?.as_f64()?;
    body.get("items")?.as_array()?;
    Some(Waiting {
        project,
        waiting: waiting.max(0.0) as u64,
        items: pairs(body.get("items"), "item", "title"),
        more: body.get("more").and_then(Value::as_bool) == Some(true),
    })
}

/// The tracker's `POST /v1/work/admission/backfill` answer, or None.
pub fn parse_backfill(body: &Value) -> Option<Backfill> {
    for k in ["created", "skipped", "failed"] {
        body.get(k)?.as_array()?;
    }
    Some(Backfill {
        created: rows(body.get("created"), &["item"])
            .into_iter()
            .filter_map(|mut r| r.pop())
            .collect(),
        skipped: pairs(body.get("skipped"), "item", "why"),
        failed: pairs(body.get("failed"), "item", "why"),
    })
}

/// Why a root was not queued, in words.
pub fn skip_text(why: &str) -> &str {
    match why {
        "already_queued" => "already has its triage",
        "decided" => "decided since the preview",
        "closed" => "closed since the preview",
        "other_project" => "in another project",
        "not_imported" => "not an imported issue",
        "outside_author" => "from an author without write access: open it to propose its triage",
        "unknown" => "not in the log",
        other => other,
    }
}

impl Backfill {
    /// Adds what another call did.
    pub fn merge(&mut self, other: Backfill) {
        self.created.extend(other.created);
        self.skipped.extend(other.skipped);
        self.failed.extend(other.failed);
    }
}

/// The result of a bulk Let agents triage in one line: what was queued, then each reason for
/// those that were not, counted. `no_project` counts roots with no project, which the tracker
/// cannot queue, and `refused` the calls it refused, with why.
pub fn bulk_line(r: &Backfill, no_project: usize, refused: &[String]) -> String {
    let mut out = format!("Queued triage for {}.", n(r.created.len() as u64, "issue"));
    let mut why: Vec<(String, usize)> = Vec::new();
    let mut count = |text: String, k: usize| {
        if k == 0 {
            return;
        }
        match why.iter_mut().find(|(t, _)| *t == text) {
            Some((_, c)) => *c += k,
            None => why.push((text, k)),
        }
    };
    for (_, w) in &r.skipped {
        count(skip_text(w).to_string(), 1);
    }
    for (_, w) in &r.failed {
        count(format!("failed: {w}"), 1);
    }
    count("in no project".into(), no_project);
    if !why.is_empty() {
        let parts: Vec<String> = why.iter().map(|(t, c)| format!("{c} {t}")).collect();
        out.push_str(&format!(" Not queued: {}.", parts.join("; ")));
    }
    for e in refused {
        out.push_str(&format!(" The tracker refused a call: {e}"));
    }
    out
}

fn n(k: u64, word: &str) -> String {
    format!("{k} {word}{}", if k == 1 { "" } else { "s" })
}

/// One line for the preview: how many wait, and what confirming does.
pub fn waiting_line(w: &Waiting) -> String {
    if w.waiting == 0 {
        return "No imported issue of this project waits for a person without agent work.".into();
    }
    let listed = if w.more {
        format!(
            " The first {} are queued now; run it again for the rest.",
            w.items.len()
        )
    } else {
        String::new()
    };
    format!(
        "{} {} for your review with no agent work queued. Queuing triage gives each a triage and an augment item, which agents take; your decision still accepts the issue.{listed}",
        n(w.waiting, "issue"),
        if w.waiting == 1 { "waits" } else { "wait" }
    )
}

/// One line for the result: created, skipped and failed.
pub fn backfill_line(r: &Backfill) -> String {
    let mut parts = vec![format!(
        "Queued triage for {}",
        n(r.created.len() as u64, "issue")
    )];
    if !r.skipped.is_empty() {
        parts.push(format!("skipped {}", r.skipped.len()));
    }
    if !r.failed.is_empty() {
        parts.push(format!("{} failed", r.failed.len()));
    }
    format!("{}.", parts.join("; "))
}

/// The body of a preview or a backfill for `project`, a page key such as
/// `github:getfelix/kbl`, or None for no project or Unassigned.
pub fn admission_body(project: Option<&str>, items: Option<&[String]>) -> Option<Value> {
    let (source, repo) = crate::logic::pools::pool_project(project)?;
    let mut b = json!({ "project": { "source": source, "repo": repo } });
    if let Some(items) = items {
        b["items"] = json!(items);
    }
    Some(b)
}

/// Why a preview or a backfill came back with no answer to show, in words.
pub fn admission_refusal(status_404: bool, reason: &str) -> String {
    if status_404 {
        "This tracker is older than the page; upgrade it to queue triage from here.".into()
    } else {
        reason.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_and_a_backfill_parse_and_read() {
        let w = parse_waiting(&json!({
            "project": "github:getfelix/kbl", "waiting": 3, "more": true,
            "items": [{ "item": "gh-1", "title": "One" }, { "item": "gh-2", "title": "Two" }, { "item": 7 }]
        }))
        .unwrap();
        assert_eq!(
            w.items,
            [("gh-1".into(), "One".into()), ("gh-2".into(), "Two".into())]
        );
        assert_eq!(
            waiting_line(&w),
            "3 issues wait for your review with no agent work queued. Queuing triage gives each a triage and an augment item, which agents take; your decision still accepts the issue. The first 2 are queued now; run it again for the rest."
        );
        let one = Waiting {
            waiting: 1,
            more: false,
            ..w.clone()
        };
        assert!(waiting_line(&one).starts_with("1 issue waits for your review"));
        assert!(!waiting_line(&one).contains("run it again"));
        let none = Waiting { waiting: 0, ..w };
        assert_eq!(
            waiting_line(&none),
            "No imported issue of this project waits for a person without agent work."
        );
        assert_eq!(
            parse_waiting(&json!({ "project": "x", "waiting": 1 })),
            None
        );

        let b = parse_backfill(&json!({
            "created": [{ "item": "gh-1" }],
            "skipped": [{ "item": "gh-2", "why": "decided" }],
            "failed": []
        }))
        .unwrap();
        assert_eq!(b.created, ["gh-1"]);
        assert_eq!(backfill_line(&b), "Queued triage for 1 issue; skipped 1.");
        assert_eq!(skip_text(&b.skipped[0].1), "decided since the preview");
        assert_eq!(skip_text("new_reason"), "new_reason");
        let f = Backfill {
            failed: vec![("gh-3".into(), "x".into())],
            ..Backfill::default()
        };
        assert_eq!(backfill_line(&f), "Queued triage for 0 issues; 1 failed.");
        assert_eq!(parse_backfill(&json!({ "created": [] })), None);
    }

    #[test]
    fn a_bulk_result_counts_what_was_not_queued_and_why() {
        let mut r = Backfill {
            created: vec!["gh-1".into(), "gh-2".into()],
            skipped: vec![("gh-3".into(), "outside_author".into())],
            failed: vec![],
        };
        r.merge(Backfill {
            created: vec!["gh-4".into()],
            skipped: vec![
                ("gh-5".into(), "outside_author".into()),
                ("gh-6".into(), "decided".into()),
            ],
            failed: vec![("gh-7".into(), "x".into())],
        });
        assert_eq!(r.created.len(), 3);
        assert_eq!(
            bulk_line(&r, 1, &["Nope.".to_string()]),
            "Queued triage for 3 issues. Not queued: 2 from an author without write access: open it to propose its triage; 1 decided since the preview; 1 failed: x; 1 in no project. The tracker refused a call: Nope."
        );
        assert_eq!(
            bulk_line(&Backfill::default(), 0, &[]),
            "Queued triage for 0 issues."
        );
    }

    #[test]
    fn the_body_names_the_project_or_there_is_none() {
        assert_eq!(
            admission_body(Some("github:getfelix/kbl"), Some(&["gh-1".to_string()])),
            Some(
                json!({ "project": { "source": "github", "repo": "getfelix/kbl" }, "items": ["gh-1"] })
            )
        );
        assert_eq!(
            admission_body(Some("github:getfelix/kbl"), None),
            Some(json!({ "project": { "source": "github", "repo": "getfelix/kbl" } }))
        );
        assert_eq!(admission_body(Some("unassigned"), None), None);
        assert_eq!(admission_body(None, None), None);
        assert!(admission_refusal(true, "x").contains("older than the page"));
        assert_eq!(admission_refusal(false, "Nope."), "Nope.");
    }
}
