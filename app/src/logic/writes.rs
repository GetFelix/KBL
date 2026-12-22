//! What a person can do to an item, the tracker request for each, how its answer reads, and
//! which writes can be undone. From the TypeScript page's `writes.ts`, with no UI: `app` sends the
//! requests and the panel shows the results. Every write is one of the tracker's person routes,
//! sent with the viewer's own token, so the app can never do more than the person could with
//! curl.

use serde_json::{Value, json};

use crate::logic::story::{DecisionLine, Story, decision_at};
use crate::model::ItemRow;
use crate::tracker::Outcome;

/// Every kind of write, and the Undo that sets a tier back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteKind {
    Accept,
    Reject,
    Tier,
    Close,
    Answer,
    Flag,
    Unflag,
    Block,
    LiftBlock,
    Rate,
    Take,
    Reassign,
    Steer,
    Redo,
    Needs,
    Advice,
    Unadmit,
    FixCheck,
    Undo,
}

/// One request to the tracker.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub path: String,
    pub body: Value,
    /// Sent first; its offset goes into `body.note`. A redo's note is its own record, which the
    /// redo names.
    pub note: Option<Box<Request>>,
    /// Sent after this one lands. A block is followed by the unflag, so no agent can claim the
    /// item in between.
    pub then: Option<Box<Request>>,
}

impl Request {
    fn new(path: &str, body: Value) -> Self {
        Request {
            path: path.to_string(),
            body,
            note: None,
            then: None,
        }
    }
}

/// What triage could not settle, as the answer form asks it. Its question has no text of its own.
pub fn unclear_question(unclear: &str) -> String {
    match unclear {
        "scope" => "Triage could not tell what this item asks for. What should the work be?".into(),
        "repo" => {
            "Triage could not tell which repository the work belongs in. Which one is it?".into()
        }
        "acceptance" => {
            "Triage could not tell what would count as done. What should be true when it is?".into()
        }
        other => format!("Triage could not settle its {other}."),
    }
}

/// The tier the panel and an accept start from: the recorded one, else triage's proposal.
pub fn shown_tier(i: &ItemRow) -> Option<u32> {
    i.tier.or(i.proposed_tier)
}

/// The tier an accept sends. `picked` is the tier field's value ("" for none shown). A tier the
/// person saw is always sent, so a proposal triage changes while the confirm is open cannot
/// apply a tier they never saw.
pub fn accept_tier(picked: &str) -> Option<u32> {
    picked.parse().ok()
}

/// The first log format that takes `flagged` records.
pub const FLAG_FORMAT: u32 = 7;
/// The first log format that takes `summary_rated` records.
pub const RATE_FORMAT: u32 = 11;
/// The first log format that takes `taken`, `reassigned` and `steered` records.
pub const ASSIGN_FORMAT: u32 = 12;
/// The first log format that takes `block_set` and `block_cleared` records.
pub const BLOCK_FORMAT: u32 = 16;
/// The first log format that takes `needs` on an item.
pub const NEEDS_FORMAT: u32 = 20;
/// The first log format that takes `line_stopped` and `line_restarted` records.
pub const LINE_FORMAT: u32 = 56;
/// The longest reason a line's stop takes, as the fold counts it.
pub const MAX_LINE_REASON: usize = 500;
/// Most needs one item carries, as the fold counts them.
pub const MAX_NEEDS: usize = 8;
/// The longest reason and resource name a block takes, and how far ahead it may end.
pub const MAX_BLOCK_REASON: usize = 300;
pub const MAX_BLOCK_RESOURCE: usize = 64;
pub const MAX_BLOCK_MS: f64 = 366.0 * 86_400_000.0;
/// Open attempts one item may have at once, as the fold counts them.
pub const OPEN_ATTEMPTS: usize = 2;
/// The longest inline text the tracker takes.
const MAX_TEXT: usize = 4096;

/// Whether any item comes from a log at `format` or later, so the palette offers a write only
/// a log that takes it.
pub fn log_takes(items: &[ItemRow], format: u32) -> bool {
    items.iter().any(|i| i.format >= format)
}

fn open(i: &ItemRow) -> bool {
    i.stage != "done" && i.stage != "closed"
}

/// Whether the page may offer a mark on an attempt's summary. A closed item's summary can still
/// be marked.
pub fn can_rate(i: &ItemRow) -> bool {
    i.format >= RATE_FORMAT
}

/// Whether the page may offer an assignee. The tracker refuses an item nobody accepted.
pub fn can_assign(i: &ItemRow) -> bool {
    i.format >= ASSIGN_FORMAT && open(i) && i.accepted
}

/// Whether the page may offer needs. Needs live on a root; the tracker refuses any other item.
pub fn can_set_needs(i: &ItemRow) -> bool {
    i.format >= NEEDS_FORMAT && open(i) && i.parent.is_none()
}

/// What an item needs now, as its root's recorded set.
pub fn needs_of(i: &ItemRow) -> Vec<String> {
    i.class_
        .as_ref()
        .and_then(|c| c.needs.as_ref())
        .map(|n| n.values.clone())
        .unwrap_or_default()
}

/// What a needs field holds: words split on commas and spaces, each once, as spelled.
pub fn parse_needs(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|w| !w.is_empty())
    {
        if !out.iter().any(|o| o.to_lowercase() == w.to_lowercase()) {
            out.push(w.to_string());
        }
    }
    out
}

fn plain_word(w: &str, extra: &str) -> bool {
    !w.is_empty()
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}

/// What is wrong with a needs field, or None. Empty is fine: it clears them.
pub fn check_needs(text: &str) -> Option<String> {
    let needs = parse_needs(text);
    if needs.len() > MAX_NEEDS {
        return Some(format!("An item takes at most {MAX_NEEDS} needs."));
    }
    needs.iter().find(|n| !plain_word(n, "_./-")).map(|bad| {
        format!("\u{201c}{bad}\u{201d} is not a plain word: use letters, digits, - _ . or /.")
    })
}

/// What the needs dialog would send for `text`, or None when it changes nothing. The fold would
/// refuse a repeat as `no_change`.
pub fn needs_pick(now: &[String], text: &str) -> Option<WriteArgs> {
    let next = parse_needs(text);
    let same = next.len() == now.len()
        && next
            .iter()
            .zip(now)
            .all(|(a, b)| a.to_lowercase() == b.to_lowercase());
    (!same).then_some(WriteArgs::Needs { needs: next })
}

/// The attempt an agent holds: the fold's `held_attempt`, else the newest open attempt of its
/// story.
pub fn held_attempt(i: &ItemRow, story: Option<&Story>) -> Option<u32> {
    if i.stage != "held" {
        return None;
    }
    i.held_attempt.or_else(|| {
        story?
            .attempts
            .iter()
            .rfind(|a| !a.done && !a.closed)
            .map(|a| a.attempt)
    })
}

/// Whether a note can go to the agent holding the item.
pub fn can_steer(i: &ItemRow) -> bool {
    i.format >= ASSIGN_FORMAT && i.stage == "held"
}

/// Whether the item stopped because its attempt used its tries, where `viewer` can take it.
pub fn can_take_after_limit(i: &ItemRow, viewer: Option<&str>) -> bool {
    can_assign(i)
        && i.needs.as_deref() == Some("tries_used")
        && (viewer.is_none() || i.assignee_person() != viewer)
}

/// A quick choice in the assign picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quick {
    Me,
    Nobody,
}

/// What a quick choice writes, or None when the item is already so.
pub fn assign_pick(now: Option<&str>, me: &str, choice: Quick) -> Option<WriteArgs> {
    match choice {
        Quick::Me => (now != Some(me)).then_some(WriteArgs::Take),
        Quick::Nobody => now.is_some().then_some(WriteArgs::Reassign {
            to: None,
            agent: false,
        }),
    }
}

/// Whether a person's block holds the item at `now`.
pub fn block_holds(i: &ItemRow, now: f64) -> bool {
    i.block
        .as_ref()
        .is_some_and(|b| b.until_ms.is_none_or(|u| u > now))
}

/// Whether unflagging would hand the item straight back to the agents that released it.
pub fn unflag_returns_wait(i: &ItemRow, now: f64) -> bool {
    i.needs.as_deref() == Some("flagged") && i.wait.is_some() && !block_holds(i, now)
}

/// `text` cut to at most `max` bytes of UTF-8, on a character boundary.
pub fn clip_bytes(text: &str, max: usize) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if out.len() + c.len_utf8() > max {
            break;
        }
        out.push(c);
    }
    out
}

/// The block dialog's fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockField {
    Resource,
    Until,
    Reason,
}

/// A date field's `YYYY-MM-DD`, as year, month and day.
pub fn parse_date(s: &str) -> Option<(i32, u32, u32)> {
    let mut p = s.splitn(3, '-');
    let y = p.next()?.parse().ok()?;
    let m = p.next()?.parse().ok().filter(|m| (1..=12).contains(m))?;
    let d = p.next()?.parse().ok().filter(|d| (1..=31).contains(d))?;
    Some((y, m, d))
}

/// The start of a day in UTC, in milliseconds (Howard Hinnant's days-from-civil).
pub fn utc_day_ms(y: i32, m: u32, d: u32) -> f64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146_097 + doe - 719_468) as f64 * 86_400_000.0
}

/// What the block dialog would send, or what is wrong and in which field. `day_ms` turns a date
/// into the start of that day where the viewer is.
pub fn check_block(
    reason: &str,
    resource: &str,
    until: &str,
    now: f64,
    day_ms: impl Fn(i32, u32, u32) -> f64,
) -> Result<WriteArgs, (BlockField, String)> {
    let reason = reason.trim();
    let resource = resource.trim();
    if !resource.is_empty() && (resource.len() > MAX_BLOCK_RESOURCE || !plain_word(resource, "_.-"))
    {
        return Err((
            BlockField::Resource,
            format!("Name the resource in up to {MAX_BLOCK_RESOURCE} letters, digits, - _ or ."),
        ));
    }
    if resource.is_empty() && until.is_empty() {
        return Err((
            BlockField::Resource,
            "Name what it waits on, pick a date, or both.".into(),
        ));
    }
    let mut until_ms = None;
    if !until.is_empty() {
        let at = parse_date(until).map(|(y, m, d)| day_ms(y, m, d));
        match at {
            Some(at) if at > now && at - now <= MAX_BLOCK_MS => until_ms = Some(at),
            Some(at) if at > now => {
                return Err((BlockField::Until, "Pick a date within a year.".into()));
            }
            _ => return Err((BlockField::Until, "Pick a date after today.".into())),
        }
    }
    if reason.is_empty() {
        return Err((BlockField::Reason, "Say why it is blocked.".into()));
    }
    if reason.len() > MAX_BLOCK_REASON {
        return Err((
            BlockField::Reason,
            format!("Keep the reason within {MAX_BLOCK_REASON} bytes."),
        ));
    }
    Ok(WriteArgs::Block {
        reason: reason.to_string(),
        resource: (!resource.is_empty()).then(|| resource.to_string()),
        until_ms,
    })
}

/// Whether the fold would take this write for the item, for the writes that depend only on the
/// item. The tracker still decides; this only hides what it would refuse. Every other kind
/// answers false: each has its own check.
pub fn can(kind: WriteKind, i: &ItemRow, now: f64) -> bool {
    match kind {
        WriteKind::Accept => i.stage == "triage" || i.stage == "proposed",
        // Only while no agent has taken it: closing is the way out after that.
        WriteKind::Unadmit => i.root && i.admitted_by.is_some() && i.accepted && i.stage == "ready",
        // The fold rejects only a proposal nobody accepted; an imported root is closed instead.
        WriteKind::Reject => i.stage == "proposed",
        WriteKind::Tier | WriteKind::Close => open(i),
        WriteKind::Answer => {
            matches!(i.needs.as_deref(), Some("question" | "unclear")) && i.question.is_some()
        }
        // Refused on an item nobody accepted (it waits in Triage already), and as a repeat.
        WriteKind::Flag => i.format >= FLAG_FORMAT && open(i) && i.accepted && !i.flagged,
        WriteKind::Unflag => i.format >= FLAG_FORMAT && open(i) && i.flagged,
        // Where an agent released the item to wait on something outside: unflagging alone hands
        // it straight back.
        WriteKind::Block => {
            i.format >= BLOCK_FORMAT
                && open(i)
                && i.needs.as_deref() == Some("flagged")
                && i.wait.as_ref().is_some_and(|w| w.why == "waits_on_outside")
        }
        WriteKind::LiftBlock => i.format >= BLOCK_FORMAT && open(i) && block_holds(i, now),
        // The fold's own word: it knows the log's format and any fix that is open.
        WriteKind::FixCheck => i.fix_ask,
        _ => false,
    }
}

/// The kinds `can` answers for, in the order the panel offers them.
pub const ITEM_KINDS: [WriteKind; 11] = [
    WriteKind::Accept,
    WriteKind::Unadmit,
    WriteKind::Reject,
    WriteKind::Tier,
    WriteKind::Close,
    WriteKind::Answer,
    WriteKind::Flag,
    WriteKind::Unflag,
    WriteKind::Block,
    WriteKind::LiftBlock,
    WriteKind::FixCheck,
];

/// Why an item is closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseWhy {
    Dismissed,
    Completed,
}

impl CloseWhy {
    pub const ALL: [CloseWhy; 2] = [CloseWhy::Dismissed, CloseWhy::Completed];

    pub fn key(self) -> &'static str {
        match self {
            CloseWhy::Dismissed => "dismissed",
            CloseWhy::Completed => "completed",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            CloseWhy::Dismissed => "Dismissed: not going to be done",
            CloseWhy::Completed => "Completed: done outside KBL",
        }
    }

    pub fn from_key(k: &str) -> Self {
        if k == "completed" {
            CloseWhy::Completed
        } else {
            CloseWhy::Dismissed
        }
    }
}

/// One write, with what it needs.
#[derive(Clone, Debug, PartialEq)]
pub enum WriteArgs {
    Accept {
        tier: Option<u32>,
    },
    Reject,
    Tier {
        tier: u32,
    },
    Close {
        why: CloseWhy,
    },
    Answer {
        question: u64,
        text: String,
        chosen: Option<String>,
    },
    Flag,
    Unflag,
    /// Holds the item back from every agent until a time or until a person lifts it, and takes
    /// it out of Needs you.
    Block {
        reason: String,
        resource: Option<String>,
        until_ms: Option<f64>,
    },
    LiftBlock,
    /// Takes back an acceptance the triage policy made.
    Unadmit,
    /// Has an agent fix the check that fails on the item's request.
    FixCheck {
        note: String,
    },
    /// Marks the summary an attempt handed off as accurate or not. The latest mark stands.
    Rate {
        attempt: u32,
        accurate: bool,
    },
    /// Assigns the item to the signed-in person.
    Take,
    /// Assigns the item to the named person, or the named agent with `agent`, or to nobody.
    Reassign {
        to: Option<String>,
        agent: bool,
    },
    /// Sends a note to the agent holding `attempt`.
    Steer {
        attempt: u32,
        text: String,
    },
    /// Starts a new attempt from the decision at offset `at` on `from_attempt`.
    Redo {
        from_attempt: u32,
        at: u64,
        note: String,
    },
    /// Sets what the item's work needs; an empty list clears it.
    Needs {
        needs: Vec<String>,
    },
    /// Adjusts triage's advice: what the proposal waits on and how to split it. `proposal` is
    /// the offset of the answer the person read, so the edit cannot land on a newer one.
    Advice {
        depends_on: Vec<String>,
        split: Vec<String>,
        proposal: u64,
    },
}

impl WriteArgs {
    pub fn kind(&self) -> WriteKind {
        match self {
            WriteArgs::Accept { .. } => WriteKind::Accept,
            WriteArgs::Reject => WriteKind::Reject,
            WriteArgs::Tier { .. } => WriteKind::Tier,
            WriteArgs::Close { .. } => WriteKind::Close,
            WriteArgs::Answer { .. } => WriteKind::Answer,
            WriteArgs::Flag => WriteKind::Flag,
            WriteArgs::Unflag => WriteKind::Unflag,
            WriteArgs::Block { .. } => WriteKind::Block,
            WriteArgs::LiftBlock => WriteKind::LiftBlock,
            WriteArgs::Unadmit => WriteKind::Unadmit,
            WriteArgs::FixCheck { .. } => WriteKind::FixCheck,
            WriteArgs::Rate { .. } => WriteKind::Rate,
            WriteArgs::Take => WriteKind::Take,
            WriteArgs::Reassign { .. } => WriteKind::Reassign,
            WriteArgs::Steer { .. } => WriteKind::Steer,
            WriteArgs::Redo { .. } => WriteKind::Redo,
            WriteArgs::Needs { .. } => WriteKind::Needs,
            WriteArgs::Advice { .. } => WriteKind::Advice,
        }
    }
}

/// The tracker request for one write on `item`.
pub fn request(item: &str, a: &WriteArgs) -> Request {
    let plain = |path: &str| Request::new(path, json!({ "item": item }));
    match a {
        WriteArgs::Accept { tier: None } => plain("/v1/work/proposals/accept"),
        WriteArgs::Accept { tier: Some(t) } => Request::new(
            "/v1/work/proposals/accept",
            json!({ "item": item, "tier": t }),
        ),
        WriteArgs::Reject => plain("/v1/work/proposals/reject"),
        WriteArgs::Tier { tier } => {
            Request::new("/v1/work/tier", json!({ "item": item, "tier": tier }))
        }
        WriteArgs::Close { why } => {
            Request::new("/v1/work/close", json!({ "item": item, "why": why.key() }))
        }
        WriteArgs::Flag => plain("/v1/work/flag"),
        WriteArgs::Unflag => plain("/v1/work/unflag"),
        WriteArgs::Block {
            reason,
            resource,
            until_ms,
        } => {
            let mut body = json!({ "item": item, "reason": reason });
            if let Some(r) = resource {
                body["resource"] = json!(r);
            }
            if let Some(u) = until_ms {
                body["until_ms"] = json!(*u as u64);
            }
            Request {
                then: Some(Box::new(plain("/v1/work/unflag"))),
                ..Request::new("/v1/work/block", body)
            }
        }
        WriteArgs::LiftBlock => plain("/v1/work/lift-block"),
        WriteArgs::Unadmit => plain("/v1/work/proposals/undo-admission"),
        WriteArgs::FixCheck { note } => {
            let mut r = plain("/v1/work/fix-check");
            let text = note.trim();
            if !text.is_empty() {
                r.body["note"] = json!({ "text": text });
            }
            r
        }
        WriteArgs::Rate { attempt, accurate } => Request::new(
            "/v1/work/rate-summary",
            json!({ "item": item, "attempt": attempt, "accurate": accurate }),
        ),
        WriteArgs::Take => plain("/v1/work/take"),
        WriteArgs::Reassign { to, agent } => {
            let to = match to {
                None => Value::Null,
                Some(a) if *agent => json!({ "agent": a }),
                Some(p) => json!({ "person": p }),
            };
            Request::new("/v1/work/reassign", json!({ "item": item, "to": to }))
        }
        WriteArgs::Steer { attempt, text } => Request::new(
            "/v1/work/steer",
            json!({ "item": item, "attempt": attempt, "text": { "text": text.trim() } }),
        ),
        WriteArgs::Redo {
            from_attempt,
            at,
            note,
        } => {
            let mut r = Request::new(
                "/v1/work/redo",
                json!({ "item": item, "from_attempt": from_attempt, "at": at }),
            );
            let text = note.trim();
            if !text.is_empty() {
                r.note = Some(Box::new(Request::new(
                    "/v1/work/note",
                    json!({ "item": item, "text": { "text": text } }),
                )));
            }
            r
        }
        WriteArgs::Needs { needs } => {
            Request::new("/v1/work/classify", json!({ "item": item, "needs": needs }))
        }
        WriteArgs::Advice {
            depends_on,
            split,
            proposal,
        } => Request::new(
            "/v1/work/proposals/edit",
            json!({ "item": item, "depends_on": depends_on, "split": split, "proposal": proposal }),
        ),
        WriteArgs::Answer {
            question,
            text,
            chosen,
        } => {
            let mut body = json!({ "item": item, "question": question });
            // The tracker reads `text` as content: inline text is `{ text }`, never a bare string.
            if !text.trim().is_empty() {
                body["text"] = json!({ "text": text.trim() });
            }
            if let Some(c) = chosen {
                body["chosen"] = json!(c);
            }
            Request::new("/v1/work/questions/answer", body)
        }
    }
}

/// Why `item` cannot be redone from a decision on `attempt`, or None. The fold decides; this
/// hides what it would refuse so the button is not offered for it.
pub fn redo_block(item: &ItemRow, story: Option<&Story>, attempt: u32) -> Option<&'static str> {
    if !open(item) {
        return Some("The item is closed.");
    }
    if item.stage == "held" || item.held_attempt.is_some() {
        return Some("An agent holds the item now. A redo starts once its attempt ends.");
    }
    if item.redo_pending {
        return Some("A redo already waits for an agent.");
    }
    if item.redos_left == Some(0) {
        return Some("No redos are left for this item.");
    }
    let Some(story) = story.filter(|s| s.attempts.iter().any(|a| a.attempt == attempt)) else {
        return Some("That attempt is not in the story.");
    };
    if story.attempts.iter().filter(|a| !a.closed).count() >= OPEN_ATTEMPTS {
        return Some("Two attempts are open. Close one before redoing.");
    }
    None
}

/// Whether a red check on the item's open pull request means a redo must carry a note.
pub fn redo_needs_note(i: &ItemRow) -> bool {
    i.pr_phase.as_deref() == Some("open") && i.pr_checks.as_deref() == Some("red")
}

/// What is wrong with a redo note, or None.
pub fn check_redo(note: &str, needs_note: bool) -> Option<&'static str> {
    let text = note.trim();
    if needs_note && text.is_empty() {
        return Some(
            "A check failed on the pull request. Write a note saying what to do differently.",
        );
    }
    (text.len() > MAX_TEXT).then_some("Keep the note under 4 KiB, or link to the longer text.")
}

/// Why a redo confirmed a moment ago would be refused now, or None. Checked before the note is
/// written, so a refusal leaves no stray note.
pub fn redo_stale(
    item: Option<&ItemRow>,
    story: Option<&Story>,
    from_attempt: u32,
    at: u64,
    note: &str,
) -> Option<String> {
    let Some(item) = item else {
        return Some("The item is no longer in the log. Nothing was sent.".into());
    };
    if let Some(why) = redo_block(item, story, from_attempt) {
        return Some(format!("{why} Nothing was sent."));
    }
    if story
        .and_then(|s| decision_at(s, at as f64))
        .map(|d| d.attempt)
        != Some(from_attempt)
    {
        return Some("That decision is not in the story now. Nothing was sent.".into());
    }
    if redo_needs_note(item) && note.trim().is_empty() {
        return Some("A check failed on the pull request since you opened this. Write a note and try again. Nothing was sent.".into());
    }
    None
}

/// What the redo dialog says it will do.
pub struct RedoCopy {
    pub title: String,
    pub does: String,
    pub budget: String,
}

pub fn redo_copy(item: &ItemRow, d: &DecisionLine) -> RedoCopy {
    let id = &item.id;
    RedoCopy {
        title: format!("Redo {id} from decision {}?", d.offset),
        does: format!(
            "A new attempt starts on {id}, branching from decision {} on attempt {} ({}). It starts from the commit recorded with that decision; the attempt it branches from stays in the story.",
            d.offset, d.attempt, d.chosen
        ),
        budget: match item.redos_left {
            None => "This counts against the redos the item may take.".into(),
            Some(left) => format!(
                "This counts against the redos the item may take. {left} left now, {} after this one.",
                left.saturating_sub(1)
            ),
        },
    }
}

/// What an answer form would send, or what is wrong with it (WCAG 3.3.1, 3.3.3).
pub fn check_answer(options: &[String], text: &str, chosen: Option<&str>) -> Option<&'static str> {
    let text = text.trim();
    if !options.is_empty() && chosen.is_none() && text.is_empty() {
        return Some("Pick an option, or write an answer.");
    }
    // The tracker takes one or the other, never both.
    if chosen.is_some() && !text.is_empty() {
        return Some(
            "Pick an option or write an answer, not both. Clear the text to send the option.",
        );
    }
    if options.is_empty() && text.is_empty() {
        return Some("Write an answer.");
    }
    if chosen.is_some_and(|c| !options.iter().any(|o| o == c)) {
        return Some("That option is no longer offered.");
    }
    (text.len() > MAX_TEXT).then_some("Keep the answer under 4 KiB, or link to the longer text.")
}

/// What a steer note would send, or what is wrong with it.
pub fn check_steer(text: &str) -> Option<&'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Some("Write the note for the agent.");
    }
    (text.len() > MAX_TEXT).then_some("Keep the note under 4 KiB, or link to the longer text.")
}

/// What is wrong with the note on an ask for a fix, or None. It may be empty.
pub fn check_fix_note(text: &str) -> Option<&'static str> {
    (text.trim().len() > MAX_TEXT)
        .then_some("Keep the note under 4 KiB, or link to the longer text.")
}

/// Why an assign picker's name is empty, or None.
pub fn check_person(name: &str) -> Option<&'static str> {
    name.trim()
        .is_empty()
        .then_some("Write the name of the person.")
}

/// What a write cannot take back, said before it is sent. Only a tier change can be undone;
/// the kinds that take each other back ask nothing first and have none.
pub fn undo_text(kind: WriteKind) -> Option<&'static str> {
    match kind {
        WriteKind::Accept => Some(
            "No record takes back a person\u{2019}s acceptance, and an accepted item is published for agents at once. Only one the triage policy made can be taken back.",
        ),
        WriteKind::Reject => Some("A rejected proposal stays rejected; nothing reopens it."),
        WriteKind::Close => Some(
            "Closing cancels the item\u{2019}s open children. A root can be reopened, but it goes back to Triage and its children stay cancelled.",
        ),
        WriteKind::Answer => Some("An answer starts the work that resumes from it."),
        WriteKind::Steer => Some("A note goes to the agent as it works; it cannot be taken back."),
        WriteKind::Redo => Some(
            "The new attempt starts at once. It counts against the redos this item may take, and no record takes it back.",
        ),
        _ => None,
    }
}

/// How to undo a tier change: the tier to put back, while the item still has the one set.
#[derive(Clone, Debug, PartialEq)]
pub struct Undo {
    pub item: String,
    pub tier: u32,
    pub set: u32,
}

/// The undo for a tier change, or why there is none.
pub fn undo_for(before: &ItemRow, tier: u32) -> Result<Undo, &'static str> {
    match before.tier {
        None => Err("it had no tier before, and no record removes a tier."),
        Some(t) if t == tier => Err("its tier did not change."),
        Some(t) => Ok(Undo {
            item: before.id.clone(),
            tier: t,
            set: tier,
        }),
    }
}

/// The request that undoes `u`, or why it cannot: someone else changed the tier since, or the
/// item closed.
pub fn undo_request(u: &Undo, items: &[ItemRow]) -> Result<Request, String> {
    let id = &u.item;
    let Some(now) = items.iter().find(|i| &i.id == id) else {
        return Err(format!("{id} is no longer in the log."));
    };
    if !open(now) {
        return Err(format!("{id} is closed now."));
    }
    if now.tier == Some(u.tier) {
        return Err(format!(
            "{id}'s tier change has not come back on the log yet; try again in a moment."
        ));
    }
    if now.tier != Some(u.set) {
        return Err(format!(
            "{id}'s tier changed again since; undo would overwrite that."
        ));
    }
    Ok(request(id, &WriteArgs::Tier { tier: u.tier }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteStatus {
    Pending,
    Ok,
    Refused,
    Failed,
}

/// One write the page sent, or refused unsent.
#[derive(Clone, Debug, PartialEq)]
pub struct Write {
    pub id: u64,
    pub batch: u64,
    pub kind: WriteKind,
    pub item: String,
    /// The offset of the question an answer was for.
    pub question: Option<u64>,
    pub status: WriteStatus,
    /// The tracker's reason for a refusal or failure.
    pub reason: Option<String>,
    pub why: Option<String>,
    pub undo: Option<Undo>,
    /// Why a tier change written here has no Undo.
    pub no_undo: Option<String>,
}

impl Write {
    /// The write once the tracker answered `o`.
    pub fn answered(&self, o: &Outcome) -> Write {
        let mut w = self.clone();
        match o {
            Outcome::Ok { .. } => w.status = WriteStatus::Ok,
            Outcome::Refused { why, reason, .. } => {
                w.status = WriteStatus::Refused;
                w.reason = Some(reason.clone());
                w.why = Some(why.clone());
                w.undo = None;
            }
            Outcome::Failed { reason } => {
                w.status = WriteStatus::Failed;
                w.reason = Some(reason.clone());
                w.why = None;
                w.undo = None;
            }
        }
        w
    }
}

/// The writes this page made, newest batches kept.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Writes {
    pub list: Vec<Write>,
    /// The batch shown in the activity line, and undone by Undo.
    pub last: Option<u64>,
}

const KEEP_BATCHES: usize = 10;

impl Writes {
    /// The writes of the batch the activity line shows.
    pub fn last_batch(&self) -> Vec<Write> {
        self.list
            .iter()
            .filter(|w| Some(w.batch) == self.last)
            .cloned()
            .collect()
    }
}

/// Adds or replaces a write by id. Old batches fall off whole, but a pending write never does:
/// Undo, the summary and the double-send guard need every write of a batch.
pub fn put_write(w: &Writes, write: Write) -> Writes {
    let mut list = w.list.clone();
    match list.iter_mut().find(|x| x.id == write.id) {
        Some(x) => *x = write.clone(),
        None => list.push(write.clone()),
    }
    let mut batches: Vec<u64> = list.iter().map(|x| x.batch).collect();
    batches.sort_unstable_by(|a, b| b.cmp(a));
    batches.dedup();
    batches.truncate(KEEP_BATCHES);
    list.retain(|x| x.status == WriteStatus::Pending || batches.contains(&x.batch));
    // Batches can finish out of order; the activity line stays on the newest.
    Writes {
        list,
        last: Some(w.last.unwrap_or(0).max(write.batch)),
    }
}

/// Why `item` would no longer take the write, or None. The view may be older than the log by a
/// confirm dialog's lifetime.
fn stale(kind: WriteKind, id: &str, items: &[ItemRow], now_ms: f64) -> Option<String> {
    let Some(now) = items.iter().find(|i| i.id == id) else {
        return Some(format!("{id} is no longer in the log."));
    };
    let fine = |ok: bool, why: String| (!ok).then_some(why);
    match kind {
        WriteKind::Take | WriteKind::Reassign => fine(
            can_assign(now),
            format!("{id} cannot be assigned now, so nothing was sent."),
        ),
        WriteKind::Steer => fine(
            can_steer(now),
            format!("{id} is not held by an agent now, so nothing was sent."),
        ),
        WriteKind::Needs => fine(
            can_set_needs(now),
            format!("{id} cannot take needs now, so nothing was sent."),
        ),
        WriteKind::Advice => fine(
            crate::logic::advice::can_advise(now),
            format!("{id} is not a proposal that can be adjusted now, so nothing was sent."),
        ),
        WriteKind::Redo | WriteKind::Undo => None,
        WriteKind::Rate => fine(
            can_rate(now),
            format!("The log is below format {RATE_FORMAT}, so nothing was sent."),
        ),
        _ if can(kind, now, now_ms) => None,
        WriteKind::Flag if open(now) && now.flagged => {
            Some(format!("{id} is already flagged, so nothing was sent."))
        }
        WriteKind::FixCheck => Some(format!(
            "{id} has an open fix or no failed check now, so nothing was sent."
        )),
        WriteKind::Unflag if open(now) => {
            Some(format!("{id} is not flagged now, so nothing was sent."))
        }
        _ => Some(format!(
            "{id} changed since: it is {} now, so nothing was sent.",
            now.stage.replace('_', " ")
        )),
    }
}

/// One write to send, or the reason it was refused unsent.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub item: String,
    pub question: Option<u64>,
    pub req: Result<Request, String>,
    pub undo: Option<Undo>,
    pub no_undo: Option<String>,
}

impl Job {
    /// A job refused before sending, with the reason.
    pub fn refused(item: &str, question: Option<u64>, why: String) -> Job {
        Job {
            item: item.to_string(),
            question,
            req: Err(why),
            undo: None,
            no_undo: None,
        }
    }
}

/// The writes to send for `ids`, checked against the items as they are now. An item with a
/// write in flight is left out, since a second send would write the same record twice; an item
/// that no longer takes the write is refused here, with the reason, unsent.
pub fn jobs_for(
    ids: &[String],
    args: &WriteArgs,
    items: &[ItemRow],
    writes: &Writes,
    now_ms: f64,
) -> Vec<Job> {
    let question = match args {
        WriteArgs::Answer { question, .. } => Some(*question),
        _ => None,
    };
    ids.iter()
        .filter(|id| !pending(writes, id))
        .map(|id| {
            if let Some(why) = stale(args.kind(), id, items, now_ms) {
                return Job::refused(id, question, why);
            }
            let before = items.iter().find(|i| &i.id == id).expect("stale checks it");
            // Triage answering again replaces what the person read; the tracker refuses it, and
            // so does the page before sending.
            if let WriteArgs::Advice { proposal, .. } = args
                && before.proposal.as_ref().and_then(|p| p.at) != Some(*proposal as f64)
            {
                return Job::refused(
                    id,
                    question,
                    format!("Triage answered {id} again since you opened it, so nothing was sent. Read its new answer and adjust that."),
                );
            }
            let undo = match args {
                WriteArgs::Tier { tier } => Some(undo_for(before, *tier)),
                _ => None,
            };
            Job {
                item: id.clone(),
                question,
                req: Ok(request(id, args)),
                undo: undo.clone().and_then(Result::ok),
                no_undo: undo.and_then(|u| u.err()).map(str::to_string),
            }
        })
        .collect()
}

/// The newest write for an item, which the panel shows next to its actions.
pub fn latest_for<'a>(w: &'a Writes, item: &str) -> Option<&'a Write> {
    w.list.iter().rev().find(|x| x.item == item)
}

/// Whether a write on `item` is in flight.
pub fn pending(w: &Writes, item: &str) -> bool {
    w.list
        .iter()
        .any(|x| x.item == item && x.status == WriteStatus::Pending)
}

/// Why the newest answer sent for `item`'s open `question` did not land, or None.
pub fn answer_error(w: &Writes, item: &str, question: Option<u64>) -> Option<String> {
    let last = w
        .list
        .iter()
        .filter(|x| x.item == item && x.kind == WriteKind::Answer && x.question == question)
        .max_by_key(|x| x.id)?;
    match last.status {
        WriteStatus::Refused | WriteStatus::Failed => Some(format!(
            "Not sent: {}{}",
            last.reason
                .as_deref()
                .unwrap_or("the tracker did not take it"),
            match (&last.why, last.status) {
                (Some(why), WriteStatus::Refused) => format!(" ({why})"),
                _ => String::new(),
            }
        )),
        _ => None,
    }
}

/// What the panel's status line says while a write on the item is in flight.
pub fn pending_text(kind: WriteKind) -> &'static str {
    match kind {
        WriteKind::Accept => "Accepting\u{2026}",
        WriteKind::Reject => "Rejecting\u{2026}",
        WriteKind::Tier => "Setting the tier\u{2026}",
        WriteKind::Close => "Closing\u{2026}",
        WriteKind::Answer => "Sending the answer\u{2026}",
        WriteKind::Flag => "Flagging\u{2026}",
        WriteKind::Unflag => "Unflagging\u{2026}",
        WriteKind::Block => "Blocking\u{2026}",
        WriteKind::LiftBlock => "Lifting the block\u{2026}",
        WriteKind::Unadmit => "Taking back the acceptance\u{2026}",
        WriteKind::FixCheck => "Opening the fix\u{2026}",
        WriteKind::Rate => "Marking the summary\u{2026}",
        WriteKind::Take => "Taking\u{2026}",
        WriteKind::Reassign => "Assigning\u{2026}",
        WriteKind::Steer => "Sending the note\u{2026}",
        WriteKind::Redo => "Starting the redo\u{2026}",
        WriteKind::Needs => "Setting the needs\u{2026}",
        WriteKind::Advice => "Adjusting the advice\u{2026}",
        WriteKind::Undo => "Undoing\u{2026}",
    }
}

fn done_text(kind: WriteKind) -> (&'static str, &'static str) {
    match kind {
        WriteKind::Accept => ("Accepting", "Accepted"),
        WriteKind::Reject => ("Rejecting", "Rejected"),
        WriteKind::Tier => ("Setting the tier of", "Set the tier of"),
        WriteKind::Close => ("Closing", "Closed"),
        WriteKind::Answer => ("Answering", "Answered"),
        WriteKind::Flag => ("Flagging", "Flagged"),
        WriteKind::Rate => ("Marking the summary of", "Marked the summary of"),
        WriteKind::Take => ("Taking", "Took"),
        WriteKind::Reassign => ("Assigning", "Assigned"),
        WriteKind::Steer => ("Sending the note on", "Sent the note on"),
        WriteKind::Redo => ("Starting a redo of", "Started a redo of"),
        WriteKind::Needs => ("Setting the needs of", "Set the needs of"),
        WriteKind::Advice => ("Adjusting the advice on", "Adjusted the advice on"),
        WriteKind::Unflag => ("Unflagging", "Unflagged"),
        WriteKind::Block => ("Blocking", "Blocked"),
        WriteKind::LiftBlock => ("Lifting the block on", "Lifted the block on"),
        WriteKind::Unadmit => (
            "Taking back the policy acceptance of",
            "Took back the policy acceptance of",
        ),
        WriteKind::FixCheck => ("Opening a fix for", "Asked an agent to fix the check on"),
        WriteKind::Undo => ("Undoing the tier change on", "Undid the tier change on"),
    }
}

fn names(ids: &[&str]) -> String {
    match ids {
        [one] => (*one).to_string(),
        _ => format!("{} items", ids.len()),
    }
}

/// Whether Undo applies now: every undoable write's tier is on the log and nobody changed it.
pub fn can_undo(batch: &[Write], items: &[ItemRow]) -> bool {
    let undos: Vec<&Undo> = batch
        .iter()
        .filter(|x| x.status == WriteStatus::Ok)
        .filter_map(|x| x.undo.as_ref())
        .collect();
    !undos.is_empty() && undos.iter().all(|u| undo_request(u, items).is_ok())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Busy,
    Ok,
    Error,
}

impl Tone {
    pub fn key(self) -> &'static str {
        match self {
            Tone::Busy => "busy",
            Tone::Ok => "ok",
            Tone::Error => "error",
        }
    }
}

/// The activity line for one batch.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub text: String,
    pub tone: Tone,
    pub undoable: usize,
}

fn format_fix(kind: WriteKind) -> String {
    match kind {
        WriteKind::Rate => format!("{RATE_FORMAT} to mark summaries"),
        WriteKind::Take | WriteKind::Reassign | WriteKind::Steer => {
            format!("{ASSIGN_FORMAT} to assign and steer")
        }
        WriteKind::Needs => format!("{NEEDS_FORMAT} to set needs"),
        WriteKind::Advice => format!(
            "{} to adjust triage\u{2019}s advice",
            crate::logic::advice::ADVICE_FORMAT
        ),
        WriteKind::Block | WriteKind::LiftBlock => format!("{BLOCK_FORMAT} to block items"),
        _ => format!("{FLAG_FORMAT} to use Needs-you flags"),
    }
}

/// One line for the activity area: what is pending, what was written, and each refusal.
pub fn summary(batch: &[Write]) -> Summary {
    let kind = batch.first().map_or(WriteKind::Tier, |w| w.kind);
    let (doing, done) = done_text(kind);
    let by = |s: WriteStatus| -> Vec<&str> {
        batch
            .iter()
            .filter(|x| x.status == s)
            .map(|x| x.item.as_str())
            .collect()
    };
    if !by(WriteStatus::Pending).is_empty() {
        let all: Vec<&str> = batch.iter().map(|x| x.item.as_str()).collect();
        return Summary {
            text: format!("{doing} {}\u{2026}", names(&all)),
            tone: Tone::Busy,
            undoable: 0,
        };
    }
    let ok = by(WriteStatus::Ok);
    let mut parts: Vec<String> = Vec::new();
    if !ok.is_empty() {
        parts.push(format!("{done} {}.", names(&ok)));
    }
    // Said here because the Undo button only appears for the writes it can take back.
    let mut no_undo: Vec<(&str, Vec<&str>)> = Vec::new();
    for x in batch.iter().filter(|x| x.status == WriteStatus::Ok) {
        if let Some(why) = &x.no_undo {
            match no_undo.iter_mut().find(|(w, _)| w == why) {
                Some((_, ids)) => ids.push(&x.item),
                None => no_undo.push((why, vec![&x.item])),
            }
        }
    }
    for (why, ids) in no_undo {
        parts.push(format!("No undo for {}: {why}", names(&ids)));
    }
    let bad: Vec<&Write> = batch
        .iter()
        .filter(|x| x.status != WriteStatus::Ok)
        .collect();
    for x in &bad {
        let refused = x.status == WriteStatus::Refused;
        if refused && x.why.as_deref() == Some("format") {
            parts.push(format!(
                "{}: refused, raise the log to format {}.",
                x.item,
                format_fix(kind)
            ));
        } else {
            parts.push(format!(
                "{}: {}, {}{}",
                x.item,
                if refused { "refused" } else { "failed" },
                x.reason.as_deref().unwrap_or_default(),
                match (&x.why, refused) {
                    (Some(why), true) => format!(" ({why})"),
                    _ => String::new(),
                }
            ));
        }
    }
    Summary {
        text: parts.join(" "),
        tone: if bad.is_empty() {
            Tone::Ok
        } else {
            Tone::Error
        },
        undoable: batch
            .iter()
            .filter(|x| x.status == WriteStatus::Ok && x.undo.is_some())
            .count(),
    }
}

/// The marks left once an action is sent on `ids`: marks are done with once their action is
/// sent, as in GitHub, but an action that did not cover every mark leaves them all, so the
/// rest of the selection is still there to act on.
pub fn marks_after(marked: &[String], ids: &[String]) -> Vec<String> {
    if !ids.is_empty() && ids.iter().all(|id| marked.contains(id)) {
        marked
            .iter()
            .filter(|m| !ids.contains(m))
            .cloned()
            .collect()
    } else {
        marked.to_vec()
    }
}

/// An answer the log already holds for an item's question.
#[derive(Clone, Debug, PartialEq)]
pub struct Answered {
    pub question: u64,
    /// The answer's own offset.
    pub at: u64,
    pub by: String,
    pub text: String,
    pub chosen: Option<String>,
    /// The worker that claimed the item after the answer, and its attempt.
    pub picked_up: Option<(String, u32)>,
}

/// What an answer says: the option chosen, the words, or both.
pub fn answer_text(a: &Answered) -> String {
    match (&a.chosen, a.text.is_empty()) {
        (Some(c), false) => format!("{c}: {}", a.text),
        (Some(c), true) => c.clone(),
        (None, false) => a.text.clone(),
        (None, true) => "(no text)".into(),
    }
}

/// Another tab or person answered first: what they recorded, so a second answer is not sent.
pub fn already_answered(a: Option<&Answered>, question: Option<u64>) -> Option<String> {
    let a = a?;
    (Some(a.question) == question).then(|| {
        format!(
            "Already answered by {}: {}",
            if a.by.is_empty() { "someone" } else { &a.by },
            answer_text(a)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::story::{AttemptLine, Group};
    use crate::model::{Assignee, Block, ClassNeeds, ItemClass, Wait};

    fn item(id: &str, stage: &str) -> ItemRow {
        ItemRow {
            id: id.into(),
            title: id.into(),
            stage: stage.into(),
            tier: Some(1),
            format: 7,
            ..ItemRow::default()
        }
    }

    fn with(id: &str, stage: &str, f: impl FnOnce(&mut ItemRow)) -> ItemRow {
        let mut i = item(id, stage);
        f(&mut i);
        i
    }

    #[test]
    fn a_log_takes_a_write_once_any_item_is_at_its_format() {
        let old = vec![item("a", "doing")];
        assert!(log_takes(&old, FLAG_FORMAT));
        assert!(!log_takes(&old, ASSIGN_FORMAT));
        let new = vec![
            item("a", "doing"),
            with("b", "doing", |i| i.format = NEEDS_FORMAT),
        ];
        assert!(log_takes(&new, NEEDS_FORMAT));
        assert!(!log_takes(&[], FLAG_FORMAT));
    }

    fn write(id: u64, item: &str, status: WriteStatus) -> Write {
        Write {
            id,
            batch: 1,
            kind: WriteKind::Tier,
            item: item.into(),
            question: None,
            status,
            reason: None,
            why: None,
            undo: None,
            no_undo: None,
        }
    }

    #[test]
    fn each_action_is_offered_only_where_the_fold_would_take_it() {
        let triage = with("t", "triage", |i| i.tier = None);
        let proposed = item("p", "proposed");
        let done = item("d", "done");
        let asked = with("q", "needs_you", |i| {
            i.needs = Some("question".into());
            i.question = Some(7.0);
        });
        let failed = with("f", "needs_you", |i| i.needs = Some("check_failed".into()));
        let c = |k, i: &ItemRow| can(k, i, 0.0);
        assert_eq!(
            [
                c(WriteKind::Accept, &triage),
                c(WriteKind::Accept, &proposed),
                c(WriteKind::Accept, &done)
            ],
            [true, true, false]
        );
        assert_eq!(
            [
                c(WriteKind::Reject, &triage),
                c(WriteKind::Reject, &proposed)
            ],
            [false, true]
        );
        assert_eq!(
            [
                c(WriteKind::Close, &done),
                c(WriteKind::Tier, &done),
                c(WriteKind::Close, &asked)
            ],
            [false, false, true]
        );
        assert_eq!(
            [c(WriteKind::Answer, &asked), c(WriteKind::Answer, &failed)],
            [true, false]
        );
    }

    #[test]
    fn requests_are_the_tracker_person_routes() {
        let r = |a: WriteArgs| request("a", &a);
        assert_eq!(
            r(WriteArgs::Accept { tier: Some(2) }),
            Request::new("/v1/work/proposals/accept", json!({"item": "a", "tier": 2}))
        );
        assert_eq!(
            r(WriteArgs::Accept { tier: None }).body,
            json!({"item": "a"})
        );
        assert_eq!(
            r(WriteArgs::Close {
                why: CloseWhy::Dismissed
            })
            .body,
            json!({"item": "a", "why": "dismissed"})
        );
        assert_eq!(
            r(WriteArgs::Answer {
                question: 4,
                text: "  ".into(),
                chosen: Some("rust".into())
            })
            .body,
            json!({"item": "a", "question": 4, "chosen": "rust"})
        );
        // Inline text is content, `{ text }`: a bare string is refused by the tracker.
        assert_eq!(
            r(WriteArgs::Answer {
                question: 4,
                text: " yes ".into(),
                chosen: None
            })
            .body,
            json!({"item": "a", "question": 4, "text": {"text": "yes"}})
        );
        assert_eq!(r(WriteArgs::Flag).path, "/v1/work/flag");
        assert_eq!(r(WriteArgs::Unflag).path, "/v1/work/unflag");
        assert_eq!(
            r(WriteArgs::Rate {
                attempt: 2,
                accurate: false
            })
            .body,
            json!({"item": "a", "attempt": 2, "accurate": false})
        );
        assert_eq!(r(WriteArgs::Take).path, "/v1/work/take");
        assert_eq!(
            r(WriteArgs::Reassign {
                to: Some("ana".into()),
                agent: false
            })
            .body,
            json!({"item": "a", "to": {"person": "ana"}})
        );
        assert_eq!(
            r(WriteArgs::Reassign {
                to: Some("sup-a".into()),
                agent: true
            })
            .body,
            json!({"item": "a", "to": {"agent": "sup-a"}})
        );
        assert_eq!(
            r(WriteArgs::Reassign {
                to: None,
                agent: false
            })
            .body,
            json!({"item": "a", "to": null})
        );
        assert_eq!(
            r(WriteArgs::Steer {
                attempt: 3,
                text: " go on ".into()
            })
            .body,
            json!({"item": "a", "attempt": 3, "text": {"text": "go on"}})
        );
        assert_eq!(
            r(WriteArgs::Needs {
                needs: vec!["gpu".into()]
            }),
            Request::new("/v1/work/classify", json!({"item": "a", "needs": ["gpu"]}))
        );
        assert_eq!(
            r(WriteArgs::Unadmit).path,
            "/v1/work/proposals/undo-admission"
        );
    }

    #[test]
    fn a_block_is_followed_by_the_unflag() {
        let r = request(
            "a",
            &WriteArgs::Block {
                reason: "waits".into(),
                resource: Some("felix-0.8".into()),
                until_ms: None,
            },
        );
        assert_eq!(r.path, "/v1/work/block");
        assert_eq!(
            r.body,
            json!({"item": "a", "reason": "waits", "resource": "felix-0.8"})
        );
        assert_eq!(r.then.unwrap().path, "/v1/work/unflag");
    }

    #[test]
    fn a_redo_writes_the_note_first() {
        let r = request(
            "a",
            &WriteArgs::Redo {
                from_attempt: 1,
                at: 40,
                note: " try the other cache ".into(),
            },
        );
        assert_eq!(r.body, json!({"item": "a", "from_attempt": 1, "at": 40}));
        let note = r.note.unwrap();
        assert_eq!(note.path, "/v1/work/note");
        assert_eq!(
            note.body,
            json!({"item": "a", "text": {"text": "try the other cache"}})
        );
        let bare = request(
            "a",
            &WriteArgs::Redo {
                from_attempt: 1,
                at: 40,
                note: " ".into(),
            },
        );
        assert!(bare.note.is_none());
    }

    #[test]
    fn an_answer_form_names_what_is_missing() {
        let opts = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(check_answer(&[], "", None), Some("Write an answer."));
        assert_eq!(
            check_answer(&opts(&["a", "b"]), "", None),
            Some("Pick an option, or write an answer.")
        );
        assert_eq!(check_answer(&opts(&["a"]), "", Some("a")), None);
        assert_eq!(
            check_answer(&opts(&["a"]), "", Some("gone")),
            Some("That option is no longer offered.")
        );
        assert!(
            check_answer(&opts(&["a"]), "and also", Some("a"))
                .unwrap()
                .contains("not both")
        );
        assert!(
            check_answer(&[], &"x".repeat(5000), None)
                .unwrap()
                .contains("4 KiB")
        );
    }

    #[test]
    fn only_a_tier_change_can_be_undone_while_nobody_changed_it_again() {
        let before = item("a", "ready");
        let u = undo_for(&before, 3).unwrap();
        assert_eq!(
            u,
            Undo {
                item: "a".into(),
                tier: 1,
                set: 3
            }
        );
        assert!(
            undo_for(&with("b", "ready", |i| i.tier = None), 2)
                .unwrap_err()
                .contains("no record removes a tier")
        );
        let at = |t: u32, stage: &str| vec![with("a", stage, |i| i.tier = Some(t))];
        assert_eq!(
            undo_request(&u, &at(3, "ready")).unwrap(),
            Request::new("/v1/work/tier", json!({"item": "a", "tier": 1}))
        );
        assert!(
            undo_request(&u, &at(0, "ready"))
                .unwrap_err()
                .contains("changed again since")
        );
        assert!(
            undo_request(&u, &at(3, "closed"))
                .unwrap_err()
                .contains("closed now")
        );
        assert!(
            undo_request(&u, &[])
                .unwrap_err()
                .contains("no longer in the log")
        );
        assert!(
            undo_request(&u, &at(1, "ready"))
                .unwrap_err()
                .contains("not come back")
        );
        let ok = Write {
            undo: Some(u),
            ..write(1, "a", WriteStatus::Ok)
        };
        assert_eq!(
            [
                can_undo(std::slice::from_ref(&ok), &at(1, "ready")),
                can_undo(&[ok], &at(3, "ready"))
            ],
            [false, true]
        );
    }

    #[test]
    fn the_write_list_moves_from_pending_to_a_result_in_one_line() {
        let mut ws = put_write(
            &Writes::default(),
            Write {
                undo: Some(Undo {
                    item: "a".into(),
                    tier: 1,
                    set: 2,
                }),
                ..write(1, "a", WriteStatus::Pending)
            },
        );
        ws = put_write(&ws, write(2, "b", WriteStatus::Pending));
        assert!(pending(&ws, "a"));
        assert_eq!(
            summary(&ws.list),
            Summary {
                text: "Setting the tier of 2 items\u{2026}".into(),
                tone: Tone::Busy,
                undoable: 0
            }
        );
        let a = Write {
            status: WriteStatus::Ok,
            ..ws.list[0].clone()
        };
        ws = put_write(&ws, a);
        let b = ws.list[1].answered(&Outcome::Refused {
            why: "closed".into(),
            reason: "the item is closed".into(),
            signed_out: false,
        });
        ws = put_write(&ws, b);
        assert!(!pending(&ws, "a"));
        assert_eq!(
            latest_for(&ws, "b").map(|w| w.status),
            Some(WriteStatus::Refused)
        );
        assert_eq!(
            summary(&ws.list),
            Summary {
                text: "Set the tier of a. b: refused, the item is closed (closed)".into(),
                tone: Tone::Error,
                undoable: 1
            }
        );
        // A slower, older batch finishing late does not take the activity line back.
        let later = put_write(
            &ws,
            Write {
                batch: 2,
                ..write(3, "c", WriteStatus::Pending)
            },
        );
        let later = put_write(
            &later,
            Write {
                status: WriteStatus::Failed,
                ..ws.list[0].clone()
            },
        );
        assert_eq!(later.last, Some(2));
    }

    #[test]
    fn old_batches_fall_off_whole_but_never_a_pending_write() {
        let mut ws = Writes::default();
        for n in 0..80 {
            ws = put_write(&ws, write(n + 1, &format!("i{n}"), WriteStatus::Ok));
        }
        ws = put_write(
            &ws,
            Write {
                batch: 2,
                kind: WriteKind::Close,
                ..write(1000, "p", WriteStatus::Pending)
            },
        );
        for b in 3..=12 {
            ws = put_write(
                &ws,
                Write {
                    batch: b,
                    ..write(1000 + b, &format!("b{b}"), WriteStatus::Ok)
                },
            );
        }
        assert!(!ws.list.iter().any(|w| w.batch == 1));
        assert!(pending(&ws, "p"));
    }

    #[test]
    fn a_write_is_checked_against_the_log_when_it_is_sent() {
        let now = vec![
            item("a", "ready"),
            with("b", "triage", |i| i.tier = None),
            with("c", "ready", |i| i.tier = None),
        ];
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let jobs = jobs_for(
            &ids(&["a", "b", "gone"]),
            &WriteArgs::Accept { tier: Some(2) },
            &now,
            &Writes::default(),
            0.0,
        );
        assert!(
            jobs[0]
                .req
                .as_ref()
                .unwrap_err()
                .starts_with("a changed since: it is ready now")
        );
        assert_eq!(
            jobs[1].req,
            Ok(Request::new(
                "/v1/work/proposals/accept",
                json!({"item": "b", "tier": 2})
            ))
        );
        assert!(
            jobs[2]
                .req
                .as_ref()
                .unwrap_err()
                .contains("no longer in the log")
        );
        // A first tier has no Undo, and the activity line says why.
        let first = &jobs_for(
            &ids(&["c"]),
            &WriteArgs::Tier { tier: 0 },
            &now,
            &Writes::default(),
            0.0,
        )[0];
        assert_eq!(first.undo, None);
        let line = summary(&[Write {
            no_undo: first.no_undo.clone(),
            ..write(1, "c", WriteStatus::Ok)
        }]);
        assert_eq!(
            line.text,
            "Set the tier of c. No undo for c: it had no tier before, and no record removes a tier."
        );
        assert_eq!(line.undoable, 0);
        // An item with a write in flight is left out.
        let busy = put_write(&Writes::default(), write(1, "c", WriteStatus::Pending));
        assert!(jobs_for(&ids(&["c"]), &WriteArgs::Tier { tier: 0 }, &now, &busy, 0.0).is_empty());
    }

    #[test]
    fn flag_and_unflag_follow_the_fold_and_the_log_format() {
        let ready = with("r", "ready", |i| i.accepted = true);
        let flagged = with("f", "needs_you", |i| {
            i.needs = Some("flagged".into());
            i.accepted = true;
            i.flagged = true;
        });
        let done = with("d", "done", |i| {
            i.accepted = true;
            i.flagged = true;
        });
        let c = |k, i: &ItemRow| can(k, i, 0.0);
        assert_eq!(
            [&ready, &flagged, &done].map(|i| c(WriteKind::Flag, i)),
            [true, false, false]
        );
        assert_eq!(
            [&ready, &flagged, &done].map(|i| c(WriteKind::Unflag, i)),
            [false, true, false]
        );
        let old = with("o", "ready", |i| {
            i.accepted = true;
            i.format = 6;
        });
        assert!(!c(WriteKind::Flag, &old));
        assert!(c(WriteKind::Close, &old));
        let jobs = jobs_for(
            &["f".to_string()],
            &WriteArgs::Flag,
            &[flagged],
            &Writes::default(),
            0.0,
        );
        assert!(
            jobs[0]
                .req
                .as_ref()
                .unwrap_err()
                .contains("already flagged")
        );
    }

    #[test]
    fn a_refusal_for_the_log_format_says_how_to_fix_it() {
        let w = Write {
            kind: WriteKind::Flag,
            reason: Some("raw".into()),
            why: Some("format".into()),
            ..write(1, "a", WriteStatus::Refused)
        };
        let line = summary(&[w]);
        assert!(
            line.text
                .contains("raise the log to format 7 to use Needs-you flags")
        );
        assert!(!line.text.contains("(format)"));
    }

    #[test]
    fn assigning_and_steering_follow_the_log_format() {
        let ok = with("a", "ready", |i| {
            i.accepted = true;
            i.format = ASSIGN_FORMAT;
        });
        assert!(can_assign(&ok));
        assert!(!can_assign(&with("b", "ready", |i| i.accepted = true)));
        assert!(!can_assign(
            &with("c", "triage", |i| i.format = ASSIGN_FORMAT)
        ));
        let held = with("h", "held", |i| i.format = ASSIGN_FORMAT);
        assert!(can_steer(&held));
        let story = Story {
            item: "h".into(),
            rev: 1,
            attempts: vec![
                AttemptLine {
                    attempt: 1,
                    forked_from: None,
                    done: true,
                    closed: false,
                    summary_accurate: None,
                },
                AttemptLine {
                    attempt: 2,
                    forked_from: None,
                    done: false,
                    closed: false,
                    summary_accurate: None,
                },
            ],
            groups: vec![],
            people: vec![],
            flags: vec![],
        };
        assert_eq!(held_attempt(&held, Some(&story)), Some(2));
        let fold_says = with("h", "held", |i| i.held_attempt = Some(5));
        assert_eq!(held_attempt(&fold_says, Some(&story)), Some(5));
        assert_eq!(held_attempt(&ok, Some(&story)), None);
        assert_eq!(check_steer("  "), Some("Write the note for the agent."));
        let mut limit = ok.clone();
        limit.needs = Some("tries_used".into());
        assert!(can_take_after_limit(&limit, Some("ana")));
        limit.assignee = Some(Assignee::Person {
            person: "ana".into(),
        });
        assert!(!can_take_after_limit(&limit, Some("ana")));
    }

    #[test]
    fn the_assign_picker_writes_nothing_for_the_choice_the_item_has() {
        assert_eq!(assign_pick(Some("ana"), "ana", Quick::Me), None);
        assert_eq!(assign_pick(None, "ana", Quick::Me), Some(WriteArgs::Take));
        assert_eq!(assign_pick(None, "ana", Quick::Nobody), None);
        assert_eq!(
            assign_pick(Some("bo"), "ana", Quick::Nobody),
            Some(WriteArgs::Reassign {
                to: None,
                agent: false
            })
        );
    }

    fn redo_story() -> Story {
        let d = DecisionLine {
            offset: 40.0,
            attempt: 1,
            chosen: "retry".into(),
            ..DecisionLine::default()
        };
        Story {
            item: "a".into(),
            rev: 1,
            attempts: vec![AttemptLine {
                attempt: 1,
                forked_from: None,
                done: true,
                closed: false,
                summary_accurate: None,
            }],
            groups: vec![Group {
                phase: "fix".into(),
                decisions: vec![d],
            }],
            people: vec![],
            flags: vec![],
        }
    }

    #[test]
    fn a_redo_is_not_offered_past_its_limits() {
        let story = redo_story();
        let ready = item("a", "needs_you");
        assert_eq!(redo_block(&ready, Some(&story), 1), None);
        assert_eq!(
            redo_block(&item("a", "closed"), Some(&story), 1),
            Some("The item is closed.")
        );
        assert!(
            redo_block(&item("a", "held"), Some(&story), 1)
                .unwrap()
                .contains("An agent holds")
        );
        assert!(
            redo_block(
                &with("a", "ready", |i| i.redo_pending = true),
                Some(&story),
                1
            )
            .unwrap()
            .contains("already waits")
        );
        assert!(
            redo_block(
                &with("a", "ready", |i| i.redos_left = Some(0)),
                Some(&story),
                1
            )
            .unwrap()
            .contains("No redos")
        );
        assert!(
            redo_block(&ready, Some(&story), 9)
                .unwrap()
                .contains("not in the story")
        );
        let mut two = story.clone();
        two.attempts.push(AttemptLine {
            attempt: 2,
            ..two.attempts[0].clone()
        });
        assert!(
            redo_block(&ready, Some(&two), 1)
                .unwrap()
                .contains("Two attempts")
        );
    }

    #[test]
    fn a_red_check_needs_a_note_and_a_stale_redo_is_refused_unsent() {
        let red = with("a", "needs_you", |i| {
            i.pr_phase = Some("open".into());
            i.pr_checks = Some("red".into());
        });
        assert!(redo_needs_note(&red));
        assert!(check_redo("", true).unwrap().contains("check failed"));
        assert_eq!(check_redo("", false), None);
        assert!(
            check_redo(&"x".repeat(5000), false)
                .unwrap()
                .contains("4 KiB")
        );
        let story = redo_story();
        assert!(
            redo_stale(Some(&red), Some(&story), 1, 40, "")
                .unwrap()
                .contains("since you opened this")
        );
        assert_eq!(redo_stale(Some(&red), Some(&story), 1, 40, "go"), None);
        assert!(
            redo_stale(Some(&red), Some(&story), 1, 41, "go")
                .unwrap()
                .contains("not in the story now")
        );
        assert!(
            redo_stale(None, Some(&story), 1, 40, "go")
                .unwrap()
                .contains("no longer in the log")
        );
        let c = redo_copy(
            &with("a", "ready", |i| i.redos_left = Some(2)),
            &story.groups[0].decisions[0],
        );
        assert_eq!(c.title, "Redo a from decision 40?");
        assert!(c.does.contains("decision 40 on attempt 1 (retry)"));
        assert!(c.budget.ends_with("2 left now, 1 after this one."));
    }

    #[test]
    fn needs_are_words_split_on_commas_each_once() {
        assert_eq!(parse_needs("gpu, GPU big-mem"), vec!["gpu", "big-mem"]);
        assert_eq!(check_needs(""), None);
        assert!(
            check_needs("a b c d e f g h i")
                .unwrap()
                .contains("at most 8")
        );
        assert!(check_needs("g p!u").unwrap().contains("not a plain word"));
        let now = vec!["gpu".to_string()];
        assert_eq!(needs_pick(&now, "GPU"), None);
        assert_eq!(
            needs_pick(&now, ""),
            Some(WriteArgs::Needs { needs: vec![] })
        );
        let root = with("a", "ready", |i| {
            i.format = NEEDS_FORMAT;
            i.class_ = Some(ItemClass {
                needs: Some(ClassNeeds {
                    values: vec!["gpu".into()],
                    by: "ana".into(),
                }),
                ..ItemClass::default()
            });
        });
        assert!(can_set_needs(&root));
        assert_eq!(needs_of(&root), vec!["gpu"]);
        let child = with("b", "ready", |i| {
            i.format = NEEDS_FORMAT;
            i.parent = Some("a".into());
        });
        assert!(!can_set_needs(&child));
    }

    #[test]
    fn taking_back_a_policy_acceptance_is_only_on_a_ready_root_the_policy_took() {
        let mk = |stage: &str, by: Option<&str>| {
            with("a", stage, |i| {
                i.root = true;
                i.accepted = true;
                i.admitted_by = by.map(str::to_string);
            })
        };
        let red = ItemRow {
            fix_ask: true,
            ..mk("in_review", None)
        };
        assert!(can(WriteKind::FixCheck, &red, 0.0));
        assert!(!can(WriteKind::FixCheck, &mk("in_review", None), 0.0));
        let r = request("r1", &WriteArgs::FixCheck { note: " ".into() });
        assert_eq!(r.path, "/v1/work/fix-check");
        assert_eq!(r.body, json!({ "item": "r1" }));
        let r = request(
            "r1",
            &WriteArgs::FixCheck {
                note: "pin serde ".into(),
            },
        );
        assert_eq!(r.body["note"]["text"], "pin serde");
        assert!(can(WriteKind::Unadmit, &mk("ready", Some("p1")), 0.0));
        assert!(!can(WriteKind::Unadmit, &mk("ready", None), 0.0));
        assert!(!can(WriteKind::Unadmit, &mk("held", Some("p1")), 0.0));
    }

    #[test]
    fn a_block_needs_what_it_waits_on_or_a_date_and_a_reason() {
        let now = utc_day_ms(2026, 12, 16);
        let day = |y, m, d| utc_day_ms(y, m, d);
        assert_eq!(
            check_block("why", "", "", now, day).unwrap_err().0,
            BlockField::Resource
        );
        assert_eq!(
            check_block("why", "a b", "", now, day).unwrap_err().0,
            BlockField::Resource
        );
        assert_eq!(
            check_block("why", "", "2026-12-16", now, day).unwrap_err(),
            (BlockField::Until, "Pick a date after today.".into())
        );
        assert_eq!(
            check_block("why", "", "2028-01-01", now, day).unwrap_err(),
            (BlockField::Until, "Pick a date within a year.".into())
        );
        assert_eq!(
            check_block(" ", "felix-0.8", "", now, day).unwrap_err().0,
            BlockField::Reason
        );
        assert_eq!(
            check_block(" waits ", "felix-0.8", "2026-12-20", now, day).unwrap(),
            WriteArgs::Block {
                reason: "waits".into(),
                resource: Some("felix-0.8".into()),
                until_ms: Some(utc_day_ms(2026, 12, 20)),
            }
        );
        assert_eq!(utc_day_ms(1970, 1, 2), 86_400_000.0);
        assert_eq!(parse_date("2026-13-01"), None);
        assert_eq!(clip_bytes("a\u{e9}b", 2), "a");
    }

    #[test]
    fn a_block_and_its_lift_follow_the_release_and_the_clock() {
        let released = with("a", "needs_you", |i| {
            i.format = BLOCK_FORMAT;
            i.needs = Some("flagged".into());
            i.flagged = true;
            i.wait = Some(Wait {
                why: "waits_on_outside".into(),
                reason: None,
            });
        });
        assert!(can(WriteKind::Block, &released, 0.0));
        assert!(unflag_returns_wait(&released, 0.0));
        let blocked = with("b", "ready", |i| {
            i.format = BLOCK_FORMAT;
            i.block = Some(Block {
                at_ms: 0.0,
                by: "ana".into(),
                until_ms: Some(100.0),
                resource: None,
                reason: "x".into(),
            });
        });
        assert!(can(WriteKind::LiftBlock, &blocked, 50.0));
        assert!(!can(WriteKind::LiftBlock, &blocked, 150.0));
    }

    #[test]
    fn a_refused_answer_is_reported_for_its_question_only() {
        let sent = Write {
            kind: WriteKind::Answer,
            question: Some(7),
            reason: Some("closed".into()),
            why: Some("no".into()),
            ..write(1, "a", WriteStatus::Refused)
        };
        let ws = put_write(&Writes::default(), sent);
        assert_eq!(
            answer_error(&ws, "a", Some(7)),
            Some("Not sent: closed (no)".into())
        );
        assert_eq!(answer_error(&ws, "a", Some(9)), None);
        let m = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            marks_after(&m(&["a", "b", "c"]), &m(&["a", "c"])),
            m(&["b"])
        );
        // The action took an item nobody marked: the marks were not what it acted on.
        assert_eq!(
            marks_after(&m(&["a", "b"]), &m(&["a", "z"])),
            m(&["a", "b"])
        );
        assert_eq!(marks_after(&m(&["a"]), &[]), m(&["a"]));
        let a = Answered {
            question: 7,
            at: 8,
            by: "bo".into(),
            text: "yes".into(),
            chosen: Some("rust".into()),
            picked_up: None,
        };
        assert_eq!(
            already_answered(Some(&a), Some(7)),
            Some("Already answered by bo: rust: yes".into())
        );
        assert_eq!(already_answered(Some(&a), Some(8)), None);
    }

    #[test]
    fn advice_names_the_answer_it_read_and_is_refused_once_triage_answers_again() {
        let p = |at: f64| {
            Some(crate::model::Proposal {
                at: Some(at),
                ..Default::default()
            })
        };
        let a = with("a", "triage", |i| {
            i.format = crate::logic::advice::ADVICE_FORMAT;
            i.proposal = p(40.0);
        });
        let args = WriteArgs::Advice {
            depends_on: vec!["b".into()],
            split: vec!["One".into()],
            proposal: 40,
        };
        assert_eq!(
            request("a", &args),
            Request::new(
                "/v1/work/proposals/edit",
                json!({"item": "a", "depends_on": ["b"], "split": ["One"], "proposal": 40})
            )
        );
        let ok = jobs_for(
            &["a".to_string()],
            &args,
            std::slice::from_ref(&a),
            &Writes::default(),
            0.0,
        );
        assert!(ok[0].req.is_ok());
        let again = with("a", "triage", |i| {
            i.format = crate::logic::advice::ADVICE_FORMAT;
            i.proposal = p(52.0);
        });
        let refused = jobs_for(&["a".to_string()], &args, &[again], &Writes::default(), 0.0);
        assert!(
            refused[0]
                .req
                .as_ref()
                .unwrap_err()
                .starts_with("Triage answered a again")
        );
        let accepted = with("a", "triage", |i| {
            i.format = crate::logic::advice::ADVICE_FORMAT;
            i.proposal = p(40.0);
            i.accepted = true;
        });
        let stale = jobs_for(
            &["a".to_string()],
            &args,
            &[accepted],
            &Writes::default(),
            0.0,
        );
        assert_eq!(
            stale[0].req.as_ref().unwrap_err(),
            "a is not a proposal that can be adjusted now, so nothing was sent."
        );
        assert_eq!(
            pending_text(WriteKind::Advice),
            "Adjusting the advice\u{2026}"
        );
    }
}
