//! Reads work.events from the start, then follows it, through felix-gateway's browser
//! protocol (docs/protocol.md in GetFelix/felix-gateway). The same steps as the TypeScript
//! page's follow.ts, written without a socket so every platform drives the same machine and
//! the tests drive it with plain messages.
//!
//! The order matters. Read until a page comes back empty, then subscribe from the offset after
//! the last record read. A record published between the two is in the log by the time the
//! subscribe registers, so the subscribe delivers it as history: nothing is missed and nothing
//! is read twice. The cursor drops any offset already applied, so a replayed event cannot
//! reach the fold.

use base64::Engine;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::board::{Board, Newer};

/// One message from the gateway, as much of it as the follow reads.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct GatewayMessage {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: Option<u64>,
    pub code: Option<String>,
    pub message: Option<String>,
    pub records: Vec<RawRecord>,
    pub next_offset: Option<u64>,
    pub offset: Option<u64>,
    pub payload: Option<String>,
    pub start_offset: Option<u64>,
    pub skipped_before: Option<u64>,
    pub features: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct RawRecord {
    pub offset: u64,
    pub payload: String,
}

impl GatewayMessage {
    /// A frame as text. Text that is not JSON reads as the gateway's `bad_frame` error.
    pub fn parse(text: &str) -> Self {
        serde_json::from_str(text).unwrap_or_else(|_| GatewayMessage {
            kind: "error".into(),
            code: Some("bad_frame".into()),
            message: Some("the gateway sent text that is not JSON".into()),
            ..Default::default()
        })
    }
}

/// The join frame: protocol 1 with the `read` feature, which lets the page read the log
/// without subscribing.
pub fn join(room: &str, token: &str) -> Value {
    json!({ "type": "join", "protocol": 1, "features": ["read"], "room": room, "token": token })
}

/// What the gateway answered to the join.
#[derive(Debug, PartialEq)]
pub enum Joined {
    Yes,
    /// Refused, with the gateway's code. `signed_out`, `forbidden` and `no_read` will not pass on a retry.
    No {
        code: String,
        message: String,
    },
}

impl Joined {
    pub fn of(m: &GatewayMessage) -> Self {
        if m.kind == "hello" && m.features.iter().any(|f| f == "read") {
            return Joined::Yes;
        }
        if m.kind == "error" {
            return Joined::No {
                code: m.code.clone().unwrap_or_else(|| "error".into()),
                message: m.message.clone().unwrap_or_default(),
            };
        }
        Joined::No {
            code: "no_read".into(),
            message: "the gateway did not grant the read feature".into(),
        }
    }
}

/// Codes a retry cannot fix: the log no longer holds the offset, or the request or sign-in is refused.
const FATAL: [&str; 6] = [
    "trimmed",
    "bad_request",
    "past_end",
    "forbidden",
    "signed_out",
    "bad_frame",
];

/// Whether a join refusal will pass on a retry.
pub fn join_fatal(code: &str) -> bool {
    matches!(code, "signed_out" | "forbidden" | "no_read")
}

/// What a person reads for a stop's code, ahead of the gateway's own words; `None` for a code
/// that says nothing more than the reason. The same words as the TypeScript page's `STOP_TEXT`.
pub fn stop_text(code: &str) -> Option<&'static str> {
    match code {
        "signed_out" => Some("Your session ended."),
        "forbidden" => Some("This link no longer gives access."),
        "newer_format" => Some("This page is older than the log."),
        _ => None,
    }
}

/// What fixes a stop, for the codes that say: a new link, or a reload for a newer page.
pub fn stop_advice(code: &str) -> Option<&'static str> {
    match code {
        "signed_out" | "forbidden" => {
            Some("A new sign-in link fixes a rejected or expired token. Reload once you have one.")
        }
        "newer_format" => {
            Some("The log has records newer than this page reads. Reload to get the current page.")
        }
        _ => None,
    }
}

/// A stop a retry cannot fix. `code` is the gateway's error code, or `newer_format`,
/// `bad_record` or `bad_subscribe`.
#[derive(Clone, Debug, PartialEq)]
pub struct FollowError {
    pub code: String,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Reading,
    Subscribing,
    Live,
}

/// What the caller does after a message.
#[derive(Debug, Default, PartialEq)]
pub struct Step {
    /// Frames to send, in order.
    pub send: Vec<Value>,
    /// Records reached the fold, so the page redraws.
    pub applied: bool,
    /// The history is folded and the subscription is live.
    pub live: bool,
    /// The follow is over: close the socket. `Ok` carries the cursor to reconnect from
    /// after a backoff; `Err` is a stop a retry cannot fix.
    pub end: Option<Result<u64, FollowError>>,
}

/// One follow over one connection. Make a new one, from the last cursor, for each reconnect.
pub struct Follow {
    stream: String,
    cursor: u64,
    next_id: u64,
    outstanding: u64,
    phase: Phase,
    last_event: Option<u64>,
    /// Records the fold did not read on this connection, counted and skipped.
    pub refused: u32,
    done: bool,
}

impl Follow {
    pub fn new(stream: &str, from: u64) -> Self {
        Follow {
            stream: stream.into(),
            cursor: from,
            next_id: 1,
            outstanding: 0,
            phase: Phase::Reading,
            last_event: None,
            refused: 0,
            done: false,
        }
    }

    /// The next offset wanted: where a reconnect starts.
    pub fn cursor(&self) -> u64 {
        self.cursor
    }

    /// The first frame: a read of the first page.
    pub fn start(&mut self) -> Vec<Value> {
        vec![self.read_page()]
    }

    /// The connection ended. Unless the follow already ended, the caller reconnects from the cursor.
    pub fn closed(&mut self) -> Option<u64> {
        (!std::mem::replace(&mut self.done, true)).then_some(self.cursor)
    }

    fn read_page(&mut self) -> Value {
        self.outstanding = self.next_id;
        self.next_id += 1;
        json!({ "type": "read", "stream": self.stream, "from": self.cursor, "id": self.outstanding })
    }

    // The gateway has no unsubscribe: a second subscribe on the same stream replaces the first.
    // Events that arrive before the new `subscribed` belong to the replaced one and are ignored
    // (the phase is not live), so they cannot trigger another resubscribe.
    fn subscribe(&mut self) -> Value {
        self.phase = Phase::Subscribing;
        self.last_event = None;
        json!({ "type": "subscribe", "stream": self.stream, "from": self.cursor })
    }

    fn fail(&mut self, step: &mut Step, code: &str, message: String) {
        self.done = true;
        step.end = Some(Err(FollowError {
            code: code.into(),
            message,
        }));
    }

    /// One record to the fold; false when the follow has failed.
    fn apply(&mut self, board: &mut Board, step: &mut Step, offset: u64, payload: &str) -> bool {
        if offset < self.cursor {
            return true; // already applied
        }
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(payload) else {
            self.fail(step, "bad_record", format!("record {offset} is not base64"));
            return false;
        };
        match board.apply(offset, &bytes) {
            Ok(true) => {}
            // Any other record the fold does not read is counted and skipped; the cursor moves past it.
            Ok(false) => self.refused += 1,
            // Skipping a record of a newer format would show a state the log does not hold.
            Err(Newer(n)) => {
                self.fail(
                    step,
                    "newer_format",
                    format!("record {offset} has format {n}, which this app is too old to read"),
                );
                return false;
            }
        }
        self.cursor = offset + 1;
        step.applied = true;
        true
    }

    /// Reads one message from the gateway.
    pub fn on_message(&mut self, m: &GatewayMessage, board: &mut Board) -> Step {
        let mut step = Step::default();
        if self.done {
            return step;
        }
        match (m.kind.as_str(), self.phase) {
            ("error", phase) => {
                let code = m.code.as_deref().unwrap_or("error");
                if code == "subscription_ended" && phase == Phase::Live {
                    // A broker failover or close: the protocol says to subscribe again from the last offset + 1.
                    step.send.push(self.subscribe());
                } else if FATAL.contains(&code) {
                    let message = format!("{code}: {}", m.message.as_deref().unwrap_or(""));
                    self.fail(&mut step, code, message);
                } else {
                    // read_failed, subscribe_failed and the rest may pass: hand the cursor back so
                    // the caller reconnects with a backoff.
                    self.done = true;
                    step.end = Some(Ok(self.cursor));
                }
            }
            ("records", Phase::Reading) if m.id == Some(self.outstanding) => {
                for r in &m.records {
                    if !self.apply(board, &mut step, r.offset, &r.payload) {
                        return step;
                    }
                }
                self.cursor = self.cursor.max(m.next_offset.unwrap_or(self.cursor));
                // A page never waits, so an empty one means we have reached what is committed.
                let next = if m.records.is_empty() {
                    self.subscribe()
                } else {
                    self.read_page()
                };
                step.send.push(next);
            }
            ("subscribed", Phase::Subscribing) => {
                if let Some(start) = m.start_offset
                    && start != self.cursor
                {
                    self.fail(
                        &mut step,
                        "bad_subscribe",
                        format!("subscribed from {start}, asked for {}", self.cursor),
                    );
                    return step;
                }
                self.phase = Phase::Live;
                step.live = true;
            }
            ("event", Phase::Live) => {
                let (Some(offset), Some(payload)) = (m.offset, m.payload.as_deref()) else {
                    return step;
                };
                if offset < self.cursor {
                    return step;
                }
                // Records the subscription skipped are counted by skipped_before; any more is a drop.
                let expected = self.last_event.map_or(self.cursor, |l| l + 1);
                if offset > expected + m.skipped_before.unwrap_or(0) {
                    step.send.push(self.subscribe()); // resume from the cursor
                    return step;
                }
                self.last_event = Some(offset);
                self.apply(board, &mut step, offset, payload);
            }
            _ => {}
        }
        step
    }
}

/// How long to wait before the next connection: 1 s, doubling to 30 s, back to 1 s once live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Backoff(pub u32);

impl Default for Backoff {
    fn default() -> Self {
        Backoff(1000)
    }
}

impl Backoff {
    pub fn next(self) -> Self {
        Backoff((self.0 * 2).min(30_000))
    }
}

/// The gateway the page talks to when the link names none.
pub const DEFAULT_GATEWAY: &str = "ws://127.0.0.1:8787/ws";

/// The address as given if it is a usable gateway: wss:, or ws: for this machine only. No
/// user, password or fragment, because a token goes only where the link said.
pub fn valid_gateway(raw: &str) -> Option<&str> {
    let (scheme, rest) = raw.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') || raw.contains('#') {
        return None;
    }
    let host = if authority.starts_with('[') {
        authority.split_inclusive(']').next()?
    } else {
        authority.split(':').next()?
    };
    match scheme.to_ascii_lowercase().as_str() {
        "wss" => Some(raw),
        "ws" if matches!(
            host.to_ascii_lowercase().as_str(),
            "localhost" | "127.0.0.1" | "[::1]"
        ) =>
        {
            Some(raw)
        }
        _ => None,
    }
}

/// The host to show next to the connection status.
pub fn gateway_host(url: &str) -> &str {
    url.split_once("://")
        .map_or("", |(_, r)| r.split(['/', '?', '#']).next().unwrap_or(""))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(s: &str) -> String {
        base64::engine::general_purpose::STANDARD.encode(s)
    }

    fn rec(item: &str) -> String {
        b64(&format!(
            r#"{{"actor":"person","by":"m","at_ms":1,"kind":"imported","item":"{item}","source":"ado","title":"T","upstream_id":"{item}"}}"#
        ))
    }

    fn msg(v: Value) -> GatewayMessage {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn it_reads_to_an_empty_page_then_subscribes_from_the_cursor() {
        let mut b = Board::new();
        let mut f = Follow::new("events", 0);
        assert_eq!(
            f.start(),
            vec![json!({"type":"read","stream":"events","from":0,"id":1})]
        );
        let s = f.on_message(&msg(json!({"type":"records","id":1,"records":[{"offset":0,"payload":rec("a")},{"offset":1,"payload":rec("b")}],"next_offset":2})), &mut b);
        assert!(s.applied);
        assert_eq!(
            s.send,
            vec![json!({"type":"read","stream":"events","from":2,"id":2})]
        );
        // A page answering an older read is not ours.
        assert_eq!(
            f.on_message(&msg(json!({"type":"records","id":1,"records":[]})), &mut b),
            Step::default()
        );
        let s = f.on_message(
            &msg(json!({"type":"records","id":2,"records":[],"next_offset":2})),
            &mut b,
        );
        assert_eq!(
            s.send,
            vec![json!({"type":"subscribe","stream":"events","from":2})]
        );
        assert!(
            f.on_message(&msg(json!({"type":"subscribed","start_offset":2})), &mut b)
                .live
        );
        let s = f.on_message(
            &msg(json!({"type":"event","offset":2,"payload":rec("c")})),
            &mut b,
        );
        assert!(s.applied && s.send.is_empty());
        assert_eq!(f.cursor(), 3);
        assert_eq!(b.snapshot(0.0).items.len(), 3);
    }

    #[test]
    fn a_gap_resubscribes_and_a_replay_is_dropped() {
        let mut b = Board::new();
        let mut f = Follow::new("events", 0);
        f.start();
        f.on_message(&msg(json!({"type":"records","id":1,"records":[]})), &mut b);
        f.on_message(&msg(json!({"type":"subscribed","start_offset":0})), &mut b);
        f.on_message(
            &msg(json!({"type":"event","offset":0,"payload":rec("a")})),
            &mut b,
        );
        // Offset 2 after 0 with nothing skipped: one record went missing.
        let s = f.on_message(
            &msg(json!({"type":"event","offset":2,"payload":rec("c")})),
            &mut b,
        );
        assert_eq!(
            s.send,
            vec![json!({"type":"subscribe","stream":"events","from":1})]
        );
        // Events of the replaced subscription are ignored until the new one says it is live.
        assert!(
            !f.on_message(
                &msg(json!({"type":"event","offset":1,"payload":rec("b")})),
                &mut b
            )
            .applied
        );
        f.on_message(&msg(json!({"type":"subscribed","start_offset":1})), &mut b);
        // A skip the subscription counts is no drop.
        assert!(
            f.on_message(
                &msg(json!({"type":"event","offset":2,"payload":rec("c"),"skipped_before":1})),
                &mut b
            )
            .applied
        );
        assert!(
            !f.on_message(
                &msg(json!({"type":"event","offset":0,"payload":rec("a")})),
                &mut b
            )
            .applied
        );
    }

    #[test]
    fn errors_end_the_follow_as_the_protocol_says() {
        let mut b = Board::new();
        let mut f = Follow::new("events", 5);
        f.start();
        let s = f.on_message(&msg(json!({"type":"error","code":"read_failed"})), &mut b);
        assert_eq!(s.end, Some(Ok(5)));
        assert_eq!(f.closed(), None, "the end was already handed back");
        let mut f = Follow::new("events", 0);
        f.start();
        let s = f.on_message(
            &msg(json!({"type":"error","code":"trimmed","message":"gone"})),
            &mut b,
        );
        assert_eq!(
            s.end,
            Some(Err(FollowError {
                code: "trimmed".into(),
                message: "trimmed: gone".into()
            }))
        );
        let mut f = Follow::new("events", 0);
        f.start();
        f.on_message(&msg(json!({"type":"records","id":1,"records":[]})), &mut b);
        let s = f.on_message(&msg(json!({"type":"subscribed","start_offset":7})), &mut b);
        assert_eq!(s.end.unwrap().unwrap_err().code, "bad_subscribe");
        let s = f.on_message(
            &msg(json!({"type":"records","id":1,"records":[{"offset":0,"payload":"!"}]})),
            &mut b,
        );
        assert_eq!(s, Step::default(), "nothing after the end");
        let mut f = Follow::new("events", 0);
        f.start();
        let s = f.on_message(
            &msg(json!({"type":"records","id":1,"records":[{"offset":0,"payload":"!!"}]})),
            &mut b,
        );
        assert_eq!(s.end.unwrap().unwrap_err().code, "bad_record");
    }

    #[test]
    fn a_stop_says_what_happened_and_what_fixes_it() {
        assert_eq!(stop_text("signed_out"), Some("Your session ended."));
        assert!(
            stop_advice("forbidden")
                .unwrap()
                .contains("new sign-in link")
        );
        assert!(
            stop_advice("newer_format")
                .unwrap()
                .starts_with("The log has records newer")
        );
        // A code that says nothing more shows the reason alone.
        assert_eq!(stop_text("bad_record"), None);
        assert_eq!(stop_advice("no_read"), None);
    }

    #[test]
    fn a_record_of_a_newer_format_stops_the_follow() {
        let mut b = Board::new();
        let mut f = Follow::new("events", 0);
        f.start();
        let newer = b64(
            r#"{"v":999,"actor":"person","by":"m","at_ms":1,"kind":"imported","item":"a","source":"ado","title":"T","upstream_id":"a"}"#,
        );
        let s = f.on_message(
            &msg(json!({"type":"records","id":1,"records":[{"offset":0,"payload":newer}]})),
            &mut b,
        );
        assert_eq!(s.end.unwrap().unwrap_err().code, "newer_format");
    }

    #[test]
    fn subscription_ended_while_live_resubscribes() {
        let mut b = Board::new();
        let mut f = Follow::new("events", 0);
        f.start();
        f.on_message(&msg(json!({"type":"records","id":1,"records":[]})), &mut b);
        f.on_message(
            &msg(json!({"type":"subscribed","start_offset":null})),
            &mut b,
        );
        let s = f.on_message(
            &msg(json!({"type":"error","code":"subscription_ended"})),
            &mut b,
        );
        assert_eq!(
            s.send,
            vec![json!({"type":"subscribe","stream":"events","from":0})]
        );
    }

    #[test]
    fn the_join_needs_the_read_feature() {
        assert_eq!(
            Joined::of(&GatewayMessage::parse(
                r#"{"type":"hello","features":["read"]}"#
            )),
            Joined::Yes
        );
        assert_eq!(
            Joined::of(&GatewayMessage::parse(r#"{"type":"hello","features":[]}"#)),
            Joined::No {
                code: "no_read".into(),
                message: "the gateway did not grant the read feature".into()
            }
        );
        assert_eq!(
            Joined::of(&GatewayMessage::parse("not json")),
            Joined::No {
                code: "bad_frame".into(),
                message: "the gateway sent text that is not JSON".into()
            }
        );
    }

    #[test]
    fn a_token_goes_only_to_a_safe_gateway() {
        assert!(valid_gateway("wss://kbl.example/ws").is_some());
        assert!(valid_gateway("ws://127.0.0.1:8787/ws").is_some());
        assert!(valid_gateway("ws://[::1]:8787/ws").is_some());
        assert!(valid_gateway("ws://kbl.example/ws").is_none());
        assert!(valid_gateway("wss://u:p@kbl.example/ws").is_none());
        assert!(valid_gateway("wss://kbl.example/ws#x").is_none());
        assert!(valid_gateway("https://kbl.example").is_none());
        assert_eq!(gateway_host("wss://kbl.example:443/ws"), "kbl.example:443");
    }

    #[test]
    fn backoff_doubles_to_thirty_seconds() {
        let mut b = Backoff::default();
        for _ in 0..10 {
            b = b.next();
        }
        assert_eq!(b, Backoff(30_000));
    }
}
