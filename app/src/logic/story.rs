//! An item's story as the fold builds it (`core/src/story.rs`): recorded decisions by phase,
//! the edits and evidence behind each, and the flags where a claim and the recorded steps
//! disagree. Nothing here is generated. Ported from the TypeScript page's `story.ts`.

use std::collections::BTreeMap;

use serde::Deserialize;

/// Text a record holds inline, or the id of an artifact it lives in.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Content {
    Text { text: String },
    Artifact { artifact: String },
}

impl Content {
    /// The text, or None when it lives in an artifact the page has not read.
    pub fn text(&self) -> Option<&str> {
        match self {
            Content::Text { text } => Some(text),
            Content::Artifact { .. } => None,
        }
    }
}

/// What the log holds at a cited offset.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Found {
    Step { command: String, exit_code: i64 },
    Edit { file: String },
    Decision { chosen: String },
    Input { by: String },
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Cited {
    #[serde(default)]
    pub stream: String,
    pub offset: f64,
    #[serde(default)]
    pub found: Option<Found>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct EditLine {
    pub offset: f64,
    pub file: String,
    pub hunk: Content,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct RevertCheck {
    pub test: String,
    #[serde(default)]
    pub failed_without_fix: bool,
    #[serde(default)]
    pub passed_with_fix: bool,
    /// What CI says of the `kbl-revert:` check on the request's head.
    #[serde(default)]
    pub verified: Option<bool>,
    #[serde(default)]
    pub ci_changed: bool,
    #[serde(default)]
    pub url: Option<String>,
}

impl RevertCheck {
    /// The badge that says who vouches for the check.
    pub fn badge(&self) -> &'static str {
        match self.verified {
            _ if self.ci_changed => "not verified: the request changes CI",
            Some(true) => "verified by CI",
            Some(false) => "failed in CI",
            None => "claimed only",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct DecisionLine {
    pub offset: f64,
    pub attempt: u32,
    pub by: String,
    pub so_far: String,
    pub question: String,
    pub options: Vec<String>,
    pub chosen: String,
    pub why: String,
    pub commit: String,
    pub evidence: Vec<Cited>,
    pub revert_check: Option<RevertCheck>,
    pub proven: bool,
    /// The agent chose without asking a person (format 46).
    pub assumed: bool,
    pub edits: Vec<EditLine>,
}

impl Default for DecisionLine {
    fn default() -> Self {
        DecisionLine {
            offset: 0.0,
            attempt: 0,
            by: String::new(),
            so_far: String::new(),
            question: String::new(),
            options: Vec::new(),
            chosen: String::new(),
            why: String::new(),
            commit: String::new(),
            evidence: Vec::new(),
            revert_check: None,
            proven: false,
            assumed: false,
            edits: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Group {
    pub phase: String,
    pub decisions: Vec<DecisionLine>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct PersonLine {
    pub offset: f64,
    #[serde(default)]
    pub attempt: Option<u32>,
    pub by: String,
    pub input: String,
    pub text: Content,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Flag {
    pub rule: String,
    pub attempt: u32,
    /// The decision the flag is about, or None for a whole attempt.
    #[serde(default)]
    pub decision: Option<f64>,
    #[serde(default)]
    pub offsets: Vec<f64>,
    pub message: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct AttemptLine {
    pub attempt: u32,
    #[serde(default)]
    pub forked_from: Option<(u32, f64)>,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub closed: bool,
    /// A person's latest mark of the summary this attempt handed off, or None.
    #[serde(default)]
    pub summary_accurate: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Story {
    pub item: String,
    /// Changes whenever the item takes a record.
    #[serde(default)]
    pub rev: u64,
    #[serde(default)]
    pub attempts: Vec<AttemptLine>,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub people: Vec<PersonLine>,
    #[serde(default)]
    pub flags: Vec<Flag>,
}

pub type Stories = BTreeMap<String, Story>;

/// A step some decision cites, once however many cite it.
#[derive(Clone, Debug, PartialEq)]
pub struct CitedStep {
    pub offset: f64,
    pub command: String,
    pub exit_code: i64,
}

/// Every cited step, in offset order.
pub fn cited_steps(story: &Story) -> Vec<CitedStep> {
    let mut seen: Vec<CitedStep> = Vec::new();
    for d in story.groups.iter().flat_map(|g| &g.decisions) {
        for c in &d.evidence {
            if let Some(Found::Step { command, exit_code }) = &c.found
                && !seen.iter().any(|s| s.offset == c.offset)
            {
                seen.push(CitedStep {
                    offset: c.offset,
                    command: command.clone(),
                    exit_code: *exit_code,
                });
            }
        }
    }
    seen.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    seen
}

/// A phase's name as the panel heads it.
pub fn phase_label(phase: &str) -> String {
    match phase {
        "understand" => "Understand".into(),
        "reproduce" => "Reproduce".into(),
        "cause" => "Cause".into(),
        "fix" => "Fix".into(),
        "verify" => "Verify".into(),
        other => crate::logic::stages::stage_label(other),
    }
}

/// Flags about one decision.
pub fn flags_for(story: &Story, decision: f64) -> Vec<&Flag> {
    story
        .flags
        .iter()
        .filter(|f| f.decision == Some(decision))
        .collect()
}

/// The flags about a whole attempt, not one decision.
pub fn attempt_flags(story: &Story) -> Vec<&Flag> {
    story
        .flags
        .iter()
        .filter(|f| f.decision.is_none())
        .collect()
}

pub fn decision_count(story: &Story) -> usize {
    story.groups.iter().map(|g| g.decisions.len()).sum()
}

/// What a cited offset shows, in words: `step 3: cargo test (exit 101)`, or `offset 9` when
/// the log holds nothing the story keeps.
pub fn cited_text(c: &Cited) -> String {
    let o = c.offset;
    match &c.found {
        None => format!("offset {o}"),
        Some(Found::Step { command, exit_code }) => {
            format!("step {o}: {command} (exit {exit_code})")
        }
        Some(Found::Edit { file }) => format!("edit {o}: {file}"),
        Some(Found::Decision { chosen }) => format!("decision {o}: {chosen}"),
        Some(Found::Input { by }) => format!("note {o} from {by}"),
    }
}

/// The two marks a reviewer can give a finished attempt's summary: `(accurate, label, pressed)`,
/// the recorded one pressed. None for an attempt still working.
pub fn rating_choices(a: &AttemptLine) -> Vec<(bool, &'static str, bool)> {
    if !a.done {
        return Vec::new();
    }
    vec![
        (true, "Accurate", a.summary_accurate == Some(true)),
        (false, "Not accurate", a.summary_accurate == Some(false)),
    ]
}

/// The decision at `offset`, wherever the story files it.
pub fn decision_at(story: &Story, offset: f64) -> Option<&DecisionLine> {
    story
        .groups
        .iter()
        .flat_map(|g| &g.decisions)
        .find(|d| d.offset == offset)
}

/// The decision a redo starts from when the person did not pick one: the last decision of the
/// newest attempt that recorded any. A picked decision must be in the story.
pub fn redo_point(story: Option<&Story>, pick: Option<f64>) -> Result<DecisionLine, String> {
    let none = || "This item has no recorded decision to redo from.".to_string();
    let story = story.ok_or_else(none)?;
    if let Some(p) = pick {
        return decision_at(story, p)
            .cloned()
            .ok_or_else(|| format!("Decision {p} is not in this item's story."));
    }
    let all: Vec<&DecisionLine> = story.groups.iter().flat_map(|g| &g.decisions).collect();
    let newest = all.iter().map(|d| d.attempt).max().ok_or_else(none)?;
    all.into_iter()
        .filter(|d| d.attempt == newest)
        .max_by(|a, b| a.offset.total_cmp(&b.offset))
        .cloned()
        .ok_or_else(none)
}

/// What the recorded mark says, or None when nobody marked the summary.
pub fn rating_text(a: &AttemptLine) -> Option<&'static str> {
    a.summary_accurate.map(|ok| {
        if ok {
            "Marked accurate"
        } else {
            "Marked not accurate"
        }
    })
}

/// Where an attempt branched, or None for an attempt that did not.
pub fn fork_text(a: &AttemptLine) -> Option<String> {
    a.forked_from.map(|(from, at)| {
        format!(
            "Attempt {} is a redo from decision {at} on attempt {from}.",
            a.attempt
        )
    })
}

/// Every offset the story section draws, so a reference to one can move there.
pub fn known_offsets(story: &Story) -> Vec<f64> {
    let mut out: Vec<f64> = cited_steps(story).iter().map(|c| c.offset).collect();
    out.extend(story.people.iter().map(|p| p.offset));
    for d in story.groups.iter().flat_map(|g| &g.decisions) {
        out.push(d.offset);
        out.extend(d.edits.iter().map(|e| e.offset));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decision(offset: f64, attempt: u32) -> DecisionLine {
        DecisionLine {
            offset,
            attempt,
            by: "w1".into(),
            so_far: "s".into(),
            question: "q".into(),
            chosen: "c".into(),
            why: "w".into(),
            commit: "abc".into(),
            ..DecisionLine::default()
        }
    }

    fn story() -> Story {
        Story {
            item: "r1".into(),
            rev: 3,
            attempts: vec![AttemptLine {
                attempt: 1,
                forked_from: None,
                done: false,
                closed: false,
                summary_accurate: None,
            }],
            groups: vec![Group {
                phase: "fix".into(),
                decisions: vec![decision(7.0, 1)],
            }],
            people: vec![],
            flags: vec![
                Flag {
                    rule: "fix_without_edit".into(),
                    attempt: 1,
                    decision: Some(7.0),
                    offsets: vec![],
                    message: "m".into(),
                },
                Flag {
                    rule: "edits_never_run".into(),
                    attempt: 1,
                    decision: None,
                    offsets: vec![8.0],
                    message: "n".into(),
                },
            ],
        }
    }

    #[test]
    fn flags_split_into_those_of_a_decision_and_those_of_an_attempt() {
        let s = story();
        let rules = |f: Vec<&Flag>| f.iter().map(|f| f.rule.clone()).collect::<Vec<_>>();
        assert_eq!(rules(flags_for(&s, 7.0)), ["fix_without_edit"]);
        assert!(flags_for(&s, 9.0).is_empty());
        assert_eq!(rules(attempt_flags(&s)), ["edits_never_run"]);
        assert_eq!(decision_count(&s), 1);
    }

    #[test]
    fn a_cited_offset_reads_as_the_record_it_points_at() {
        let step = Cited {
            stream: "work.events".into(),
            offset: 3.0,
            found: Some(Found::Step {
                command: "cargo test".into(),
                exit_code: 1,
            }),
        };
        assert_eq!(cited_text(&step), "step 3: cargo test (exit 1)");
        let none = Cited {
            stream: "work.events".into(),
            offset: 4.0,
            found: None,
        };
        assert_eq!(cited_text(&none), "offset 4");
    }

    #[test]
    fn a_story_reads_from_the_folds_json() {
        let json = r#"{"r1":{"item":"r1","rev":2,"attempts":[{"attempt":2,"forked_from":[1,7],"done":true,"closed":false,"summary_accurate":false}],
            "groups":[{"phase":"cause","decisions":[{"offset":7,"attempt":1,"by":"w","so_far":"","question":"","options":["a"],"chosen":"a","why":"","commit":"",
              "evidence":[{"stream":"work.events","offset":3,"found":{"kind":"step","command":"t","exit_code":0}}],"revert_check":null,"proven":false,
              "edits":[{"offset":9,"file":"f.rs","hunk":{"artifact":"sha256:x"}}]}]}],
            "people":[{"offset":11,"attempt":null,"by":"ana","input":"steer","text":{"text":"hi"}}],"flags":[]}}"#;
        let got: Stories = serde_json::from_str(json).unwrap();
        let s = &got["r1"];
        assert_eq!(s.groups[0].decisions[0].edits[0].hunk.text(), None);
        assert_eq!(s.people[0].text.text(), Some("hi"));
        assert_eq!(
            fork_text(&s.attempts[0]).as_deref(),
            Some("Attempt 2 is a redo from decision 7 on attempt 1.")
        );
        assert_eq!(rating_text(&s.attempts[0]), Some("Marked not accurate"));
        assert_eq!(known_offsets(s), [3.0, 11.0, 7.0, 9.0]);
    }

    #[test]
    fn a_step_cited_by_two_decisions_is_listed_once_in_offset_order() {
        let step = |offset: f64, exit_code: i64| Cited {
            stream: "work.events".into(),
            offset,
            found: Some(Found::Step {
                command: format!("run {offset}"),
                exit_code,
            }),
        };
        let mut s = story();
        s.groups[0].decisions = vec![
            DecisionLine {
                evidence: vec![step(5.0, 0), step(3.0, 1)],
                ..decision(7.0, 1)
            },
            DecisionLine {
                evidence: vec![
                    step(3.0, 1),
                    Cited {
                        stream: "work.events".into(),
                        offset: 9.0,
                        found: None,
                    },
                ],
                ..decision(8.0, 1)
            },
        ];
        assert_eq!(
            cited_steps(&s),
            [
                CitedStep {
                    offset: 3.0,
                    command: "run 3".into(),
                    exit_code: 1
                },
                CitedStep {
                    offset: 5.0,
                    command: "run 5".into(),
                    exit_code: 0
                },
            ]
        );
    }

    #[test]
    fn a_revert_check_says_who_vouches_for_it() {
        let check = |verified, ci_changed| RevertCheck {
            test: "t".into(),
            failed_without_fix: true,
            passed_with_fix: true,
            verified,
            ci_changed,
            url: None,
        };
        assert_eq!(check(Some(true), false).badge(), "verified by CI");
        assert_eq!(check(Some(false), false).badge(), "failed in CI");
        assert_eq!(check(None, false).badge(), "claimed only");
        assert_eq!(
            check(None, true).badge(),
            "not verified: the request changes CI"
        );
    }
}
