//! What happened on each item, in log order, for the panel's timeline and attempt history.
//!
//! Fold-only: the page reads these from records it already applies, and nothing here is
//! written to the log. A step's output keeps only its tail, so a long build log does not
//! sit in memory for every item.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use kbl_core::content::Content;
use kbl_core::names::ItemId;
use kbl_core::work::{Actor, WorkLogged, WorkRecord};
use kbl_core::work_fold::Reject;
use serde_json::{Value, json};

/// Events kept per item; the oldest go first.
const MAX_EVENTS: usize = 500;
/// Bytes of a step's output kept, from the end.
const OUTPUT_TAIL: usize = 800;

/// Failed steps kept per attempt; the rest are only counted.
const MAX_FAILED: usize = 10;
/// Files counted per attempt; edits past this still add to the line totals.
const MAX_FILES: usize = 500;
/// Assumed decisions listed per attempt; the rest are only counted.
const MAX_ASSUMED: usize = 20;

/// What one attempt handed off, from the records the fold accepted.
#[derive(Default)]
struct Hand {
    summary: Option<String>,
    files: BTreeSet<String>,
    added: u64,
    removed: u64,
    /// An edit's hunk lives in an artifact, so the line totals leave it out.
    partial: bool,
    failed: Vec<(u64, String, i32)>,
    failed_total: u32,
    done: Option<u64>,
    accurate: Option<bool>,
    /// Decisions the agent marked assumed: offset, what it would have asked,
    /// what it chose and why (format 46).
    assumed: Vec<(u64, String, String, String)>,
    assumed_total: u32,
}

/// Lines a unified diff hunk adds and removes, without its file headers.
fn hunk_lines(hunk: &str) -> (u64, u64) {
    // File headers come before the first `@@`; inside a hunk every `+` or `-` line is content.
    let mut in_hunk = false;
    let mut counts = (0, 0);
    for l in hunk.lines() {
        if l.starts_with("@@") {
            in_hunk = true;
        } else if in_hunk || !(l.starts_with("+++") || l.starts_with("---")) {
            if l.starts_with('+') {
                counts.0 += 1;
            } else if l.starts_with('-') {
                counts.1 += 1;
            }
        }
    }
    counts
}

#[derive(Default)]
pub(crate) struct Activity {
    /// Each event as its JSON text: one allocation, not a map and a string per
    /// field, since the page keeps one for nearly every record of the log.
    by_item: BTreeMap<ItemId, Vec<Box<str>>>,
    hands: BTreeMap<ItemId, BTreeMap<u32, Hand>>,
    /// The release that last parked each item as a wait, until a claim or a
    /// person's flag change makes it old news.
    waits: BTreeMap<ItemId, Value>,
}

fn text(c: &Content) -> Value {
    match c {
        Content::Text(t) => json!(t),
        Content::Artifact(_) => Value::Null,
    }
}

/// The last `OUTPUT_TAIL` bytes of `s`, cut on a character boundary.
fn tail(s: &str) -> &str {
    if s.len() <= OUTPUT_TAIL {
        return s;
    }
    let mut from = s.len() - OUTPUT_TAIL;
    while !s.is_char_boundary(from) {
        from += 1;
    }
    &s[from..]
}

impl Activity {
    /// Notes `rec` at `offset`. `charged` is what the fold charged the item for it, and
    /// `refused` is why the fold took nothing from it.
    pub(crate) fn note(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        charged: u64,
        refused: Option<Reject>,
    ) {
        let Some(item) = rec.record.item() else {
            return;
        };
        if refused.is_none() {
            self.note_handoff(offset, rec);
            self.note_wait(rec);
        }
        let by = rec.by.as_str();
        let e = |kind: &str, attempt: Option<u32>, more: Value| {
            let mut v = json!({ "offset": offset, "at_ms": rec.at_ms, "by": by, "kind": kind });
            if let Some(a) = attempt {
                v["attempt"] = json!(a);
            }
            if charged > 0 {
                v["cost_micros"] = json!(charged);
            }
            if let (Some(m), Some(extra)) = (v.as_object_mut(), more.as_object()) {
                m.extend(extra.clone());
            }
            Some(v)
        };
        let event = match &rec.record {
            WorkRecord::Claimed {
                attempt,
                deadline_ms,
                ..
            } => e(
                "claimed",
                Some(*attempt),
                json!({ "deadline_ms": deadline_ms }),
            ),
            WorkRecord::Progress { attempt, note, .. } => {
                e("progress", Some(*attempt), json!({ "text": text(note) }))
            }
            WorkRecord::Step {
                attempt,
                command,
                exit_code,
                output,
                ..
            } => {
                let out = match output {
                    Content::Text(t) => json!(tail(t)),
                    Content::Artifact(_) => Value::Null,
                };
                e(
                    "step",
                    Some(*attempt),
                    json!({ "command": command, "exit_code": exit_code, "output": out }),
                )
            }
            WorkRecord::Edit { attempt, file, .. } => {
                e("edit", Some(*attempt), json!({ "file": file }))
            }
            WorkRecord::Decision {
                attempt,
                phase,
                chosen,
                why,
                ..
            } => e(
                "decision",
                Some(*attempt),
                json!({ "phase": phase, "chosen": chosen, "why": why }),
            ),
            WorkRecord::Question {
                attempt,
                text: t,
                options,
                ..
            } => e(
                "question",
                Some(*attempt),
                json!({ "text": text(t), "options": options }),
            ),
            WorkRecord::Answer {
                question,
                text: t,
                chosen,
                ..
            } => e(
                "answer",
                None,
                json!({ "question": question, "text": text(t), "chosen": chosen }),
            ),
            WorkRecord::HumanInput {
                attempt, text: t, ..
            } => e("note", *attempt, json!({ "text": text(t) })),
            WorkRecord::Steered {
                attempt, text: t, ..
            } => e(
                "note",
                Some(*attempt),
                json!({ "text": text(t), "steered": true }),
            ),
            WorkRecord::Done { attempt, .. } => e("done", Some(*attempt), json!({})),
            WorkRecord::Released {
                attempt,
                reason,
                why,
                ..
            } => e(
                "released",
                Some(*attempt),
                json!({ "reason": reason, "why": why }),
            ),
            WorkRecord::GaveUp {
                attempt, reason, ..
            } => e("gave_up", Some(*attempt), json!({ "reason": reason })),
            WorkRecord::AttemptClosed { attempt, .. } => {
                e("attempt_closed", Some(*attempt), json!({}))
            }
            WorkRecord::SummaryRated {
                attempt, accurate, ..
            } => e("rated", Some(*attempt), json!({ "accurate": accurate })),
            WorkRecord::Accepted {
                tier, admitted_by, ..
            } => {
                let mut more = json!({ "tier": tier });
                if let Some(rule) = admitted_by {
                    more["rule"] = json!(rule);
                }
                e("accepted", None, more)
            }
            WorkRecord::AdmissionUndone { .. } => e("admission_undone", None, json!({})),
            WorkRecord::TierChanged { tier, .. } => e("tier", None, json!({ "tier": tier })),
            WorkRecord::Taken { .. } => e("taken", None, json!({})),
            WorkRecord::Reassigned { to, .. } => e("reassigned", None, json!({ "to": to })),
            WorkRecord::Closed { why, .. } => e("closed", None, json!({ "why": why })),
            WorkRecord::Reopened { .. } => e("reopened", None, json!({})),
            _ => None,
        };
        if let Some(mut v) = event {
            if let Some(why) = refused {
                v["refused"] = serde_json::to_value(why).expect("plain data serializes");
            }
            let list = self.by_item.entry(item.clone()).or_default();
            list.push(v.to_string().into_boxed_str());
            if list.len() > MAX_EVENTS {
                list.remove(0);
            }
        }
    }

    fn note_wait(&mut self, rec: &WorkLogged) {
        match &rec.record {
            WorkRecord::Released {
                item,
                reason,
                why: Some(why),
                ..
            } if why.waits() => {
                self.waits
                    .insert(item.clone(), json!({ "why": why, "reason": reason }));
            }
            WorkRecord::Claimed { item, .. }
            | WorkRecord::Flagged { item, .. }
            | WorkRecord::Reopened { item } => {
                self.waits.remove(item);
            }
            _ => {}
        }
    }

    /// The waiting release behind `item`, as `{why, reason}`.
    pub(crate) fn wait(&self, item: &ItemId) -> Option<&Value> {
        self.waits.get(item)
    }

    /// Folds an accepted record into the attempt's handoff. A refused record never gets here.
    fn note_handoff(&mut self, offset: u64, rec: &WorkLogged) {
        let (item, attempt) = match &rec.record {
            WorkRecord::Progress { item, attempt, .. }
            | WorkRecord::Step { item, attempt, .. }
            | WorkRecord::Edit { item, attempt, .. }
            | WorkRecord::Done { item, attempt, .. }
            | WorkRecord::Decision { item, attempt, .. }
            | WorkRecord::SummaryRated { item, attempt, .. } => (item, *attempt),
            _ => return,
        };
        let h = self
            .hands
            .entry(item.clone())
            .or_default()
            .entry(attempt)
            .or_default();
        match &rec.record {
            // Only the agent's own note is its summary; a person's note on the attempt is not.
            WorkRecord::Progress { note, .. } if rec.actor == Actor::Agent => {
                h.summary = match note {
                    Content::Text(t) => Some(t.clone()),
                    Content::Artifact(_) => None,
                };
            }
            WorkRecord::Step {
                command, exit_code, ..
            } if *exit_code != 0 => {
                h.failed_total += 1;
                if h.failed.len() < MAX_FAILED {
                    h.failed.push((offset, command.clone(), *exit_code));
                }
            }
            WorkRecord::Edit { file, hunk, .. } => {
                if h.files.len() < MAX_FILES {
                    h.files.insert(file.clone());
                }
                match hunk {
                    Content::Text(t) => {
                        let (a, r) = hunk_lines(t);
                        h.added += a;
                        h.removed += r;
                    }
                    Content::Artifact(_) => h.partial = true,
                }
            }
            WorkRecord::Decision {
                question,
                chosen,
                why,
                assumed: true,
                ..
            } => {
                h.assumed_total += 1;
                if h.assumed.len() < MAX_ASSUMED {
                    h.assumed
                        .push((offset, question.clone(), chosen.clone(), why.clone()));
                }
            }
            WorkRecord::Done { .. } => h.done = Some(offset),
            WorkRecord::SummaryRated { accurate, .. } => h.accurate = Some(*accurate),
            _ => {}
        }
    }

    /// For each item, its latest finished attempt's handoff, as `{item: {...}}`.
    pub(crate) fn handoffs_json(&self) -> String {
        let mut out = serde_json::Map::new();
        for (item, attempts) in &self.hands {
            let Some((attempt, h)) = attempts.iter().rev().find(|(_, h)| h.done.is_some()) else {
                continue;
            };
            out.insert(
                item.as_str().to_owned(),
                json!({
                    "attempt": attempt,
                    "done_at": h.done,
                    "summary": h.summary,
                    "files": h.files.len(),
                    "added": h.added,
                    "removed": h.removed,
                    "partial": h.partial,
                    "failed_steps": h.failed.iter()
                        .map(|(o, c, x)| json!({ "offset": o, "command": c, "exit_code": x }))
                        .collect::<Vec<_>>(),
                    "failed_total": h.failed_total,
                    "accurate": h.accurate,
                    "assumptions": h.assumed.iter()
                        .map(|(o, q, c, w)| json!({ "offset": o, "question": q, "chosen": c, "why": w }))
                        .collect::<Vec<_>>(),
                    "assumed_total": h.assumed_total,
                }),
            );
        }
        Value::Object(out).to_string()
    }

    /// The item's events as a JSON array, oldest first.
    pub(crate) fn json(&self, item: &ItemId) -> String {
        let events = self.by_item.get(item).map_or(&[][..], Vec::as_slice);
        format!("[{}]", events.join(","))
    }
}

/// The most events the tail keeps; older ones drop.
pub const TAIL_LINES: usize = 20;

/// The record kinds a person follows. The rest (usage, liveness, notes, reads by ingest)
/// would push these out of so short a list.
const SHOWN: [&str; 17] = [
    "accepted",
    "claimed",
    "done",
    "released",
    "gave_up",
    "question",
    "answer",
    "review_verdict",
    "taken",
    "reassigned",
    "closed",
    "reopened",
    "merge_marked",
    "ruling_proposed",
    "ruling_committed",
    "proposal_accepted",
    "proposal_rejected",
];

/// The newest things that happened across every item, for Home's live tail, oldest first. A
/// bounded ring the fold fills as it applies records, so a replayed offset, which the fold does
/// not apply, adds no second line.
#[derive(Default)]
pub(crate) struct Tail(VecDeque<Value>);

impl Tail {
    /// Keeps a record the fold accepted. `just_merged` when it is the one that made the
    /// item's request merged: ingest repeats a request's status, which is no new event.
    pub(crate) fn note(&mut self, offset: u64, rec: &WorkLogged, just_merged: bool) {
        let kind = match &rec.record {
            WorkRecord::PrStatus { .. } if just_merged => "merged",
            r if SHOWN.contains(&r.kind()) => r.kind(),
            _ => return,
        };
        let Some(item) = rec.record.item() else {
            return;
        };
        if self.0.len() == TAIL_LINES {
            self.0.pop_front();
        }
        self.0.push_back(json!({
            "offset": offset,
            "at_ms": rec.at_ms,
            "by": rec.by,
            "kind": kind,
            "item": item,
        }));
    }

    pub(crate) fn json(&self) -> String {
        Value::from_iter(self.0.iter().cloned()).to_string()
    }
}
