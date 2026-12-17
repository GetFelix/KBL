//! The phone app's root: the board its link names, and the question a `kbl://open` link asks
//! before the app opens another board (docs/design/native-sign-in.md).

use dioxus::prelude::*;

use crate::logic::app_sign_in::{OPEN_LINK, OpenLink, read_open_link};
use crate::net;

/// How often the root looks for an open link the system handed the app.
const LOOK_MS: u32 = 500;

#[component]
pub fn Root() -> Element {
    // A new board is a new page: the key changes, so the old page and its tasks end.
    let mut board = use_signal(|| 0u64);
    let mut asking = use_signal(|| None::<OpenLink>);
    use_hook(move || {
        spawn(async move {
            loop {
                if asking.peek().is_none() {
                    while let Some(url) = crate::phone::take(OPEN_LINK) {
                        match read_open_link(&url) {
                            // The board already open needs no question.
                            Some(o) if o.query == crate::phone::link() => {}
                            Some(o) => {
                                asking.set(Some(o));
                                break;
                            }
                            None => {}
                        }
                    }
                }
                net::sleep(LOOK_MS).await;
            }
        });
    });
    let mut open = move |o: OpenLink| {
        crate::app::forget_board();
        crate::phone::set_link(&o.query);
        asking.set(None);
        board += 1;
    };
    rsx! {
        for b in [board()] {
            super::App { key: "{b}" }
        }
        if let Some(o) = asking() {
            OpenBoard {
                link: o.clone(),
                on_open: move |_| open(o.clone()),
                on_close: move |_| asking.set(None),
            }
        }
    }
}

/// Opening a link changes the tracker the person signs in to and the gateway the board comes
/// from, so the app names both and asks first: a link from a page they did not mean to follow
/// opens nothing.
#[component]
fn OpenBoard(link: OpenLink, on_open: EventHandler<()>, on_close: EventHandler<()>) -> Element {
    let tracker = link.tracker.clone().unwrap_or_else(|| "None".into());
    let gateway = link
        .gateway
        .clone()
        .unwrap_or_else(|| "The default gateway".into());
    let room = link.room.clone().unwrap_or_else(|| "None".into());
    let had = !crate::phone::link().is_empty();
    rsx! {
        div { class: "scrim", onclick: move |_| on_close.call(()) }
        div {
            class: "dialog surface",
            role: "dialog",
            "aria-modal": "true",
            "aria-labelledby": "open-board-title",
            "aria-describedby": "open-board-note",
            onkeydown: move |e: KeyboardEvent| {
                if e.key() == Key::Escape {
                    on_close.call(());
                }
            },
            h2 { id: "open-board-title", class: "title", "Open this board?" }
            dl { class: "fields",
                dt { "Tracker" }
                dd { class: "mono", "{tracker}" }
                dt { "Gateway" }
                dd { class: "mono", "{gateway}" }
                dt { "Room" }
                dd { class: "mono", "{room}" }
            }
            p { id: "open-board-note", class: "muted",
                if had {
                    "A link asks KBL to open this board in place of the one it shows now. Open it only if you meant to follow the link. KBL keeps it for the next time it starts."
                } else {
                    "A link asks KBL to open this board. Open it only if you meant to follow the link. KBL keeps it for the next time it starts."
                }
            }
            div { class: "btns end",
                button { class: "btn ghost", r#type: "button", onclick: move |_| on_close.call(()), "Not now" }
                button { class: "btn primary", r#type: "button", onclick: move |_| on_open.call(()), "Open board" }
            }
        }
    }
}
