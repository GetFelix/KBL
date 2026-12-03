//! An identity provider as the tracker talks to it: an OIDC provider (Entra,
//! Keycloak, the dev stack's stand-in) or GitHub's OAuth2. The tracker makes
//! every call server side; the browser only follows redirects.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::Url;
use serde_json::{Map, Value};

use super::Fail;
use super::jwt::Parts;
use super::settings::{Kind, ProviderSettings, check_scheme};

/// How long discovery and the JWKS are kept.
const CACHE_SECS: u64 = 3600;
/// The least time between two JWKS fetches for a `kid` the cache lacks, so
/// tokens naming made-up keys cannot make the tracker hammer the IdP.
const REFETCH_SECS: u64 = 30;
/// How long a failed discovery is remembered, so logins while the IdP is
/// down fail at once instead of each waiting on its own fetch.
pub(crate) const FAILED_SECS: u64 = 30;
/// Clock skew allowed on `exp` and `iat`.
pub(crate) const SKEW_SECS: u64 = 60;
/// The largest answer read from an IdP.
const MAX_BODY: usize = 256 * 1024;

struct Meta {
    authorize: String,
    token: Url,
    jwks: Url,
}

/// Why a sign-in failed at the IdP, split by whether the code was spent: a
/// state may be given back only when its code never was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failed {
    /// The IdP refused the code, or was never asked to trade it.
    Untraded,
    /// The IdP traded the code, or may have, and then this went wrong.
    Traded(Fail),
}

impl From<Fail> for Failed {
    fn from(f: Fail) -> Self {
        Failed::Traded(f)
    }
}

pub(crate) struct Provider {
    pub(crate) s: ProviderSettings,
    http: reqwest::Client,
    /// The last discovery, or its failure, and when.
    meta: Mutex<Option<(u64, Option<Arc<Meta>>)>>,
    /// Held while discovery is fetched, so only one fetch is in flight.
    fetching: tokio::sync::Mutex<()>,
    jwks: Mutex<Option<(u64, Arc<Value>)>>,
}

impl Provider {
    pub(crate) fn new(s: ProviderSettings) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("kbl-tracker/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("an HTTP client");
        Self {
            s,
            http,
            meta: Mutex::new(None),
            fetching: tokio::sync::Mutex::new(()),
            jwks: Mutex::new(None),
        }
    }

    /// The URL the browser is sent to.
    pub(crate) async fn authorize_url(
        &self,
        now: u64,
        redirect_uri: &str,
        state: &str,
        nonce: &str,
        challenge: &str,
    ) -> Result<String, Fail> {
        let base = match self.s.kind {
            Kind::Oidc => self.meta(now).await?.authorize.clone(),
            Kind::Github => format!("{}/login/oauth/authorize", self.s.issuer),
        };
        let mut url = Url::parse(&base).map_err(|_| Fail::Idp)?;
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("response_type", "code")
                .append_pair("client_id", &self.s.client_id)
                .append_pair("redirect_uri", redirect_uri)
                .append_pair("scope", &self.s.scopes)
                .append_pair("state", state)
                .append_pair("code_challenge", challenge)
                .append_pair("code_challenge_method", "S256");
            if self.s.kind == Kind::Oidc {
                q.append_pair("nonce", nonce);
            }
        }
        Ok(url.into())
    }

    /// Trades the code and answers the person's verified email, lowercased.
    pub(crate) async fn email(
        &self,
        now: u64,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
        nonce: &str,
    ) -> Result<String, Failed> {
        let email = match self.s.kind {
            Kind::Oidc => {
                self.oidc_email(now, code, verifier, redirect_uri, nonce)
                    .await?
            }
            Kind::Github => self.github_email(code, verifier, redirect_uri).await?,
        };
        let email = email.trim().to_ascii_lowercase();
        let Some((local, domain)) = email.rsplit_once('@') else {
            return Err(Fail::Unverified.into());
        };
        if local.is_empty() || domain.is_empty() {
            return Err(Fail::Unverified.into());
        }
        if !self.s.allowed_domains.is_empty() && !self.s.allowed_domains.iter().any(|d| d == domain)
        {
            return Err(Fail::Domain.into());
        }
        Ok(email)
    }

    async fn oidc_email(
        &self,
        now: u64,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
        nonce: &str,
    ) -> Result<String, Failed> {
        let meta = self.meta(now).await.map_err(|_| Failed::Untraded)?;
        let answer = self
            .trade(
                meta.token.clone(),
                &[
                    ("grant_type", "authorization_code"),
                    ("code", code),
                    ("redirect_uri", redirect_uri),
                    ("client_id", &self.s.client_id),
                    ("client_secret", &self.s.client_secret),
                    ("code_verifier", verifier),
                ],
            )
            .await?;
        let id_token = answer
            .get("id_token")
            .and_then(Value::as_str)
            .ok_or(Fail::Idp)?;
        let parts = Parts::of(id_token).ok_or(Fail::Token)?;
        let mut jwks = self.jwks(now, &meta, false).await?;
        if !parts.signed_by(&jwks) {
            jwks = self.jwks(now, &meta, true).await?;
            if !parts.signed_by(&jwks) {
                return Err(Fail::Token.into());
            }
        }
        let claims = &parts.claims;
        self.check_claims(claims, now, nonce)?;
        let email = claims
            .get(&self.s.email_claim)
            .and_then(Value::as_str)
            .ok_or(Fail::Unverified)?;
        if let Some(claim) = &self.s.verified_claim {
            let verified = match claims.get(claim) {
                Some(Value::Bool(b)) => *b,
                Some(Value::String(s)) => s == "true",
                _ => false,
            };
            if !verified {
                return Err(Fail::Unverified.into());
            }
        }
        Ok(email.to_owned())
    }

    fn check_claims(&self, c: &Map<String, Value>, now: u64, nonce: &str) -> Result<(), Fail> {
        let str_of = |k: &str| c.get(k).and_then(Value::as_str);
        if str_of("iss") != Some(self.s.issuer.as_str()) {
            return Err(Fail::Token);
        }
        let client = self.s.client_id.as_str();
        let audiences: Vec<&str> = match c.get("aud") {
            Some(Value::String(a)) => vec![a.as_str()],
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if !audiences.contains(&client) {
            return Err(Fail::Token);
        }
        // OIDC Core 3.1.3.7: with other audiences, `azp` must be this client.
        match str_of("azp") {
            Some(azp) if azp != client => return Err(Fail::Token),
            None if audiences.len() > 1 => return Err(Fail::Token),
            _ => {}
        }
        let exp = c.get("exp").and_then(Value::as_u64).ok_or(Fail::Token)?;
        let iat = c.get("iat").and_then(Value::as_u64).ok_or(Fail::Token)?;
        if exp + SKEW_SECS <= now || iat > now + SKEW_SECS {
            return Err(Fail::Token);
        }
        if !same(str_of("nonce").unwrap_or(""), nonce) {
            return Err(Fail::Token);
        }
        Ok(())
    }

    async fn github_email(
        &self,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<String, Failed> {
        let token_url = Url::parse(&format!("{}/login/oauth/access_token", self.s.issuer))
            .map_err(|_| Failed::Untraded)?;
        let answer = self
            .trade(
                self.back(token_url),
                &[
                    ("client_id", &self.s.client_id),
                    ("client_secret", &self.s.client_secret),
                    ("code", code),
                    ("redirect_uri", redirect_uri),
                    ("code_verifier", verifier),
                ],
            )
            .await?;
        // GitHub refuses a code with a 200 and an `error`, such as
        // `bad_verification_code` for one already used.
        let access = answer
            .get("access_token")
            .and_then(Value::as_str)
            .ok_or(Failed::Untraded)?;
        let url = Url::parse(&format!("{}/user/emails", self.s.api_url)).map_err(|_| Fail::Idp)?;
        let res = self
            .http
            .get(self.back(url))
            .bearer_auth(access)
            .header("accept", "application/vnd.github+json")
            .send()
            .await
            .map_err(|_| Fail::Idp)?;
        let emails = read_json(res).await?;
        let primary = emails
            .as_array()
            .ok_or(Fail::Idp)?
            .iter()
            .find(|e| e.get("primary").and_then(Value::as_bool) == Some(true))
            .ok_or(Fail::Unverified)?;
        if primary.get("verified").and_then(Value::as_bool) != Some(true) {
            return Err(Fail::Unverified.into());
        }
        Ok(primary
            .get("email")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or(Fail::Unverified)?)
    }

    /// Posts the code to the token endpoint. An error status is a refusal;
    /// a lost answer may have traded the code, so it counts as traded.
    async fn trade(&self, url: Url, form: &[(&str, &str)]) -> Result<Value, Failed> {
        let res = self
            .http
            .post(url)
            .header("accept", "application/json")
            .form(form)
            .send()
            .await
            .map_err(|_| Fail::Idp)?;
        if !res.status().is_success() {
            return Err(Failed::Untraded);
        }
        Ok(read_json(res).await?)
    }

    async fn meta(&self, now: u64) -> Result<Arc<Meta>, Fail> {
        if let Some(known) = self.cached_meta(now) {
            return known;
        }
        let _one = self.fetching.lock().await;
        if let Some(known) = self.cached_meta(now) {
            return known;
        }
        let fetched = self.fetch_meta().await;
        *self.meta.lock().expect("meta lock") = Some((now, fetched.as_ref().ok().cloned()));
        fetched
    }

    /// Discovery, or its failure, while still fresh.
    fn cached_meta(&self, now: u64) -> Option<Result<Arc<Meta>, Fail>> {
        match &*self.meta.lock().expect("meta lock") {
            Some((at, Some(meta))) if now < at + CACHE_SECS => Some(Ok(meta.clone())),
            Some((at, None)) if now < at + FAILED_SECS => Some(Err(Fail::Idp)),
            _ => None,
        }
    }

    async fn fetch_meta(&self) -> Result<Arc<Meta>, Fail> {
        let url = Url::parse(&format!(
            "{}/.well-known/openid-configuration",
            self.s.issuer
        ))
        .map_err(|_| Fail::Idp)?;
        let res = self
            .http
            .get(self.back(url))
            .send()
            .await
            .map_err(|_| Fail::Idp)?;
        if !res.status().is_success() {
            return Err(Fail::Idp);
        }
        let doc = read_json(res).await?;
        let field = |k: &str| doc.get(k).and_then(Value::as_str).ok_or(Fail::Idp);
        if field("issuer")? != self.s.issuer {
            eprintln!(
                "kbl-tracker: sign-in provider {}: discovery names another issuer",
                self.s.name
            );
            return Err(Fail::Idp);
        }
        let endpoint = |k: &str| -> Result<Url, Fail> {
            let url = Url::parse(field(k)?).map_err(|_| Fail::Idp)?;
            check_scheme(&url, self.s.allow_insecure_http, k).map_err(|_| Fail::Idp)?;
            Ok(url)
        };
        let authorize = endpoint("authorization_endpoint")?;
        let meta = Arc::new(Meta {
            authorize: authorize.into(),
            token: self.back(endpoint("token_endpoint")?),
            jwks: self.back(endpoint("jwks_uri")?),
        });
        Ok(meta)
    }

    async fn jwks(&self, now: u64, meta: &Meta, fresh: bool) -> Result<Arc<Value>, Fail> {
        if let Some((at, keys)) = &*self.jwks.lock().expect("jwks lock") {
            let young = now < at + REFETCH_SECS;
            if (!fresh && now < at + CACHE_SECS) || (fresh && young) {
                return Ok(keys.clone());
            }
        }
        let res = self
            .http
            .get(meta.jwks.clone())
            .send()
            .await
            .map_err(|_| Fail::Idp)?;
        if !res.status().is_success() {
            return Err(Fail::Idp);
        }
        let keys = Arc::new(read_json(res).await?);
        *self.jwks.lock().expect("jwks lock") = Some((now, keys.clone()));
        Ok(keys)
    }

    /// `url` with the issuer's origin swapped for `backchannel_url`'s, for a
    /// tracker that reaches the IdP at another address than browsers do.
    fn back(&self, url: Url) -> Url {
        let Some(back) = &self.s.backchannel else {
            return url;
        };
        let Ok(issuer) = Url::parse(&self.s.issuer) else {
            return url;
        };
        if url.origin() != issuer.origin() {
            return url;
        }
        let mut out = back.clone();
        out.set_path(url.path());
        out.set_query(url.query());
        out
    }
}

async fn read_json(mut res: reqwest::Response) -> Result<Value, Fail> {
    let mut body = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|_| Fail::Idp)? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_BODY {
            return Err(Fail::Idp);
        }
    }
    serde_json::from_slice(&body).map_err(|_| Fail::Idp)
}

/// Equal in time that depends on the lengths only.
pub(crate) fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= usize::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}
