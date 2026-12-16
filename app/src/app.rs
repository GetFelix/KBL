//! The app's state and the one task that feeds it: the log, followed from a gateway, or the
//! built-in fixture. Components read the signals here and nothing else.

use std::collections::BTreeMap;
use std::rc::Rc;

use dioxus::prelude::*;

use crate::board::{Board, Snapshot};
use crate::follow::{
    Backoff, DEFAULT_GATEWAY, Follow, GatewayMessage, Joined, gateway_host, join, join_fatal,
};
use crate::logic::inbox::{Waiting, track_waiting};
use crate::logic::views::{View, decode_view, parse_query, write_query};
use crate::net::{self, Incoming};
use crate::session::{self, GatewaySession, Pick};

/// Where the log stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Conn {
    /// The link named no gateway session.
    Setup,
    /// The link named a gateway the app will not send a token to.
    Refused(String),
    /// Reading the log; `records` have reached the fold.
    Loading {
        records: u64,
    },
    Live,
    /// Lost the connection; trying again in `secs`.
    Retrying {
        secs: u32,
        why: String,
    },
    /// A stop a retry cannot fix.
    Stopped(String),
    /// The built-in log, read at a pinned time.
    #[cfg_attr(not(feature = "fixture"), allow(dead_code))]
    Fixture,
}

/// Everything the page draws from. All fields are signals, so the struct is `Copy`.
#[derive(Clone, Copy)]
pub struct Store {
    pub snap: Signal<Option<Rc<Snapshot>>>,
    pub conn: Signal<Conn>,
    /// The page's clock, moved on every 30 s so ages stay true without a new record.
    pub now: Signal<f64>,
    pub view: Signal<View>,
    /// The gateway's host, shown beside the connection state.
    pub host: Signal<String>,
    pub waiting: Signal<BTreeMap<String, Waiting>>,
}

impl Store {
    pub fn new() -> Self {
        let search = net::opened_with();
        Store {
            snap: Signal::new(None),
            conn: Signal::new(Conn::Setup),
            now: Signal::new(net::now_ms()),
            view: Signal::new(decode_view(&search)),
            host: Signal::new(String::new()),
            waiting: Signal::new(BTreeMap::new()),
        }
    }

    fn publish(mut self, board: &Board, now: f64) {
        let snap = board.snapshot(now);
        let at = snap.head.map_or(0.0, |h| h as f64);
        let next = track_waiting(&self.waiting.peek(), &snap.items, at);
        self.waiting.set(next);
        self.snap.set(Some(Rc::new(snap)));
    }
}

/// Starts the source. Call once, from the root component. A build with the `fixture` feature
/// shows its built-in log when the link names no gateway session.
pub fn start(store: Store) {
    let search = net::opened_with();
    let mut q = parse_query(&search);
    let pick = session::pick_session(&q, session::load());
    // The token never stays in the address, where it would be shared with the link.
    if q.iter().any(|(k, _)| k == "token") {
        q.retain(|(k, _)| k != "token");
        net::set_address(&write_query(&q), false);
    }
    let stream = q
        .iter()
        .find(|(k, _)| k == "stream")
        .map_or("events".to_string(), |(_, v)| v.clone());
    let mut conn = store.conn;
    match pick {
        #[cfg(feature = "fixture")]
        Pick::None => {
            spawn(fixture(store));
        }
        #[cfg(not(feature = "fixture"))]
        Pick::None => conn.set(Conn::Setup),
        Pick::Refused(why) => conn.set(Conn::Refused(why)),
        Pick::Session { session, fresh } => {
            if fresh {
                session::save(&session);
            }
            spawn(follow_live(session, stream, store));
            spawn(tick(store));
        }
    }
}

#[cfg(feature = "fixture")]
async fn fixture(mut store: Store) {
    let f = crate::fixture::Fixture::home();
    let mut board = Board::new();
    for (offset, r) in f.records.iter().enumerate() {
        let _ = board.apply(offset as u64, r);
    }
    store.now.set(f.now_ms);
    store.host.set("built-in log".into());
    store.conn.set(Conn::Fixture);
    store.publish(&board, f.now_ms);
}

/// Moves the page's clock on, so "waiting 3h" becomes "waiting 4h" with no new record.
async fn tick(mut store: Store) {
    loop {
        net::sleep(30_000).await;
        store.now.set(net::now_ms());
    }
}

enum Outcome {
    /// Try again from the cursor, after the backoff; `live` resets the backoff.
    Retry {
        why: String,
        live: bool,
    },
    Stop(String),
}

async fn follow_live(s: GatewaySession, stream: String, mut store: Store) {
    let url = s
        .gateway
        .clone()
        .unwrap_or_else(|| DEFAULT_GATEWAY.to_string());
    store.host.set(gateway_host(&url).to_string());
    let mut board = Board::new();
    let mut cursor = 0;
    let mut backoff = Backoff::default();
    loop {
        store.conn.set(Conn::Loading { records: cursor });
        match connect(&url, &s, &stream, &mut board, &mut cursor, store).await {
            Outcome::Stop(why) => {
                store.conn.set(Conn::Stopped(why));
                return;
            }
            Outcome::Retry { why, live } => {
                if live {
                    backoff = Backoff::default();
                }
                store.conn.set(Conn::Retrying {
                    secs: backoff.0.div_ceil(1000),
                    why,
                });
                net::sleep(backoff.0).await;
                backoff = backoff.next();
            }
        }
    }
}

/// While the history loads, the page redraws at most this often.
const LOADING_DRAW_MS: f64 = 500.0;

async fn connect(
    url: &str,
    s: &GatewaySession,
    stream: &str,
    board: &mut Board,
    cursor: &mut u64,
    mut store: Store,
) -> Outcome {
    let mut socket = match net::open(url).await {
        Ok(socket) => socket,
        Err(why) => return Outcome::Retry { why, live: false },
    };
    socket.send(join(&s.room, &s.token).to_string());
    let first = match socket.next().await {
        Incoming::Text(t) => GatewayMessage::parse(&t),
        Incoming::Closed => {
            return Outcome::Retry {
                why: "the gateway closed the connection".into(),
                live: false,
            };
        }
    };
    if let Joined::No { code, message } = Joined::of(&first) {
        socket.close();
        let why = format!(
            "The gateway refused the room: {code}{}",
            if message.is_empty() {
                String::new()
            } else {
                format!(", {message}")
            }
        );
        return if join_fatal(&code) {
            Outcome::Stop(why)
        } else {
            Outcome::Retry { why, live: false }
        };
    }
    let mut follow = Follow::new(stream, *cursor);
    for frame in follow.start() {
        socket.send(frame.to_string());
    }
    let mut live = false;
    let mut drawn = 0.0;
    loop {
        let text = match socket.next().await {
            Incoming::Text(t) => t,
            Incoming::Closed => {
                *cursor = follow.closed().unwrap_or(follow.cursor());
                return Outcome::Retry {
                    why: "the connection closed".into(),
                    live,
                };
            }
        };
        let step = follow.on_message(&GatewayMessage::parse(&text), board);
        for frame in step.send {
            socket.send(frame.to_string());
        }
        *cursor = follow.cursor();
        if step.live {
            live = true;
            store.conn.set(Conn::Live);
            store.publish(board, net::now_ms());
        } else if step.applied {
            let now = net::now_ms();
            if live {
                store.publish(board, now);
            } else if now - drawn >= LOADING_DRAW_MS {
                drawn = now;
                store.conn.set(Conn::Loading { records: *cursor });
                store.publish(board, now);
            }
        }
        match step.end {
            None => {}
            Some(Ok(c)) => {
                socket.close();
                *cursor = c;
                return Outcome::Retry {
                    why: "the gateway could not read the log just now".into(),
                    live,
                };
            }
            Some(Err(e)) => {
                socket.close();
                return Outcome::Stop(e.message);
            }
        }
    }
}

/// Opens a view: draws it and puts it in the address, so a reload or a shared link opens it too.
pub fn open_view(mut store: Store, v: View) {
    if *store.view.peek() == v {
        return;
    }
    store.view.set(v);
    let search = net::current_search();
    net::set_address(&crate::logic::views::encode_view(&search, v), true);
}

/// Opens the view an address search names, such as a count's `stage=ready`, and keeps it in
/// the address so the link can be shared.
pub fn open_search(mut store: Store, search: &str) {
    store.view.set(crate::logic::views::decode_view(search));
    net::set_address(search, true);
}

/// Back and forward in the browser move between views.
pub fn follow_history(mut store: Store) {
    let mut rx = net::on_history();
    spawn(async move {
        use futures_util::StreamExt;
        while let Some(search) = rx.next().await {
            store.view.set(decode_view(&search));
        }
    });
}
