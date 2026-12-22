//! Home's live tail: the last things recorded across items, newest first. It holds still
//! while the pointer or the focus is on it, and announces new lines only while it moves.

use std::cell::RefCell;
use std::rc::Rc;

use dioxus::prelude::*;
use kbl_wasm::TAIL_LINES;

use crate::app::{self, Conn, Store};
use crate::logic::plain::plain;
use crate::logic::tail::{TailLine, shown, tail};

#[component]
pub fn Tail() -> Element {
    let store: Store = use_context();
    let mut hovered = use_signal(|| false);
    let mut focused = use_signal(|| false);
    let held = use_hook(|| Rc::new(RefCell::new(None::<Vec<TailLine>>)));
    let live = store
        .snap
        .read()
        .as_ref()
        .map(|s| tail(&s.tail, &s.items, &s.features, TAIL_LINES))
        .unwrap_or_default();
    let paused = hovered() || focused();
    let lines = shown(&mut held.borrow_mut(), live, paused);
    // While the history loads, its lines are not news.
    let announce = !paused && matches!(*store.conn.read(), Conn::Live | Conn::Fixture);
    rsx! {
        section {
            class: "surface span-12",
            aria_labelledby: "home-tail-title",
            onmouseenter: move |_| hovered.set(true),
            onmouseleave: move |_| hovered.set(false),
            onfocusin: move |_| focused.set(true),
            onfocusout: move |_| focused.set(false),
            div { class: "row head",
                div {
                    p { class: "title", id: "home-tail-title", "Recent activity" }
                    p { class: "note", "From the log, newest first. Holds still while you point at it or focus it." }
                }
                if paused {
                    span { class: "chip", "Paused" }
                }
            }
            if lines.is_empty() {
                p { class: "empty", "Nothing has been recorded yet." }
            }
            // Always there, so a screen reader is already listening when the first line comes.
            ol {
                class: "tail-list",
                "aria-live": if announce { "polite" } else { "off" },
                "aria-relevant": "additions",
                for l in lines {
                    li { key: "{l.offset}",
                        span { class: "tail-time", "{l.time}" }
                        " {plain(&l.actor)} {l.verb} "
                        if l.feature {
                            a {
                                class: "link",
                                href: super::features::feature_href(Some(&l.item)),
                                onclick: {
                                    let id = l.item.clone();
                                    move |e: MouseEvent| super::features::go(store, &e, Some(id.clone()))
                                },
                                "{l.reference} {plain(&l.title)}"
                            }
                        } else {
                            button {
                                class: "link",
                                r#type: "button",
                                onclick: {
                                    let id = l.item.clone();
                                    move |_| app::open_item(store, Some(id.clone()))
                                },
                                "{plain(&l.reference)} {plain(&l.title)}"
                            }
                        }
                    }
                }
            }
        }
    }
}
