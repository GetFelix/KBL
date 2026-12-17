//! The page steps the renderer has no call for, from `dom.js`: moving the keyboard, typing into
//! the text box, reading a size or the system's theme.
//!
//! The web build imports `dom.js` as a module through wasm-bindgen, because the dashboard's
//! Content-Security-Policy (`script-src 'self' 'wasm-unsafe-eval'`) refuses `document::eval`,
//! which runs its text through `new Function`. Desktop and phones have no such policy and
//! evaluate the same file, calling the function by name and sending its arguments as data, so
//! there is one copy of each step and no code is ever built from a value.

#[cfg(feature = "web")]
mod imp {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(module = "/src/dom.js")]
    extern "C" {
        #[wasm_bindgen(js_name = focusId)]
        pub fn focus_id(id: &str, still: bool, tries: u32, gap: u32) -> js_sys::Promise;
        pub fn reveal(id: &str) -> js_sys::Promise;
        #[wasm_bindgen(js_name = focusForm)]
        pub fn focus_form(id: &str) -> js_sys::Promise;
        #[wasm_bindgen(js_name = typeInto)]
        pub fn type_into(start: u32, end: u32, text: &str);
        #[wasm_bindgen(js_name = insertText)]
        pub fn insert_text(text: &str);
        #[wasm_bindgen(js_name = editorHistory)]
        pub fn editor_history(cmd: &str, back: &str) -> bool;
        #[wasm_bindgen(js_name = goToLine)]
        pub fn go_to_line(at: u32, line: u32);
        #[wasm_bindgen(js_name = selectionStart)]
        pub fn selection_start(id: &str) -> u32;
        #[wasm_bindgen(js_name = boxSize)]
        pub fn box_size(id: &str) -> JsValue;
        #[wasm_bindgen(js_name = scrollBy)]
        pub fn scroll_by(id: &str, dx: f64, dy: f64);
        #[wasm_bindgen(js_name = clickId)]
        pub fn click_id(id: &str);
        #[wasm_bindgen(js_name = clearValue)]
        pub fn clear_value(id: &str);
        #[wasm_bindgen(js_name = selectText)]
        pub fn select_text(id: &str);
        #[wasm_bindgen(js_name = pressInboxAct)]
        pub fn press_inbox_act(item: &str, key: &str);
        #[wasm_bindgen(js_name = openFilters)]
        pub fn open_filters();
        #[wasm_bindgen(js_name = focusedDecisionAt)]
        pub fn focused_decision_at() -> JsValue;
        #[wasm_bindgen(js_name = copyText)]
        pub fn copy_text(text: &str);
        #[wasm_bindgen(js_name = prefersLight)]
        pub fn prefers_light() -> bool;
        #[wasm_bindgen(js_name = setTheme)]
        pub fn set_theme(key: &str);
        #[wasm_bindgen(js_name = setAccent)]
        pub fn set_accent(key: &str);
        #[wasm_bindgen(js_name = setTitle)]
        pub fn set_title(title: &str);
        #[wasm_bindgen(js_name = setDensity)]
        pub fn set_density(compact: bool);
        #[wasm_bindgen(js_name = openFold)]
        pub fn open_fold(id: &str);
        #[wasm_bindgen(js_name = focusStep)]
        pub fn focus_step(selector: &str, step: i32, edge: &str);
    }

    /// Waits for a step that answers a promise, and reads its answer as a bool.
    pub async fn settled(p: js_sys::Promise) -> bool {
        wasm_bindgen_futures::JsFuture::from(p)
            .await
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }
}

#[cfg(not(feature = "web"))]
mod imp {
    use dioxus::prelude::*;
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};
    use std::sync::LazyLock;

    /// `dom.js` as a script: the same functions, without the module's exports.
    static SOURCE: LazyLock<String> = LazyLock::new(|| {
        include_str!("dom.js")
            .replace("export function", "function")
            .replace("export async function", "async function")
    });

    /// Runs `name` from `dom.js`. The name is one of the file's own functions; the arguments go
    /// through the eval's channel as data, so no value is ever part of the script's text.
    fn run(name: &str, args: &[Value]) -> document::Eval {
        let eval = document::eval(&format!(
            "{}\nconst args = await dioxus.recv();\nreturn await {name}(...args);",
            *SOURCE
        ));
        let _ = eval.send(Value::Array(args.to_vec()));
        eval
    }

    /// Runs a step and does not wait for it.
    pub fn call(name: &str, args: &[Value]) {
        let _ = run(name, args);
    }

    /// Runs a step and reads its answer.
    pub async fn ask<T: DeserializeOwned>(name: &str, args: &[Value]) -> Option<T> {
        run(name, args).join::<T>().await.ok()
    }

    pub fn j<T: serde::Serialize>(v: T) -> Value {
        json!(v)
    }
}

#[cfg(not(feature = "web"))]
use imp::{ask, call, j};

/// Puts the keyboard on element `id` once it is drawn, looking again for up to 800 ms.
pub fn focus(id: &str) {
    #[cfg(feature = "web")]
    let _ = imp::focus_id(id, false, 20, 40);
    #[cfg(not(feature = "web"))]
    call("focusId", &[j(id), j(false), j(20), j(40)]);
}

/// As `focus`, without scrolling the element into view.
pub fn focus_still(id: &str) {
    #[cfg(feature = "web")]
    let _ = imp::focus_id(id, true, 20, 40);
    #[cfg(not(feature = "web"))]
    call("focusId", &[j(id), j(true), j(20), j(40)]);
}

/// As `focus`, for a section that waits on the tracker's read: looks for up to five seconds.
pub async fn focus_when_read(id: &str) {
    #[cfg(feature = "web")]
    imp::settled(imp::focus_id(id, false, 50, 100)).await;
    #[cfg(not(feature = "web"))]
    let _ = ask::<bool>("focusId", &[j(id), j(false), j(50), j(100)]).await;
}

/// Scrolls element `id` into view and focuses it, opening any fold that holds it.
pub fn reveal(id: &str) {
    #[cfg(feature = "web")]
    let _ = imp::reveal(id);
    #[cfg(not(feature = "web"))]
    call("reveal", &[j(id)]);
}

/// A form's control after a change, else the form's first control.
pub fn focus_form(id: &str) {
    #[cfg(feature = "web")]
    let _ = imp::focus_form(id);
    #[cfg(not(feature = "web"))]
    call("focusForm", &[j(id)]);
}

/// Replaces UTF-16 range `start..end` of the editor's text box through the browser's insert.
pub fn type_into(start: usize, end: usize, text: &str) {
    #[cfg(feature = "web")]
    imp::type_into(start as u32, end as u32, text);
    #[cfg(not(feature = "web"))]
    call("typeInto", &[j(start), j(end), j(text)]);
}

/// Types `text` at the caret.
pub fn insert_text(text: &str) {
    #[cfg(feature = "web")]
    imp::insert_text(text);
    #[cfg(not(feature = "web"))]
    call("insertText", &[j(text)]);
}

/// Undo (`undo`) or redo (`redo`) in the editor's text box, then the keyboard on `back`.
/// Answers whether the text changed.
pub async fn editor_history(cmd: &str, back: &str) -> bool {
    #[cfg(feature = "web")]
    return imp::editor_history(cmd, back);
    #[cfg(not(feature = "web"))]
    ask("editorHistory", &[j(cmd), j(back)])
        .await
        .unwrap_or(true)
}

/// The caret at UTF-16 offset `at` of the editor's text box, with `line` near the top.
pub fn go_to_line(at: usize, line: usize) {
    #[cfg(feature = "web")]
    imp::go_to_line(at as u32, line as u32);
    #[cfg(not(feature = "web"))]
    call("goToLine", &[j(at), j(line)]);
}

/// The UTF-16 offset of the caret in text box `id`.
pub async fn selection_start(id: &str) -> usize {
    #[cfg(feature = "web")]
    return imp::selection_start(id) as usize;
    #[cfg(not(feature = "web"))]
    ask("selectionStart", &[j(id)]).await.unwrap_or(0)
}

/// The visible width and height of element `id`.
pub async fn box_size(id: &str) -> Option<(f64, f64)> {
    #[cfg(feature = "web")]
    {
        let v = imp::box_size(id);
        let a = js_sys::Array::from(&v);
        if v.is_null() || a.length() != 2 {
            None
        } else {
            Some((a.get(0).as_f64()?, a.get(1).as_f64()?))
        }
    }
    #[cfg(not(feature = "web"))]
    ask::<Option<(f64, f64)>>("boxSize", &[j(id)])
        .await
        .flatten()
}

pub fn scroll_by(id: &str, dx: f64, dy: f64) {
    #[cfg(feature = "web")]
    imp::scroll_by(id, dx, dy);
    #[cfg(not(feature = "web"))]
    call("scrollBy", &[j(id), j(dx), j(dy)]);
}

pub fn click(id: &str) {
    #[cfg(feature = "web")]
    imp::click_id(id);
    #[cfg(not(feature = "web"))]
    call("clickId", &[j(id)]);
}

/// Empties a file input, so the same file can be opened again.
pub fn clear_value(id: &str) {
    #[cfg(feature = "web")]
    imp::clear_value(id);
    #[cfg(not(feature = "web"))]
    call("clearValue", &[j(id)]);
}

/// Selects the text of input `id`.
pub fn select_text(id: &str) {
    #[cfg(feature = "web")]
    imp::select_text(id);
    #[cfg(not(feature = "web"))]
    call("selectText", &[j(id)]);
}

/// Presses the action button `key` of the inbox row for `item`.
pub fn press_inbox_act(item: &str, key: &str) {
    #[cfg(feature = "web")]
    imp::press_inbox_act(item, key);
    #[cfg(not(feature = "web"))]
    call("pressInboxAct", &[j(item), j(key)]);
}

/// Opens the list's filters where they fold away, with the keyboard on the first.
pub fn open_filters() {
    #[cfg(feature = "web")]
    imp::open_filters();
    #[cfg(not(feature = "web"))]
    call("openFilters", &[]);
}

/// The story offset of the decision that holds the keyboard.
pub async fn focused_decision_at() -> Option<f64> {
    #[cfg(feature = "web")]
    return imp::focused_decision_at().as_f64();
    #[cfg(not(feature = "web"))]
    ask::<Option<f64>>("focusedDecisionAt", &[]).await.flatten()
}

pub fn copy_text(text: &str) {
    #[cfg(feature = "web")]
    imp::copy_text(text);
    #[cfg(not(feature = "web"))]
    call("copyText", &[j(text)]);
}

/// Whether the system asks for a light theme.
pub async fn prefers_light() -> bool {
    #[cfg(feature = "web")]
    return imp::prefers_light();
    #[cfg(not(feature = "web"))]
    ask("prefersLight", &[]).await.unwrap_or(false)
}

/// Sets `data-theme` on the root element, for the tokens.
pub fn set_theme(key: &str) {
    #[cfg(feature = "web")]
    imp::set_theme(key);
    #[cfg(not(feature = "web"))]
    call("setTheme", &[j(key)]);
}

/// Sets `data-accent` on the root element, for the tokens.
pub fn set_accent(key: &str) {
    #[cfg(feature = "web")]
    imp::set_accent(key);
    #[cfg(not(feature = "web"))]
    call("setAccent", &[j(key)]);
}

/// Sets `data-density` on the root element: compact, or the default when off.
pub fn set_density(compact: bool) {
    #[cfg(feature = "web")]
    imp::set_density(compact);
    #[cfg(not(feature = "web"))]
    call("setDensity", &[j(compact)]);
}

/// Opens the `<details>` fold `id`.
pub fn open_fold(id: &str) {
    #[cfg(feature = "web")]
    imp::open_fold(id);
    #[cfg(not(feature = "web"))]
    call("openFold", &[j(id)]);
}

/// Moves the focus `step` along what `selector` matches, or to its first or last with `edge`
/// ("first", "last" or "").
pub fn focus_step(selector: &str, step: i32, edge: &str) {
    #[cfg(feature = "web")]
    imp::focus_step(selector, step, edge);
    #[cfg(not(feature = "web"))]
    call("focusStep", &[j(selector), j(step), j(edge)]);
}

/// The window's title. `document::Title` sets it through eval on the web, which the policy refuses.
pub fn set_title(title: &str) {
    #[cfg(feature = "web")]
    imp::set_title(title);
    #[cfg(not(feature = "web"))]
    call("setTitle", &[j(title)]);
}

/// Has the browser ask before a reload or close loses the editor's changes, when they are too
/// large to keep as a draft. A kept draft comes back, so it needs no warning.
#[cfg(feature = "web")]
pub fn warn_before_leaving() {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::Closure;
    let Some(w) = web_sys::window() else {
        return;
    };
    let warn = Closure::<dyn Fn(web_sys::Event)>::new(|e: web_sys::Event| {
        if crate::app::unsaved_lost() {
            e.prevent_default();
        }
    });
    let _ = w.add_event_listener_with_callback("beforeunload", warn.as_ref().unchecked_ref());
    // The page lives as long as the tab, so the listener does too.
    warn.forget();
}

#[cfg(test)]
mod tests {
    /// Every function the Rust side names, for the web import or the native call, is exported
    /// from `dom.js`.
    #[test]
    fn every_step_is_exported_from_dom_js() {
        let js = include_str!("dom.js");
        let rs = include_str!("dom.rs");
        let mut names: Vec<&str> = Vec::new();
        for marker in [
            "js_name = ",
            "call(\"",
            "ask(\"",
            "ask::<bool>(\"",
            "ask::<Option<f64>>(\"",
            "ask::<Option<(f64, f64)>>(\"",
        ] {
            for part in rs.split(marker).skip(1) {
                let n = part
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .next()
                    .unwrap_or("");
                if !n.is_empty() {
                    names.push(n);
                }
            }
        }
        names.push("reveal");
        names.sort();
        names.dedup();
        assert!(names.len() >= 20, "{names:?}");
        for n in names {
            assert!(
                js.contains(&format!("export function {n}("))
                    || js.contains(&format!("export async function {n}(")),
                "{n} is not exported from dom.js"
            );
        }
    }

    /// The web build has no eval: no view calls it, so the page runs under a policy without
    /// `unsafe-eval`.
    #[test]
    fn no_view_calls_eval() {
        let mut dirs = vec![std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/ui"
        ))];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).expect("ui") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                let src = std::fs::read_to_string(&path).expect("read");
                assert!(
                    !src.contains("document::eval"),
                    "{path:?} calls document::eval; add a step to dom.js"
                );
                assert!(
                    !src.contains("document::Title"),
                    "{path:?} sets the title through eval; use dom::set_title"
                );
            }
        }
    }

    /// No view parses a string as HTML: an upstream title or a doc's text is always a text node.
    /// Dioxus sets text as text, so the only ways in are its raw HTML attribute and the DOM's own
    /// parsers, which neither the views nor dom.js use.
    #[test]
    fn no_view_parses_html() {
        let root = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
        let mut dirs = vec![root];
        let banned = [
            ["dangerous", "_inner_html"].concat(),
            ["inner", "HTML"].concat(),
            ["outer", "HTML"].concat(),
            ["insertAdjacent", "HTML"].concat(),
            ["DOM", "Parser"].concat(),
            ["createContextual", "Fragment"].concat(),
        ];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).expect("src") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                let src = std::fs::read_to_string(&path).expect("read");
                for b in &banned {
                    assert!(!src.contains(b.as_str()), "{path:?} uses {b}");
                }
            }
        }
    }
}
