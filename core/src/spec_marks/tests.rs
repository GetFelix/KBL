use super::*;
use crate::doc_read::summarize;
use crate::model_form::apply;
use crate::work::DocKind;

const SPEC: &str = "---\ntitle: x\n# not a heading\n---\nIntro <!-- kbl: D8 -->\n# Retention windows\n\n<!-- kbl: D3 D5 -->\nText.\n## Limits & edges\n```\n# in code\n<!-- kbl: D9 -->\n```\n## Limits & edges\n#### Closing #\nplain <!-- kbl: D1 --> text <!-- note -->\n    # indented code\n";

fn summary_covers(text: &str) -> Vec<u32> {
    summarize(DocKind::Spec, "docs/spec.md", text.as_bytes())
        .unwrap()
        .covers
}

/// Every marker of the outline, by section and above the first one, in number order.
fn union(o: &Outline) -> Vec<u32> {
    let mut all: BTreeSet<u32> = o.before.iter().copied().collect();
    for s in &o.sections {
        all.extend(s.covers.iter().copied());
    }
    all.into_iter().collect()
}

#[test]
fn the_outline_places_each_marker_in_its_section() {
    let o = outline(SPEC);
    let names: Vec<(&str, usize, u8, bool)> = o
        .sections
        .iter()
        .map(|s| (s.slug.as_str(), s.line, s.level, s.marker))
        .collect();
    assert_eq!(
        names,
        [
            ("retention-windows", 6, 1, true),
            ("limits--edges", 10, 2, false),
            ("limits--edges-1", 15, 2, false),
            ("closing", 16, 4, false),
        ]
    );
    assert_eq!(o.sections[0].title, "Retention windows");
    assert_eq!(o.sections[0].covers, [3, 5]);
    // A marker in fenced code names nothing.
    assert!(o.sections[1].covers.is_empty());
    assert_eq!(o.sections[3].covers, [1]);
    assert_eq!(o.before, [8]);
    assert_eq!(o.covers, [1, 3, 5, 8]);
}

#[test]
fn coverage_from_markers_is_the_summary_s_covers() {
    let texts = [
        SPEC,
        "",
        "no headings <!-- kbl: D2 -->\n",
        "# A\r\n<!-- kbl: D4 -->\r\n# B\r\n<!-- kbl: D4 D6 -->",
        "# A\n~~~\n<!-- kbl: D1 -->\n~~~\n<!-- kbl: D2 -->\n#\n<!-- kbl: D3 -->\n",
    ];
    for text in texts {
        let o = outline(text);
        assert_eq!(o.covers, summary_covers(text), "{text:?}");
        assert_eq!(union(&o), o.covers, "{text:?}");
        let slugs: Vec<String> = o.sections.iter().map(|s| s.slug.clone()).collect();
        let summary = summarize(DocKind::Spec, "d.md", text.as_bytes()).unwrap();
        assert_eq!(slugs, summary.sections);
    }
    // Under a heading with no anchor, a marker counts for the section above.
    let o = outline(texts[4]);
    assert_eq!(o.sections[0].covers, [2, 3]);
}

#[test]
fn past_the_cap_the_outline_keeps_what_the_summary_keeps() {
    let mut text = String::from("# Many\n");
    for n in 1..=(MAX_COVERS as u32 + 20) {
        text.push_str(&format!("<!-- kbl: D{n} -->\n"));
    }
    let o = outline(&text);
    assert_eq!(o.covers.len(), MAX_COVERS);
    assert_eq!(o.covers, summary_covers(&text));
}

#[test]
fn cover_inserts_a_marker_line_under_a_heading_with_none() {
    let text = "# Retention\nWindows last 30 days.\n## Limits\n";
    let e = cover(text, "retention", 7).unwrap();
    let after = apply(text, &e);
    assert_eq!(
        after,
        "# Retention\n<!-- kbl: D7 -->\nWindows last 30 days.\n## Limits\n"
    );
    let o = outline(&after);
    assert!(o.sections[0].marker);
    assert_eq!(o.sections[0].covers, [7]);
    assert_eq!(summary_covers(&after), [7]);
}

#[test]
fn cover_adds_to_the_marker_already_under_the_heading() {
    let text = "# Retention\n\n<!-- kbl: D3 D5 -->\nText.\n";
    let after = apply(text, &cover(text, "retention", 7).unwrap());
    assert_eq!(after, "# Retention\n\n<!-- kbl: D3 D5 D7 -->\nText.\n");
    let tight = "# R\n<!-- kbl: D3-->\n";
    assert_eq!(
        apply(tight, &cover(tight, "r", 4).unwrap()),
        "# R\n<!-- kbl: D3 D4-->\n"
    );
}

#[test]
fn cover_keeps_the_line_ends_and_handles_a_last_heading() {
    let crlf = "# A\r\nText\r\n";
    assert_eq!(
        apply(crlf, &cover(crlf, "a", 2).unwrap()),
        "# A\r\n<!-- kbl: D2 -->\r\nText\r\n"
    );
    let last = "Intro\n# End";
    assert_eq!(
        apply(last, &cover(last, "end", 2).unwrap()),
        "Intro\n# End\n<!-- kbl: D2 -->"
    );
}

#[test]
fn cover_refuses_what_it_cannot_do() {
    let text = "# A\n<!-- kbl: D2 -->\n";
    assert!(cover(text, "a", 2).unwrap_err().contains("already"));
    assert!(cover(text, "gone", 3).unwrap_err().contains("no longer"));
    assert!(cover(text, "a", 0).is_err());
    // A marker in a code block under a heading is not the heading's marker.
    let code = "# A\n```\n<!-- kbl: D1 -->\n```\n";
    assert_eq!(
        apply(code, &cover(code, "a", 1).unwrap()),
        "# A\n<!-- kbl: D1 -->\n```\n<!-- kbl: D1 -->\n```\n"
    );
}

/// The new text, rebuilt from the old one and the diff's added lines, when no line was cut.
fn rebuilt(old: &str, d: &SpecDiff) -> Vec<String> {
    let old: Vec<&str> = old.lines().collect();
    let mut out = Vec::new();
    let mut x = 0;
    for h in &d.hunks {
        let first_old = h.lines.iter().find_map(|l| l.old);
        // Unchanged lines before the hunk.
        let upto = first_old.map_or(x, |o| o - 1);
        while x < upto {
            out.push(old[x].to_owned());
            x += 1;
        }
        for l in &h.lines {
            match l.change {
                Change::Same => {
                    out.push(l.text.clone());
                    x += 1;
                }
                Change::Added => out.push(l.text.clone()),
                Change::Removed => x += 1,
            }
        }
    }
    while x < old.len() {
        out.push(old[x].to_owned());
        x += 1;
    }
    out
}

#[test]
fn a_diff_shows_the_changes_and_the_rulings_they_bring_in_or_drop() {
    let old =
        "# Retention\n<!-- kbl: D1 D3 -->\nKeep 30 days.\nA\nB\nC\nD\nE\nF\nG\n# Limits\nNone.\n";
    let new = "# Retention\n<!-- kbl: D3 D4 -->\nKeep 90 days.\nA\nB\nC\nD\nE\nF\nG\n# Limits\n<!-- kbl: D6 -->\nNone.\n";
    let d = diff(old, new);
    assert!(!d.too_large);
    assert_eq!(d.brought, [4, 6]);
    assert_eq!(d.dropped, [1]);
    assert_eq!((d.added, d.removed), (3, 2));
    assert_eq!(d.hunks.len(), 2);
    assert_eq!(d.hunks[0].section.as_deref(), Some("retention"));
    assert_eq!(d.hunks[0].brought, [4]);
    assert_eq!(d.hunks[0].dropped, [1]);
    assert_eq!(d.hunks[1].section.as_deref(), Some("limits"));
    assert_eq!(d.hunks[1].brought, [6]);
    let added: Vec<&str> = d.hunks[1]
        .lines
        .iter()
        .filter(|l| l.change == Change::Added)
        .map(|l| l.text.as_str())
        .collect();
    assert_eq!(added, ["<!-- kbl: D6 -->"]);
    assert_eq!(rebuilt(old, &d), new.lines().collect::<Vec<_>>());
    assert_eq!(diff(old, old), SpecDiff::default());
}

#[test]
fn a_diff_rebuilds_the_new_text_for_many_edits() {
    // A fixed pseudo-random walk, so the test is the same on every run.
    let mut seed = 7u32;
    let mut next = || {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) % 7
    };
    for _ in 0..40 {
        let old: Vec<String> = (0..30).map(|_| format!("l{}", next())).collect();
        let mut new: Vec<String> = Vec::new();
        for l in &old {
            match next() {
                0 => {}
                1 => {
                    new.push(l.clone());
                    new.push(format!("n{}", next()));
                }
                _ => new.push(l.clone()),
            }
        }
        let (o, n) = (old.join("\n"), new.join("\n"));
        let d = diff(&o, &n);
        assert!(!d.too_large);
        assert_eq!(rebuilt(&o, &d), new);
    }
}

#[test]
fn a_diff_past_the_edit_bound_says_so() {
    let old: String = (0..1200).map(|i| format!("a{i}\n")).collect();
    let new: String = (0..1200).map(|i| format!("b{i}\n")).collect();
    let d = diff(&old, &new);
    assert!(d.too_large);
    assert!(d.hunks.is_empty());
}

const PROVEN: &str = "Intro: the store MUST keep a copy.\n# Retention\n<!-- kbl: D1 scenario:\"Old orders D5 go\" -->\nOrders MUST be kept 90 days.\n## Limits\nA list SHALL hold 50 rows.\n# Export\nExports MUST be `MUST`-free.\n<!-- kbl: check:dev/check-export.mjs -->\n# Notes\nUse `MUST` in code and <!-- MUST --> in comments; must is not a requirement.\n```\nIt MUST not count in a fence.\n```\n";

#[test]
fn a_section_names_its_proof_and_its_subsections_inherit_it() {
    let o = outline(PROVEN);
    let reqs: Vec<(&str, u32)> = o
        .sections
        .iter()
        .map(|s| (s.slug.as_str(), s.reqs))
        .collect();
    assert_eq!(
        reqs,
        [("retention", 1), ("limits", 1), ("export", 1), ("notes", 0)]
    );
    assert_eq!(
        o.proofs,
        [
            SpecProof {
                section: "retention".into(),
                kind: ProofKind::Scenario,
                name: "Old orders D5 go".into()
            },
            SpecProof {
                section: "export".into(),
                kind: ProofKind::Check,
                name: "dev/check-export.mjs".into()
            },
        ]
    );
    // The text above the first heading states a requirement and names no proof.
    assert_eq!(o.unproven, [TOP]);
    // A quoted scenario name is one word: its `D5` names no ruling.
    assert_eq!(o.sections[0].covers, [1]);
    assert_eq!(o.covers, [1]);
}

#[test]
fn a_requirement_with_no_proof_above_it_is_unproven() {
    let o =
        outline("# A\n<!-- kbl: check:a -->\n## B\nIt MUST hold.\n# C\n## D\nIt is REQUIRED.\n");
    assert_eq!(o.unproven, ["d"]);
    let o = outline("# A\n## B\n<!-- kbl: scenario: -->\nIt MUST hold.\n");
    assert!(o.proofs.is_empty(), "an empty name is no proof");
    assert_eq!(o.unproven, ["b"]);
}

#[test]
fn the_summary_lists_the_proofs_and_the_unproven_sections() {
    let s = summarize(DocKind::Spec, "docs/spec.md", PROVEN.as_bytes()).unwrap();
    assert_eq!(s.proofs.len(), 2);
    assert_eq!(s.unproven, [TOP]);
    let s = summarize(DocKind::Spec, "docs/spec.md", b"# A\nPlain text.\n").unwrap();
    assert!(s.proofs.is_empty() && s.unproven.is_empty());
}

#[test]
fn a_requirement_sentence_is_in_an_ears_shape_or_not() {
    let shaped = [
        "The tracker SHALL record each claim.",
        "the work tracker MUST NOT drop an event",
        "When a claim lands, the tracker SHALL record it.",
        "While the log is frozen, the tracker MUST refuse writes.",
        "If the budget is spent, then the tracker SHALL refuse a claim.",
        "If the budget is spent, the tracker SHALL refuse a claim.",
        "Where a lane has rules, the tracker SHALL route by them.",
        "While the log is open, when a claim lands, the tracker SHALL record it.",
        "When a, b and c land, the tracker SHALL record them.",
        "**The tracker** SHALL record each claim.",
    ];
    for s in shaped {
        assert!(ears_shaped(s), "{s:?}");
    }
    let unshaped = [
        "Each claim MUST name its attempt.",
        "It is REQUIRED.",
        "The tracker SHALL.",
        "When a claim lands the tracker SHALL record it.",
        "When, the tracker SHALL record it.",
        "When the tracker MUST, the tracker SHALL record it.",
        "Then the tracker SHALL record it.",
        "The tracker, and the log, SHALL agree.",
        "The one two three four five six seven eight nine ten eleven twelve thirteen SHALL x.",
    ];
    for s in unshaped {
        assert!(!ears_shaped(s), "{s:?}");
    }
}

const SHAPED: &str = "<!-- kbl: ears -->\nThe system SHALL start.\n# Claims\n<!-- kbl: check:a property:claims_are_unique -->\nWhen a claim lands,\nthe tracker SHALL record it. Each claim MUST name\nits attempt.\n\n- When an item closes, the tracker SHALL free it.\n- Items MUST stay.\n# Table\n| when | what |\n| --- | --- |\n| x | The tracker SHALL keep `a, b. c` intact. |\n# Code\n```\nIt MUST be.\n```\nThe store SHALL keep `x.y` as is.\n";

#[test]
fn a_doc_that_asks_for_ears_lists_the_sections_with_another_shape() {
    let o = outline(SHAPED);
    assert!(o.ears);
    let counts: Vec<(&str, u32)> = o
        .sections
        .iter()
        .map(|s| (s.slug.as_str(), s.unshaped))
        .collect();
    // Two in claims: a sentence that runs over lines, and a list item.
    assert_eq!(counts, [("claims", 2), ("table", 0), ("code", 0)]);
    assert_eq!(o.unshaped, ["claims"]);
    // A property proof proves a section as a check does.
    assert_eq!(
        o.sections[0].proofs,
        [
            (ProofKind::Check, "a".to_owned()),
            (ProofKind::Property, "claims_are_unique".to_owned())
        ]
    );
    assert_eq!(o.unproven, [TOP, "table", "code"]);
    // Without the ask the sections are still counted, and none is listed.
    let o = outline(&SHAPED.replacen("<!-- kbl: ears -->\n", "", 1));
    assert!(!o.ears);
    assert_eq!(o.sections[0].unshaped, 2);
    assert!(o.unshaped.is_empty());
    let o = outline("<!-- kbl: ears -->\nRows MUST be kept.\n# A\nThe store SHALL keep rows.\n");
    assert_eq!(o.unshaped, [TOP]);
}

#[test]
fn the_summary_lists_the_unshaped_sections_and_an_older_log_holds_less() {
    let mut s = summarize(DocKind::Spec, "docs/spec.md", SHAPED.as_bytes()).unwrap();
    assert_eq!(s.unshaped, ["claims"]);
    assert!(s.fits(DocKind::Spec));
    let mut older = s.clone();
    older.fit_to(crate::work::FORMAT_V51);
    assert!(older.unshaped.is_empty());
    // A property proof is a check CI runs too, so an older log keeps it as one.
    assert!(older.proofs.iter().all(|p| p.kind == ProofKind::Check));
    assert_eq!(older.proofs.len(), s.proofs.len());
    s.fit_to(crate::work::FORMAT_V42);
    assert!(s.proofs.is_empty() && s.unproven.is_empty() && s.unshaped.is_empty());
}
