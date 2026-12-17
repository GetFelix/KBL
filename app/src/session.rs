//! Which gateway, room and token the app follows, from the link it was opened with or the
//! tab's saved session. The same rules as the page's gateway-url.ts and session.ts: a token
//! goes only to the gateway its own link named (or the local default), and the token never
//! stays in the address.

use serde::{Deserialize, Serialize};

use crate::follow::valid_gateway;

/// The tab's gateway session, saved under the same key and shape as the TypeScript page's,
/// so a reload of either page keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GatewaySession {
    pub gateway: Option<String>,
    pub room: String,
    pub token: String,
}

#[derive(Debug, PartialEq)]
pub enum Pick {
    Session {
        session: GatewaySession,
        fresh: bool,
    },
    Refused(String),
    None,
}

fn get<'a>(q: &'a [(String, String)], key: &str) -> Option<&'a str> {
    q.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// A gateway is taken from the address only together with a token and room in the same
/// link; a link with a gateway alone keeps the saved session's gateway.
pub fn pick_session(q: &[(String, String)], saved: Option<GatewaySession>) -> Pick {
    if let (Some(token), Some(room)) = (
        get(q, "token").filter(|t| !t.is_empty()),
        get(q, "room").filter(|r| !r.is_empty()),
    ) {
        let asked = get(q, "gateway");
        if let Some(a) = asked
            && valid_gateway(a).is_none()
        {
            return Pick::Refused("The link names a gateway address that is not allowed: use wss://, or ws:// for localhost only.".into());
        }
        let session = GatewaySession {
            gateway: asked.map(str::to_string),
            room: room.into(),
            token: token.into(),
        };
        return Pick::Session {
            session,
            fresh: true,
        };
    }
    let Some(mut s) = saved else {
        return Pick::None;
    };
    if s.gateway
        .as_deref()
        .is_some_and(|g| valid_gateway(g).is_none())
    {
        return Pick::None;
    }
    // The room may come from the address; the gateway and token never do.
    if let Some(room) = get(q, "room") {
        s.room = room.into();
    }
    Pick::Session {
        session: s,
        fresh: false,
    }
}

const GATEWAY_KEY: &str = "kbl.session.gateway";

/// The tab's saved session. Desktop and phone apps keep none: each start reads its link.
pub fn load() -> Option<GatewaySession> {
    #[cfg(feature = "web")]
    {
        let raw = web_sys::window()?
            .session_storage()
            .ok()??
            .get_item(GATEWAY_KEY)
            .ok()??;
        serde_json::from_str(&raw).ok()
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = GATEWAY_KEY;
        None
    }
}

pub fn save(s: &GatewaySession) {
    #[cfg(feature = "web")]
    if let Some(Ok(Some(st))) = web_sys::window().map(|w| w.session_storage())
        && let Ok(v) = serde_json::to_string(s)
    {
        // Storage can be missing or full; the session then lasts until a reload.
        let _ = st.set_item(GATEWAY_KEY, &v);
    }
    let _ = s;
}

/// Drops the tab's saved session, after a stop a reload could not fix either.
pub fn forget() {
    #[cfg(feature = "web")]
    if let Some(Ok(Some(st))) = web_sys::window().map(|w| w.session_storage()) {
        let _ = st.remove_item(GATEWAY_KEY);
    }
}

const PERSON_KEY: &str = "kbl.session.person";

/// The tab's person token, kept as the TypeScript page keeps it: in this tab only, never in the
/// address or the store. Desktop and phone apps keep none, so each start asks again.
pub fn load_person() -> Option<String> {
    #[cfg(feature = "web")]
    return web_sys::window()?
        .session_storage()
        .ok()??
        .get_item(PERSON_KEY)
        .ok()?
        .filter(|t| !t.is_empty());
    #[cfg(not(feature = "web"))]
    {
        let _ = PERSON_KEY;
        None
    }
}

pub fn save_person(token: &str) {
    #[cfg(feature = "web")]
    if let Some(Ok(Some(st))) = web_sys::window().map(|w| w.session_storage()) {
        let _ = st.set_item(PERSON_KEY, token);
    }
    let _ = token;
}

pub fn forget_person() {
    #[cfg(feature = "web")]
    if let Some(Ok(Some(st))) = web_sys::window().map(|w| w.session_storage()) {
        let _ = st.remove_item(PERSON_KEY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::views::parse_query;

    fn saved(gateway: Option<&str>) -> Option<GatewaySession> {
        Some(GatewaySession {
            gateway: gateway.map(str::to_string),
            room: "kbl".into(),
            token: "old".into(),
        })
    }

    #[test]
    fn a_link_with_token_and_room_is_a_fresh_session() {
        let q = parse_query("?gateway=wss%3A%2F%2Fgw.example%2Fws&room=r&token=t");
        let Pick::Session { session, fresh } = pick_session(&q, saved(None)) else {
            panic!()
        };
        assert!(fresh);
        assert_eq!(
            session,
            GatewaySession {
                gateway: Some("wss://gw.example/ws".into()),
                room: "r".into(),
                token: "t".into()
            }
        );
    }

    #[test]
    fn a_plain_ws_gateway_off_this_machine_is_refused() {
        let q = parse_query("gateway=ws%3A%2F%2Fgw.example%2Fws&room=r&token=t");
        assert!(matches!(pick_session(&q, None), Pick::Refused(_)));
    }

    #[test]
    fn a_gateway_alone_never_moves_the_saved_token() {
        let q = parse_query("gateway=wss%3A%2F%2Fevil.example%2Fws&room=other");
        let Pick::Session { session, fresh } = pick_session(&q, saved(Some("wss://gw.example/ws")))
        else {
            panic!()
        };
        assert!(!fresh);
        assert_eq!(session.gateway.as_deref(), Some("wss://gw.example/ws"));
        assert_eq!(session.room, "other");
        assert_eq!(session.token, "old");
    }

    #[test]
    fn nothing_saved_and_no_token_is_no_session() {
        assert_eq!(pick_session(&parse_query("view=all"), None), Pick::None);
        assert_eq!(
            pick_session(&[], saved(Some("ws://gw.example/ws"))),
            Pick::None
        );
    }
}
