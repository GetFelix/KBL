//! The modeler views (docs/design/spec-editor.md#modeler-views), a port of `spec-marks.ts`:
//! the margin of a Markdown text with the decisions each section's `<!-- kbl: D3 D5 -->` marker
//! names, the current decisions no section names, the open proposals at the section they name,
//! and the diff of two published spec commits. Sections, markers and the diff come from the
//! core's own walk (kbl-wasm), the one ingest's summary is built from, so the margin's coverage
//! is what publishing would record. Nothing here writes.

use serde::Deserialize;
use serde_json::{Value, json};

use super::features::{
    Control, ControlContext, FeaturePage, Request, Ruling, proposal_rows, replaced_by, short_commit,
};
use super::plain::plain;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct OutlineSection {
    pub slug: String,
    pub title: String,
    pub level: u8,
    /// The heading's line, from 1.
    pub line: usize,
    /// The decisions named by markers from this heading to the next one.
    pub covers: Vec<u32>,
    /// Whether a marker line sits right under the heading.
    pub marker: bool,
    /// The lines from this heading to the next one that state a requirement: an RFC 2119
    /// keyword in capitals.
    pub reqs: u32,
    /// What the markers from this heading to the next one name as proof: `check`,
    /// `scenario` or `property`, and the name.
    pub proofs: Vec<(String, String)>,
    /// The requirement sentences from this heading to the next one in no EARS shape.
    pub unshaped: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Outline {
    pub sections: Vec<OutlineSection>,
    /// The decisions named by markers above the first heading.
    pub before: Vec<u32>,
    /// Every decision the markers name: what ingest's summary will say the text covers.
    pub covers: Vec<u32>,
    /// The sections that state a requirement and name no proof, in them or above them, with
    /// `top` for the text above the first heading. Publishing refuses while any is listed.
    pub unproven: Vec<String>,
    /// Whether a marker names `ears`: the text asks for its requirements in the EARS shapes.
    pub ears: bool,
    /// When the text asks for the EARS shapes, the sections with a requirement in none of
    /// them, with `top` for the text above the first heading. Publishing refuses while any
    /// is listed.
    pub unshaped: Vec<String>,
}

/// The core's outline of `text`, with every title made plain; empty for an answer this build
/// does not read.
pub fn read_outline(json: &str) -> Outline {
    let mut o: Outline = serde_json::from_str(json).unwrap_or_default();
    for s in &mut o.sections {
        s.title = plain(&s.title);
        s.slug = plain(&s.slug);
        for (_, name) in &mut s.proofs {
            *name = plain(name);
        }
    }
    for u in o.unproven.iter_mut().chain(&mut o.unshaped) {
        *u = plain(u);
    }
    o
}

/// The replacement that names decision `n` under the heading `section`, in UTF-16 offsets as a
/// text box counts them, or why it cannot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoverEdit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

pub fn read_cover(json: &str) -> Result<CoverEdit, String> {
    let fallback =
        || "The marker could not be added. Type it under the heading instead.".to_string();
    let v: Value = serde_json::from_str(json).map_err(|_| fallback())?;
    if let Some(e) = v.get("error").and_then(Value::as_str) {
        return Err(plain(e));
    }
    match (
        v.get("start").and_then(Value::as_u64),
        v.get("end").and_then(Value::as_u64),
        v.get("text").and_then(Value::as_str),
    ) {
        (Some(s), Some(e), Some(t)) => Ok(CoverEdit {
            start: s as usize,
            end: e as usize,
            text: t.to_string(),
        }),
        _ => Err(fallback()),
    }
}

/// The section the caret is in: the last heading at or above `line`, or None above the first.
pub fn section_at(o: &Outline, line: usize) -> Option<&OutlineSection> {
    o.sections.iter().take_while(|s| s.line <= line).last()
}

/// A decision a marker names, as the margin words it.
#[derive(Clone, Debug, PartialEq)]
pub struct MarginRuling {
    pub n: u32,
    /// The decision's title, or None for a number this feature has no decision for.
    pub title: Option<String>,
    pub current: bool,
    /// Its place in the supersede chain, in words.
    pub chain: String,
}

/// An open proposal as the margin shows it, with the feature page's own Accept and Reject.
#[derive(Clone, Debug, PartialEq)]
pub struct MarginProposal {
    pub p: u32,
    pub title: String,
    pub section: Option<String>,
    pub source: String,
    pub flag: &'static str,
    pub accept: Control,
    pub reject: Control,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MarginSection {
    pub section: OutlineSection,
    /// The section states a requirement that no proof, in it or above it, covers.
    pub unproven: bool,
    /// The text asks for the EARS shapes and a requirement here is in none of them.
    pub unshaped: bool,
    pub rulings: Vec<MarginRuling>,
    pub proposals: Vec<MarginProposal>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Margin {
    pub sections: Vec<MarginSection>,
    pub before: Vec<MarginRuling>,
    /// Current decisions no marker in the text names: publishing this text would not cover them.
    pub flagged: Vec<MarginRuling>,
    /// Open proposals with no section, or one this text does not have.
    pub unplaced: Vec<MarginProposal>,
    /// Whether proposals are placed here: only in the feature's own spec file.
    pub proposals: bool,
    /// The text above the first heading states a requirement and names no proof.
    pub top_unproven: bool,
    /// The text asks for the EARS shapes and a requirement above the first heading is in
    /// none of them.
    pub top_unshaped: bool,
}

/// The decisions `n` replaced, newest first, following `supersedes`.
fn older(rulings: &[Ruling], n: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut at = rulings.iter().find(|r| r.n == n);
    while let Some(r) = at {
        let Some(prev) = r.supersedes.filter(|p| !out.contains(p) && *p != n) else {
            break;
        };
        out.push(prev);
        at = rulings.iter().find(|x| x.n == prev);
    }
    out
}

/// What replaced a decision and what it replaced, from the fold's own `supersedes` and
/// `superseded_by`.
pub fn chain_text(rulings: &[Ruling], n: u32) -> String {
    let Some(r) = rulings.iter().find(|x| x.n == n) else {
        return "No decision of this feature has this number. Publish refuses it.".into();
    };
    let mut parts = Vec::new();
    let old = older(rulings, n);
    if !old.is_empty() {
        let names: Vec<String> = old.iter().map(|x| format!("D{x}")).collect();
        parts.push(format!("replaces {}", names.join(", then ")));
    }
    if let Some(newer) = replaced_by(rulings, r) {
        parts.push(format!("replaced by D{}, which is current", newer.n));
    }
    parts.join("; ")
}

fn margin_ruling(page: Option<&FeaturePage>, n: u32) -> MarginRuling {
    let rulings = page.map(|p| p.rulings.as_slice()).unwrap_or_default();
    let r = rulings.iter().find(|x| x.n == n);
    MarginRuling {
        n,
        title: r.map(|r| plain(&r.title)),
        current: r.is_some_and(|r| r.superseded_by.is_none()),
        chain: if page.is_some() {
            chain_text(rulings, n)
        } else {
            String::new()
        },
    }
}

/// The margin of a Markdown text. `page` is the fold's feature page; without it the margin
/// lists the markers alone. Proposals are placed only in the feature's own spec file.
pub fn margin(
    o: &Outline,
    page: Option<&FeaturePage>,
    ctx: &ControlContext,
    is_spec: bool,
) -> Margin {
    let rows: Vec<MarginProposal> = match page.filter(|_| is_spec) {
        Some(p) => proposal_rows(p, ctx)
            .into_iter()
            .filter(|r| r.open)
            .map(|r| MarginProposal {
                p: r.proposal.p,
                title: plain(&r.proposal.title),
                section: r.proposal.section.as_deref().map(plain),
                source: r.source,
                flag: r.flag,
                accept: r.accept,
                reject: r.reject,
            })
            .collect(),
        None => Vec::new(),
    };
    let has = |slug: &str| o.sections.iter().any(|s| s.slug == slug);
    Margin {
        sections: o
            .sections
            .iter()
            .map(|s| MarginSection {
                section: s.clone(),
                unproven: o.unproven.contains(&s.slug),
                unshaped: o.unshaped.contains(&s.slug),
                rulings: s.covers.iter().map(|&n| margin_ruling(page, n)).collect(),
                proposals: rows
                    .iter()
                    .filter(|r| r.section.as_deref() == Some(s.slug.as_str()))
                    .cloned()
                    .collect(),
            })
            .collect(),
        before: o.before.iter().map(|&n| margin_ruling(page, n)).collect(),
        flagged: page
            .map(|p| p.current.as_slice())
            .unwrap_or_default()
            .iter()
            .filter(|n| !o.covers.contains(n))
            .map(|&n| margin_ruling(page, n))
            .collect(),
        unplaced: rows
            .iter()
            .filter(|r| r.section.as_deref().is_none_or(|s| !has(s)))
            .cloned()
            .collect(),
        proposals: is_spec && page.is_some(),
        top_unproven: o.unproven.iter().any(|u| u == TOP),
        top_unshaped: o.unshaped.iter().any(|u| u == TOP),
    }
}

/// What the core names the text above the first heading in [`Outline::unproven`].
pub const TOP: &str = "top";

/// A proof as a person reads it: the check's name, the scenario's in quotes, or the property
/// test's.
pub fn proof_text((kind, name): &(String, String)) -> String {
    match kind.as_str() {
        "scenario" => format!("scenario \u{201c}{name}\u{201d}"),
        "property" => format!("property test {name}"),
        _ => format!("check {name}"),
    }
}

/// Whether the text is ready to publish by its proofs, in one sentence: every requirement
/// names its proof, or how many sections do not.
pub fn readiness_text(o: &Outline) -> String {
    let n = o.unproven.len();
    let proofs: usize = o.sections.iter().map(|s| s.proofs.len()).sum();
    match n {
        0 if o.sections.iter().all(|s| s.reqs == 0) => {
            "No line states a requirement (MUST, SHALL or REQUIRED), so nothing needs a proof."
                .into()
        }
        0 => format!(
            "Every requirement names its proof: {proofs} {}.",
            if proofs == 1 { "proof" } else { "proofs" }
        ),
        1 => "1 part states a requirement and names no proof. Publishing refuses until it does."
            .into(),
        k => format!(
            "{k} parts state a requirement and name no proof. Publishing refuses until they do."
        ),
    }
}

/// Whether the text's requirements are in the EARS shapes it asks for, in one sentence, or None
/// when it does not ask for them.
pub fn shape_text(o: &Outline) -> Option<String> {
    if !o.ears {
        return None;
    }
    Some(match o.unshaped.len() {
        0 => "Every requirement is in an EARS shape.".into(),
        1 => "1 part has a requirement in no EARS shape. Publishing refuses until it is.".into(),
        k => format!(
            "{k} parts have a requirement in no EARS shape. Publishing refuses until they are."
        ),
    })
}

/// Whether a linked doc is the file the feature's spec link names: only its margin places
/// proposals.
pub fn is_spec_file(page: Option<&FeaturePage>, repo: &str, path: &str) -> bool {
    page.and_then(|p| p.spec.as_ref())
        .is_some_and(|s| s.repo == repo && s.path == path)
}

/// The decisions a marker names, as a short list: `D3, D5`.
pub fn decision_list(ns: &[u32]) -> String {
    ns.iter()
        .map(|n| format!("D{n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What the margin says about the flagged decisions, for the polite announcement.
pub fn margin_summary(m: &Margin) -> String {
    let n: Vec<u32> = m.flagged.iter().map(|r| r.n).collect();
    match n.len() {
        0 => "Every current decision is named.".into(),
        1 => format!(
            "1 current decision is named nowhere: {}.",
            decision_list(&n)
        ),
        k => format!(
            "{k} current decisions are named nowhere: {}.",
            decision_list(&n)
        ),
    }
}

// The diff of two published commits ---------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    #[default]
    Same,
    Added,
    Removed,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiffLine {
    pub change: Change,
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Hunk {
    pub section: Option<String>,
    pub brought: Vec<u32>,
    pub dropped: Vec<u32>,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SpecDiff {
    pub hunks: Vec<Hunk>,
    pub brought: Vec<u32>,
    pub dropped: Vec<u32>,
    pub added: usize,
    pub removed: usize,
    pub omitted: usize,
    pub too_large: bool,
}

/// The line diff of two texts with the decisions each change brings in or drops, or None for
/// an answer this build does not read. Every line is made plain.
pub fn read_diff(json: &str) -> Option<SpecDiff> {
    let v: Value = serde_json::from_str(json).ok()?;
    v.get("hunks")?.as_array()?;
    v.get("brought")?.as_array()?;
    let mut d: SpecDiff = serde_json::from_value(v).ok()?;
    for h in &mut d.hunks {
        h.section = h.section.as_deref().map(plain);
        for l in &mut h.lines {
            l.text = plain(&l.text);
        }
    }
    Some(d)
}

/// The tracker's stored copy of a published commit.
pub fn spec_copy_request(feature: &str, commit: &str) -> Request {
    Request {
        path: "/v1/work/features/spec/copy".into(),
        body: json!({ "feature": feature, "commit": commit }),
    }
}

/// The text of a copy the tracker answered with, or None for a body this build does not read.
pub fn parse_copy(body: &Value, commit: &str) -> Option<String> {
    (body.get("commit")?.as_str()? == commit)
        .then(|| body.get("text")?.as_str().map(str::to_string))
        .flatten()
}

/// The published commits a diff can compare: those ingest stored a copy of, newest first, once
/// each, with what each publish said it covers.
pub fn comparable(page: &FeaturePage) -> Vec<(String, Vec<u32>)> {
    let mut out: Vec<(String, Vec<u32>)> = Vec::new();
    for p in page.published.iter().rev() {
        if p.digest.is_none() || out.iter().any(|(c, _)| *c == p.commit) {
            continue;
        }
        out.push((p.commit.clone(), p.covers.clone()));
    }
    out
}

/// What the published `covers` of two commits differ by: brought in, then dropped.
pub fn covers_change(old: &[u32], next: &[u32]) -> (Vec<u32>, Vec<u32>) {
    (
        next.iter().filter(|n| !old.contains(n)).copied().collect(),
        old.iter().filter(|n| !next.contains(n)).copied().collect(),
    )
}

/// The sentence on what the two publishes said they cover.
pub fn covers_line(brought: &[u32], dropped: &[u32]) -> String {
    let mut parts = Vec::new();
    if !brought.is_empty() {
        parts.push(format!("the newer publish adds {}", decision_list(brought)));
    }
    if !dropped.is_empty() {
        parts.push(format!("it no longer names {}", decision_list(dropped)));
    }
    if parts.is_empty() {
        "Published covers: the same decisions at both commits.".into()
    } else {
        format!("Published covers: {}.", parts.join("; "))
    }
}

/// One line summary of a diff, for the announcement and the heading.
pub fn diff_summary(d: &SpecDiff) -> String {
    if d.too_large {
        return "The two copies differ too much to show line by line.".into();
    }
    if d.added == 0 && d.removed == 0 {
        return "The two copies have the same text.".into();
    }
    let lines = |n: usize| format!("{n} {}", if n == 1 { "line" } else { "lines" });
    let mut marks = Vec::new();
    if !d.brought.is_empty() {
        marks.push(format!("markers bring in {}", decision_list(&d.brought)));
    }
    if !d.dropped.is_empty() {
        marks.push(format!("markers drop {}", decision_list(&d.dropped)));
    }
    format!(
        "{} added, {} removed{}.",
        lines(d.added),
        lines(d.removed),
        if marks.is_empty() {
            String::new()
        } else {
            format!("; {}", marks.join(", "))
        }
    )
}

/// Where a hunk is and what its markers change, as its heading reads.
/// `titles` names each heading slug of the newer text by its title.
pub fn hunk_heading(h: &Hunk, titles: &Outline) -> (String, String) {
    let at = match &h.section {
        Some(s) => {
            let t = titles
                .sections
                .iter()
                .find(|x| x.slug == *s)
                .map_or(s.as_str(), |x| x.title.as_str());
            format!("In section {t}")
        }
        None => "Above the first heading".into(),
    };
    let mut marks = Vec::new();
    if !h.brought.is_empty() {
        marks.push(format!("bring in {}", decision_list(&h.brought)));
    }
    if !h.dropped.is_empty() {
        marks.push(format!("drop {}", decision_list(&h.dropped)));
    }
    let marks = if marks.is_empty() {
        String::new()
    } else {
        format!(" · markers {}", marks.join(", "))
    };
    (at, marks)
}

/// Both commits shortened for a summary line.
pub fn pair(from: &str, to: &str) -> String {
    format!("{} to {}", short_commit(from), short_commit(to))
}

/// Where a decision's text goes under section `slug`: at the end of the section's own text,
/// before the next heading of any level, with a blank line on each side. The edit is an
/// insertion at a UTF-16 offset of the text box, so it is one step of its undo history. None
/// when the text has no such section or nothing to write.
pub fn write_in(text: &str, o: &Outline, slug: &str, body: &str) -> Option<CoverEdit> {
    let body = body.trim();
    let i = o.sections.iter().position(|s| s.slug == slug)?;
    if body.is_empty() {
        return None;
    }
    let end = match o.sections.get(i + 1) {
        Some(next) => super::doc_editor::offset_of_line(text, next.line),
        None => text.len(),
    };
    let before = &text[..end];
    let lead = if before.ends_with("\n\n") || before.is_empty() {
        ""
    } else if before.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    let tail = if end < text.len() { "\n\n" } else { "\n" };
    let at = super::doc_editor::utf16_at(text, end);
    Some(CoverEdit {
        start: at,
        end: at,
        text: format!("{lead}{body}{tail}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str =
        "# Saved views\n\n## View\n<!-- kbl: D1 -->\n\nText.\n\n## Sharing\n\nMore.\n";

    fn ruling(n: u32, sup: Option<u32>, by: Option<u32>) -> Ruling {
        Ruling {
            n,
            title: format!("Ruling {n}"),
            text: String::new(),
            by: "gabriel".into(),
            at: 0.0,
            spec_commit: None,
            supersedes: sup,
            superseded_by: by,
            from_proposal: None,
        }
    }

    #[test]
    fn the_outline_names_the_markers_by_section() {
        let o = read_outline(&kbl_wasm::spec_outline(SPEC));
        let slugs: Vec<&str> = o.sections.iter().map(|s| s.slug.as_str()).collect();
        assert_eq!(slugs, ["saved-views", "view", "sharing"]);
        assert_eq!(o.covers, [1]);
        assert_eq!(o.sections[1].covers, [1]);
        assert_eq!(section_at(&o, 9).map(|s| s.slug.as_str()), Some("sharing"));
        assert_eq!(section_at(&o, 0), None);
    }

    #[test]
    fn cover_is_an_edit_under_the_heading() {
        let e = read_cover(&kbl_wasm::spec_cover(SPEC, "sharing", 2)).expect("edit");
        let mut s: Vec<u16> = SPEC.encode_utf16().collect();
        s.splice(e.start..e.end, e.text.encode_utf16());
        let after = String::from_utf16(&s).expect("text");
        assert!(
            read_outline(&kbl_wasm::spec_outline(&after))
                .covers
                .contains(&2)
        );
        assert!(read_cover(&kbl_wasm::spec_cover(SPEC, "gone", 2)).is_err());
    }

    #[test]
    fn chains_read_both_ways() {
        let rs = vec![
            ruling(1, None, Some(3)),
            ruling(2, None, None),
            ruling(3, Some(1), None),
        ];
        assert_eq!(chain_text(&rs, 3), "replaces D1");
        assert_eq!(chain_text(&rs, 1), "replaced by D3, which is current");
        assert_eq!(chain_text(&rs, 2), "");
        assert!(chain_text(&rs, 9).starts_with("No decision"));
    }

    #[test]
    fn the_diff_says_what_markers_change() {
        let next = SPEC.replace("## Sharing\n", "## Sharing\n<!-- kbl: D2 -->\n");
        let d = read_diff(&kbl_wasm::spec_diff(SPEC, &next)).expect("diff");
        assert_eq!(d.brought, [2]);
        assert_eq!(
            diff_summary(&d),
            "1 line added, 0 lines removed; markers bring in D2."
        );
        assert_eq!(covers_change(&[1], &[1, 2]), (vec![2], vec![]));
        assert_eq!(
            covers_line(&[2], &[]),
            "Published covers: the newer publish adds D2."
        );
        let body = json!({"commit": "abc", "text": "x"});
        assert_eq!(parse_copy(&body, "abc").as_deref(), Some("x"));
        assert_eq!(parse_copy(&body, "def"), None);
    }

    fn section(slug: &str, line: usize) -> OutlineSection {
        OutlineSection {
            slug: slug.into(),
            title: slug.into(),
            level: 2,
            line,
            covers: vec![],
            marker: false,
            ..Default::default()
        }
    }

    #[test]
    fn a_decision_is_written_at_the_end_of_its_section_with_blank_lines_around_it() {
        let text = "# Spec\n\nIntro.\n\n## Storage\n\nKept a week.\n## Limits\n\nNone.";
        let o = Outline {
            sections: vec![
                section("spec", 1),
                section("storage", 5),
                section("limits", 8),
            ],
            ..Default::default()
        };
        assert_eq!(section_at(&o, 6).map(|s| s.line), Some(5));
        let e = write_in(text, &o, "storage", " Keep it 30 days. ").unwrap();
        let mut out = text.to_string();
        out.insert_str(e.start, &e.text);
        assert_eq!(
            out,
            "# Spec\n\nIntro.\n\n## Storage\n\nKept a week.\n\nKeep it 30 days.\n\n## Limits\n\nNone."
        );
        let e = write_in(text, &o, "limits", "More.").unwrap();
        let mut out = text.to_string();
        out.insert_str(e.start, &e.text);
        assert!(out.ends_with("None.\n\nMore.\n"));
        assert!(write_in(text, &o, "nowhere", "x").is_none());
        assert!(write_in(text, &o, "limits", "  ").is_none());
    }

    #[test]
    fn the_margin_marks_each_section_with_a_requirement_in_no_ears_shape() {
        let text = "<!-- kbl: ears -->\nRows MUST stay.\n# Claims\n<!-- kbl: property:claims_are_unique -->\nWhen a claim lands, the tracker SHALL record it.\n# Items\n<!-- kbl: check:a -->\nItems MUST close.\n";
        let o = read_outline(&kbl_wasm::spec_outline(text));
        assert!(o.ears);
        assert_eq!(o.unshaped, [TOP, "items"]);
        assert_eq!(o.sections[1].unshaped, 1);
        assert_eq!(
            proof_text(&o.sections[0].proofs[0]),
            "property test claims_are_unique"
        );
        let m = margin(&o, None, &ControlContext::default(), false);
        let flags: Vec<bool> = m.sections.iter().map(|s| s.unshaped).collect();
        assert_eq!(flags, [false, true]);
        assert!(m.top_unshaped);
        assert_eq!(
            shape_text(&o).as_deref(),
            Some("2 parts have a requirement in no EARS shape. Publishing refuses until they are.")
        );
        // A text that does not ask for the shapes is not held to them.
        let o = read_outline(&kbl_wasm::spec_outline(
            "# A\n<!-- kbl: check:a -->\nIt MUST.\n",
        ));
        assert!(o.unshaped.is_empty());
        assert_eq!(shape_text(&o), None);
    }

    #[test]
    fn the_margin_marks_each_section_that_states_a_requirement_with_no_proof() {
        let text = "Intro MUST hold.\n# Retention\n<!-- kbl: scenario:\"Old orders go\" -->\nOrders MUST go.\n## Limits\nA list SHALL hold 50.\n# Export\nIt MUST be quick.\n";
        let o = read_outline(&kbl_wasm::spec_outline(text));
        assert_eq!(o.unproven, [TOP, "export"]);
        assert_eq!(o.sections[0].reqs, 1);
        assert_eq!(
            proof_text(&o.sections[0].proofs[0]),
            "scenario \u{201c}Old orders go\u{201d}"
        );
        let m = margin(&o, None, &ControlContext::default(), false);
        let flags: Vec<bool> = m.sections.iter().map(|s| s.unproven).collect();
        assert_eq!(flags, [false, false, true]);
        assert!(m.top_unproven);
        assert_eq!(
            readiness_text(&o),
            "2 parts state a requirement and name no proof. Publishing refuses until they do."
        );
        let o = read_outline(&kbl_wasm::spec_outline(
            "# A\n<!-- kbl: check:dev/a.mjs -->\nIt MUST.\n",
        ));
        assert_eq!(
            readiness_text(&o),
            "Every requirement names its proof: 1 proof."
        );
        let o = read_outline(&kbl_wasm::spec_outline("# A\nPlain.\n"));
        assert!(readiness_text(&o).starts_with("No line states a requirement"));
    }
}
