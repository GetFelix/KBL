//! The diff between two published spec commits (docs/design/spec-editor.md#modeler-views): the
//! tracker's stored copy of each, read with the viewer's own token, compared line by line by
//! the core, with the decisions each change brings in or drops from the markers and from what
//! each publish said it covers. It reads; it writes nothing.

use dioxus::prelude::*;

use crate::app::{self, Store};
use crate::logic::features::{FeaturePage, short_commit};
use crate::logic::spec_marks::{
    Change, Hunk, Outline, SpecDiff, comparable, covers_change, covers_line, diff_summary,
    hunk_heading, pair, parse_copy, read_diff, read_outline, spec_copy_request,
};

/// What a comparison came to.
#[derive(Clone, PartialEq)]
struct Compared {
    diff: SpecDiff,
    titles: Outline,
    covers: String,
}

async fn copy(store: Store, feature: &str, commit: &str) -> Result<String, String> {
    let short = short_commit(commit).to_string();
    match app::feature_send(store, spec_copy_request(feature, commit)).await {
        Ok(body) => parse_copy(&body, commit).ok_or_else(|| {
            format!("{short}: the tracker answered with a copy this build does not read.")
        }),
        Err((why, _)) => Err(format!("{short}: {why}")),
    }
}

#[component]
pub(super) fn SpecCompare(page: FeaturePage, signed_in: bool) -> Element {
    let store: Store = use_context();
    let choices = comparable(&page);
    let newest = choices.first().map(|c| c.0.clone()).unwrap_or_default();
    let before = choices.get(1).map(|c| c.0.clone()).unwrap_or_default();
    // The person's picks, kept while they are still choices: newest against the one before it.
    let mut from = use_signal(String::new);
    let mut to = use_signal(String::new);
    let has = |c: &str| choices.iter().any(|x| x.0 == c);
    let from_now = if has(&from.read()) {
        from.read().clone()
    } else {
        before
    };
    let to_now = if has(&to.read()) {
        to.read().clone()
    } else {
        newest
    };
    let mut status = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut out = use_signal(|| None::<Compared>);
    let enough = choices.len() >= 2;
    let note = if !enough {
        "Two published commits with a stored copy are needed. Ingest stores a copy of each commit after it is published."
    } else if signed_in {
        "The tracker’s stored copy of each commit, compared line by line. Markers that change say which decisions a change brings in or drops."
    } else {
        "Sign in to the tracker to compare: the copies are read with your own access."
    };

    let id = page.id.clone();
    let all = choices.clone();
    let compare = use_callback(move |(a, b): (String, String)| {
        if busy() {
            return;
        }
        if !signed_in {
            status.set("Sign in to the tracker to compare.".into());
            return;
        }
        if a == b {
            status.set("Pick two different commits.".into());
            return;
        }
        busy.set(true);
        status.set("Reading the two copies.".into());
        let (id, all) = (id.clone(), all.clone());
        spawn(async move {
            let got = async {
                let old = copy(store, &id, &a).await?;
                let new = copy(store, &id, &b).await?;
                let d = read_diff(&kbl_wasm::spec_diff(&old, &new))
                    .ok_or_else(|| "The diff could not be read.".to_string())?;
                Ok::<_, String>((d, read_outline(&kbl_wasm::spec_outline(&new))))
            }
            .await;
            match got {
                Ok((d, titles)) => {
                    let covers = |c: &str| {
                        all.iter()
                            .find(|x| x.0 == c)
                            .map(|x| x.1.clone())
                            .unwrap_or_default()
                    };
                    let (brought, dropped) = covers_change(&covers(&a), &covers(&b));
                    status.set(format!("{}: {}", pair(&a, &b), diff_summary(&d)));
                    out.set(Some(Compared {
                        diff: d,
                        titles,
                        covers: covers_line(&brought, &dropped),
                    }));
                }
                Err(why) => {
                    status.set(why);
                    out.set(None);
                }
            }
            busy.set(false);
        });
    });

    // `compare=1` compares the two newest copies on open, for screenshots.
    #[cfg(feature = "fixture")]
    {
        let pick = (from_now.clone(), to_now.clone());
        use_hook(move || {
            if enough && app::fixture_param("compare").is_some() {
                compare.call(pick);
            }
        });
    }
    let (fa, ta) = (from_now.clone(), to_now.clone());
    rsx! {
        section { class: "spec-diff", "aria-labelledby": "spec-diff-title",
            h4 { id: "spec-diff-title", "Compare published commits" }
            p { class: "note", "{note}" }
            if enough {
                div { class: "spec-diff-pick",
                    label { r#for: "spec-diff-from", "From" }
                    select {
                        id: "spec-diff-from",
                        value: "{from_now}",
                        onchange: move |e| from.set(e.value()),
                        for (i, c) in choices.iter().enumerate() {
                            option { key: "{c.0}", value: "{c.0}", selected: c.0 == from_now,
                                "{short_commit(&c.0)}"
                                if i == 0 { " (newest)" }
                            }
                        }
                    }
                    label { r#for: "spec-diff-to", "To" }
                    select {
                        id: "spec-diff-to",
                        value: "{to_now}",
                        onchange: move |e| to.set(e.value()),
                        for (i, c) in choices.iter().enumerate() {
                            option { key: "{c.0}", value: "{c.0}", selected: c.0 == to_now,
                                "{short_commit(&c.0)}"
                                if i == 0 { " (newest)" }
                            }
                        }
                    }
                    button {
                        class: "btn small",
                        r#type: "button",
                        id: "spec-diff-go",
                        "aria-disabled": (!signed_in || busy()).then_some("true"),
                        onclick: move |_| compare.call((fa.clone(), ta.clone())),
                        "Compare"
                    }
                }
            }
            p { class: "note", role: "status", "{status}" }
            if let Some(c) = out.read().clone() {
                div { class: "spec-diff-out", role: "group", aria_label: "Differences",
                    p { class: "note", "{c.covers}" }
                    if !c.diff.too_large {
                        ol { class: "plain-list spec-hunks",
                            for (i, h) in c.diff.hunks.iter().cloned().enumerate() {
                                HunkView { key: "{i}", h, titles: c.titles.clone() }
                            }
                        }
                    }
                    if c.diff.omitted > 0 {
                        p { class: "note", "{c.diff.omitted} more lines are not shown." }
                    }
                }
            }
        }
    }
}

#[component]
fn HunkView(h: Hunk, titles: Outline) -> Element {
    let (at, marks) = hunk_heading(&h, &titles);
    rsx! {
        li { class: "spec-hunk",
            h5 { "{at}" if !marks.is_empty() { span { class: "note", "{marks}" } } }
            ol { class: "plain-list diff-lines",
                for (i, l) in h.lines.iter().enumerate() {
                    {
                        let (change, sign, said, num) = match l.change {
                            Change::Added => ("added", "+", format!("Added, line {}: ", l.new.unwrap_or_default()), l.new),
                            Change::Removed => ("removed", "\u{2212}", format!("Removed, line {}: ", l.old.unwrap_or_default()), l.old),
                            Change::Same => ("same", " ", format!("Line {}: ", l.new.unwrap_or_default()), l.new),
                        };
                        let num = num.map(|n| n.to_string()).unwrap_or_default();
                        rsx! {
                            li { key: "{i}", class: "diff-line", "data-change": "{change}",
                                span { class: "diff-num", "aria-hidden": "true", "{num}" }
                                span { class: "diff-sign", "aria-hidden": "true", "{sign}" }
                                span { class: "sr-only", "{said}" }
                                code { dir: "auto", "{l.text}" }
                            }
                        }
                    }
                }
            }
        }
    }
}
