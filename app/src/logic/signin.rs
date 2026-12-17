//! Single sign-on through the tracker, from the TypeScript page's `sign-in.ts` (docs/design/sign-in.md).
//! The tracker sends the person to their identity provider and back, then keeps the session in
//! an HttpOnly cookie the page cannot read. The page trades that cookie at /v1/auth/refresh for
//! short-lived tokens it holds in memory only, and trades again before they expire. This module
//! reads the tracker's answers; the calls themselves are in `tracker.rs`.

use serde_json::Value;

use super::views::{parse_query, write_query};
use crate::follow::valid_gateway;

#[derive(Clone, Debug, PartialEq)]
pub struct Provider {
    pub name: String,
    pub label: String,
}

/// What the tracker offers.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub providers: Vec<Provider>,
    /// Whether the tracker lets people paste a person token instead.
    pub allow_token_paste: bool,
}

/// The gateway the tracker names for this person's room.
#[derive(Clone, Debug, PartialEq)]
pub struct GatewayLink {
    pub url: String,
    pub room: String,
}

/// A signed-in session, from a refresh.
#[derive(Clone, Debug, PartialEq)]
pub struct Signed {
    pub person: String,
    pub email: String,
    /// For the tracker's /v1 routes.
    pub access_token: String,
    /// For felix-gateway; None when the tracker has no gateway set up.
    pub id_token: Option<String>,
    pub expires_in: f64,
    pub gateway: Option<GatewayLink>,
}

/// The answer to /v1/auth/providers. Providers without a name and label are left out.
pub fn parse_offer(body: &Value) -> Offer {
    let providers = body
        .get("providers")
        .and_then(Value::as_array)
        .map(|ps| {
            ps.iter()
                .filter_map(|p| {
                    Some(Provider {
                        name: p.get("name")?.as_str()?.to_string(),
                        label: p.get("label")?.as_str()?.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Offer {
        providers,
        allow_token_paste: body.get("allow_token_paste") == Some(&Value::Bool(true)),
    }
}

/// The tracker's answer to a refresh, or None when it is not one. A gateway the page would not
/// send a token to is dropped, as the page's own link rules drop it.
pub fn parse_signed(body: &Value) -> Option<Signed> {
    let person = body.get("person")?.as_str()?.to_string();
    let access_token = body.get("access_token")?.as_str()?.to_string();
    let expires_in = body.get("expires_in")?.as_f64()?;
    let gateway = body.get("gateway").and_then(|g| {
        let url = valid_gateway(g.get("url")?.as_str()?)?.to_string();
        let room = g.get("room")?.as_str()?.to_string();
        Some(GatewayLink { url, room })
    });
    Some(Signed {
        person,
        email: body
            .get("email")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        access_token,
        id_token: body
            .get("id_token")
            .and_then(Value::as_str)
            .map(str::to_string),
        expires_in,
        gateway,
    })
}

/// Where a provider's button goes. The tracker comes back to `back`, a path on this page.
pub fn login_url(provider: &str, back: &str) -> String {
    format!(
        "/v1/auth/login/{}?return={}",
        encode_component(provider),
        encode_component(back)
    )
}

/// JavaScript's `encodeURIComponent`.
pub fn encode_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// What a person reads for the tracker's `sign_in_error` codes.
pub fn sign_in_error(code: &str) -> &'static str {
    match code {
        "provider" => "That sign-in provider is not set up on this tracker.",
        "state" => "The sign-in took too long or was opened twice. Try again.",
        "idp" => "The identity provider refused the sign-in.",
        "token" => {
            "The identity provider’s answer could not be checked. Try again, or ask whoever runs the tracker."
        }
        "unverified" => "Your identity provider has not verified your email address.",
        "domain" => "Your email address is not from a domain this tracker allows.",
        "unknown_person" => {
            "Your email address is not on this tracker’s team list. Ask whoever runs the tracker to add it."
        }
        "busy" => "Too many sign-ins at once. Try again in a minute.",
        "cancelled" => "Sign-in was cancelled.",
        _ => "Sign-in failed.",
    }
}

/// The sign-in error in the address, and the address without it.
pub fn take_error(search: &str) -> (Option<&'static str>, String) {
    let mut q = parse_query(search);
    let Some(code) = q
        .iter()
        .find(|(k, _)| k == "sign_in_error")
        .map(|(_, v)| v.clone())
    else {
        return (None, search.to_string());
    };
    q.retain(|(k, _)| k != "sign_in_error");
    let rest = if q.is_empty() {
        String::new()
    } else {
        format!("?{}", write_query(&q))
    };
    (Some(sign_in_error(&code)), rest)
}

/// When to trade for new tokens, in ms: a minute before they expire, and never sooner than ten
/// seconds.
pub fn renew_in(expires_in: f64) -> f64 {
    let lead = (expires_in / 4.0).min(60.0);
    (expires_in - lead).max(10.0) * 1000.0
}

/// Whether `viewer`'s teams fit the team the link names: None when they do, or the sentence
/// that says what to open instead. The same checks for a pasted token and a sign-on session.
pub fn team_problem(team: Option<&str>, teams: &[String]) -> Option<String> {
    match team {
        None if teams.len() > 1 => Some(format!(
            "You are in {} teams; open the page with ?team= naming one ({}).",
            teams.len(),
            teams.join(", ")
        )),
        Some(t) if !teams.iter().any(|x| x == t) => Some(format!(
            "You are not in the team {t}; open the page with ?team= naming one of yours ({}).",
            teams.join(", ")
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_offer_keeps_only_whole_providers() {
        let o = parse_offer(&json!({
            "providers": [{"name": "google", "label": "Google"}, {"name": 3}, {"label": "x"}],
            "allow_token_paste": true
        }));
        assert_eq!(
            o.providers,
            vec![Provider {
                name: "google".into(),
                label: "Google".into()
            }]
        );
        assert!(o.allow_token_paste);
        assert!(!parse_offer(&json!({})).allow_token_paste);
    }

    #[test]
    fn a_refresh_needs_a_person_a_token_and_an_expiry() {
        let s = parse_signed(&json!({
            "person": "ana", "email": "ana@example.com", "access_token": "a", "id_token": "i",
            "expires_in": 900, "gateway": {"url": "wss://gw.example/ws", "room": "kbl"}
        }))
        .unwrap();
        assert_eq!(s.person, "ana");
        assert_eq!(s.id_token.as_deref(), Some("i"));
        assert_eq!(
            s.gateway,
            Some(GatewayLink {
                url: "wss://gw.example/ws".into(),
                room: "kbl".into()
            })
        );
        assert!(parse_signed(&json!({"person": "ana", "expires_in": 900})).is_none());
    }

    #[test]
    fn a_gateway_the_page_would_not_trust_is_dropped() {
        let s = parse_signed(&json!({
            "person": "ana", "access_token": "a", "expires_in": 900,
            "gateway": {"url": "ws://gw.example/ws", "room": "kbl"}
        }))
        .unwrap();
        assert_eq!(s.gateway, None);
        assert_eq!(s.id_token, None);
    }

    #[test]
    fn the_error_is_read_once_and_dropped_from_the_address() {
        assert_eq!(
            take_error("?view=all&sign_in_error=domain"),
            (Some(sign_in_error("domain")), "?view=all".to_string())
        );
        assert_eq!(
            take_error("?sign_in_error=what"),
            (Some("Sign-in failed."), String::new())
        );
        assert_eq!(take_error("?view=all"), (None, "?view=all".to_string()));
    }

    #[test]
    fn renewal_comes_a_minute_early_but_not_under_ten_seconds() {
        assert_eq!(renew_in(900.0), 840_000.0);
        assert_eq!(renew_in(100.0), 75_000.0);
        assert_eq!(renew_in(8.0), 10_000.0);
    }

    #[test]
    fn the_login_address_encodes_the_provider_and_the_way_back() {
        assert_eq!(
            login_url("google", "/?view=all"),
            "/v1/auth/login/google?return=%2F%3Fview%3Dall"
        );
        assert_eq!(encode_component("a b/c"), "a%20b%2Fc");
    }

    #[test]
    fn a_person_in_several_teams_names_one() {
        let teams = vec!["a".to_string(), "b".to_string()];
        assert!(team_problem(None, &teams).unwrap().contains("2 teams"));
        assert!(
            team_problem(Some("c"), &teams)
                .unwrap()
                .contains("not in the team c")
        );
        assert_eq!(team_problem(Some("a"), &teams), None);
        assert_eq!(team_problem(None, &teams[..1]), None);
    }
}
