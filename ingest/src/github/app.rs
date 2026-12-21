//! GitHub App credentials: sign a short-lived JWT with the App's private
//! key, trade it for an installation token, and keep that token until it is
//! about to expire. The key, the JWT and the token are never logged and
//! never put in an error.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ring::rand::SystemRandom;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::budget::Budget;
use crate::config::{AppConfig, Installation};
use crate::github::Res;

/// The JWT is backdated this far, so a clock a little ahead of GitHub's
/// does not make it "issued in the future".
const IAT_SKEW: u64 = 60;
/// GitHub refuses a JWT valid for more than ten minutes. The expiry is the
/// whole of that window counted from `iat`, so it stays under the limit.
const JWT_LIFETIME: u64 = 9 * 60;
/// A cached token is replaced once this little of its life is left.
const REFRESH_BEFORE: u64 = 5 * 60;
/// A token minted this recently is reused whatever its expiry says, so a
/// local clock far ahead of GitHub's does not mint on every request.
const REUSE_FOR: u64 = 60;

/// The most each installation token asks for, by GitHub App permission.
/// The App itself may hold more: saving a doc as a pull request needs
/// contents write, which only the tracker uses, with a person's own token.
/// Each token asks for the lesser of this and what the installation granted,
/// so ingest's tokens never carry contents write or anything it does not use.
pub(crate) const INGEST_PERMISSIONS: &[(&str, &str)] = &[
    ("actions", "write"),
    ("administration", "read"),
    ("checks", "read"),
    ("contents", "read"),
    ("issues", "write"),
    ("members", "read"),
    ("metadata", "read"),
    ("pull_requests", "write"),
    ("statuses", "read"),
];

/// The permissions a token asks for: each of ingest's, at the lower of its
/// ceiling and the installation's grant, and none the installation lacks.
/// None when the grant is not known: the token then carries the whole grant.
pub(crate) fn narrowed(granted: &Value) -> Option<Value> {
    let granted = granted.as_object()?;
    let rank = |level: &str| match level {
        "read" => Some(1),
        "write" => Some(2),
        "admin" => Some(3),
        _ => None,
    };
    let mut out = serde_json::Map::new();
    for (name, most) in INGEST_PERMISSIONS {
        let Some(has) = granted.get(*name).and_then(Value::as_str).and_then(rank) else {
            continue;
        };
        let level = if has >= rank(most).unwrap_or(1) {
            *most
        } else {
            "read"
        };
        out.insert((*name).to_owned(), json!(level));
    }
    Some(Value::Object(out))
}

/// The most repositories GitHub lets one installation token name.
const MAX_REPOS: usize = 500;

/// The leased repos, as `owner/name`, or none for a worker with no lease,
/// whose token then reaches the whole installation.
pub(crate) type Leased = Arc<dyn Fn() -> Option<Vec<String>> + Send + Sync>;

/// The repository names of the chunk of `leased` that holds `repo`
/// (`owner/name`), or none when it is not leased.
fn chunk_of(mut leased: Vec<String>, repo: &str) -> Option<Vec<String>> {
    leased.sort_by_key(|r| r.to_ascii_lowercase());
    let at = leased.iter().position(|r| r.eq_ignore_ascii_case(repo))?;
    let start = at / MAX_REPOS * MAX_REPOS;
    Some(
        leased[start..(start + MAX_REPOS).min(leased.len())]
            .iter()
            .map(|r| r.split_once('/').map_or(r.as_str(), |(_, n)| n).to_owned())
            .collect(),
    )
}

/// Unix seconds. A function so tests move time.
pub(crate) type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;
/// Where progress lines go. A function so tests can read them.
pub(crate) type Log = Arc<dyn Fn(&str) + Send + Sync>;

pub(crate) fn system_clock() -> Clock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    })
}

pub(crate) fn stderr_log() -> Log {
    Arc::new(|m| eprintln!("kbl-ingest: {m}"))
}

/// GitHub's `422` to a mint: it cannot name these repositories.
#[derive(Debug)]
struct Unprocessable(String);

impl fmt::Display for Unprocessable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unprocessable {}

struct Cached {
    token: String,
    expires_at: u64,
    /// Local clock reading at the mint.
    minted_at: u64,
}

pub(crate) struct AppAuth {
    app_id: String,
    installation: Installation,
    key: RsaKeyPair,
    api: String,
    client: reqwest::Client,
    clock: Clock,
    log: Log,
    /// Charged for the mint and the installation lookup, which are requests
    /// to the vendor like any other.
    budget: Option<Arc<Budget>>,
    // Held across the mint, so requests that arrive together mint once.
    // Keyed by the repositories the token names; none names them all.
    cache: Mutex<BTreeMap<Vec<String>, Cached>>,
    leased: Option<Leased>,
    /// Chunks GitHub refused to mint for, such as one naming a repository
    /// the installation does not hold.
    refused: std::sync::Mutex<BTreeSet<Vec<String>>>,
    installation_id: Mutex<Option<u64>>,
    /// What the installation granted the App, as GitHub last said.
    granted: Mutex<Option<Value>>,
}

impl fmt::Debug for AppAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppAuth")
            .field("app_id", &self.app_id)
            .finish_non_exhaustive()
    }
}

impl AppAuth {
    pub(crate) fn new(cfg: &AppConfig, api: &str, clock: Clock, log: Log) -> Result<Self> {
        // The key signs every mint, so like the tracker's token file it must
        // be private to its owner; a looser file refuses the start.
        check_key_mode(&cfg.private_key_file)?;
        if !api.starts_with("https://") {
            log(&format!(
                "warning: the GitHub api base {api} is not https; the App JWT and installation tokens would cross the network in the clear"
            ));
        }
        let pem = std::fs::read_to_string(&cfg.private_key_file).with_context(|| {
            format!(
                "read the GitHub App private key {}",
                cfg.private_key_file.display()
            )
        })?;
        let key = parse_key(&pem).with_context(|| {
            format!(
                "load the GitHub App private key {}",
                cfg.private_key_file.display()
            )
        })?;
        Ok(Self {
            app_id: cfg.id.clone(),
            installation: cfg.installation.clone(),
            key,
            api: api.trim_end_matches('/').to_owned(),
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(30))
                .user_agent("kbl-ingest")
                .build()?,
            clock,
            log,
            budget: None,
            cache: Mutex::new(BTreeMap::new()),
            leased: None,
            refused: std::sync::Mutex::default(),
            installation_id: Mutex::new(match cfg.installation {
                Installation::Id(id) => Some(id),
                _ => None,
            }),
            granted: Mutex::new(None),
        })
    }

    pub(crate) fn with_budget(mut self, budget: Arc<Budget>) -> Self {
        self.budget = Some(budget);
        self
    }

    /// Scopes each token to a chunk of the repos `leased` answers.
    pub(crate) fn scoped_to(mut self, leased: Leased) -> Self {
        self.leased = Some(leased);
        self
    }

    /// The App id, for error messages. Not a secret.
    pub(crate) fn id(&self) -> &str {
        &self.app_id
    }

    /// A token for the whole installation, minted if needed.
    #[cfg(test)]
    pub(crate) async fn token(&self) -> Result<String> {
        self.token_for(None).await
    }

    /// A token with more than the refresh margin left, minted if needed, for a
    /// request about `repo`. A leased repo gets the token of its chunk of at
    /// most [`MAX_REPOS`]. A request about no repo, or one outside the leases
    /// (a read of a pull request elsewhere), gets the whole installation's.
    pub(crate) async fn token_for(&self, repo: Option<&str>) -> Result<String> {
        let chunk = repo.and_then(|repo| chunk_of(self.leased.as_ref()?()?, repo));
        let Some(chunk) = chunk else {
            return self.cached(Vec::new()).await;
        };
        let refused = self
            .refused
            .lock()
            .expect("refused chunks")
            .contains(&chunk);
        if !refused {
            match self.cached(chunk.clone()).await {
                Err(e) if e.is::<Unprocessable>() => {
                    (self.log)(&format!(
                        "{e}; minting a token for each of these {} repositories alone",
                        chunk.len()
                    ));
                    self.refused.lock().expect("refused chunks").insert(chunk);
                }
                other => return other,
            }
        }
        let name = repo.and_then(|r| r.split_once('/')).map(|(_, n)| n);
        self.cached(name.into_iter().map(str::to_owned).collect())
            .await
    }

    async fn cached(&self, repos: Vec<String>) -> Result<String> {
        let mut cache = self.cache.lock().await;
        let now = (self.clock)();
        if let Some(c) = cache.get(&repos)
            && (c.expires_at > now + REFRESH_BEFORE
                || (c.minted_at..c.minted_at + REUSE_FOR).contains(&now))
        {
            return Ok(c.token.clone());
        }
        let fresh = self.mint(now, &repos).await?;
        let token = fresh.token.clone();
        // Chunks move as leases do; an expired one is not minted again.
        cache.retain(|_, c| c.expires_at > now);
        cache.insert(repos, fresh);
        Ok(token)
    }

    /// Drops the cached token, for GitHub having refused it.
    pub(crate) async fn forget(&self, token: &str) {
        // Another request may have refreshed already; keep that one.
        self.cache.lock().await.retain(|_, c| c.token != token);
    }

    /// The login this App's comments carry, `<slug>[bot]`, which GitHub gives
    /// only to the App's own JWT, not to an installation token.
    pub(crate) async fn bot_login(&self) -> Result<String> {
        let jwt = self.jwt((self.clock)())?;
        let (status, body) = self
            .call("GET", &format!("{}/app", self.api), &jwt, None)
            .await?;
        if status != 200 {
            bail!(
                "GitHub would not name App {} ({status}): {}",
                self.app_id,
                message(&body)
            );
        }
        let slug = body["slug"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("GitHub's App answer has no slug"))?;
        Ok(format!("{slug}[bot]"))
    }

    async fn mint(&self, now: u64, repos: &[String]) -> Result<Cached> {
        let jwt = self.jwt(now)?;
        // A looked-up installation id goes stale when the App is uninstalled
        // and installed again, so a refused id is dropped and found once more.
        let mut rediscovered = false;
        let (id, status, body) = loop {
            let id = self.installation_id(&jwt).await?;
            let url = format!("{}/app/installations/{id}/access_tokens", self.api);
            let ask = self.granted(&jwt, id).await.as_ref().and_then(narrowed);
            let mut body = serde_json::Map::new();
            if let Some(p) = ask {
                body.insert("permissions".into(), p);
            }
            if !repos.is_empty() {
                body.insert("repositories".into(), json!(repos));
            }
            let body = (!body.is_empty()).then_some(Value::Object(body));
            let (status, body) = self.call("POST", &url, &jwt, body.as_ref()).await?;
            let stale = status == 404 || status == 401;
            if stale && !rediscovered && !matches!(self.installation, Installation::Id(_)) {
                rediscovered = true;
                *self.installation_id.lock().await = None;
                *self.granted.lock().await = None;
                (self.log)(&format!(
                    "GitHub answered {status} for installation {id}; looking the installation up again"
                ));
                continue;
            }
            break (id, status, body);
        };
        if status == 422 && !repos.is_empty() {
            return Err(anyhow::Error::new(Unprocessable(format!(
                "GitHub would not mint a token naming {} repositories: {}",
                repos.len(),
                message(&body)
            ))));
        }
        if status != 201 && status != 200 {
            bail!(
                "GitHub refused to mint an installation token for App {} installation {id} ({status}): {}",
                self.app_id,
                message(&body)
            );
        }
        let token = body["token"]
            .as_str()
            .filter(|t| !t.is_empty())
            .ok_or_else(|| anyhow!("GitHub's installation token answer has no token"))?
            .to_owned();
        let expires_at = body["expires_at"]
            .as_str()
            .and_then(super::parse_utc_ms)
            .map(|ms| ms / 1000)
            .ok_or_else(|| anyhow!("GitHub's installation token answer has no valid expires_at"))?;
        (self.log)(&format!(
            "minted a GitHub installation token for installation {id}, {}s of life",
            expires_at.saturating_sub(now)
        ));
        Ok(Cached {
            token,
            expires_at,
            minted_at: now,
        })
    }

    async fn installation_id(&self, jwt: &str) -> Result<u64> {
        let mut known = self.installation_id.lock().await;
        if let Some(id) = *known {
            return Ok(id);
        }
        let path = match &self.installation {
            Installation::Repo(r) => format!("repos/{r}/installation"),
            Installation::Org(o) => format!("orgs/{o}/installation"),
            Installation::Id(_) => unreachable!("an id is known from the start"),
        };
        let (status, body) = self
            .call("GET", &format!("{}/{path}", self.api), jwt, None)
            .await?;
        if status != 200 {
            bail!(
                "GitHub would not say which installation serves {path} ({status}): {}",
                message(&body)
            );
        }
        let id = body["id"]
            .as_u64()
            .ok_or_else(|| anyhow!("GitHub's installation answer has no id"))?;
        *known = Some(id);
        if body["permissions"].is_object() {
            *self.granted.lock().await = Some(body["permissions"].clone());
        }
        Ok(id)
    }

    /// What installation `id` granted the App: from its lookup, or asked
    /// once for an id the config fixed. None when GitHub would not say; the
    /// token then asks for nothing narrower than the installation.
    async fn granted(&self, jwt: &str, id: u64) -> Option<Value> {
        let mut granted = self.granted.lock().await;
        if granted.is_none() {
            let url = format!("{}/app/installations/{id}", self.api);
            match self.call("GET", &url, jwt, None).await {
                Ok((200, body)) if body["permissions"].is_object() => {
                    *granted = Some(body["permissions"].clone());
                }
                Ok((status, _)) => (self.log)(&format!(
                    "GitHub answered {status} for installation {id}'s permissions; its tokens are not narrowed"
                )),
                Err(e) => (self.log)(&format!(
                    "could not read installation {id}'s permissions ({e:#}); its tokens are not narrowed"
                )),
            }
        }
        granted.clone()
    }

    async fn call(
        &self,
        method: &str,
        url: &str,
        jwt: &str,
        body: Option<&Value>,
    ) -> Result<(u16, Value)> {
        let res = match &self.budget {
            Some(b) => b.metered(self.send(method, url, jwt, body)).await?,
            None => self.send(method, url, jwt, body).await?,
        };
        Ok((res.status, res.body))
    }

    async fn send(&self, method: &str, url: &str, jwt: &str, body: Option<&Value>) -> Result<Res> {
        let mut req = self
            .client
            .request(reqwest::Method::from_bytes(method.as_bytes())?, url)
            .bearer_auth(jwt)
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28");
        if let Some(b) = body {
            req = req.json(b);
        }
        let res = req
            .send()
            .await
            // A reqwest error can carry the URL but never a header.
            .with_context(|| format!("reach {url}"))?;
        let status = res.status().as_u16();
        let headers = res
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_owned(), v.to_str().ok()?.to_owned())))
            .collect();
        Ok(Res {
            status,
            headers,
            body: res.json().await.unwrap_or(Value::Null),
        })
    }

    fn jwt(&self, now: u64) -> Result<String> {
        let iat = now.saturating_sub(IAT_SKEW);
        let claims = json!({ "iat": iat, "exp": iat + JWT_LIFETIME, "iss": self.app_id });
        let head = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
        let mut signing = format!("{head}.{}", URL_SAFE_NO_PAD.encode(claims.to_string()));
        let mut sig = vec![0; self.key.public().modulus_len()];
        self.key
            .sign(
                &RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                signing.as_bytes(),
                &mut sig,
            )
            .map_err(|_| anyhow!("sign the GitHub App JWT"))?;
        signing.push('.');
        signing.push_str(&URL_SAFE_NO_PAD.encode(sig));
        Ok(signing)
    }
}

pub(crate) fn check_key_mode(path: &std::path::Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)
            .with_context(|| format!("read the GitHub App private key {}", path.display()))?
            .permissions()
            .mode()
            & 0o777;
        anyhow::ensure!(
            mode == 0o600 || mode == 0o400,
            "the GitHub App private key {} has mode {mode:o}; set it to 600 or 400",
            path.display()
        );
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// GitHub's `message`, with any known secret shape cut out.
fn message(body: &Value) -> String {
    let m = body["message"].as_str().unwrap_or("no message");
    kbl_core::redact::redact(m).into_owned()
}

/// An RSA key in PEM, as GitHub hands it out (PKCS#1) or as PKCS#8.
fn parse_key(pem: &str) -> Result<RsaKeyPair> {
    let mut label = None;
    let mut b64 = String::new();
    for line in pem.lines().map(str::trim) {
        if let Some(l) = line
            .strip_prefix("-----BEGIN ")
            .and_then(|l| l.strip_suffix("-----"))
        {
            label = Some(l.to_owned());
        } else if line.starts_with("-----") || line.contains(':') {
            continue;
        } else if label.is_some() {
            b64.push_str(line);
        }
    }
    // The decoder's own error would not echo the input, but say less anyway.
    let der = STANDARD
        .decode(b64)
        .map_err(|_| anyhow!("the key is not valid PEM"))?;
    let pair = match label.as_deref() {
        Some("RSA PRIVATE KEY") => RsaKeyPair::from_der(&der),
        Some("PRIVATE KEY") => RsaKeyPair::from_pkcs8(&der),
        _ => bail!("the key must be a PEM `RSA PRIVATE KEY` or `PRIVATE KEY`"),
    };
    pair.map_err(|_| anyhow!("the key is not a usable RSA private key (2048 bits or more)"))
}

#[cfg(test)]
mod tests;
