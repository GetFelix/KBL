//! The `kbl` markers of a Markdown doc as the modeler views read them
//! (docs/design/spec-editor.md#modeler-views).
//!
//! One walk over the text, [`outline`], gives a doc's sections, the rulings
//! each section's `<!-- kbl: D3 D5 -->` markers name, and the marker line right
//! under each heading. The Markdown summary that ingest writes in a `doc_read`
//! is built from the same outline ([`crate::doc_read::summarize`]), so the
//! margin the editor draws and the `covers` the fold reads cannot disagree.
//!
//! A marker can also name what proves the section's requirements: a check,
//! `check:dev/check-bound-workers.mjs`, or a holdout scenario,
//! `scenario:"Empty queue never claims"`. A requirement is a line of text
//! with an RFC 2119 keyword in capitals (`MUST`, `SHALL`, `REQUIRED`), and a
//! section whose requirements no proof covers, in it or in a section above
//! it, is listed in [`Outline::unproven`]. Publishing a spec refuses while
//! any is (docs/design/spec-editor.md#requirements-and-their-proof).
//!
//! A marker is a reference, never words: [`cover`] inserts one under a heading,
//! or adds a number to the one already there, as a text edit. [`diff`] compares
//! two versions of a doc line by line and says which rulings each change brings
//! in or drops. Nothing here reads a file or a ruling's text.

use std::collections::{BTreeSet, HashMap};

use serde::Serialize;

use crate::doc_read::{
    MAX_COVERS, MAX_DOC_BYTES, MAX_NAME, MAX_PROOFS, MAX_SECTIONS, ProofKind, SpecProof,
};
use crate::model_form::TextEdit;

/// A heading of a Markdown doc and the rulings its markers name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Section {
    /// The heading's anchor, unique in the doc, as the summary lists it.
    pub slug: String,
    pub title: String,
    pub level: u8,
    /// The heading's line, from 1, counting any front matter.
    pub line: usize,
    /// The rulings named by markers from this heading to the next one.
    pub covers: Vec<u32>,
    /// Whether a marker line sits right under the heading, past blank lines.
    pub marker: bool,
    /// The lines from this heading to the next one that state a requirement.
    pub reqs: u32,
    /// What the markers from this heading to the next one name as proof.
    pub proofs: Vec<(ProofKind, String)>,
    /// Where the line after the heading starts, in bytes, and whether the
    /// heading line ends in `\r\n`. None when the heading is the last line and
    /// has no line break.
    #[serde(skip)]
    after: Option<(usize, bool)>,
    /// The byte offset of the `-->` that closes the marker under the heading.
    #[serde(skip)]
    close: Option<usize>,
}

/// A Markdown doc's sections and the rulings its markers name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Outline {
    /// The headings with an anchor, at most [`MAX_SECTIONS`]. A marker under a
    /// heading past the cap, or one with no anchor, counts for the section above.
    pub sections: Vec<Section>,
    /// The rulings named by markers above the first section.
    pub before: Vec<u32>,
    /// Every ruling the markers name, at most [`MAX_COVERS`]: the summary's `covers`.
    pub covers: Vec<u32>,
    /// Every proof the markers name, by section, at most [`MAX_PROOFS`]: the
    /// summary's `proofs`. Above the first heading the section is [`TOP`].
    pub proofs: Vec<SpecProof>,
    /// The sections that state a requirement no proof covers, in their order:
    /// the summary's `unproven`. [`TOP`] for requirements above the first heading.
    pub unproven: Vec<String>,
    /// The rulings each marker line names, by line from 1.
    #[serde(skip)]
    marks: Vec<(usize, Vec<u32>)>,
}

/// The name the text above the first heading goes by in `proofs` and `unproven`.
pub const TOP: &str = "top";

/// One line of the text: where it starts and ends (before its line break),
/// where the next starts, and whether it ends in `\r\n`.
struct Line {
    start: usize,
    end: usize,
    next: usize,
    crlf: bool,
}

fn lines(text: &str) -> Vec<Line> {
    let mut out = Vec::new();
    let mut at = 0;
    for raw in text.split_inclusive('\n') {
        let (end, crlf) = match raw.strip_suffix('\n') {
            Some(l) => match l.strip_suffix('\r') {
                Some(l) => (at + l.len(), true),
                None => (at + l.len(), false),
            },
            None => (at + raw.len(), false),
        };
        out.push(Line {
            start: at,
            end,
            next: at + raw.len(),
            crlf,
        });
        at += raw.len();
    }
    out
}

/// The sections and markers of a Markdown text. ATX headings only, outside
/// fenced code; a leading front matter block is skipped.
pub fn outline(text: &str) -> Outline {
    let all = lines(text);
    let line = |l: &Line| &text[l.start..l.end];
    let mut skip = 0;
    if all.first().is_some_and(|l| line(l).trim_end() == "---")
        && let Some(end) = all
            .iter()
            .skip(1)
            .position(|l| matches!(line(l).trim_end(), "---" | "..."))
    {
        skip = end + 2;
    }
    let mut out = Outline::default();
    let mut own: Vec<BTreeSet<u32>> = Vec::new();
    let mut before = BTreeSet::new();
    let mut covers = BTreeSet::new();
    let mut before_reqs = 0u32;
    let mut before_proofs: Vec<(ProofKind, String)> = Vec::new();
    let mut nproofs = 0usize;
    let mut fence: Option<(char, usize)> = None;
    // The section just opened looks for its marker on its first line that is not blank.
    let mut waiting = false;
    for (i, l) in all.iter().enumerate().skip(skip) {
        let line = line(l);
        let t = line.trim_start_matches(' ');
        let indent = line.len() - t.len();
        if waiting && !line.trim().is_empty() {
            waiting = false;
            if fence.is_none()
                && let Some(close) = lone_marker(line)
                && let Some(s) = out.sections.last_mut()
            {
                s.marker = true;
                s.close = Some(l.start + close);
            }
        }
        if let Some(c) = t.chars().next().filter(|c| matches!(c, '`' | '~')) {
            let run = t.chars().take_while(|x| *x == c).count();
            match fence {
                Some((open, n)) if open == c && run >= n && t[run..].trim().is_empty() => {
                    fence = None;
                    continue;
                }
                None if run >= 3 && indent < 4 => {
                    fence = Some((c, run));
                    continue;
                }
                _ => {}
            }
        }
        if fence.is_some() {
            continue;
        }
        if indent < 4
            && let Some(rest) = t.strip_prefix('#')
        {
            let level = 1 + rest.chars().take_while(|c| *c == '#').count();
            let title = &t[level..];
            if level <= 6 && (title.is_empty() || title.starts_with([' ', '\t'])) {
                let slug = slug(title);
                if !slug.is_empty() && out.sections.len() < MAX_SECTIONS {
                    let mut unique = slug.clone();
                    let mut n = 0;
                    while out.sections.iter().any(|s| s.slug == unique) {
                        n += 1;
                        unique = format!("{slug}-{n}");
                    }
                    out.sections.push(Section {
                        slug: unique,
                        title: title.trim().trim_end_matches('#').trim_end().to_owned(),
                        level: u8::try_from(level).unwrap_or(6),
                        line: i + 1,
                        covers: Vec::new(),
                        marker: false,
                        reqs: 0,
                        proofs: Vec::new(),
                        after: (l.next > l.end).then_some((l.next, l.crlf)),
                        close: None,
                    });
                    own.push(BTreeSet::new());
                    waiting = true;
                }
                continue;
            }
        }
        let mut named = Vec::new();
        proofs(line, &mut named);
        for p in named {
            let at = match out.sections.last_mut() {
                Some(s) => &mut s.proofs,
                None => &mut before_proofs,
            };
            if nproofs < MAX_PROOFS && !at.contains(&p) {
                at.push(p);
                nproofs += 1;
            }
        }
        if states_requirement(line) {
            match out.sections.last_mut() {
                Some(s) => s.reqs += 1,
                None => before_reqs += 1,
            }
        }
        if covers.len() < MAX_COVERS {
            let mut found = BTreeSet::new();
            marker(line, &mut found);
            if !found.is_empty() {
                covers.extend(found.iter().copied());
                own.last_mut()
                    .unwrap_or(&mut before)
                    .extend(found.iter().copied());
                out.marks.push((i + 1, found.into_iter().collect()));
            }
        }
    }
    for (s, c) in out.sections.iter_mut().zip(own) {
        s.covers = c.into_iter().collect();
    }
    out.before = before.into_iter().collect();
    out.covers = covers.into_iter().take(MAX_COVERS).collect();
    let row = |section: &str, (kind, name): &(ProofKind, String)| SpecProof {
        section: section.to_owned(),
        kind: *kind,
        name: name.clone(),
    };
    out.proofs = before_proofs.iter().map(|p| row(TOP, p)).collect();
    if before_reqs > 0 && before_proofs.is_empty() {
        out.unproven.push(TOP.to_owned());
    }
    for (i, s) in out.sections.iter().enumerate() {
        out.proofs.extend(s.proofs.iter().map(|p| row(&s.slug, p)));
        if s.reqs > 0 && !proven(&out.sections, i) && !out.unproven.contains(&s.slug) {
            out.unproven.push(s.slug.clone());
        }
    }
    out
}

/// Whether section `i` or a section it sits under names a proof.
fn proven(sections: &[Section], i: usize) -> bool {
    let mut level = u8::MAX;
    sections[..=i].iter().rev().any(|s| {
        if s.level >= level {
            return false;
        }
        level = s.level;
        !s.proofs.is_empty()
    })
}

/// Whether a line of text states a requirement: an RFC 2119 keyword in
/// capitals as a word of its own, outside code spans and comments.
fn states_requirement(line: &str) -> bool {
    let mut text = String::with_capacity(line.len());
    let mut rest = line;
    // Comments go first, since a marker may name a check that reads MUST.
    while let Some(open) = rest.find("<!--") {
        text.push_str(&rest[..open]);
        match rest[open + 4..].find("-->") {
            Some(close) => rest = &rest[open + 4 + close + 3..],
            None => {
                rest = "";
                break;
            }
        }
    }
    text.push_str(rest);
    text.split('`')
        .step_by(2)
        .flat_map(|t| t.split(|c: char| !c.is_alphanumeric()))
        .any(|w| matches!(w, "MUST" | "SHALL" | "REQUIRED"))
}

/// The proofs a `<!-- kbl: check:NAME scenario:"NAME" -->` comment on this
/// line names. A name runs to the next space, or is in double quotes; one
/// that is empty, over [`MAX_NAME`] bytes or holds a control character is
/// left out.
fn proofs(line: &str, out: &mut Vec<(ProofKind, String)>) {
    let mut rest = line;
    while let Some(open) = rest.find("<!--") {
        let after = &rest[open + 4..];
        let Some(close) = after.find("-->") else {
            break;
        };
        if let Some(list) = after[..close].trim().strip_prefix("kbl:") {
            let mut words = list.trim_start();
            while !words.is_empty() {
                let (word, next) = take_word(words);
                for (prefix, kind) in [
                    ("check:", ProofKind::Check),
                    ("scenario:", ProofKind::Scenario),
                ] {
                    if let Some(name) = word.strip_prefix(prefix) {
                        let name = name
                            .strip_prefix('"')
                            .and_then(|n| n.strip_suffix('"'))
                            .unwrap_or(name)
                            .trim();
                        if !name.is_empty()
                            && name.len() <= MAX_NAME
                            && !name.chars().any(char::is_control)
                        {
                            out.push((kind, name.to_owned()));
                        }
                    }
                }
                words = next.trim_start();
            }
        }
        rest = &after[close + 3..];
    }
}

/// The first word of `s` and what follows it. A word runs to the next space,
/// except that a double quote runs to the next one.
fn take_word(s: &str) -> (&str, &str) {
    let mut quoted = false;
    for (i, c) in s.char_indices() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => return (&s[..i], &s[i..]),
            _ => {}
        }
    }
    (s, "")
}

/// Where the `-->` of a line that is one `kbl` marker and nothing else starts.
fn lone_marker(line: &str) -> Option<usize> {
    let t = line.trim();
    let inner = t.strip_prefix("<!--")?.strip_suffix("-->")?;
    if inner.contains("-->") || !inner.trim_start().starts_with("kbl:") {
        return None;
    }
    line.rfind("-->")
}

/// The ruling numbers in a `<!-- kbl: D3 D5 -->` comment on this line.
fn marker(line: &str, out: &mut BTreeSet<u32>) {
    let mut rest = line;
    while let Some(open) = rest.find("<!--") {
        let after = &rest[open + 4..];
        let Some(close) = after.find("-->") else {
            break;
        };
        if let Some(list) = after[..close].trim().strip_prefix("kbl:") {
            // Word by word as the proofs are read, so a quoted scenario name
            // that holds `D5` names no ruling.
            let mut words = list.trim_start();
            while !words.is_empty() {
                let (word, next) = take_word(words);
                if let Some(n) = word.strip_prefix('D').and_then(|n| n.parse::<u32>().ok())
                    && n > 0
                {
                    out.insert(n);
                }
                words = next.trim_start();
            }
        }
        rest = &after[close + 3..];
    }
}

/// A heading's anchor, as GitHub makes it: lower case, letters and digits
/// kept, spaces and hyphens as hyphens, the rest dropped.
pub(crate) fn slug(title: &str) -> String {
    let title = title.trim().trim_end_matches('#').trim_end();
    let mut out = String::new();
    for c in title.chars() {
        if c.is_alphanumeric() || c == '_' {
            out.extend(c.to_lowercase());
        } else if c == ' ' || c == '-' {
            out.push('-');
        }
        if out.len() >= MAX_NAME {
            break;
        }
    }
    while out.len() > MAX_NAME {
        out.pop();
    }
    out
}

/// The text edit that names ruling `n` in the marker right under the heading
/// `section`: a number added before the `-->` of the marker that is there, or
/// a marker line inserted under the heading. Refused, with the reason, when the
/// section is gone or already names `n`.
pub fn cover(text: &str, section: &str, n: u32) -> Result<TextEdit, String> {
    if n == 0 {
        return Err("A decision number starts at 1.".into());
    }
    let o = outline(text);
    if o.covers.len() >= MAX_COVERS && !o.covers.contains(&n) {
        return Err(format!(
            "This text already names {MAX_COVERS} decisions, the most a summary keeps."
        ));
    }
    let Some(s) = o.sections.iter().find(|s| s.slug == section) else {
        return Err("That section is no longer in the text.".into());
    };
    if s.covers.contains(&n) {
        return Err(format!("D{n} is already named in this section."));
    }
    let edit = |at: usize, text: String| TextEdit {
        start: at,
        end: at,
        text,
    };
    Ok(match (s.close, s.after) {
        (Some(close), _) => {
            let spaced = text[..close].ends_with(|c: char| c.is_whitespace());
            edit(
                close,
                if spaced {
                    format!("D{n} ")
                } else {
                    format!(" D{n}")
                },
            )
        }
        (None, Some((next, crlf))) => edit(
            next,
            format!("<!-- kbl: D{n} -->{}", if crlf { "\r\n" } else { "\n" }),
        ),
        (None, None) => edit(text.len(), format!("\n<!-- kbl: D{n} -->")),
    })
}

/// Most edits a diff looks for before it says the two texts differ too much.
pub const MAX_DIFF_EDITS: usize = 1000;
/// Most lines a diff shows, context included. Past it the rest is counted.
pub const MAX_DIFF_LINES: usize = 2000;
/// Unchanged lines shown around a change.
const CONTEXT: usize = 3;

/// What happened to one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Same,
    Added,
    Removed,
}

/// A line of a diff, with its line number in the old and the new text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiffLine {
    pub change: Change,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new: Option<usize>,
    pub text: String,
}

/// A run of changes with the lines around them, the section of the new text it
/// falls in, and the rulings its added and removed markers bring in or drop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hunk {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    pub brought: Vec<u32>,
    pub dropped: Vec<u32>,
    pub lines: Vec<DiffLine>,
}

/// A line diff of two versions of a Markdown doc.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SpecDiff {
    pub hunks: Vec<Hunk>,
    /// The rulings the new text's markers name and the old one's do not.
    pub brought: Vec<u32>,
    /// The rulings the old text's markers name and the new one's do not.
    pub dropped: Vec<u32>,
    pub added: usize,
    pub removed: usize,
    /// Lines past [`MAX_DIFF_LINES`] that are not shown.
    pub omitted: usize,
    /// The texts differ by more than [`MAX_DIFF_EDITS`] lines, or one is over
    /// the size a doc may be: no hunks are given.
    pub too_large: bool,
}

/// The line diff of `old` and `new`, with the rulings each change brings in or drops.
pub fn diff(old: &str, new: &str) -> SpecDiff {
    let (o, n) = (outline(old), outline(new));
    let minus = |a: &[u32], b: &[u32]| a.iter().filter(|x| !b.contains(x)).copied().collect();
    let mut out = SpecDiff {
        brought: minus(&n.covers, &o.covers),
        dropped: minus(&o.covers, &n.covers),
        ..SpecDiff::default()
    };
    if old.len() > MAX_DOC_BYTES || new.len() > MAX_DOC_BYTES {
        out.too_large = true;
        return out;
    }
    let text = |t: &'_ str| -> Vec<String> {
        lines(t)
            .iter()
            .map(|l| t[l.start..l.end].to_owned())
            .collect()
    };
    let (a, b) = (text(old), text(new));
    let Some(script) = script(&a, &b) else {
        out.too_large = true;
        return out;
    };
    out.added = script.iter().filter(|c| **c == Change::Added).count();
    out.removed = script.iter().filter(|c| **c == Change::Removed).count();
    // Each step's line numbers, from 1.
    let mut at = Vec::with_capacity(script.len());
    let (mut x, mut y) = (0, 0);
    for c in &script {
        at.push((x, y));
        match c {
            Change::Same => (x, y) = (x + 1, y + 1),
            Change::Removed => x += 1,
            Change::Added => y += 1,
        }
    }
    let marks = |o: &Outline| -> HashMap<usize, Vec<u32>> { o.marks.iter().cloned().collect() };
    let (old_marks, new_marks) = (marks(&o), marks(&n));
    let changed: Vec<usize> = (0..script.len())
        .filter(|i| script[*i] != Change::Same)
        .collect();
    let mut shown = 0;
    let mut i = 0;
    while i < changed.len() {
        // A hunk runs while the next change is within twice the context.
        let first = changed[i];
        let mut last = first;
        while i + 1 < changed.len() && changed[i + 1] <= last + 2 * CONTEXT + 1 {
            i += 1;
            last = changed[i];
        }
        i += 1;
        let from = first.saturating_sub(CONTEXT);
        let to = (last + CONTEXT).min(script.len() - 1);
        let mut hunk = Hunk {
            section: n
                .sections
                .iter()
                .rev()
                .find(|s| s.line <= at[first].1 + 1)
                .map(|s| s.slug.clone()),
            brought: Vec::new(),
            dropped: Vec::new(),
            lines: Vec::new(),
        };
        let (mut put, mut took) = (BTreeSet::new(), BTreeSet::new());
        for (k, change) in script.iter().enumerate().take(to + 1).skip(from) {
            let (x, y) = at[k];
            let (old_no, new_no) = match change {
                Change::Same => (Some(x + 1), Some(y + 1)),
                Change::Removed => (Some(x + 1), None),
                Change::Added => (None, Some(y + 1)),
            };
            if let Some(m) = old_no
                .filter(|_| *change == Change::Removed)
                .and_then(|l| old_marks.get(&l))
            {
                took.extend(m.iter().copied());
            }
            if let Some(m) = new_no
                .filter(|_| *change == Change::Added)
                .and_then(|l| new_marks.get(&l))
            {
                put.extend(m.iter().copied());
            }
            if shown < MAX_DIFF_LINES {
                shown += 1;
                hunk.lines.push(DiffLine {
                    change: *change,
                    old: old_no,
                    new: new_no,
                    text: if *change == Change::Removed {
                        a[x].clone()
                    } else {
                        b[y].clone()
                    },
                });
            } else {
                out.omitted += 1;
            }
        }
        hunk.brought = put.difference(&took).copied().collect();
        hunk.dropped = took.difference(&put).copied().collect();
        if !hunk.lines.is_empty() {
            out.hunks.push(hunk);
        }
    }
    out
}

/// The shortest edit script from `a` to `b` (Myers), one step per line, or
/// None when it needs more than [`MAX_DIFF_EDITS`] edits.
fn script(a: &[String], b: &[String]) -> Option<Vec<Change>> {
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    // Lines as numbers, so the search compares integers.
    let mut ids: HashMap<&str, u32> = HashMap::new();
    let x = number(&mut ids, &a[head..a.len() - tail]);
    let y = number(&mut ids, &b[head..b.len() - tail]);
    let mid = myers(&x, &y)?;
    let mut out = vec![Change::Same; head];
    out.extend(mid);
    out.extend(std::iter::repeat_n(Change::Same, tail));
    Some(out)
}

/// Each line as a number, the same number for the same text.
fn number<'a>(ids: &mut HashMap<&'a str, u32>, lines: &'a [String]) -> Vec<u32> {
    lines
        .iter()
        .map(|s| {
            let next = u32::try_from(ids.len()).unwrap_or(u32::MAX);
            *ids.entry(s.as_str()).or_insert(next)
        })
        .collect()
}

fn myers(a: &[u32], b: &[u32]) -> Option<Vec<Change>> {
    let n = i32::try_from(a.len()).ok()?;
    let m = i32::try_from(b.len()).ok()?;
    let max = i32::try_from(MAX_DIFF_EDITS).unwrap_or(i32::MAX);
    // trace[d][k + d] is the furthest x on diagonal k after d edits.
    let mut trace: Vec<Vec<i32>> = Vec::new();
    let snake = |mut x: i32, k: i32| {
        let mut y = x - k;
        while x < n && y < m && a[x as usize] == b[y as usize] {
            x += 1;
            y += 1;
        }
        x
    };
    let mut done = None;
    for d in 0..=max {
        let mut v = vec![0i32; (2 * d + 1) as usize];
        for k in (-d..=d).step_by(2) {
            let start = match trace.last() {
                None => 0,
                Some(p) => {
                    let at = |k: i32| p[(k + d - 1) as usize];
                    if k == -d || (k != d && at(k - 1) < at(k + 1)) {
                        at(k + 1)
                    } else {
                        at(k - 1) + 1
                    }
                }
            };
            let x = snake(start, k);
            v[(k + d) as usize] = x;
            if x >= n && x - k >= m {
                done = Some(d);
            }
        }
        trace.push(v);
        if done.is_some() {
            break;
        }
    }
    let end = done?;
    // Walk back from the end to the start, one edit at a time.
    let mut out = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (1..=end).rev() {
        let p = &trace[(d - 1) as usize];
        let at = |k: i32| p[(k + d - 1) as usize];
        let k = x - y;
        let down = k == -d || (k != d && at(k - 1) < at(k + 1));
        let pk = if down { k + 1 } else { k - 1 };
        let (px, py) = (at(pk), at(pk) - pk);
        let (mx, my) = if down { (px, py + 1) } else { (px + 1, py) };
        while x > mx && y > my {
            out.push(Change::Same);
            x -= 1;
            y -= 1;
        }
        if down {
            out.push(Change::Added);
            y -= 1;
        } else {
            out.push(Change::Removed);
            x -= 1;
        }
    }
    while x > 0 && y > 0 {
        out.push(Change::Same);
        x -= 1;
        y -= 1;
    }
    out.reverse();
    Some(out)
}

#[cfg(test)]
mod tests;
