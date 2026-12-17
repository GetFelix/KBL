//! The artifact editor: a feature's linked file as text, with a preview for Markdown and
//! flowcharts, its problems, a draft kept in this browser, and Save as a pull request.
//!
//! The editor starts from the copy of the file ingest stored when it last read it, from a draft
//! kept on this device, or from a copy the person opens from their computer. A save goes to the tracker, which sends the browser to GitHub to
//! approve the pull request and back to the page. The desktop and phone apps open a one-time
//! start link in the system browser instead and follow the save in the log. logic/doc_editor.rs decides
//! what a save sends and what each refusal means.

use dioxus::prelude::*;

use crate::app::{self, Drafts, Store};
use crate::logic::api_form::{api_form, api_preview, api_problems, link_kind};
use crate::logic::doc_editor::{
    DraftStore, EDIT_MAX_BYTES, MAX_PROBLEMS, Mode, Problem, SaveBack, base_of, compare_url,
    decode_file, draft_key, editor_controls, find_problems, has_form, has_preview, hold_draft,
    is_markdown, keep_draft, line_of, load_draft, new_file_base, next_mode, next_problem,
    offset_of_line, opened_at, opened_published, other_drafts, problem_count, published_text,
    save_control, save_label, save_refusal, save_request, spec_template, text_refusal,
    text_request, utf16_at,
};
use crate::logic::feature_docs::{
    DocKind, DocRow, DocsContext, DocsPage, doc_controls, link_request, save_state,
};
use crate::logic::features::Control;
use crate::logic::flow::{
    FlowPreview, bound_only, diagram_note, label_of, parse_flow_read, unsupported_words,
};
use crate::logic::keys::{KeyPress, editor_command_for};
use crate::logic::model_form::{
    linked_paths, merge_problems, model_form, model_graph, model_problems,
};
use crate::net;

use super::api_form::{ApiFormView, ApiPreviewView, LinkIt};
use super::feature_dialogs::{Said, typing};
use super::feature_flows::StepList;
use super::markdown_view::Markdown;
use super::model_form::{ModelForm, ModelPreview};
use super::spec_margin::SpecMargin;

/// Whether this build saves: the web page, and the desktop and phone apps through the system
/// browser.
const SAVES: bool = cfg!(any(feature = "web", feature = "native"));

/// The byte offset of UTF-16 offset `u`, which a browser's text box counts in.
fn byte_at_utf16(text: &str, u: usize) -> usize {
    let mut n = 0;
    for (i, c) in text.char_indices() {
        if n >= u {
            return i;
        }
        n += c.len_utf16();
    }
    text.len()
}

/// The text box's problems, and for a model or an API the core's as well.
fn all_problems(text: &str, doc: &DocRow, docs: &[DocRow]) -> Vec<Problem> {
    let base = find_problems(text, doc.kind, &doc.path);
    let core = match doc.kind {
        DocKind::Model => model_problems(&doc.path, text, &linked_paths(doc, docs)),
        DocKind::Api => api_problems(&doc.path, text, &linked_paths(doc, docs)),
        _ => return base,
    };
    merge_problems(base, core, MAX_PROBLEMS)
}

/// The last segment of a path, which a file linked from the editor takes as its title.
fn file_title(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

fn eval_focus(id: &str) {
    crate::dom::focus(id);
}

/// Puts the caret at the start of a 1-based line and scrolls it into view.
fn go_to_line(text: &str, line: usize) {
    let at = utf16_at(text, offset_of_line(text, line));
    crate::dom::go_to_line(at, line);
}

/// Opens the tracker's start link in the system browser and follows the save in the log.
#[cfg(feature = "native")]
async fn start_app_save(
    store: Store,
    body: &serde_json::Value,
    row: &DocRow,
    mut following: Signal<Option<crate::logic::doc_editor::AppSave>>,
    mut save_msg: Signal<String>,
    mut save_failed: Signal<bool>,
) {
    use crate::logic::doc_editor::{AppSaveState, app_save, app_save_words};
    let Some(s) = app_save(body, row) else {
        save_failed.set(true);
        save_msg.set("The tracker answered without a start link, so nothing was saved. Your draft stays on this device.".into());
        return;
    };
    if crate::native_sign_in::open_browser(s.start_url.clone())
        .await
        .is_err()
    {
        save_failed.set(true);
        save_msg.set("KBL could not open your browser, so the save did not start. Your draft stays on this device.".into());
        return;
    }
    save_msg.set(app_save_words(&AppSaveState::Waiting).0);
    following.set(Some(s.clone()));
    spawn(follow_app_save(
        store,
        row.a,
        s,
        following,
        save_msg,
        save_failed,
    ));
}

/// Reads the doc's row again as the log moves, or every 15 seconds, until this save ends, a
/// new one takes its place, or the tracker's wait for GitHub has passed with nothing to show.
#[cfg(feature = "native")]
async fn follow_app_save(
    store: Store,
    a: u32,
    s: crate::logic::doc_editor::AppSave,
    mut following: Signal<Option<crate::logic::doc_editor::AppSave>>,
    mut save_msg: Signal<String>,
    mut save_failed: Signal<bool>,
) {
    use crate::logic::doc_editor::{
        APP_SAVE_EXPIRED, AppSaveState, SAVE_WAIT_MS, app_save_state, app_save_words,
    };
    use std::time::{Duration, Instant};
    let head = move || store.snap.peek().as_ref().and_then(|v| v.head);
    let (started, mut asked, mut seen) = (Instant::now(), Instant::now(), head());
    let wait = Duration::from_millis(SAVE_WAIT_MS as u64);
    let mut said = AppSaveState::Waiting;
    loop {
        net::sleep(1000).await;
        if following.peek().as_ref() != Some(&s) {
            return;
        }
        let now = head();
        if now != seen || asked.elapsed() >= Duration::from_secs(15) {
            (seen, asked) = (now, Instant::now());
            app::reread_docs(store);
        }
        let state = store
            .docs_read
            .peek()
            .page
            .as_ref()
            .and_then(|p| p.docs.iter().find(|d| d.a == a))
            .map_or(AppSaveState::Waiting, |d| app_save_state(d, &s));
        let ended = matches!(state, AppSaveState::Saved | AppSaveState::Failed(_));
        if state != said {
            let (words, failed) = app_save_words(&state);
            save_failed.set(failed);
            save_msg.set(words);
            said = state.clone();
        }
        let late = match state {
            AppSaveState::Waiting => started.elapsed() >= wait,
            // Once GitHub let it through, the tracker ends it; the row shows how if this stops.
            _ => started.elapsed() >= wait * 2,
        };
        if ended || late {
            if late && !ended {
                save_failed.set(said == AppSaveState::Waiting);
                save_msg.set(if said == AppSaveState::Waiting {
                    APP_SAVE_EXPIRED.into()
                } else {
                    "The tracker has not ended the save yet. The artifact's row shows how it ends."
                        .into()
                });
            }
            following.set(None);
            return;
        }
    }
}

/// The editor for one doc. On the Spec tab (`spec_tab`) it is the tab itself, so it has no way
/// back to the artifacts, and opening another doc goes to the Artifacts tab.
#[component]
pub(super) fn Editor(
    feature: String,
    doc: DocRow,
    page: DocsPage,
    checking: bool,
    #[props(default)] spec_tab: bool,
) -> Element {
    let mut store: Store = use_context();
    let Said(mut said) = use_context();
    let person = app::signed_in(store).unwrap_or_default();
    let base = base_of(&doc);
    let key = draft_key(&net::origin(), &feature, &person, doc.a, &base);

    // What the editor opened from: the published text once it arrives, or the copy opened from
    // the computer. The built-in log keeps a few files by hand and opens them as the published
    // text.
    let path = doc.path.clone();
    let f2 = feature.clone();
    let mut original = use_signal(move || {
        #[cfg(feature = "fixture")]
        if let Some(t) = app::fixture_text(store, &f2, &path) {
            return t;
        }
        let _ = (&f2, &path);
        String::new()
    });
    let k2 = key.clone();
    let draft_found = use_hook(move || load_draft(&Drafts, &k2));
    let had_draft = draft_found.is_some();
    // A spec file that is not in the repo yet starts from the template, as a draft against the
    // empty file it will be.
    let templated = !had_draft && doc.kind == DocKind::Spec && new_file_base(&doc).is_some();
    let f5 = feature.clone();
    let mut text = use_signal(|| {
        draft_found.clone().unwrap_or_else(|| {
            if templated {
                let title = app::feature_page(store, &f5).and_then(|p| p.title);
                spec_template(title.as_deref().unwrap_or_default())
            } else {
                original.peek().clone()
            }
        })
    });
    let fetching = !original.peek().is_empty() || text_request(&feature, &doc).is_some();
    let b0 = base.clone();
    let new_file = new_file_base(&doc).is_some();
    let mut source = use_signal(move || {
        if had_draft {
            "Draft restored from this browser. It was not saved to the repo.".to_string()
        } else if templated {
            "This file is not in the repo yet, so it starts from the spec template. Save as a pull request adds it.".to_string()
        } else if new_file {
            "This file is not in the repo yet. Write it here: Save as a pull request adds it."
                .to_string()
        } else if !original.peek().is_empty() {
            opened_published(&b0)
        } else if fetching {
            "Opening the published text.".to_string()
        } else {
            "Empty. Open a copy of the file from your computer to start from the repo’s text."
                .to_string()
        }
    });
    // The published text at the commit the editor is based on. It becomes what a draft is
    // compared with, and the text itself unless a draft was restored or the person has typed.
    let (f4, d4) = (feature.clone(), doc.clone());
    use_hook(move || {
        if !original.peek().is_empty() {
            return;
        }
        let Some(req) = text_request(&f4, &d4) else {
            return;
        };
        spawn(async move {
            let got = match app::feature_send(store, req).await {
                Ok(body) => published_text(&body, &d4),
                Err((_, body)) => Err(text_refusal(
                    body.get("why").and_then(|w| w.as_str()).unwrap_or_default(),
                )),
            };
            match got {
                Ok(t) => {
                    if *text.peek() == *original.peek() {
                        text.set(t.clone());
                    }
                    original.set(t);
                    if !had_draft {
                        source.set(opened_published(&base_of(&d4)));
                    }
                }
                Err(why) if !had_draft && original.peek().is_empty() => source.set(why.into()),
                Err(_) => {}
            }
        });
    });
    let (f3, p3, b3) = (feature.clone(), person.clone(), base.clone());
    let a = doc.a;
    let older = use_signal(move || {
        if had_draft {
            Vec::new()
        } else {
            other_drafts(&Drafts, &net::origin(), &f3, &p3, a, &b3)
        }
    });
    #[cfg(feature = "fixture")]
    let doc_kind = doc.kind;
    let mut kept = use_signal(|| true);
    let mut mode = use_signal(move || {
        // `mode=preview` opens the preview, for screenshots.
        #[cfg(feature = "fixture")]
        match app::fixture_param("mode").as_deref() {
            Some("preview") if has_preview(doc_kind) => return Mode::Preview,
            Some("form") if has_form(doc_kind) => return Mode::Form,
            _ => {}
        }
        Mode::Text
    });
    let mut tab_indents = use_signal(|| false);
    let mut wrap = use_signal(|| true);
    let mut caret = use_signal(|| 1usize);
    let mut file_err = use_signal(String::new);
    let mut save_msg = use_signal(String::new);
    let mut save_failed = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut asking_discard = use_signal(|| false);
    // The desktop or phone app's save the editor follows in the log, until it ends or a new one
    // starts.
    #[cfg(feature = "native")]
    let following = use_signal(|| None::<crate::logic::doc_editor::AppSave>);
    let mut announced = use_signal(|| None::<usize>);

    let ctx = DocsContext {
        signed_in: true,
        checking,
        page: Some(&page),
    };
    let (edit, _) = editor_controls(ctx, SAVES);
    let now = text.read().clone();
    let dirty = now != *original.read();
    let save = save_control(ctx, SAVES, &doc, &person, &now);
    let (label_kind, label, label_detail) = save_label(&doc, dirty);
    let problems = all_problems(&now, &doc, &page.docs);
    let count = problems.len();

    // A change in the count is said once, not on every key.
    use_effect(use_reactive!(|count| {
        let before = *announced.peek();
        if before.is_some_and(|b| b != count) {
            said.set(format!("{}.", problem_count(count)));
        }
        announced.set(Some(count));
    }));

    let k = key.clone();
    let changed = use_callback(move |v: String| {
        text.set(v.clone());
        let ok = keep_draft(&mut Drafts, &k, &v, &original.peek());
        kept.set(ok);
        if v != *original.peek() {
            let line = if ok {
                "Changes kept as a draft in this browser, for you, until you save, discard or sign out. They are not in the repo."
            } else {
                "This text is too large or the browser will not keep it, so there is no draft."
            };
            if *source.peek() != line {
                source.set(line.into());
            }
        }
    });

    // What leaving costs, for the ways out of the editor and the browser's own warning.
    use_effect(use_reactive!(|dirty| {
        let u = match (dirty, kept()) {
            (false, _) => app::Unsaved::None,
            (true, true) => app::Unsaved::Kept,
            (true, false) => app::Unsaved::Lost,
        };
        app::set_unsaved(store, u);
    }));
    use_drop(move || app::set_unsaved(store, app::Unsaved::None));

    let leave = use_callback(move |()| {
        app::leave_then(store, false, move || {
            let mut store = store;
            typing(store, false);
            store.editing.set(None);
            eval_focus(&format!("open-doc-{a}"));
        });
    });

    let kind = doc.kind;
    let (drow, ddocs) = (doc.clone(), page.docs.clone());
    let next = use_callback(move |()| {
        let (drow, ddocs) = (drow.clone(), ddocs.clone());
        spawn(async move {
            let at = crate::dom::selection_start("editor-text").await;
            let t = text.peek().clone();
            let line = line_of(&t, byte_at_utf16(&t, at));
            let probs = all_problems(&t, &drow, &ddocs);
            match next_problem(&probs, line) {
                Some(p) => {
                    mode.set(Mode::Text);
                    said.set(format!("Line {}: {}", p.line, p.message));
                    go_to_line(&t, p.line);
                }
                None => said.set("No problems on a line.".into()),
            }
        });
    });

    let (feat, row, who) = (feature.clone(), doc.clone(), person.clone());
    let k = key.clone();
    let save_ctl = save.clone();
    let do_save = use_callback(move |()| {
        if !save_ctl.enabled {
            said.set(save_ctl.reason.clone());
            return;
        }
        if busy() {
            return;
        }
        let t = text.peek().clone();
        #[cfg(not(feature = "native"))]
        let here = net::here();
        #[cfg(not(feature = "native"))]
        let back = SaveBack::Page(&here);
        #[cfg(feature = "native")]
        let back = SaveBack::App;
        let Some(req) = save_request(&feat, &row, &who, &t, back) else {
            return;
        };
        hold_draft(&mut Drafts, &k, &t);
        busy.set(true);
        save_failed.set(false);
        save_msg.set("Sending the text to the tracker.".into());
        #[cfg(feature = "native")]
        let row = row.clone();
        spawn(async move {
            match app::feature_send(store, req).await {
                #[cfg(not(feature = "native"))]
                Ok(body) => match crate::logic::doc_editor::authorize_url(&body) {
                    Some(url) => {
                        save_msg.set(
                            "Opening GitHub to approve the save. Your draft stays in this browser."
                                .into(),
                        );
                        net::go(&url);
                    }
                    None => {
                        save_failed.set(true);
                        save_msg.set("The tracker answered without a GitHub address, so nothing was saved. Your draft stays in this browser.".into());
                    }
                },
                #[cfg(feature = "native")]
                Ok(body) => {
                    start_app_save(store, &body, &row, following, save_msg, save_failed).await
                }
                Err((why, body)) => {
                    save_failed.set(true);
                    let words = body
                        .get("why")
                        .and_then(|w| w.as_str())
                        .and_then(save_refusal)
                        .map(str::to_string)
                        .unwrap_or(why);
                    save_msg.set(words);
                }
            }
            busy.set(false);
        });
    });

    let k = key.clone();
    let discard = use_callback(move |()| {
        let o = original.peek().clone();
        Drafts.remove(&k);
        text.set(o);
        kept.set(true);
        asking_discard.set(false);
        source.set("Draft discarded.".into());
        said.set("Draft discarded.".into());
        eval_focus("editor-text");
    });

    let run = use_callback(move |id: &'static str| match id {
        "docSave" => do_save.call(()),
        "docMode" => {
            let m = next_mode(*mode.peek(), kind);
            mode.set(m);
            said.set(match m {
                Mode::Text => "Text.".into(),
                Mode::Form => "Form.".into(),
                Mode::Preview => "Preview.".into(),
            });
        }
        "docProblem" => next.call(()),
        "docProblems" => eval_focus("editor-problems-title"),
        "docDiscard" => {
            if *text.peek() == *original.peek() {
                said.set("There is no draft to discard.".into());
            } else {
                asking_discard.set(true);
                eval_focus("discard-keep");
            }
        }
        "docLeave" => eval_focus("editor-title"),
        // Out of the editor, through the same question as Leave, to the form that links one.
        "docLink" => app::leave_then(store, false, move || {
            let mut store = store;
            typing(store, false);
            store.editing.set(None);
            eval_focus("docs-link-kind");
        }),
        "flowcharts" => said.set("Leave the editor to see the flowcharts.".into()),
        _ => {}
    });

    // The palette sends its editor commands here.
    use_effect(move || {
        let cmd = *store.editor_command.read();
        if let Some(id) = cmd {
            store.editor_command.set(None);
            run.call(id);
        }
    });

    let on_keys = move |e: KeyboardEvent| {
        let key = match e.key() {
            Key::Character(c) => c,
            k => k.to_string(),
        };
        let m = e.modifiers();
        if key == "Tab" && *tab_indents.peek() && !m.ctrl() && !m.meta() && !m.alt() && !m.shift() {
            e.prevent_default();
            e.stop_propagation();
            crate::dom::insert_text("  ");
            return;
        }
        let press = KeyPress {
            key,
            meta: m.meta(),
            ctrl: m.ctrl(),
            alt: m.alt(),
            in_text: true,
        };
        if let Some(id) = editor_command_for(&press, net::on_mac()) {
            e.prevent_default();
            e.stop_propagation();
            run.call(id);
        }
    };

    let kf = key.clone();
    let open_file = move |e: FormEvent| {
        let Some(f) = e.files().into_iter().next() else {
            return;
        };
        file_err.set(String::new());
        // Checked before it is read, so a huge file is never pulled into memory.
        if f.size() > EDIT_MAX_BYTES as u64 {
            file_err.set(format!(
                "That file is over {} KiB, the most an artifact holds here.",
                EDIT_MAX_BYTES / 1024
            ));
            return;
        }
        let k = kf.clone();
        spawn(async move {
            let bytes = match f.read_bytes().await {
                Ok(b) => b,
                Err(_) => {
                    file_err.set("That file could not be read.".into());
                    return;
                }
            };
            match decode_file(&bytes) {
                Err(why) => file_err.set(why.into()),
                Ok(t) => {
                    let name: String = f.name().chars().take(80).collect();
                    original.set(t.clone());
                    text.set(t);
                    Drafts.remove(&k);
                    kept.set(true);
                    source.set(format!("Opened from {name} on your computer."));
                    eval_focus("editor-text");
                }
            }
            crate::dom::clear_value("editor-file");
        });
    };

    let pr = doc.pr.clone();
    let save_line = save_state(&doc);
    let conflict = doc.save.as_ref().is_some_and(|s| {
        s.state == crate::logic::feature_docs::SaveState::Failed
            && s.code.as_deref() == Some("conflict")
    });
    let compare = doc
        .read
        .as_ref()
        .zip(pr.as_ref())
        .and_then(|(r, p)| compare_url(&doc.repo, &r.commit, &p.head));
    // Link it, from the problems or the API preview: the file joins this feature in the same
    // repo with its last segment as the title, as on the artifacts list, and the docs are read
    // again so the problem goes.
    let link_ctl = doc_controls(ctx).0;
    let (lf, lrepo, lctl) = (feature.clone(), doc.repo.clone(), link_ctl.clone());
    let mut linking = use_signal(|| false);
    let link_file = use_callback(move |path: String| {
        if !lctl.enabled {
            said.set(lctl.reason.clone());
            return;
        }
        if linking() {
            return;
        }
        let req = link_request(&lf, link_kind(&path), &lrepo, &path, &file_title(&path));
        linking.set(true);
        spawn(async move {
            match app::feature_write(store, req).await {
                Ok(()) => {
                    said.set(format!("{path} linked."));
                    app::reread_docs(store);
                }
                Err(why) => said.set(why),
            }
            linking.set(false);
        });
    });
    let of = feature.clone();
    let open_doc = use_callback(move |a: u32| {
        store.editing.set(Some((of.clone(), a)));
        if spec_tab {
            app::set_graph(
                store,
                crate::logic::feature_graph::GraphView {
                    tab: crate::logic::feature_graph::FeatureTab::Artifacts,
                    ..Default::default()
                },
            );
        }
    });
    let preview_on = has_preview(kind);
    let form_on = has_form(kind);
    let model = kind == DocKind::Model && mode() != Mode::Text;
    let read = model.then(|| model_form(&doc.path, &now));
    let graph = (model && mode() == Mode::Preview)
        .then(|| model_graph(&doc.path, &now))
        .flatten();
    let api_read =
        (kind == DocKind::Api && mode() == Mode::Form).then(|| api_form(&doc.path, &now));
    let api_shown = (kind == DocKind::Api && mode() == Mode::Preview)
        .then(|| api_preview(&doc, &now, &page.docs));
    let hint = format!(
        "Esc leaves the text box. {} Undo and redo work as in any text box{}",
        if tab_indents() {
            "Tab inserts two spaces; Esc then Tab moves on."
        } else {
            "Tab moves on; tick “Tab indents” to indent with it."
        },
        match (form_on, preview_on) {
            (true, _) =>
                ". Ctrl or ⌘ with Alt and M goes from the text to the form to the preview.",
            (false, true) => {
                ". Ctrl or ⌘ with Alt and M switches between the text and the preview."
            }
            _ => ".",
        }
    );
    // The caret's line, read after each key or click, since the gutter cannot show which line
    // the caret is on and problems are named by line.
    let track_caret = use_callback(move |()| {
        spawn(async move {
            let at = crate::dom::selection_start("editor-text").await;
            let t = text.peek().clone();
            let line = line_of(&t, byte_at_utf16(&t, at));
            if *caret.peek() != line {
                caret.set(line);
            }
        });
    });
    let lines = now.split('\n').count();
    let caret_words = format!("Line {} of {lines}", caret().min(lines));
    let older_now = older.read().first().cloned();
    let read_only = (!edit.enabled).then(|| edit.reason.clone());

    rsx! {
        section { class: "editor", "aria-labelledby": "editor-title",
            div { class: "editor-head",
                h3 { id: "editor-title", tabindex: "-1", "Editing {doc.path}" }
                if !spec_tab {
                    button {
                        class: "btn small",
                        r#type: "button",
                        id: "editor-back",
                        onclick: move |_| leave.call(()),
                        "Back to artifacts"
                    }
                }
            }
            p { class: "note", "{opened_at(&doc)}" }
            p { class: "editor-label",
                strong { class: "save-label save-{label_kind.key()}", "data-save-label": "{label_kind.key()}", "{label}" }
                " "
                span { class: "note", "{label_detail}" }
            }
            p { class: "note", role: "status", "{source}" }
            if let Some(o) = older_now {
                {rsx! { Older { key: "{o.key}", doc: doc.clone(), base: base.clone(), draft: o, text, older, source, draft_key: key.clone(), original } }}
            }
            if let Some(why) = read_only {
                p { class: "note control-reason", "{why}" }
            }
            div { class: "editor-bar", role: "group", aria_label: "Editor modes and actions",
                button {
                    class: "btn small",
                    r#type: "button",
                    "aria-pressed": if mode() == Mode::Text { "true" } else { "false" },
                    onclick: move |_| mode.set(Mode::Text),
                    "Text"
                }
                if form_on {
                    button {
                        class: "btn small",
                        r#type: "button",
                        id: "editor-form-mode",
                        "aria-pressed": if mode() == Mode::Form { "true" } else { "false" },
                        onclick: move |_| mode.set(Mode::Form),
                        "Form"
                    }
                }
                if preview_on {
                    button {
                        class: "btn small",
                        r#type: "button",
                        id: "editor-preview-mode",
                        "aria-pressed": if mode() == Mode::Preview { "true" } else { "false" },
                        onclick: move |_| mode.set(Mode::Preview),
                        "Preview"
                    }
                }
                button {
                    class: "btn small",
                    r#type: "button",
                    "aria-disabled": (!edit.enabled).then_some("true"),
                    onclick: {
                        let edit = edit.clone();
                        move |_| {
                            if !edit.enabled {
                                said.set(edit.reason.clone());
                                return;
                            }
                            crate::dom::click("editor-file");
                        }
                    },
                    "Open a copy from your computer"
                }
                label { class: "editor-tab", r#for: "editor-tab",
                    input {
                        id: "editor-tab",
                        r#type: "checkbox",
                        checked: tab_indents(),
                        onchange: move |e| tab_indents.set(e.checked()),
                    }
                    " Tab indents"
                }
                label { class: "editor-tab", r#for: "editor-wrap",
                    input {
                        id: "editor-wrap",
                        r#type: "checkbox",
                        checked: wrap(),
                        onchange: move |e| wrap.set(e.checked()),
                    }
                    " Wrap lines"
                }
                span { class: "editor-caret note", id: "editor-caret", "{caret_words}" }
                input {
                    id: "editor-file",
                    class: "sr-only",
                    r#type: "file",
                    tabindex: "-1",
                    "aria-hidden": "true",
                    onchange: open_file,
                }
            }
            if !file_err.read().is_empty() {
                p { class: "field-error", role: "alert", "{file_err}" }
            }
            div { class: "editor-main",
            div { class: "editor-pane",
            // In Form mode the text box stays in the page, out of sight, because the form's
            // changes are typed into it.
            div {
                class: if mode() == Mode::Form { "editor-text sr-only" } else { "editor-text" },
                hidden: mode() == Mode::Preview,
                label { class: "field-label", r#for: "editor-text", "Text of {doc.path}" }
                // The text box sits over a copy of its own lines, laid out with the same font,
                // width and wrapping, which gives the box its height and each line its number in
                // the gutter. The outer box scrolls both together.
                div { class: "editor-scroll", id: "editor-scroll",
                    div { class: if wrap() { "editor-lines wrap" } else { "editor-lines" },
                        div { class: "editor-backdrop mono", "aria-hidden": "true",
                            for (i, line) in now.split('\n').enumerate() {
                                div {
                                    key: "{i}",
                                    class: "ln",
                                    id: "editor-line-{i + 1}",
                                    "data-n": "{i + 1}",
                                    if line.is_empty() { "\u{200b}" } else { "{line}" }
                                }
                            }
                        }
                        textarea {
                            id: "editor-text",
                            tabindex: if mode() == Mode::Form { "-1" } else { "0" },
                            class: "editor-box mono",
                            spellcheck: "false",
                            wrap: if wrap() { "soft" } else { "off" },
                            autocomplete: "off",
                            readonly: !edit.enabled,
                            "aria-describedby": "editor-hint",
                            value: "{now}",
                            onfocus: move |_| typing(store, true),
                            onblur: move |_| typing(store, false),
                            oninput: move |e| {
                                changed.call(e.value());
                                track_caret.call(());
                            },
                            onkeydown: on_keys,
                            onkeyup: move |_| track_caret.call(()),
                            onclick: move |_| track_caret.call(()),
                        }
                    }
                }
                p { class: "hint", id: "editor-hint", "{hint}" }
            }
            if mode() == Mode::Form {
                if let Some(read) = read.clone() {
                    ModelForm {
                        doc: doc.clone(),
                        docs: page.docs.clone(),
                        text: now.clone(),
                        edit: edit.clone(),
                        read,
                    }
                }
                if let Some(read) = api_read.clone() {
                    ApiFormView {
                        doc: doc.clone(),
                        docs: page.docs.clone(),
                        text: now.clone(),
                        edit: edit.clone(),
                        read,
                    }
                }
            }
            if mode() == Mode::Preview {
                div { class: "editor-preview", role: "region", aria_label: "Preview of {doc.path}",
                    if kind == DocKind::Model {
                        ModelPreview { read: read.clone().unwrap_or_else(|| Err(String::new())), graph: graph.clone() }
                    } else if let Some(shown) = api_shown.clone() {
                        ApiPreviewView {
                            read: shown,
                            docs: page.docs.clone(),
                            link: link_ctl.clone(),
                            on_link: move |p: String| link_file.call(p),
                            on_open: move |a: u32| open_doc.call(a),
                        }
                    } else if kind == DocKind::Flow {
                        FlowPreviewView { feature: feature.clone(), doc: doc.clone(), text: now.clone() }
                    } else {
                        Markdown { text: now.clone() }
                    }
                }
            }
            }
            if is_markdown(kind) {
                SpecMargin {
                    caret: caret(),
                    feature: feature.clone(),
                    doc: doc.clone(),
                    text: now.clone(),
                    edit: edit.clone(),
                    on_go: {
                        let t = now.clone();
                        move |line: usize| {
                            mode.set(Mode::Text);
                            go_to_line(&t, line);
                        }
                    },
                }
            }
            }
            Problems {
                problems,
                text: now.clone(),
                mode,
                link: link_ctl.clone(),
                on_link: move |p: String| link_file.call(p),
            }
            div { class: "editor-save",
                div { class: "btns",
                    button {
                        class: "btn small primary",
                        r#type: "button",
                        id: "editor-save",
                        "aria-disabled": (!save.enabled || busy()).then_some("true"),
                        "aria-describedby": (!save.enabled).then_some("editor-save-why"),
                        onclick: move |_| do_save.call(()),
                        "Save as pull request"
                    }
                    if dirty {
                        button {
                            class: "btn small",
                            r#type: "button",
                            id: "editor-discard",
                            onclick: move |_| run.call("docDiscard"),
                            "Discard draft"
                        }
                    }
                }
                if !save.enabled {
                    p { class: "note control-reason", id: "editor-save-why", "{save.reason}" }
                }
                if asking_discard() {
                    div { class: "editor-confirm", role: "alertdialog", aria_label: "Discard the draft?",
                        p { strong { "Discard the draft? " } "The text goes back to the version you opened. This cannot be undone." }
                        div { class: "btns",
                            button {
                                class: "btn small",
                                r#type: "button",
                                id: "discard-keep",
                                onclick: move |_| {
                                    asking_discard.set(false);
                                    eval_focus("editor-discard");
                                },
                                "Keep the draft"
                            }
                            button {
                                class: "btn small danger",
                                r#type: "button",
                                onclick: move |_| discard.call(()),
                                "Discard draft"
                            }
                        }
                    }
                }
                if !save_msg.read().is_empty() {
                    p {
                        class: if save_failed() { "field-error" } else { "note" },
                        role: if save_failed() { "alert" } else { "status" },
                        "{save_msg}"
                    }
                }
                if !save_line.is_empty() || pr.is_some() {
                    p { class: "note",
                        "{save_line}"
                        if let Some(p) = &pr {
                            " "
                            a { href: "{p.pr}", rel: "noopener noreferrer", target: "_blank", "Open the pull request" }
                        }
                        if conflict {
                            if let Some(c) = &compare {
                                " "
                                a { href: "{c}", rel: "noopener noreferrer", target: "_blank", "See what changed on GitHub" }
                            }
                        }
                    }
                }
                if !kept() {
                    p { class: "field-error", role: "alert",
                        "This text is too large or the browser will not keep it, so there is no draft."
                    }
                }
            }
        }
    }
}

/// A draft kept under an older base. It is not restored on its own: saving it would replace
/// the file with text written against an older commit and undo what changed since.
#[component]
fn Older(
    doc: DocRow,
    base: String,
    draft: crate::logic::doc_editor::OlderDraft,
    text: Signal<String>,
    older: Signal<Vec<crate::logic::doc_editor::OlderDraft>>,
    source: Signal<String>,
    draft_key: String,
    original: Signal<String>,
) -> Element {
    let Said(mut said) = use_context();
    let (mut text, mut older, mut source) = (text, older, source);
    let short = |s: &str| s.chars().take(7).collect::<String>();
    let diff = compare_url(&doc.repo, &draft.base, &base);
    let now = if base == "none" {
        String::new()
    } else {
        format!(" (now {})", short(&base))
    };
    let (d1, d2) = (draft.clone(), draft.clone());
    rsx! {
        div { class: "editor-older",
            p { class: "note",
                "A draft of this artifact based on {short(&draft.base)} is kept in this browser. The file has moved on since{now}: saving that draft would replace the file and undo what changed. Compare first, then bring your changes over."
            }
            div { class: "btns",
                if let Some(d) = diff {
                    a { class: "btn small", href: "{d}", rel: "noopener noreferrer", target: "_blank", "See what changed on GitHub" }
                }
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |_| {
                        text.set(d1.text.clone());
                        keep_draft(&mut Drafts, &draft_key, &d1.text, &original.peek());
                        Drafts.remove(&d1.key);
                        older.set(Vec::new());
                        source.set("The older draft is restored. Bring over what changed on GitHub since its base before you save.".into());
                        said.set("Older draft restored.".into());
                        eval_focus("editor-text");
                    },
                    "Restore it here"
                }
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |_| {
                        Drafts.remove(&d2.key);
                        older.with_mut(|o| o.retain(|x| x.key != d2.key));
                        said.set("Older draft discarded.".into());
                    },
                    "Discard it"
                }
            }
        }
    }
}

/// The problems with the text, each a button that puts the caret on its line.
#[component]
fn Problems(
    problems: Vec<Problem>,
    text: String,
    mode: Signal<Mode>,
    link: Control,
    on_link: EventHandler<String>,
) -> Element {
    let mut mode = mode;
    let n = problems.len();
    rsx! {
        section { class: "editor-problems", "aria-labelledby": "editor-problems-title",
            h4 { id: "editor-problems-title", tabindex: "-1", "{problem_count(n)}" }
            if n > 0 {
                ul { class: "plain-list",
                    for (i, p) in problems.into_iter().enumerate() {
                        li { key: "{i}",
                            if p.line > 0 {
                                button {
                                    class: "btn small link-like",
                                    r#type: "button",
                                    onclick: {
                                        let t = text.clone();
                                        move |_| {
                                            mode.set(Mode::Text);
                                            go_to_line(&t, p.line);
                                        }
                                    },
                                    "Line {p.line}: {p.message}"
                                }
                            } else {
                                span { "{p.message}" }
                            }
                            if let Some(path) = p.link.clone() {
                                " "
                                LinkIt { path, control: link.clone(), place: "problem-link", on_link }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The list form of a flow text: the page's fold reads it and joins its steps to the items'
/// recorded status. Before the fold knows the doc, the core's read shows the bindings alone.
#[component]
fn FlowPreviewView(feature: String, doc: DocRow, text: String) -> Element {
    let mut store: Store = use_context();
    let live = app::flow_preview(store, &feature, doc.a, &text);
    let preview = live.or_else(|| {
        parse_flow_read(&kbl_wasm::flow_read(&text)).map(|read| FlowPreview { read, steps: None })
    });
    let Some(FlowPreview { read, steps }) = preview else {
        return rsx! { p { "Loading the preview." } };
    };
    let f = feature.clone();
    let open = EventHandler::new(move |a: u32| store.editing.set(Some((f.clone(), a))));
    let d = &read.diagram;
    let unsupported: Vec<String> = d
        .unsupported
        .iter()
        .filter_map(|u| unsupported_words(&u.feature).map(|w| format!("Line {}: {w}", u.line)))
        .collect();
    let have_items = steps.is_some();
    let steps = steps.unwrap_or_else(|| bound_only(&read));
    let edges: Vec<String> = d
        .edges
        .iter()
        .map(|e| {
            let l = format!("{} → {}", label_of(d, &e.from), label_of(d, &e.to));
            if e.label.is_empty() {
                l
            } else {
                format!("{l}: {}", e.label)
            }
        })
        .collect();
    rsx! {
        div { class: "flow-preview",
            p { class: "note", "{crate::logic::flow::NOT_DRAWN_LINE}" }
            if !unsupported.is_empty() {
                p { class: "note",
                    "KBL does not draw these parts of the diagram, so GitHub shows them: "
                    "{unsupported.join(\"; \")}."
                }
            }
            h4 { "Bound steps" }
            if !have_items {
                p { class: "note", "The items of each step show once the page has read the log." }
            }
            StepList { steps, label: format!("Bound steps of {}", doc.path), open: Some(open) }
            if !read.problems.is_empty() {
                h4 { "Problems with the bindings" }
                ul { class: "plain-list",
                    for (i, p) in read.problems.iter().enumerate() {
                        li { key: "{i}", "Line {p.line}: {p.message}" }
                    }
                }
            }
            h4 { "The diagram as a list" }
            p { class: "note", "{diagram_note(d)}" }
            if !d.nodes.is_empty() {
                ul { class: "plain-list flow-nodes", aria_label: "Nodes",
                    for (i, n) in d.nodes.iter().enumerate() {
                        li { key: "{i}", "{label_of(d, &n.id)}" }
                    }
                }
            }
            if !edges.is_empty() {
                ul { class: "plain-list flow-edges", aria_label: "Edges",
                    for (i, e) in edges.iter().enumerate() {
                        li { key: "{i}", "{e}" }
                    }
                }
            }
            if !d.notes.is_empty() {
                ul { class: "plain-list", aria_label: "Notes",
                    for (i, n) in d.notes.iter().enumerate() {
                        li { key: "{i}", "Note over {n.over.join(\", \")}: {n.text}" }
                    }
                }
            }
            h4 { "Source" }
            pre { class: "flow-source", tabindex: "0", aria_label: "Source of {doc.path}", "{text}" }
        }
    }
}
