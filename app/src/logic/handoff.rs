//! What a finished attempt handed off, read from the fold: the agent's last note, the lines its
//! edits touch, its failed steps and the reviewer's mark, beside the pull request's recorded
//! checks. Only recorded fields. Ported from the TypeScript page's `handoff.ts`.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::model::{CheckTry, ItemRow};

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct FailedStep {
    pub offset: f64,
    pub command: String,
    pub exit_code: i64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Handoff {
    /// The latest attempt the fold saw finish.
    pub attempt: u32,
    pub summary: Option<String>,
    pub files: u32,
    pub added: u32,
    pub removed: u32,
    /// A hunk is stored outside the log, so the line totals are a floor.
    pub partial: bool,
    pub failed_steps: Vec<FailedStep>,
    pub failed_total: u32,
    /// The reviewer's standing mark, or None if nobody marked the summary.
    pub accurate: Option<bool>,
    /// Choices the agent made without asking, listed up to a cap.
    pub assumptions: Vec<Assumed>,
    pub assumed_total: u32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Assumed {
    pub offset: f64,
    /// What the agent would have asked.
    pub question: String,
    pub chosen: String,
    pub why: String,
}

pub type Handoffs = BTreeMap<String, Handoff>;

/// The pull request's address, only for an `owner/repo#number` reference.
pub fn pr_url(pr: Option<&str>) -> Option<String> {
    let (path, n) = pr?.split_once('#')?;
    let (owner, repo) = path.split_once('/')?;
    let word = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    (word(owner) && word(repo) && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .then(|| format!("https://github.com/{owner}/{repo}/pull/{n}"))
}

fn count(n: u32, one: &str, many: &str) -> String {
    let digits = n.to_string();
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    format!("{grouped} {}", if n == 1 { one } else { many })
}

/// `Logged edits: 3 files, +42 -7`, counted from the agent's recorded edits and not from the
/// pull request, with a note when part of the diff is not in the log.
pub fn diff_text(h: &Handoff) -> String {
    if h.files == 0 && h.added == 0 && h.removed == 0 && !h.partial {
        return "No edits logged".into();
    }
    let lines = format!("+{} -{}", h.added, h.removed);
    let lines = if h.partial {
        format!("at least {lines} (some hunks are stored outside the log)")
    } else {
        lines
    };
    format!("Logged edits: {}, {lines}", count(h.files, "file", "files"))
}

/// What the diff is counted from, for the reader who wonders.
pub const DIFF_NOTE: &str = "Counted from the edits the agent recorded, not from the pull request.";

/// The recorded checks of the item's pull request, or None when it reports none.
pub fn checks_text(i: &ItemRow) -> Option<String> {
    i.pr.as_ref()?;
    match i.pr_checks.as_deref() {
        Some("green") => Some("Checks pass".into()),
        Some("red") => Some(match &i.failing_check {
            Some(c) => format!("Checks fail: {c}"),
            None => "Checks fail".into(),
        }),
        Some("pending") => Some("Checks running".into()),
        _ => None,
    }
}

/// One line per failed try: the check, the short head commit and whether a fix was opened.
pub fn try_text(t: &CheckTry, n: usize) -> String {
    let head: String = t.head.chars().take(7).collect();
    let fix = match (&t.fix, &t.asked, &t.inherited) {
        (Some(f), _, _) => format!(", fix {f}"),
        (None, Some(a), _) => format!(", fix {a} asked for"),
        (None, None, Some(m)) => format!(", red on the default branch too, waits on {m}"),
        (None, None, None) => ", no fix opened".into(),
    };
    format!("Try {n}: {} on {head}{fix}", t.check)
}

/// What a person reads about each failed try, in order: title, address and log excerpt.
pub fn check_tries(i: &ItemRow) -> Vec<(String, String, String)> {
    i.check_tries
        .iter()
        .enumerate()
        .map(|(n, t)| {
            let log = t
                .log
                .as_deref()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .unwrap_or("No log excerpt was recorded.");
            (try_text(t, n + 1), t.url.clone(), log.to_string())
        })
        .collect()
}

pub fn failed_text(h: &Handoff) -> Option<String> {
    if h.failed_total == 0 {
        return None;
    }
    let more = h.failed_total as usize - h.failed_steps.len().min(h.failed_total as usize);
    let base = count(h.failed_total, "step failed", "steps failed");
    Some(if more > 0 {
        format!("{base} ({more} not listed)")
    } else {
        base
    })
}

/// `2 assumptions to check`, or None when the agent asked or decided nothing
/// a person might choose differently.
pub fn assumed_text(h: &Handoff) -> Option<String> {
    if h.assumed_total == 0 {
        return None;
    }
    let base = count(
        h.assumed_total,
        "assumption to check",
        "assumptions to check",
    );
    let more = (h.assumed_total as usize).saturating_sub(h.assumptions.len());
    Some(if more > 0 {
        format!("{base} ({more} not listed)")
    } else {
        base
    })
}

/// One assumption as a line: what was chosen, and for which question when the
/// agent named one.
pub fn assumption_line(a: &Assumed) -> String {
    let chosen = a.chosen.trim();
    let chosen = if chosen.is_empty() {
        "a choice"
    } else {
        chosen
    };
    match a.question.trim() {
        "" => format!("Chose {chosen}"),
        q => format!("{q}: chose {chosen}"),
    }
}

/// The two marks a reviewer can give: `(accurate, label, pressed)`, the recorded one pressed.
pub fn marks(accurate: Option<bool>) -> [(bool, &'static str, bool); 2] {
    [
        (true, "Accurate", accurate == Some(true)),
        (false, "Not accurate", accurate == Some(false)),
    ]
}

pub fn mark_text(accurate: Option<bool>) -> &'static str {
    match accurate {
        None => "Summary not marked yet",
        Some(true) => "Summary marked accurate",
        Some(false) => "Summary marked not accurate",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ho() -> Handoff {
        Handoff {
            attempt: 2,
            summary: Some("fixed it".into()),
            files: 3,
            added: 42,
            removed: 7,
            ..Handoff::default()
        }
    }

    fn item() -> ItemRow {
        ItemRow {
            id: "r1".into(),
            title: "r1".into(),
            stage: "in_review".into(),
            ..ItemRow::default()
        }
    }

    #[test]
    fn assumptions_are_counted_and_read_as_choices() {
        assert_eq!(assumed_text(&ho()), None);
        let a = Assumed {
            offset: 9.0,
            question: "Keep the old flag?".into(),
            chosen: "keep it".into(),
            why: "callers still pass it".into(),
        };
        let one = Handoff {
            assumptions: vec![a.clone()],
            assumed_total: 1,
            ..ho()
        };
        assert_eq!(assumed_text(&one).as_deref(), Some("1 assumption to check"));
        let more = Handoff {
            assumed_total: 3,
            ..one
        };
        assert_eq!(
            assumed_text(&more).as_deref(),
            Some("3 assumptions to check (2 not listed)")
        );
        assert_eq!(assumption_line(&a), "Keep the old flag?: chose keep it");
        let bare = Assumed {
            question: String::new(),
            chosen: String::new(),
            ..a
        };
        assert_eq!(assumption_line(&bare), "Chose a choice");
    }

    #[test]
    fn handoffs_are_keyed_by_item() {
        let got: Handoffs = serde_json::from_str(
            r#"{"r1":{"attempt":2,"done_at":5,"summary":"fixed it","files":3,"added":42,"removed":7,"partial":false,"failed_steps":[],"failed_total":0,"accurate":null}}"#,
        )
        .unwrap();
        assert_eq!(got["r1"].attempt, 2);
        assert!(!got.contains_key("r2"));
    }

    #[test]
    fn the_diff_is_the_recorded_edits_and_says_so_when_none_or_part() {
        assert_eq!(diff_text(&ho()), "Logged edits: 3 files, +42 -7");
        let one = Handoff {
            files: 1,
            added: 1,
            removed: 0,
            ..ho()
        };
        assert_eq!(diff_text(&one), "Logged edits: 1 file, +1 -0");
        let none = Handoff {
            files: 0,
            added: 0,
            removed: 0,
            ..ho()
        };
        assert_eq!(diff_text(&none), "No edits logged");
        let part = Handoff {
            partial: true,
            ..ho()
        };
        assert!(
            diff_text(&part).contains("at least +42 -7 (some hunks are stored outside the log)")
        );
    }

    #[test]
    fn checks_are_shown_only_when_the_pull_request_reports_them() {
        assert_eq!(checks_text(&item()), None);
        let pr = |checks: Option<&str>, failing: Option<&str>| ItemRow {
            pr: Some("GetFelix/felix#9".into()),
            pr_checks: checks.map(str::to_string),
            failing_check: failing.map(str::to_string),
            ..item()
        };
        assert_eq!(checks_text(&pr(None, None)), None);
        assert_eq!(
            checks_text(&pr(Some("green"), None)).as_deref(),
            Some("Checks pass")
        );
        assert_eq!(
            checks_text(&pr(Some("red"), Some("lint"))).as_deref(),
            Some("Checks fail: lint")
        );
        assert_eq!(
            checks_text(&pr(Some("pending"), None)).as_deref(),
            Some("Checks running")
        );
    }

    #[test]
    fn the_pull_request_links_only_when_it_names_a_repository() {
        assert_eq!(
            pr_url(Some("GetFelix/felix#9")).as_deref(),
            Some("https://github.com/GetFelix/felix/pull/9")
        );
        assert_eq!(pr_url(Some("#9")), None);
        assert_eq!(pr_url(None), None);
    }

    #[test]
    fn failed_steps_are_counted_and_a_capped_list_says_how_many_are_not_shown() {
        assert_eq!(failed_text(&ho()), None);
        let one = Handoff {
            failed_total: 1,
            failed_steps: vec![FailedStep {
                offset: 5.0,
                command: "cargo test".into(),
                exit_code: 101,
            }],
            ..ho()
        };
        assert_eq!(failed_text(&one).as_deref(), Some("1 step failed"));
        let many = Handoff {
            failed_total: 12,
            failed_steps: (0..10)
                .map(|i| FailedStep {
                    offset: i as f64,
                    command: "x".into(),
                    exit_code: 1,
                })
                .collect(),
            ..ho()
        };
        assert_eq!(
            failed_text(&many).as_deref(),
            Some("12 steps failed (2 not listed)")
        );
        assert_eq!(mark_text(None), "Summary not marked yet");
        assert_eq!(mark_text(Some(true)), "Summary marked accurate");
    }

    #[test]
    fn a_root_shows_every_failed_try_with_its_check_head_fix_and_log() {
        let with = ItemRow {
            check_tries: vec![
                CheckTry {
                    offset: 7.0,
                    check: "lint".into(),
                    head: "abcdef123".into(),
                    url: "https://x/job/1".into(),
                    fix: Some("r1-f1".into()),
                    log: Some("error: unused\n".into()),
                    ..CheckTry::default()
                },
                CheckTry {
                    offset: 9.0,
                    check: "lint".into(),
                    head: "def4567".into(),
                    url: "https://x/job/2".into(),
                    ..CheckTry::default()
                },
            ],
            ..item()
        };
        let rows = check_tries(&with);
        assert_eq!(rows[0].0, "Try 1: lint on abcdef1, fix r1-f1");
        assert_eq!(rows[1].0, "Try 2: lint on def4567, no fix opened");
        assert_eq!(rows[0].2, "error: unused");
        assert_eq!(rows[1].2, "No log excerpt was recorded.");
        assert!(check_tries(&item()).is_empty());
        assert_eq!(count(1234, "file", "files"), "1,234 files");
    }
}

#[cfg(test)]
mod try_tests {
    use super::*;

    #[test]
    fn a_try_says_whether_it_opened_a_fix_or_waits_on_the_default_branch() {
        let t = CheckTry {
            check: "lint".into(),
            head: "abcdef123".into(),
            ..CheckTry::default()
        };
        assert_eq!(try_text(&t, 1), "Try 1: lint on abcdef1, no fix opened");
        let fixed = CheckTry {
            fix: Some("w1".into()),
            ..t.clone()
        };
        assert_eq!(try_text(&fixed, 2), "Try 2: lint on abcdef1, fix w1");
        let asked = CheckTry {
            asked: Some("w2".into()),
            ..t.clone()
        };
        assert_eq!(
            try_text(&asked, 2),
            "Try 2: lint on abcdef1, fix w2 asked for"
        );
        let inherited = CheckTry {
            inherited: Some("wm".into()),
            ..t
        };
        assert_eq!(
            try_text(&inherited, 3),
            "Try 3: lint on abcdef1, red on the default branch too, waits on wm"
        );
    }
}
