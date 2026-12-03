//! Sign-in: the tracker as the login broker and KBL's token issuer. It runs
//! the code flow with an IdP, maps the verified email to a person of the
//! token file, and issues short-lived ES256 tokens: an access token for the
//! tracker and an ID token for felix-gateway, which the Felix control plane
//! checks against `/.well-known/jwks.json`. Docs: docs/design/sign-in.md.
//!
//! Pending logins and sessions live in memory only: a restart signs
//! everyone out.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use kbl_core::names::Key;
use kbl_core::org::TokenHash;
use serde_json::{Value, json};

pub(crate) mod jwt;
mod provider;
pub(crate) mod settings;

use jwt::Keys;
use provider::Provider;
pub(crate) use settings::Settings;
use settings::TRACKER_AUDIENCE;

/// How long a login may take between `/login` and the callback.
pub(crate) const PENDING_SECS: u64 = 600;
/// Logins waiting at once, so the map cannot grow unbounded.
pub(crate) const MAX_PENDING: usize = 1024;
/// Sessions at once; past it the oldest ends.
pub(crate) const MAX_SESSIONS: usize = 10_000;
/// Sessions per person; past it their oldest ends.
pub(crate) const MAX_PER_PERSON: usize = 16;
/// How long the refresh token before the current one is still taken without
/// ending the session: two tabs share the cookie and may refresh at once.
pub(crate) const REUSE_GRACE_SECS: u64 = 30;
/// How long an agent ID token lasts.
pub(crate) const AGENT_TOKEN_SECS: u64 = 300;

/// Unix seconds. Injected so tests can move time.
pub(crate) type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

fn system_clock() -> Clock {
    Arc::new(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    })
}

/// Why a sign-in failed: a fixed code the dashboard turns into a message.
/// Nothing else about the failure leaves the tracker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fail {
    /// No such provider.
    Provider,
    /// The state is unknown, used, out of time, or not this browser's.
    State,
    /// The IdP refused, or could not be reached.
    Idp,
    /// The ID token failed a check: signature, issuer, audience, time, nonce.
    Token,
    /// No email, or one the IdP has not verified.
    Unverified,
    /// The email's domain is not allowed.
    Domain,
    /// The email names no person.
    UnknownPerson,
    /// Too many logins at once.
    Busy,
    /// The IdP sent the browser back with an error (the person cancelled).
    Cancelled,
}

impl Fail {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Fail::Provider => "provider",
            Fail::State => "state",
            Fail::Idp => "idp",
            Fail::Token => "token",
            Fail::Unverified => "unverified",
            Fail::Domain => "domain",
            Fail::UnknownPerson => "unknown_person",
            Fail::Busy => "busy",
            Fail::Cancelled => "cancelled",
        }
    }
}

struct Pending {
    provider: String,
    nonce: String,
    verifier: String,
    /// The hash of the browser's binding cookie.
    binding: String,
    return_to: String,
    until: u64,
}

struct Session {
    person: Key,
    email: String,
    /// Hashes of the current refresh token and the one before it.
    refresh: String,
    previous: Option<String>,
    rotated: u64,
    created: u64,
    until: u64,
}

/// A started login: where to send the browser, and the binding cookie.
pub(crate) struct Started {
    pub(crate) location: String,
    pub(crate) binding: String,
}

/// A refresh's answer.
pub(crate) struct Issued {
    pub(crate) person: Key,
    pub(crate) email: String,
    pub(crate) access_token: String,
    pub(crate) id_token: Option<String>,
    pub(crate) expires_in: u64,
    /// The new refresh cookie, or none when a tab refreshed with the one
    /// just replaced and the browser already holds the new one.
    pub(crate) refresh: Option<String>,
}

pub(crate) struct SignIn {
    pub(crate) settings: Settings,
    keys: Keys,
    providers: Vec<Provider>,
    pending: Mutex<HashMap<String, Pending>>,
    sessions: Mutex<HashMap<String, Session>>,
    clock: Clock,
}

impl SignIn {
    pub(crate) fn new(settings: Settings) -> Result<Self> {
        Self::with_clock(settings, system_clock())
    }

    pub(crate) fn with_clock(mut settings: Settings, clock: Clock) -> Result<Self> {
        let keys = Keys::from_pems(&settings.signing_key, &settings.previous_keys)?;
        settings.signing_key.clear();
        settings.previous_keys.clear();
        let providers = std::mem::take(&mut settings.providers)
            .into_iter()
            .map(Provider::new)
            .collect();
        Ok(Self {
            settings,
            keys,
            providers,
            pending: Mutex::new(HashMap::new()),
            sessions: Mutex::new(HashMap::new()),
            clock,
        })
    }

    pub(crate) fn now(&self) -> u64 {
        (self.clock)()
    }

    pub(crate) fn jwks(&self) -> Value {
        self.keys.jwks()
    }

    /// What the sign-in page lists.
    pub(crate) fn providers(&self) -> Value {
        let list: Vec<Value> = self
            .providers
            .iter()
            .map(|p| json!({ "name": p.s.name, "label": p.s.label }))
            .collect();
        json!({
            "providers": list,
            "allow_token_paste": self.settings.allow_token_paste,
            "gateway": self.settings.gateway.as_ref().map(|g| json!({ "url": g.url, "room": g.room })),
        })
    }

    pub(crate) fn discovery(&self) -> Value {
        let issuer = &self.settings.issuer;
        json!({
            "issuer": issuer,
            "jwks_uri": format!("{}/.well-known/jwks.json", self.settings.public_url),
            "id_token_signing_alg_values_supported": ["ES256"],
            "subject_types_supported": ["public"],
            "response_types_supported": ["id_token"],
            "claims_supported": ["iss", "sub", "aud", "exp", "iat", "jti", "sid", "email", "name"],
        })
    }

    pub(crate) fn redirect_uri(&self, provider: &str) -> String {
        format!("{}/v1/auth/callback/{provider}", self.settings.public_url)
    }

    fn provider(&self, name: &str) -> Option<&Provider> {
        self.providers.iter().find(|p| p.s.name == name)
    }

    /// Starts a login with `provider`: a new single-use state, nonce and PKCE
    /// verifier, bound to the browser by a cookie.
    pub(crate) async fn start(&self, provider: &str, return_to: &str) -> Result<Started, Fail> {
        let p = self.provider(provider).ok_or(Fail::Provider)?;
        let now = self.now();
        let (state, nonce, verifier, binding) = (draw()?, draw()?, draw()?, draw()?);
        let challenge =
            jwt::b64(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref());
        let location = p
            .authorize_url(
                now,
                &self.redirect_uri(provider),
                &state,
                &nonce,
                &challenge,
            )
            .await?;
        let mut pending = self.pending.lock().expect("pending lock");
        pending.retain(|_, p| p.until > now);
        if pending.len() >= MAX_PENDING {
            return Err(Fail::Busy);
        }
        pending.insert(
            hash(&state),
            Pending {
                provider: provider.to_owned(),
                nonce,
                verifier,
                binding: hash(&binding),
                return_to: safe_return(return_to),
                until: now + PENDING_SECS,
            },
        );
        Ok(Started { location, binding })
    }

    /// Takes the pending login `state` names, once: it is gone after this
    /// whether the rest succeeds or not.
    fn take(&self, provider: &str, state: &str, binding: Option<&str>) -> Result<Pending, Fail> {
        let now = self.now();
        let p = self
            .pending
            .lock()
            .expect("pending lock")
            .remove(&hash(state))
            .ok_or(Fail::State)?;
        let bound = binding.is_some_and(|b| provider::same(&hash(b), &p.binding));
        if p.until <= now || p.provider != provider || !bound {
            return Err(Fail::State);
        }
        Ok(p)
    }

    /// The return path of a login the IdP ended with an error, which also
    /// uses its state up.
    pub(crate) fn cancel(&self, provider: &str, state: &str, binding: Option<&str>) -> String {
        self.take(provider, state, binding)
            .map(|p| p.return_to)
            .unwrap_or_else(|_| "/".into())
    }

    /// Finishes a login: the verified email and where to send the browser.
    pub(crate) async fn finish(
        &self,
        provider: &str,
        code: &str,
        state: &str,
        binding: Option<&str>,
    ) -> Result<(String, String), (Fail, String)> {
        let pending = self
            .take(provider, state, binding)
            .map_err(|f| (f, "/".to_owned()))?;
        let back = pending.return_to.clone();
        let p = self
            .provider(provider)
            .ok_or((Fail::Provider, back.clone()))?;
        let email = p
            .email(
                self.now(),
                code,
                &pending.verifier,
                &self.redirect_uri(provider),
                &pending.nonce,
            )
            .await
            .map_err(|f| (f, back.clone()))?;
        Ok((email, back))
    }

    /// A new session for `person`; answers its refresh cookie value.
    pub(crate) fn open(&self, person: Key, email: String) -> Result<String, Fail> {
        let now = self.now();
        let (sid, secret) = (draw()?, draw()?);
        let mut sessions = self.sessions.lock().expect("sessions lock");
        sessions.retain(|_, s| s.until > now);
        let mut theirs: Vec<(String, u64)> = sessions
            .iter()
            .filter(|(_, s)| s.person == person)
            .map(|(k, s)| (k.clone(), s.created))
            .collect();
        if theirs.len() >= MAX_PER_PERSON {
            theirs.sort_by_key(|(_, c)| *c);
            sessions.remove(&theirs[0].0);
        }
        if sessions.len() >= MAX_SESSIONS
            && let Some(oldest) = sessions
                .iter()
                .min_by_key(|(_, s)| s.created)
                .map(|(k, _)| k.clone())
        {
            sessions.remove(&oldest);
        }
        sessions.insert(
            sid.clone(),
            Session {
                person,
                email,
                refresh: hash(&secret),
                previous: None,
                rotated: now,
                created: now,
                until: now + self.settings.refresh_ttl,
            },
        );
        Ok(format!("{sid}.{secret}"))
    }

    /// Trades a refresh cookie for new tokens, if `still_in` says the person
    /// is still someone the tracker knows by that email. A cookie used again
    /// after the grace period ends the session: one of its holders is not
    /// its owner.
    pub(crate) fn refresh(
        &self,
        cookie: &str,
        still_in: impl Fn(&Key, &str) -> bool,
    ) -> Option<Issued> {
        let (sid, secret) = cookie.split_once('.')?;
        let now = self.now();
        let mut sessions = self.sessions.lock().expect("sessions lock");
        let s = sessions.get_mut(sid)?;
        let presented = hash(secret);
        let current = provider::same(&presented, &s.refresh);
        let grace = !current
            && s.previous
                .as_deref()
                .is_some_and(|p| provider::same(&presented, p))
            && now < s.rotated + REUSE_GRACE_SECS;
        if s.until <= now || (!current && !grace) || !still_in(&s.person, &s.email) {
            sessions.remove(sid);
            return None;
        }
        let refresh = if current {
            let secret = draw().ok()?;
            s.previous = Some(std::mem::replace(&mut s.refresh, hash(&secret)));
            s.rotated = now;
            Some(format!("{sid}.{secret}"))
        } else {
            None
        };
        let (person, email) = (s.person.clone(), s.email.clone());
        drop(sessions);
        let ttl = self.settings.access_ttl;
        let sub = format!("person:{}", person.as_str());
        let claims = |aud: &str| {
            json!({
                "iss": self.settings.issuer, "sub": sub, "aud": aud,
                "iat": now, "exp": now + ttl, "jti": draw().unwrap_or_default(), "sid": sid,
            })
        };
        let mut access = claims(TRACKER_AUDIENCE);
        access["email"] = json!(email);
        let id_token = self.settings.gateway.as_ref().map(|g| {
            let mut c = claims(&g.client_id);
            c["name"] = json!(person.as_str());
            self.keys.sign(&c)
        });
        Some(Issued {
            person,
            email,
            access_token: self.keys.sign(&access),
            id_token,
            expires_in: ttl,
            refresh,
        })
    }

    /// Ends the session a refresh cookie names, if the cookie is its current
    /// or previous one.
    pub(crate) fn logout(&self, cookie: &str) {
        let Some((sid, secret)) = cookie.split_once('.') else {
            return;
        };
        let presented = hash(secret);
        let mut sessions = self.sessions.lock().expect("sessions lock");
        if let Some(s) = sessions.get(sid)
            && (provider::same(&presented, &s.refresh)
                || s.previous
                    .as_deref()
                    .is_some_and(|p| provider::same(&presented, p)))
        {
            sessions.remove(sid);
        }
    }

    /// The person an access token names, when it is the tracker's own, for
    /// the tracker, unexpired, and its session is live.
    pub(crate) fn person(&self, token: &str) -> Option<Key> {
        let claims = self.keys.verify(token)?;
        let str_of = |k: &str| claims.get(k).and_then(Value::as_str);
        if str_of("iss") != Some(self.settings.issuer.as_str())
            || str_of("aud") != Some(TRACKER_AUDIENCE)
        {
            return None;
        }
        let exp = claims.get("exp").and_then(Value::as_u64)?;
        if exp <= self.now() {
            return None;
        }
        let person = Key::new(str_of("sub")?.strip_prefix("person:")?).ok()?;
        let sessions = self.sessions.lock().expect("sessions lock");
        let s = sessions.get(str_of("sid")?)?;
        (s.person == person && s.until > self.now()).then_some(person)
    }

    /// An ID token for an agent or a worker of `team`, for the Felix
    /// control plane's exchange. None when no agent audience is configured.
    pub(crate) fn agent_token(&self, team: &str, agent: &str) -> Option<String> {
        let aud = self.settings.agent_audience.as_deref()?;
        let now = self.now();
        // Workers' names have a `-`, agents' never do (docs/design/supervise.md).
        let kind = if agent.contains('-') {
            "worker"
        } else {
            "agent"
        };
        Some(self.keys.sign(&json!({
            "iss": self.settings.issuer, "sub": format!("{kind}:{team}/{agent}"), "aud": aud,
            "iat": now, "exp": now + AGENT_TOKEN_SECS, "jti": draw().ok()?, "team": team,
        })))
    }

    #[cfg(test)]
    pub(crate) fn sign_for_test(&self, claims: &Value) -> String {
        self.keys.sign(claims)
    }
}

/// Where a login may send the browser back to: a path on the dashboard's
/// own origin, or `/`.
pub(crate) fn safe_return(path: &str) -> String {
    let ok = path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains('\\')
        && path.len() <= 512
        && !path.chars().any(char::is_control);
    if ok { path.to_owned() } else { "/".into() }
}

fn hash(value: &str) -> String {
    TokenHash::of(value).as_str().to_owned()
}

/// 256 random bits, base64url.
fn draw() -> Result<String, Fail> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| Fail::Busy)?;
    Ok(jwt::b64(&bytes))
}

#[cfg(test)]
mod tests;
