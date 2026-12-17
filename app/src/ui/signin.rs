//! Signing in to the tracker: the account chip at the top of each view, the sign-in dialog, and
//! the sign-in screen the page shows when the tracker offers single sign-on and nobody is
//! signed in. From `signInDialog` in the TypeScript page's `write-dialogs.ts`.

use dioxus::prelude::*;

use crate::app::{self, Auth, Store};
#[cfg(not(feature = "native"))]
use crate::logic::signin::login_url;
use crate::net;

/// Who is signed in, with Sign out; or Sign in, where this build can reach a tracker.
#[component]
pub fn Account() -> Element {
    let mut store: Store = use_context();
    let auth = store.auth.read().clone();
    let can = app::tracker_reachable() || store.offer.read().is_some();
    match auth {
        Auth::SignedIn { person, email } => {
            let who = if email.is_empty() {
                person.clone()
            } else {
                format!("{person}, {email}")
            };
            rsx! {
                span { class: "chip", title: "{who}", "Signed in as {person}" }
                button { class: "btn ghost", r#type: "button", onclick: move |_| app::sign_out(store), "Sign out" }
            }
        }
        Auth::Checking => rsx! {
            span { class: "chip", "Checking sign-in…" }
        },
        Auth::Refused(_) if can => rsx! {
            button {
                class: "btn",
                r#type: "button",
                "data-tone": "bad",
                onclick: move |_| store.sign_in_open.set(true),
                "Sign in again"
            }
        },
        _ if can => rsx! {
            button { class: "btn", r#type: "button", onclick: move |_| store.sign_in_open.set(true), "Sign in" }
        },
        _ => rsx! {},
    }
}

/// The providers' buttons and the paste field, shared by the dialog and the sign-in screen.
#[component]
fn SignInForm(on_done: EventHandler<()>) -> Element {
    let store: Store = use_context();
    let offer = store.offer.read().clone();
    let auth = store.auth.read().clone();
    let mut token = use_signal(String::new);
    let mut problem = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let reachable = app::tracker_reachable();
    let back = net::here();
    let error = (*store.sign_in_error.read())
        .map(|e| e.to_string())
        .or(match auth {
            Auth::Refused(r) => Some(r),
            _ => None,
        });
    let submit = move |e: FormEvent| {
        e.prevent_default();
        if *busy.peek() {
            return;
        }
        let t = token.peek().trim().to_string();
        if t.is_empty() {
            problem.set(Some("Paste your person token.".into()));
            return;
        }
        busy.set(true);
        spawn(async move {
            let p = app::sign_in_person(store, t).await;
            busy.set(false);
            if p.is_none() {
                token.set(String::new());
                on_done.call(());
            }
            problem.set(p);
        });
    };
    let invalid = problem.read().is_some();
    let paste = rsx! {
        form { class: "paste", onsubmit: submit,
            div { class: "field",
            label { r#for: "tracker-token", class: "field-label", "Person token" }
            input {
                id: "tracker-token",
                r#type: "password",
                autofocus: true,
                autocomplete: "off",
                spellcheck: "false",
                "aria-required": "true",
                "aria-invalid": if invalid { Some("true") } else { None },
                "aria-describedby": if invalid { "tracker-token-help tracker-token-error" } else { "tracker-token-help" },
                value: "{token}",
                oninput: move |e| token.set(e.value()),
            }
            }
            p { id: "tracker-token-help", class: "note",
                if cfg!(feature = "web") {
                    "Your own token from the tracker. Writes are made as you, with what the token allows. The page keeps it in this tab only and sends it only to its own /v1 routes."
                } else {
                    "Your own token from the tracker. Writes are made as you, with what the token allows. The app keeps it in memory only and sends it only to the tracker its link names."
                }
            }
            if let Some(p) = problem.read().as_ref() {
                p { id: "tracker-token-error", class: "field-error", role: "alert", "{p}" }
            }
            div { class: "btns",
                button {
                    class: "btn primary",
                    r#type: "submit",
                    "aria-disabled": if *busy.read() { Some("true") } else { None },
                    if *busy.read() { "Checking…" } else { "Sign in" }
                }
            }
        }
    };
    rsx! {
        if let Some(e) = error {
            p { class: "field-error", role: "alert", "{e}" }
        }
        match offer {
            Some(o) => rsx! {
                p { class: "note", "Sign in with your work account. Writes are made as you." }
                if !o.providers.is_empty() {
                    div { class: "btns",
                        for p in o.providers {
                            ProviderButton { key: "{p.name}", name: p.name.clone(), label: p.label.clone(), back: back.clone() }
                        }
                    }
                }
                if *store.sign_in_waiting.read() {
                    p { class: "note", role: "status",
                        "Finish signing in in your browser. KBL is waiting for it to come back."
                    }
                    div { class: "btns",
                        button { class: "btn ghost", r#type: "button", onclick: move |_| stop_waiting(), "Stop waiting" }
                    }
                }
                // Single sign-on puts the paste behind Advanced, or leaves it out when the
                // tracker does not allow it.
                if o.allow_token_paste {
                    details { class: "advanced",
                        summary { "Advanced: paste a person token" }
                        {paste}
                    }
                }
            },
            None if reachable => paste,
            None => rsx! {
                p { class: "note",
                    "This app has no tracker to sign in to. Add tracker=https://… to the link in KBL_LINK, or to the kbl://open link on a phone, beside the gateway and room."
                }
            },
        }
    }
}

/// A provider's sign-in. The web page goes to the tracker's login in this tab; the desktop and
/// phone apps open it in the system browser and wait for it to come back.
#[component]
fn ProviderButton(name: String, label: String, back: String) -> Element {
    #[cfg(feature = "native")]
    {
        let store: Store = use_context();
        let _ = back;
        let waiting = *store.sign_in_waiting.read();
        rsx! {
            button {
                class: "btn primary",
                r#type: "button",
                "aria-disabled": if waiting { Some("true") } else { None },
                onclick: move |_| app::sign_in_app(store, name.clone()),
                "Sign in with {label}"
            }
        }
    }
    #[cfg(not(feature = "native"))]
    rsx! {
        a { class: "btn primary", href: login_url(&name, &back), "Sign in with {label}" }
    }
}

/// Stops a desktop or phone sign-on's wait for the browser.
fn stop_waiting() {
    #[cfg(feature = "native")]
    app::cancel_sign_in_app();
}

/// The sign-in dialog, over the page.
#[component]
pub fn SignInDialog() -> Element {
    let mut store: Store = use_context();
    if !*store.sign_in_open.read() {
        return rsx! {};
    }
    let mut close = move || {
        stop_waiting();
        store.sign_in_open.set(false);
    };
    rsx! {
        div { class: "scrim", onclick: move |_| close() }
        div {
            class: "dialog surface",
            role: "dialog",
            "aria-modal": "true",
            "aria-labelledby": "sign-in-title",
            onkeydown: move |e: KeyboardEvent| {
                if e.key() == Key::Escape {
                    close();
                }
            },
            h2 { id: "sign-in-title", class: "title", "Sign in to the tracker" }
            SignInForm { on_done: move |_| close() }
            div { class: "btns end",
                button { class: "btn ghost", r#type: "button", onclick: move |_| close(), "Cancel" }
            }
        }
    }
}

/// The page with no view link where the tracker offers single sign-on and nobody is signed in.
#[component]
pub fn SignInScreen() -> Element {
    rsx! {
        section { class: "surface later",
            p { class: "title", "Sign in to KBL" }
            SignInForm { on_done: move |_| {} }
        }
    }
}
