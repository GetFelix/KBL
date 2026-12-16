//! The page: the shell (nav on the panel, the view on the background) and each view. The
//! look is the GetFelix design language's specimen-dark; every colour and size comes from
//! tokens.css, and no element carries a style attribute.

mod actions;
mod charts;
mod dialogs;
mod home;
mod inbox;
mod metrics;
mod palette;
pub mod panel;
mod prices;
mod signin;
mod sources;
mod spend;
mod work;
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
    let view = *store.view.read();
    rsx! {
        document::Title { "KBL" }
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
            main { class: "page", id: "main",
                if matches!(view, View::Home | View::All | View::Blocked | View::Inbox) {
                    div { class: "writes",
                        if view != View::Home {
                            actions::BulkBar {}
                        }
                        actions::WriteLine {}
                    }
                }
                match view {
                    View::Home => rsx! { home::Home {} },
                    View::All | View::Blocked | View::Inbox => rsx! { work::Work {} },
                    View::Metrics => rsx! { metrics::Metrics {} },
                    View::Spend => rsx! { spend::SpendPage {} },
                    View::Prices => rsx! { prices::Prices {} },
                    View::Workers => rsx! { workers::Workers {} },
                    View::Sources => rsx! { sources::Sources {} },
                    v => rsx! { Later { view: v } },
                }
            }
            panel::Panel {}
            palette::Overlays {}
        }
        signin::SignInDialog {}
        dialogs::WriteDialogs {}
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
        View::Metrics | View::Spend | View::Prices | View::Workers | View::Sources => None,
    }
}

#[component]
fn Nav() -> Element {
    rsx! {
        nav { class: "nav", aria_label: "Main",
            div { class: "brand", i { aria_hidden: "true" } "KBL" }
            div { class: "nav-sec", "Work" }
            NavLink { view: View::Home }
            NavLink { view: View::All }
            NavLink { view: View::Inbox }
            NavLink { view: View::Blocked }
            div { class: "nav-sec", "Plan" }
            NavLink { view: View::Features }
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

/// The page's title, a sentence under it, and the connection on the right.
#[component]
pub fn Top(title: String, sub: String) -> Element {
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
        Conn::Stopped(_) => (Some("bad"), "Stopped".to_string()),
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
    let (title, body) = match conn {
        Conn::Refused(why) => ("This link cannot be followed", why),
        Conn::Stopped(why) => (
            "The log stopped",
            format!("{why}. Reloading the page tries again."),
        ),
        _ => (
            "Open KBL from a view link",
            format!(
                "A view link names the gateway, the room and a token: ?gateway={DEFAULT_GATEWAY}&room=…&token=…, as in docs/deploy.md. On desktop, put the whole link in KBL_LINK."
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

/// A view the port has not reached yet.
#[component]
fn Later(view: View) -> Element {
    rsx! {
        Top { title: view.label().to_string(), sub: "This view comes in a later part of the port.".to_string() }
        section { class: "surface later",
            p { class: "title", "Not here yet" }
            p { class: "note",
                "{view.label()} is still on the current KBL dashboard. Home is the first view in the new app; the list, the item panel and the rest follow part by part."
            }
        }
    }
}
