//! The tracker's REST routes, from the TypeScript page's `tracker.ts` and `sign-in.ts`, called with the
//! viewer's own person token or sign-on session token. The web build talks to the tracker at its
//! own origin (`/v1/...`) only; desktop and phone builds talk to the one tracker their link
//! names (`tracker=`), and never send the token anywhere else.

use std::rc::Rc;

use serde_json::Value;

use crate::logic::moving::Eligibility;
use crate::logic::signin::Signed;
#[cfg(not(feature = "native"))]
use crate::logic::signin::parse_signed;
#[cfg(feature = "web")]
use crate::logic::signin::{Offer, parse_offer};
use crate::logic::writes::Request;
use crate::net::{self, Http};

/// How long a request may take before the app gives up on it.
pub const REQUEST_TIMEOUT_MS: u32 = 30_000;

const TIMED_OUT: &str = "timed out";

/// What the tracker said to a request.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Ok {
        offset: Option<u64>,
    },
    /// The tracker's own words and code. `signed_out` when the token itself was refused.
    Refused {
        why: String,
        reason: String,
        signed_out: bool,
    },
    Failed {
        reason: String,
    },
}

impl Outcome {
    /// The sentence a person reads.
    pub fn reason(&self) -> String {
        match self {
            Outcome::Ok { .. } => String::new(),
            Outcome::Refused { why, reason, .. } => format!("{reason} ({why})"),
            Outcome::Failed { reason } => reason.clone(),
        }
    }
}

/// Reads the tracker's answer, as `outcome` in writes.ts: a refusal keeps the tracker's own
/// words and code, so the page shows its reason rather than a guess. `status` is None when the
/// request never got an answer.
pub fn outcome(status: Option<u16>, body: &Value, network: &str) -> Outcome {
    let text = |k: &str| {
        body.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let (error, why) = (text("error"), text("why"));
    let or = |a: String, b: &str| if a.is_empty() { b.to_string() } else { a };
    let Some(status) = status else {
        return Outcome::Failed {
            reason: format!(
                "Cannot reach the tracker{}.",
                if network.is_empty() {
                    String::new()
                } else {
                    format!(": {network}")
                }
            ),
        };
    };
    match status {
        200..=299 => Outcome::Ok {
            offset: body.get("offset").and_then(Value::as_u64),
        },
        // Only the status says the token itself was refused; a `why` in a 409 is the fold's.
        401 => Outcome::Refused {
            why: or(why, "signed_out"),
            reason: or(
                error,
                "The tracker does not know this token. Sign in again.",
            ),
            signed_out: true,
        },
        403 => Outcome::Refused {
            why: or(why, "forbidden"),
            reason: or(error, "This token may not make that write."),
            signed_out: true,
        },
        400 | 404 | 409 | 422 => Outcome::Refused {
            why: or(why, &status.to_string()),
            reason: or(error, &format!("The tracker refused it ({status}).")),
            signed_out: false,
        },
        503 => Outcome::Failed {
            reason: format!(
                "{}. Nothing was written; try again.",
                or(error, "The tracker is busy")
            ),
        },
        _ => Outcome::Failed {
            reason: format!(
                "{}. It may not have been written; the list shows what the log holds.",
                or(error, &format!("The tracker answered {status}"))
            ),
        },
    }
}

fn then_reason(reason: &str) -> String {
    format!("It is blocked, so no agent can claim it, but it is still in Needs you: {reason}")
}

/// A team's route: `/v1/x` becomes `/v1/teams/{team}/x` when the link names a team.
pub fn route(path: &str, team: Option<&str>) -> String {
    match team {
        Some(t) => format!(
            "/v1/teams/{}/{}",
            crate::logic::signin::encode_component(t),
            path.trim_start_matches("/v1/")
        ),
        None => path.to_string(),
    }
}

/// Who the token is.
#[derive(Clone, Debug, PartialEq)]
pub struct Me {
    pub person: String,
    pub teams: Vec<String>,
    /// The review limit each team reported; a team that sent none, or none that applies, is
    /// left out.
    pub limits: Vec<(String, u32)>,
    /// An org admin may connect sources; the tracker refuses anyone else.
    pub org_admin: bool,
}

pub fn parse_me(body: &Value) -> Option<Me> {
    let person = body.get("person")?.as_str()?.to_string();
    let teams_raw = body
        .get("teams")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let teams = teams_raw
        .iter()
        .filter_map(|t| t.get("team")?.as_str().map(str::to_string))
        .collect();
    let limits = teams_raw
        .iter()
        .filter_map(|t| {
            let team = t.get("team")?.as_str()?.to_string();
            let limit = t.get("review_limit")?.as_f64().filter(|l| *l > 0.0)?;
            Some((team, limit as u32))
        })
        .collect();
    Some(Me {
        person,
        teams,
        limits,
        org_admin: body.get("org_admin") == Some(&Value::Bool(true)),
    })
}

/// Why each agent that asked for work gets none, as `parseEligibility` reads it: None when the
/// answer is not one. Agents without a name, count or steps are left out.
pub fn parse_eligibility(body: &Value) -> Option<Eligibility> {
    let ready = body.get("ready")?.as_f64()?;
    let agents = body.get("agents")?.as_array()?;
    Some(Eligibility {
        ready: ready as u32,
        paused: body
            .get("paused")
            .and_then(Value::as_str)
            .map(str::to_string),
        agents: agents
            .iter()
            .filter(|a| {
                a.get("agent").is_some_and(Value::is_string)
                    && a.get("eligible").is_some_and(Value::is_number)
                    && a.get("steps").is_some_and(Value::is_array)
            })
            .filter_map(|a| serde_json::from_value(a.clone()).ok())
            .collect(),
    })
}

/// Where the token comes from: a pasted person token, or the sign-on session's current one.
pub type TokenSource = Rc<dyn Fn() -> Option<String>>;

/// The tracker, as one viewer.
#[derive(Clone)]
pub struct Tracker {
    base: String,
    token: TokenSource,
    team: Option<String>,
}

impl PartialEq for Tracker {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.token, &other.token) && self.base == other.base && self.team == other.team
    }
}

struct Sent {
    status: Option<u16>,
    body: Value,
    network: String,
}

impl Tracker {
    pub fn new(base: &str, token: TokenSource, team: Option<String>) -> Self {
        Tracker {
            base: base.trim_end_matches('/').to_string(),
            token,
            team,
        }
    }

    pub fn team(&self) -> Option<&str> {
        self.team.as_deref()
    }

    async fn send(&self, method: &str, path: &str, body: Option<Value>) -> Sent {
        let Some(token) = (self.token)() else {
            return Sent {
                status: None,
                body: Value::Null,
                network: "Not signed in to the tracker.".into(),
            };
        };
        let req = Http {
            method,
            url: format!("{}{path}", self.base),
            bearer: Some(token),
            body: body.map(|b| b.to_string()),
            session_cookie: false,
            timeout_ms: REQUEST_TIMEOUT_MS,
        };
        match net::http(req).await {
            // A proxy's HTML error page, say, has no JSON; the status still says what happened.
            Ok((status, text)) => Sent {
                status: Some(status),
                body: serde_json::from_str(&text).unwrap_or(Value::Null),
                network: String::new(),
            },
            Err(e) => Sent {
                status: None,
                body: Value::Null,
                network: e,
            },
        }
    }

    /// Who the token is, or why the tracker would not say.
    pub async fn me(&self) -> Result<Me, Outcome> {
        let r = self.send("GET", "/v1/me", None).await;
        match outcome(r.status, &r.body, &r.network) {
            Outcome::Ok { .. } => parse_me(&r.body).ok_or(Outcome::Failed {
                reason: "The tracker answered /v1/me without a person.".into(),
            }),
            o => Err(o),
        }
    }

    /// Sends one write, under the team when the link names one.
    pub async fn write(&self, req: &Request) -> Outcome {
        let r = self
            .send(
                "POST",
                &route(&req.path, self.team.as_deref()),
                Some(req.body.clone()),
            )
            .await;
        // The tracker may have appended the record before the app stopped waiting.
        if r.network == TIMED_OUT {
            return Outcome::Failed {
                reason: "No answer from the tracker; it may or may not have been written.".into(),
            };
        }
        outcome(r.status, &r.body, &r.network)
    }

    /// Sends `req` and then the request that follows it. A block already set as asked is
    /// refused as `no_change`, so the follow-up still goes: that is how a retry finishes.
    pub async fn write_then(&self, req: &Request) -> Outcome {
        let first = self.write(req).await;
        let Some(then) = &req.then else {
            return first;
        };
        let carry_on = match &first {
            Outcome::Ok { .. } => true,
            Outcome::Refused { why, .. } => why == "no_change",
            Outcome::Failed { .. } => false,
        };
        if !carry_on {
            return first;
        }
        match self.write(then).await {
            Outcome::Ok { offset } => Outcome::Ok { offset },
            Outcome::Refused {
                why,
                reason,
                signed_out,
            } => Outcome::Refused {
                why,
                reason: then_reason(&reason),
                signed_out,
            },
            Outcome::Failed { reason } => Outcome::Failed {
                reason: then_reason(&reason),
            },
        }
    }

    /// The team's agents, for the assign picker.
    pub async fn agents(&self) -> Result<Vec<String>, Outcome> {
        let r = self
            .send("GET", &route("/v1/work/agents", self.team.as_deref()), None)
            .await;
        if r.network == TIMED_OUT {
            return Err(Outcome::Failed {
                reason: "No answer from the tracker.".into(),
            });
        }
        match outcome(r.status, &r.body, &r.network) {
            Outcome::Ok { .. } => r
                .body
                .get("agents")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|a| a.as_str().map(str::to_string))
                        .collect()
                })
                .ok_or(Outcome::Failed {
                    reason: "The tracker answered without a list of agents.".into(),
                }),
            o => Err(o),
        }
    }

    /// Why each agent that asked for work gets none (`/v1/work/eligibility`).
    pub async fn eligibility(&self) -> Result<Eligibility, Outcome> {
        let r = self
            .send(
                "GET",
                &route("/v1/work/eligibility", self.team.as_deref()),
                None,
            )
            .await;
        if r.network == TIMED_OUT {
            return Err(Outcome::Failed {
                reason: "No answer from the tracker.".into(),
            });
        }
        match outcome(r.status, &r.body, &r.network) {
            Outcome::Ok { .. } => parse_eligibility(&r.body).ok_or(Outcome::Failed {
                reason: "The tracker answered eligibility in a shape this page does not read."
                    .into(),
            }),
            o => Err(o),
        }
    }
}

impl Tracker {
    /// Trust in summaries over `days` (`/v1/work/metrics/summary-trust`), or why the tracker
    /// would not say.
    pub async fn summary_trust(&self, days: u32) -> Result<crate::logic::numbers::Trust, Outcome> {
        // The built-in fixture's tracker answers with a sample, so the page can be seen whole.
        #[cfg(feature = "fixture")]
        if self.base == crate::fixture::TRACKER {
            return Ok(crate::fixture::trust(days));
        }
        let path = format!("/v1/work/metrics/summary-trust?days={days}");
        let r = self
            .send("GET", &route(&path, self.team.as_deref()), None)
            .await;
        if r.network == TIMED_OUT {
            return Err(Outcome::Failed {
                reason: "No answer from the tracker.".into(),
            });
        }
        match outcome(r.status, &r.body, &r.network) {
            Outcome::Ok { .. } => crate::logic::numbers::parse_trust(&r.body)
                .ok_or(Outcome::Failed {
                reason:
                    "The tracker answered with numbers this page does not read. Reload the page."
                        .into(),
            }),
            o => Err(o),
        }
    }
}

impl Tracker {
    /// The risk lanes over `days` (`/v1/work/metrics/lanes`): merges per lane, the ones that
    /// disagreed with their lane, and each repo's gate for a lane-based merge, or why the
    /// tracker would not say.
    pub async fn lane_metrics(
        &self,
        days: u32,
    ) -> Result<crate::logic::lanes::LaneMetrics, Outcome> {
        // The built-in fixture's tracker answers with a sample, so the page can be seen whole.
        #[cfg(feature = "fixture")]
        if self.base == crate::fixture::TRACKER {
            return Ok(crate::fixture::lane_metrics(days));
        }
        let path = format!("/v1/work/metrics/lanes?days={days}");
        let r = self
            .send("GET", &route(&path, self.team.as_deref()), None)
            .await;
        if r.network == TIMED_OUT {
            return Err(Outcome::Failed {
                reason: "No answer from the tracker.".into(),
            });
        }
        match outcome(r.status, &r.body, &r.network) {
            Outcome::Ok { .. } => crate::logic::lanes::parse_lane_metrics(&r.body)
                .ok_or(Outcome::Failed {
                reason:
                    "The tracker answered with numbers this page does not read. Reload the page."
                        .into(),
            }),
            o => Err(o),
        }
    }
}

impl Tracker {
    /// Each supervisor's project, whether it is online, its pool and its latest request
    /// (`/v1/work/pools`), or why the tracker would not say.
    pub async fn pools(&self) -> Result<Vec<crate::logic::pools::PoolRow>, Outcome> {
        // The built-in fixture's tracker answers with a sample, so the page can be seen whole.
        #[cfg(feature = "fixture")]
        if self.base == crate::fixture::TRACKER {
            return Ok(crate::fixture::pools());
        }
        let r = self
            .send("GET", &route("/v1/work/pools", self.team.as_deref()), None)
            .await;
        if r.network == TIMED_OUT {
            return Err(Outcome::Failed {
                reason: "No answer from the tracker.".into(),
            });
        }
        match outcome(r.status, &r.body, &r.network) {
            Outcome::Ok { .. } => {
                crate::logic::pools::parse_pools(&r.body).ok_or(Outcome::Failed {
                    reason: "The tracker answered pools in a shape this page does not read.".into(),
                })
            }
            o => Err(o),
        }
    }
}

impl Tracker {
    /// A call under `/v1/teams/{team}/`, such as the Sources page's `sources` and `connections`
    /// routes: the outcome and the answer's body. A 403 there is the person's role
    /// (`org_admin_required`), not a bad token, so only a 401 signs out.
    pub async fn team_call(
        &self,
        method: &str,
        team: &str,
        path: &str,
        body: Option<Value>,
    ) -> (Outcome, Value) {
        #[cfg(feature = "fixture")]
        if self.base == crate::fixture::TRACKER {
            return crate::fixture::sources_call(method, path, body.as_ref());
        }
        let r = self
            .send(
                method,
                &format!(
                    "/v1/teams/{}/{path}",
                    crate::logic::signin::encode_component(team)
                ),
                body,
            )
            .await;
        if r.network == TIMED_OUT {
            return (
                Outcome::Failed {
                    reason: "No answer from the tracker.".into(),
                },
                Value::Null,
            );
        }
        let o = match outcome(r.status, &r.body, &r.network) {
            Outcome::Refused { reason, .. } if r.status == Some(403) => Outcome::Refused {
                why: r
                    .body
                    .get("why")
                    .and_then(Value::as_str)
                    .unwrap_or("forbidden")
                    .to_string(),
                reason,
                signed_out: false,
            },
            o => o,
        };
        (o, r.body)
    }
}

/// Marks a call as the page's own, which the tracker asks of refresh and sign-out (CSRF).
#[cfg(not(feature = "native"))]
const AUTH_MARK: bool = true;

#[cfg(not(feature = "native"))]
async fn auth_call(method: &'static str, path: &str) -> Result<(u16, Value), String> {
    let (status, text) = net::http(Http {
        method,
        url: path.to_string(),
        bearer: None,
        body: None,
        session_cookie: AUTH_MARK,
        timeout_ms: REQUEST_TIMEOUT_MS,
    })
    .await?;
    Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

/// What the tracker offers for sign-in, or None when it has no sign-in set up (or cannot be
/// reached). Only the web build signs on: the session lives in the tracker's cookie for this
/// origin.
#[cfg(feature = "web")]
pub async fn offer() -> Option<Offer> {
    let (status, body) = auth_call("GET", "/v1/auth/providers").await.ok()?;
    (status == 200).then(|| parse_offer(&body))
}

/// A refresh's answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Refresh {
    Signed(Signed),
    /// The tracker holds no session for this browser.
    SignedOut,
    /// It could not be asked.
    Failed,
}

#[cfg(not(feature = "native"))]
pub async fn refresh() -> Refresh {
    match auth_call("POST", "/v1/auth/refresh").await {
        Ok((401, _)) => Refresh::SignedOut,
        Ok((200, body)) => parse_signed(&body).map_or(Refresh::Failed, Refresh::Signed),
        _ => Refresh::Failed,
    }
}

#[cfg(not(feature = "native"))]
pub async fn logout() -> bool {
    matches!(auth_call("POST", "/v1/auth/logout").await, Ok((200, _)))
}

/// The desktop app's sign-on routes, which take the refresh token in the body instead of a
/// cookie and answer the next one there (docs/design/native-sign-in.md).
#[cfg(feature = "native")]
pub mod app {
    use serde_json::{Value, json};

    use super::REQUEST_TIMEOUT_MS;
    use crate::logic::app_sign_in::parse_app_signed;
    use crate::logic::signin::{Offer, Signed, parse_offer};
    use crate::net::{self, Http};

    async fn call(
        base: &str,
        method: &'static str,
        path: &str,
        body: Option<Value>,
    ) -> Result<(u16, Value), String> {
        let (status, text) = net::http(Http {
            method,
            url: format!("{}{path}", base.trim_end_matches('/')),
            bearer: None,
            body: body.map(|b| b.to_string()),
            session_cookie: false,
            timeout_ms: REQUEST_TIMEOUT_MS,
        })
        .await?;
        Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
    }

    /// What `base` offers for sign-in, or None without single sign-on.
    pub async fn offer(base: &str) -> Option<Offer> {
        let (status, body) = call(base, "GET", "/v1/auth/providers", None).await.ok()?;
        (status == 200).then(|| parse_offer(&body))
    }

    /// A session and the next refresh token; or how the tracker refused.
    pub enum Answer {
        Signed(Signed, String),
        /// The tracker refused the code or token.
        SignedOut,
        /// It could not be asked.
        Failed,
    }

    fn read(r: Result<(u16, Value), String>) -> Answer {
        match r {
            Ok((200, body)) => {
                parse_app_signed(&body).map_or(Answer::Failed, |(s, t)| Answer::Signed(s, t))
            }
            Ok((401, _)) => Answer::SignedOut,
            _ => Answer::Failed,
        }
    }

    /// Trades the login's one-time code and the verifier for the first tokens.
    pub async fn token(base: &str, code: &str, verifier: &str) -> Answer {
        read(
            call(
                base,
                "POST",
                "/v1/auth/app/token",
                Some(json!({"code": code, "verifier": verifier})),
            )
            .await,
        )
    }

    /// Trades the refresh token for new tokens and the next refresh token.
    pub async fn refresh(base: &str, refresh_token: &str) -> Answer {
        read(
            call(
                base,
                "POST",
                "/v1/auth/app/refresh",
                Some(json!({"refresh_token": refresh_token})),
            )
            .await,
        )
    }

    /// Ends the session at the tracker.
    pub async fn logout(base: &str, refresh_token: &str) -> bool {
        matches!(
            call(
                base,
                "POST",
                "/v1/auth/app/logout",
                Some(json!({"refresh_token": refresh_token}))
            )
            .await,
            Ok((200, _))
        )
    }
}

impl Tracker {
    /// A POST under the link's team that answers with a body to read, such as Queue triage's
    /// `admission/preview` and `admission/backfill`: the outcome and the body. `timed_out` is
    /// what to say when the tracker stops answering, which differs for a write.
    pub async fn post_read(&self, path: &str, body: Value, timed_out: &str) -> (Outcome, Value) {
        self.post_with(path, body, timed_out, outcome).await
    }

    /// A GET under the link's team that answers with a body to read: the outcome and the body.
    pub async fn get_read(&self, path: &str, timed_out: &str) -> (Outcome, Value) {
        let r = self
            .send("GET", &route(path, self.team.as_deref()), None)
            .await;
        if r.network == TIMED_OUT {
            return (
                Outcome::Failed {
                    reason: timed_out.to_string(),
                },
                Value::Null,
            );
        }
        (outcome(r.status, &r.body, &r.network), r.body)
    }

    /// `post_read` with the answer read by `read`, for routes whose 403 says a role rather than
    /// a refused token, such as the feature routes.
    pub async fn post_with(
        &self,
        path: &str,
        body: Value,
        timed_out: &str,
        read: fn(Option<u16>, &Value, &str) -> Outcome,
    ) -> (Outcome, Value) {
        let r = self
            .send("POST", &route(path, self.team.as_deref()), Some(body))
            .await;
        if r.network == TIMED_OUT {
            return (
                Outcome::Failed {
                    reason: timed_out.to_string(),
                },
                Value::Null,
            );
        }
        (read(r.status, &r.body, &r.network), r.body)
    }

    /// Whether this is the built-in log's tracker, which answers nothing.
    #[cfg(feature = "fixture")]
    pub fn is_fixture(&self) -> bool {
        self.base == crate::fixture::TRACKER
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_401_signs_out_and_keeps_the_trackers_words() {
        assert_eq!(
            outcome(Some(401), &json!({"error": "expired"}), ""),
            Outcome::Refused {
                why: "signed_out".into(),
                reason: "expired".into(),
                signed_out: true
            }
        );
        assert_eq!(
            outcome(Some(409), &json!({"why": "moved"}), ""),
            Outcome::Refused {
                why: "moved".into(),
                reason: "The tracker refused it (409).".into(),
                signed_out: false
            }
        );
    }

    #[test]
    fn no_answer_names_the_network_error() {
        assert_eq!(
            outcome(None, &Value::Null, "refused"),
            Outcome::Failed {
                reason: "Cannot reach the tracker: refused.".into()
            }
        );
        assert_eq!(
            outcome(Some(201), &json!({"offset": 7}), ""),
            Outcome::Ok { offset: Some(7) }
        );
        assert!(matches!(
            outcome(Some(503), &Value::Null, ""),
            Outcome::Failed { reason } if reason.starts_with("The tracker is busy.")
        ));
    }

    #[test]
    fn a_team_moves_the_route_under_it() {
        assert_eq!(
            route("/v1/work/eligibility", Some("core team")),
            "/v1/teams/core%20team/work/eligibility"
        );
        assert_eq!(route("/v1/work/eligibility", None), "/v1/work/eligibility");
    }

    #[test]
    fn me_reads_teams_and_their_limits() {
        let me = parse_me(&json!({
            "person": "ana", "org_admin": true,
            "teams": [{"team": "a", "review_limit": 3}, {"team": "b", "review_limit": 0}, {"team": "c"}]
        }))
        .unwrap();
        assert_eq!(me.teams, vec!["a", "b", "c"]);
        assert_eq!(me.limits, vec![("a".to_string(), 3)]);
        assert!(me.org_admin);
        assert!(parse_me(&json!({"teams": []})).is_none());
    }

    #[test]
    fn eligibility_keeps_agents_with_steps() {
        let e = parse_eligibility(&json!({
            "ready": 4, "paused": null,
            "agents": [
                {"agent": "sup-a", "eligible": 0, "steps": [], "first_unmet": "tier"},
                {"agent": "sup-b", "eligible": 2},
            ]
        }))
        .unwrap();
        assert_eq!(e.ready, 4);
        assert_eq!(e.paused, None);
        assert_eq!(e.agents.len(), 1);
        assert_eq!(e.agents[0].first_unmet.as_deref(), Some("tier"));
        assert!(parse_eligibility(&json!({"agents": []})).is_none());
    }
}
