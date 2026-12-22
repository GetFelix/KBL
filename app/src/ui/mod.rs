//! The page: the shell (nav on the panel, the view on the background) and each view. The
//! look is the GetFelix design language's specimen-dark; every colour and size comes from
//! tokens.css, and no element carries a style attribute.

mod actions;
mod api_form;
mod arch;
mod charts;
mod dialogs;
mod doc_editor;
mod feature_code;
mod feature_dialogs;
mod feature_docs;
mod feature_flows;
mod feature_forms;
mod feature_graph;
mod features;
mod home;
mod inbox;
mod markdown_view;
mod metrics;
mod model_form;
mod palette;
pub mod panel;
#[cfg(all(feature = "mobile", not(feature = "desktop")))]
pub mod phone;
mod prices;
mod signin;
mod sources;
mod spec_diff;
mod spec_margin;
mod spend;
mod tail;
mod triage;
mod work;
mod work_map;
mod workers;

use dioxus::prelude::*;

use crate::app::{self, Auth, Conn, Store};
use crate::follow::DEFAULT_GATEWAY;
use crate::logic::list::scope_counts;
use crate::logic::plural;
use crate::logic::views::{View, ViewSpec, encode_spec};
use crate::net;

const TOKENS: Asset = asset!("/assets/tokens.css");
const STYLES: Asset = asset!("/assets/kbl.css");
// A folder, so fonts.css finds the font files beside it.
const FONTS: Asset = asset!("/assets/fonts");

#[component]
pub fn App() -> Element {
    let store = use_hook(|| {
        let s = Store::new();
        app::start(s);
        app::follow_history(s);
        s
    });
    use_context_provider(|| store);
    // The viewer's queue in the tab's title, so it shows without opening the tab.
    let queued = {
        let viewer = {
            let _ = (store.auth.read(), store.tracker.read());
            app::signed_in(store)
        };
        store.snap.read().as_ref().map_or(0, |s| {
            crate::logic::inbox::inbox_for(&s.items, viewer.as_deref(), None).len()
        })
    };
    use_effect(use_reactive!(|queued| {
        crate::dom::set_title(&crate::logic::header::tab_title(queued));
    }));
    // With no theme in the link, the system's setting picks one; then the root element carries
    // it for the tokens.
    use_hook(move || {
        if crate::logic::theme::theme_param(&crate::net::opened_with()).is_none() {
            let mut theme = store.theme;
            spawn(async move {
                if crate::dom::prefers_light().await {
                    theme.set(crate::logic::theme::Theme::Light);
                }
            });
        }
    });
    // The browser warns before a reload or close loses the editor's changes.
    #[cfg(feature = "web")]
    use_hook(crate::dom::warn_before_leaving);
    let theme = store.theme.read().key();
    use_effect(use_reactive!(|theme| {
        crate::dom::set_theme(theme);
    }));
    let accent = store.accent.read().key();
    use_effect(use_reactive!(|accent| {
        crate::dom::set_accent(accent);
    }));
    let compact = *store.compact.read();
    use_effect(use_reactive!(|compact| {
        crate::dom::set_density(compact);
    }));
    let view = *store.view.read();
    rsx! {
        document::Stylesheet { href: "{FONTS}/fonts.css" }
        document::Stylesheet { href: TOKENS }
        document::Stylesheet { href: STYLES }
        div {
            class: "shell",
            // A third column holds the open item on a wide window.
            "data-panel": if store.open.read().is_some() { Some("") } else { None },
            tabindex: "-1",
            // The page's keys: the shell holds the focus when nothing else does.
            onmounted: move |e| async move {
                let _ = e.data().set_focus(true).await;
            },
            onkeydown: move |e| palette::on_key(store, e),
            Nav {}
            main { class: "page",
                if matches!(view, View::Home | View::All | View::Blocked | View::Inbox) {
                    div { class: "writes",
                        if view != View::Home {
                            actions::BulkBar {}
                        }
                        actions::WriteLine {}
                    }
                }
                ProjectUnavailable {}
                HeaderLines {}
                match view {
                    View::Home => rsx! { home::Home {} },
                    View::All | View::Blocked | View::Inbox => rsx! { work::Work {} },
                    View::Metrics => rsx! { metrics::Metrics {} },
                    View::Spend => rsx! { spend::SpendPage {} },
                    View::Prices => rsx! { prices::Prices {} },
                    View::Workers => rsx! { workers::Workers {} },
                    View::Sources => rsx! { sources::Sources {} },
                    View::Features => rsx! { features::Features {} },
                    View::Map => rsx! { work_map::Map {} },
                    View::Arch => rsx! { arch::ArchMap {} },
                }
                if view != View::Home {
                    FlowFooter {}
                }
            }
            panel::Panel {}
            palette::Overlays {}
        }
        signin::SignInDialog {}
        dialogs::WriteDialogs {}
        LeaveEditor {}
    }
}

/// Asks before a way out of the editor loses its changes. Keep editing has the focus, as in the
/// other dialogs that lose something.
#[component]
fn LeaveEditor() -> Element {
    let store: Store = use_context();
    let mut leave = store.leave;
    let Some(ask) = leave() else {
        return rsx! {};
    };
    let mut close = move || leave.set(None);
    rsx! {
        div { class: "scrim", onclick: move |_| close() }
        div {
            class: "dialog surface",
            role: "alertdialog",
            "aria-modal": "true",
            "aria-labelledby": "leave-editor-title",
            "aria-describedby": "leave-editor-why",
            onkeydown: move |e: KeyboardEvent| {
                if e.key() == Key::Escape {
                    e.stop_propagation();
                    close();
                }
            },
            h2 { id: "leave-editor-title", class: "title", "Leave the editor?" }
            p { id: "leave-editor-why", class: "note", "{ask.why}" }
            div { class: "btns end",
                button {
                    class: "btn danger",
                    r#type: "button",
                    onclick: move |_| {
                        let go = ask.go.clone();
                        close();
                        go();
                    },
                    "Leave"
                }
                button {
                    class: "btn",
                    r#type: "button",
                    onmounted: move |e| async move {
                        let _ = e.data().set_focus(true).await;
                    },
                    onclick: move |_| close(),
                    "Keep editing"
                }
            }
        }
    }
}

/// Counts beside the nav's views, from the same rows the views list: the roots, and the
/// sub-tasks under them as "+N".
fn nav_count(store: Store, v: View) -> Option<(usize, usize)> {
    let snap = store.snap.read();
    let s = snap.as_ref()?;
    let filters = Default::default();
    match v {
        View::Home => None,
        View::All | View::Blocked => {
            let mut shown = crate::logic::list::Shown::new(&s.items, v, &filters);
            shown.blocked = &s.blocked;
            shown.child_cards = *store.child_cards.read();
            Some(scope_counts(&shown))
        }
        View::Inbox => Some((
            crate::logic::inbox::inbox_for(
                &s.items,
                app::Look::read(store).viewer.as_deref(),
                None,
            )
            .len(),
            0,
        )),
        View::Features => Some((s.feature_count as usize, 0)),
        View::Map
        | View::Arch
        | View::Metrics
        | View::Spend
        | View::Prices
        | View::Workers
        | View::Sources => None,
    }
}

#[component]
fn Nav() -> Element {
    rsx! {
        nav { class: "nav", aria_label: "Main",
            div { class: "brand", i { aria_hidden: "true" } "KBL" }
            Projects {}
            div { class: "nav-sec", "Work" }
            NavLink { view: View::Home }
            NavLink { view: View::All }
            NavLink { view: View::Inbox }
            NavLink { view: View::Blocked }
            NavLink { view: View::Map }
            div { class: "nav-sec", "Plan" }
            NavLink { view: View::Features }
            NavLink { view: View::Arch }
            div { class: "nav-sec", "Team" }
            NavLink { view: View::Metrics }
            NavLink { view: View::Spend }
            NavLink { view: View::Prices }
            NavLink { view: View::Workers }
            div { class: "nav-sec", "Settings" }
            NavLink { view: View::Sources }
            palette::SavedNav {}
        }
    }
}

#[component]
fn NavLink(view: View) -> Element {
    let store: Store = use_context();
    // A saved view's link is marked instead when it is the one showing.
    let current = *store.view.read() == view
        && !store.saved.read().iter().any(|s| {
            crate::logic::views::same_view(
                &store.spec.read(),
                &crate::logic::views::decode_spec(&s.search),
            )
        });
    let search = encode_spec(
        &net::current_search(),
        &ViewSpec {
            view,
            ..ViewSpec::default()
        },
    );
    let href = if search.is_empty() {
        "./".to_string()
    } else {
        format!("?{search}")
    };
    let count = nav_count(store, view);
    rsx! {
        a {
            href,
            "aria-current": if current { Some("page") } else { None },
            onclick: move |e: MouseEvent| {
                // A modified click opens the view's own address in a new tab, as a link does.
                let m = e.modifiers();
                if m.ctrl() || m.meta() || m.shift() {
                    return;
                }
                e.prevent_default();
                app::open_view(store, view);
            },
            span { "{view.label()}" }
            if let Some((n, kids)) = count {
                span { class: "count",
                    "{n}"
                    if kids > 0 {
                        span { class: "sub-count", title: "{plural(kids, \"sub-task\", \"sub-tasks\")} besides", " +{kids}" }
                    }
                }
            }
        }
    }
}

/// The projects the log has work in, each a link that keeps the view and changes only the
/// scope. Closed, it is one row naming the scope, so a team with many projects does not push
/// the views off the screen.
#[component]
fn Projects() -> Element {
    let store: Store = use_context();
    let mut open = use_signal(|| false);
    let (list, _) = app::projects(store);
    let current = store.project.read().clone();
    if list.is_empty() && current.is_none() {
        return rsx! {};
    }
    let label = crate::logic::projects::scope_label(&list, current.as_deref());
    let entries: Vec<(Option<String>, String, usize)> =
        std::iter::once((None, "All projects".to_string(), 0))
            .chain(list.into_iter().map(|e| (Some(e.key), e.label, e.open)))
            .collect();
    rsx! {
        details { class: "projects", open: *open.read(),
            summary {
                onclick: move |e: MouseEvent| {
                    e.prevent_default();
                    let was = *open.peek();
                    open.set(!was);
                },
                span { class: "projects-k", "Project" }
                span { class: "projects-v", "{label}" }
            }
            ul { class: "project-list", aria_label: "Projects",
                for (key , name , n) in entries {
                    ProjectLink { key: "{key.clone().unwrap_or_default()}", project: key.clone(), label: name, open: n, current: key == current, shut: open }
                }
            }
        }
    }
}

#[component]
fn ProjectLink(
    project: Option<String>,
    label: String,
    open: usize,
    current: bool,
    shut: Signal<bool>,
) -> Element {
    let store: Store = use_context();
    let search = crate::logic::projects::project_to_search(
        &crate::logic::views::encode_item(&net::current_search(), *store.view.read(), None),
        project.as_deref(),
    );
    let href = if search.is_empty() {
        "./".to_string()
    } else {
        format!("?{search}")
    };
    rsx! {
        li {
            a {
                href,
                "data-project": "{project.clone().unwrap_or_default()}",
                "aria-current": current.then_some("true"),
                onclick: move |e: MouseEvent| {
                    let m = e.modifiers();
                    if m.ctrl() || m.meta() || m.shift() {
                        return;
                    }
                    e.prevent_default();
                    shut.set(false);
                    app::show_project(store, project.clone());
                },
                span { "{label}" }
                if open > 0 {
                    span { class: "count", "{open}" }
                }
            }
        }
    }
}

/// What every view says at the top, as the TypeScript page's header did: a red default branch,
/// a full review queue with agents paused, and where the work comes from. Each line is a status,
/// so a screen reader hears it when it appears.
#[component]
fn HeaderLines() -> Element {
    let store: Store = use_context();
    let snap = store.snap.read().clone();
    let Some(s) = snap else {
        return rsx! {};
    };
    let signed_in = {
        let _ = (store.auth.read(), store.tracker.read());
        app::signed_in(store).is_some()
    };
    let limit = *store.review_limit.read();
    let full = signed_in
        .then(|| crate::logic::header::review_full(&s.review_load, limit))
        .flatten();
    let stopped = crate::logic::header::line_stopped(&s.lines);
    let red = crate::logic::header::main_line(&s.mains, &s.lines);
    let chip = crate::logic::header::sources_chip(&s.sources);
    let lines = crate::logic::header::source_lines(&s.sources);
    let stalled = !s.sources.stalled.is_empty();
    if full.is_none() && red.is_none() && stopped.is_none() && chip.is_none() {
        return rsx! {};
    }
    rsx! {
        div { class: "header-lines",
            if let Some(l) = stopped {
                p { class: "header-line", "data-tone": "bad", role: "status",
                    span { class: "status-icon", aria_hidden: "true", "\u{25a0}" }
                    " {l}"
                }
            }
            if let Some(r) = red {
                p { class: "header-line", "data-tone": "bad", role: "status",
                    span { class: "status-icon", aria_hidden: "true", "\u{25a0}" }
                    " {r}"
                }
            }
            if let Some(f) = full {
                p { class: "header-line", "data-tone": "warn", role: "status",
                    span { class: "status-icon", aria_hidden: "true", "\u{25b2}" }
                    " {f}"
                }
            }
            if let Some(c) = chip {
                details { class: "sources-chip", "data-stalled": stalled.then_some(""),
                    summary { class: "chip", "{c}" }
                    ul { class: "sources-list",
                        for l in lines {
                            li { "{l}" }
                        }
                        li {
                            button {
                                r#type: "button",
                                class: "btn small",
                                onclick: move |_| app::open_view(store, View::Sources),
                                "Manage sources"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The stage slowest to move and why, under every view but Home, which says it beside its flow
/// strip. While review is full the agents are paused, and the line says so.
#[component]
fn FlowFooter() -> Element {
    let store: Store = use_context();
    let snap = store.snap.read().clone();
    let Some(s) = snap.filter(|s| !s.items.is_empty()) else {
        return rsx! {};
    };
    let now = *store.now.read();
    let paused = {
        let _ = (store.auth.read(), store.tracker.read());
        app::signed_in(store).is_some()
    } && crate::logic::header::review_full(&s.review_load, *store.review_limit.read())
        .is_some();
    let base = crate::logic::metrics::baselines(&s.stage_times);
    let text = crate::logic::metrics::binding_stage(&s.items, now, &base, paused);
    if text.is_empty() {
        return rsx! {};
    }
    rsx! {
        footer { class: "flow-footer note", "{text}" }
    }
}

/// A link to a project the log does not have: said, and nothing else shown, rather than every
/// project's work.
#[component]
fn ProjectUnavailable() -> Element {
    let store: Store = use_context();
    let (_, known) = app::projects(store);
    if known {
        return rsx! {};
    }
    let p = store.project.read().clone().unwrap_or_default();
    rsx! {
        p { class: "project-unavailable", role: "status",
            span { "Project unavailable: {p} has no work in this team's log." }
            button { class: "btn small", r#type: "button", onclick: move |_| app::show_project(store, None), "Show all projects" }
        }
    }
}

/// The page's title, a sentence under it, and the connection on the right. Under a project the
/// scope leads the title, so whoever reads the page knows whose work it is.
#[component]
pub fn Top(title: String, sub: String) -> Element {
    let store: Store = use_context();
    let scoped = store.project.read().clone();
    let title = match scoped {
        None => title,
        Some(p) => {
            let (list, _) = app::projects(store);
            format!(
                "{} / {title}",
                crate::logic::projects::scope_label(&list, Some(&p))
            )
        }
    };
    rsx! {
        div { class: "top",
            div {
                h1 { "{title}" }
                p { class: "sub", "{sub}" }
            }
            div { class: "chips",
                ConnChips {}
                signin::Account {}
            }
        }
    }
}

#[component]
fn ConnChips() -> Element {
    let store: Store = use_context();
    let host = store.host.read().clone();
    let (tone, words) = match &*store.conn.read() {
        Conn::Live => (Some("ok"), "Live".to_string()),
        Conn::Fixture => (None, "Built-in log".to_string()),
        Conn::Loading { records } => (
            None,
            format!(
                "Loading, {} read",
                plural(*records as usize, "record", "records")
            ),
        ),
        Conn::Retrying { secs, .. } => (Some("watch"), format!("Reconnecting in {secs}s")),
        Conn::Stopped { .. } => (Some("bad"), "Stopped".to_string()),
        Conn::Setup | Conn::SignIn | Conn::Refused(_) => (None, "Not connected".to_string()),
    };
    rsx! {
        span { class: "chips", role: "status",
            span { class: "chip", "data-tone": tone,
                if tone.is_some() {
                    span { class: "pip", aria_hidden: "true" }
                }
                "{words}"
            }
            if !host.is_empty() && host != "built-in log" {
                span { class: "chip mono", "{host}" }
            }
        }
    }
}

/// What the page shows instead of a view when there is no log to show.
#[component]
pub fn NoLog(conn: Conn) -> Element {
    let store: Store = use_context();
    let signed_in = matches!(*store.auth.read(), Auth::SignedIn { .. });
    if conn == Conn::SignIn && !signed_in {
        return rsx! { signin::SignInScreen {} };
    }
    if let Conn::Stopped { why, code } = &conn {
        let plain = crate::follow::stop_text(code);
        let advice = crate::follow::stop_advice(code);
        return rsx! {
            section { class: "surface later", role: "alert",
                p { class: "title", "The log stopped" }
                p { class: "note", "{plain.unwrap_or(why)}" }
                if plain.is_some() {
                    p { class: "note muted", "data-stop-detail": "", "{why}" }
                }
                if let Some(advice) = advice {
                    p { class: "note", "{advice}" }
                    if cfg!(feature = "web") {
                        div { class: "btns",
                            button {
                                class: "btn",
                                r#type: "button",
                                onclick: |_| {
                                    #[cfg(feature = "web")]
                                    net::reload();
                                },
                                "Reload"
                            }
                        }
                    }
                } else {
                    p { class: "note", "Reloading the page tries again." }
                }
            }
        };
    }
    let (title, body) = match conn {
        Conn::Refused(why) => ("This link cannot be followed", why),
        _ => (
            "Open KBL from a view link",
            format!(
                "A view link names the gateway, the room and a token: ?gateway={DEFAULT_GATEWAY}&room=…&token=…, as in docs/deploy.md. On desktop, put the whole link in KBL_LINK; on a phone, open it as kbl://open?gateway=…&room=…&token=…."
            ),
        ),
    };
    rsx! {
        section { class: "surface later",
            p { class: "title", "{title}" }
            p { class: "note", "{body}" }
        }
    }
}
