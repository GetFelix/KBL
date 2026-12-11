//! The sign-in file (`KBL_SIGN_IN_FILE`): the issuer, its keys, the gateway
//! the dashboard connects to, and the identity providers. Docs:
//! docs/design/sign-in.md "Configuration".

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use reqwest::Url;
use serde::Deserialize;

/// The access token's audience: the tracker. Never a Felix audience.
pub(crate) const TRACKER_AUDIENCE: &str = "kbl-tracker";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    public_url: String,
    issuer: Option<String>,
    signing_key_file: PathBuf,
    #[serde(default)]
    previous_key_files: Vec<PathBuf>,
    /// Writes a new key to `signing_key_file` when it is missing. For a local tracker.
    #[serde(default)]
    generate_key: bool,
    #[serde(default = "default_access_ttl")]
    access_ttl_secs: u64,
    #[serde(default = "default_refresh_ttl")]
    refresh_ttl_secs: u64,
    #[serde(default)]
    allow_token_paste: bool,
    gateway: Option<Gateway>,
    agent_audience: Option<String>,
    #[serde(default)]
    providers: Vec<ProviderFile>,
}

fn default_access_ttl() -> u64 {
    900
}

fn default_refresh_ttl() -> u64 {
    12 * 3600
}

/// Where the dashboard connects once a person is signed in.
#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Gateway {
    pub(crate) url: String,
    pub(crate) room: String,
    /// The gateway ID token's audience, one of the tenant's audiences for the
    /// tracker issuer.
    pub(crate) client_id: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Oidc,
    Github,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProviderFile {
    name: String,
    label: Option<String>,
    kind: Kind,
    issuer: Option<String>,
    client_id: String,
    client_secret_file: PathBuf,
    #[serde(default = "default_email_claim")]
    email_claim: String,
    /// Missing: `email_verified`. `null`: trust the email, allowed only with
    /// `allowed_domains`.
    #[serde(default, deserialize_with = "present")]
    email_verified_claim: Option<Option<String>>,
    #[serde(default)]
    allowed_domains: Vec<String>,
    scopes: Option<Vec<String>>,
    backchannel_url: Option<String>,
    #[serde(default)]
    allow_insecure_http: bool,
    web_url: Option<String>,
    api_url: Option<String>,
}

fn default_email_claim() -> String {
    "email".into()
}

fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

/// The file, checked, with its secrets read.
pub(crate) struct Settings {
    /// The browser-facing origin, no trailing slash.
    pub(crate) public_url: String,
    pub(crate) issuer: String,
    pub(crate) signing_key: String,
    pub(crate) previous_keys: Vec<String>,
    pub(crate) access_ttl: u64,
    pub(crate) refresh_ttl: u64,
    pub(crate) allow_token_paste: bool,
    pub(crate) gateway: Option<Gateway>,
    pub(crate) agent_audience: Option<String>,
    pub(crate) providers: Vec<ProviderSettings>,
}

impl Settings {
    /// Whether the refresh cookie gets `Secure`: always, except for a plain
    /// HTTP public URL, which is allowed on loopback only.
    pub(crate) fn secure(&self) -> bool {
        self.public_url.starts_with("https://")
    }
}

pub(crate) struct ProviderSettings {
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) kind: Kind,
    /// The `iss` of the provider's ID tokens. For GitHub, its web URL.
    pub(crate) issuer: String,
    pub(crate) client_id: String,
    pub(crate) client_secret: String,
    pub(crate) email_claim: String,
    pub(crate) verified_claim: Option<String>,
    pub(crate) allowed_domains: Vec<String>,
    pub(crate) scopes: String,
    pub(crate) backchannel: Option<Url>,
    pub(crate) allow_insecure_http: bool,
    pub(crate) api_url: String,
}

impl Settings {
    pub(crate) fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("read the sign-in file {}", path.display()))?;
        let file: File = serde_json::from_str(&text)
            .with_context(|| format!("parse the sign-in file {}", path.display()))?;
        let base = path.parent().unwrap_or(Path::new("."));
        Self::from_file(file, base, &|p| read_secret(p))
            .with_context(|| format!("the sign-in file {}", path.display()))
    }

    #[cfg(test)]
    pub(crate) fn parse(text: &str, secrets: &dyn Fn(&Path) -> Result<String>) -> Result<Self> {
        Self::from_file(serde_json::from_str(text)?, Path::new("."), secrets)
    }

    fn from_file(
        file: File,
        base: &Path,
        secrets: &dyn Fn(&Path) -> Result<String>,
    ) -> Result<Self> {
        let resolve = |p: &Path| -> PathBuf {
            if p.is_absolute() {
                p.to_owned()
            } else {
                base.join(p)
            }
        };
        let public_url = origin(&file.public_url, "public_url")?;
        let issuer = match file.issuer {
            Some(i) => i.trim_end_matches('/').to_owned(),
            None => public_url.clone(),
        };
        anyhow::ensure!(
            (60..=3600).contains(&file.access_ttl_secs),
            "access_ttl_secs must be 60 to 3600"
        );
        anyhow::ensure!(
            (file.access_ttl_secs..=30 * 86_400).contains(&file.refresh_ttl_secs),
            "refresh_ttl_secs must be at least access_ttl_secs and at most 30 days"
        );
        if let Some(g) = &file.gateway {
            anyhow::ensure!(
                g.url.starts_with("ws://") || g.url.starts_with("wss://"),
                "gateway.url must be a ws:// or wss:// URL"
            );
            anyhow::ensure!(
                !g.client_id.is_empty() && g.client_id != TRACKER_AUDIENCE,
                "gateway.client_id must be set and must not be {TRACKER_AUDIENCE}"
            );
        }
        if let Some(a) = &file.agent_audience {
            anyhow::ensure!(
                !a.is_empty()
                    && a != TRACKER_AUDIENCE
                    && file.gateway.as_ref().is_none_or(|g| &g.client_id != a),
                "agent_audience must differ from {TRACKER_AUDIENCE} and gateway.client_id: an audience per use"
            );
        }
        let key_path = resolve(&file.signing_key_file);
        if file.generate_key && !key_path.exists() {
            write_new_key(&key_path)?;
        }
        let signing_key = secrets(&key_path)?;
        let previous_keys = file
            .previous_key_files
            .iter()
            .map(|p| secrets(&resolve(p)))
            .collect::<Result<Vec<_>>>()?;
        let mut providers: Vec<ProviderSettings> = Vec::new();
        for p in file.providers {
            let name = p.name.clone();
            let provider =
                provider(p, &resolve, secrets).with_context(|| format!("the provider {name:?}"))?;
            anyhow::ensure!(
                providers.iter().all(|o| o.name != provider.name),
                "the provider {name:?} is listed twice"
            );
            providers.push(provider);
        }
        Ok(Self {
            public_url,
            issuer,
            signing_key,
            previous_keys,
            access_ttl: file.access_ttl_secs,
            refresh_ttl: file.refresh_ttl_secs,
            allow_token_paste: file.allow_token_paste,
            gateway: file.gateway,
            agent_audience: file.agent_audience,
            providers,
        })
    }
}

fn provider(
    p: ProviderFile,
    resolve: &dyn Fn(&Path) -> PathBuf,
    secrets: &dyn Fn(&Path) -> Result<String>,
) -> Result<ProviderSettings> {
    anyhow::ensure!(
        !p.name.is_empty()
            && p.name.len() <= 32
            && p.name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_'),
        "a provider's name is 1 to 32 of a-z, 0-9, - and _"
    );
    anyhow::ensure!(!p.client_id.is_empty(), "client_id is empty");
    let client_secret = secrets(&resolve(&p.client_secret_file))?.trim().to_owned();
    let verified_claim = match p.email_verified_claim {
        None => Some("email_verified".to_owned()),
        Some(c) => c,
    };
    let allowed_domains: Vec<String> = p
        .allowed_domains
        .iter()
        .map(|d| d.trim().trim_start_matches('@').to_ascii_lowercase())
        .collect();
    anyhow::ensure!(
        verified_claim.is_some() || !allowed_domains.is_empty(),
        "email_verified_claim is null, which needs allowed_domains: an unverified email from any domain is no identity"
    );
    let (issuer, scopes, api_url) = match p.kind {
        Kind::Oidc => {
            anyhow::ensure!(
                p.web_url.is_none() && p.api_url.is_none(),
                "web_url and api_url are for kind github"
            );
            let issuer = p.issuer.context("an oidc provider needs its issuer")?;
            let url = Url::parse(&issuer).context("issuer is not a URL")?;
            check_scheme(&url, p.allow_insecure_http, "issuer")?;
            let scopes = p
                .scopes
                .unwrap_or_else(|| vec!["openid".into(), "email".into(), "profile".into()]);
            anyhow::ensure!(
                scopes.iter().any(|s| s == "openid"),
                "scopes must include openid"
            );
            (
                issuer.trim_end_matches('/').to_owned(),
                scopes.join(" "),
                String::new(),
            )
        }
        Kind::Github => {
            anyhow::ensure!(p.issuer.is_none(), "a github provider has no issuer");
            let web = origin_or(p.web_url.as_deref(), "https://github.com", "web_url")?;
            let api = p
                .api_url
                .as_deref()
                .unwrap_or("https://api.github.com")
                .trim_end_matches('/')
                .to_owned();
            check_scheme(
                &Url::parse(&api).context("api_url is not a URL")?,
                p.allow_insecure_http,
                "api_url",
            )?;
            check_scheme(&Url::parse(&web)?, p.allow_insecure_http, "web_url")?;
            let scopes = p.scopes.unwrap_or_else(|| vec!["user:email".into()]);
            (web, scopes.join(" "), api)
        }
    };
    let backchannel = match p.backchannel_url {
        Some(b) => {
            let url = Url::parse(&b).context("backchannel_url is not a URL")?;
            check_scheme(&url, p.allow_insecure_http, "backchannel_url")?;
            Some(url)
        }
        None => None,
    };
    Ok(ProviderSettings {
        label: p.label.unwrap_or_else(|| p.name.clone()),
        name: p.name,
        kind: p.kind,
        issuer,
        client_id: p.client_id,
        client_secret,
        email_claim: p.email_claim,
        verified_claim,
        allowed_domains,
        scopes,
        backchannel,
        allow_insecure_http: p.allow_insecure_http,
        api_url,
    })
}

/// HTTPS, or plain HTTP to a loopback host or when allowed.
pub(crate) fn check_scheme(url: &Url, allow_http: bool, what: &str) -> Result<()> {
    match url.scheme() {
        "https" => Ok(()),
        "http" if allow_http || is_loopback(url) => Ok(()),
        _ => anyhow::bail!(
            "{what} must use https (http only for loopback, or with allow_insecure_http)"
        ),
    }
}

fn is_loopback(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// A scheme, host and port only, no trailing slash.
pub(crate) fn origin(raw: &str, what: &str) -> Result<String> {
    let url = Url::parse(raw).with_context(|| format!("{what} is not a URL"))?;
    anyhow::ensure!(
        (url.path() == "/" || url.path().is_empty())
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty(),
        "{what} must be an origin only, such as https://kbl.example.com"
    );
    check_scheme(&url, false, what)?;
    Ok(url.origin().ascii_serialization())
}

fn origin_or(raw: Option<&str>, default: &str, what: &str) -> Result<String> {
    let url = Url::parse(raw.unwrap_or(default)).with_context(|| format!("{what} is not a URL"))?;
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

/// A secret file, readable by its owner only, like the token file.
pub(crate) fn read_secret(path: &Path) -> Result<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)
            .with_context(|| format!("read {}", path.display()))?
            .permissions()
            .mode()
            & 0o777;
        anyhow::ensure!(
            mode == 0o600 || mode == 0o400,
            "{} has mode {mode:o}; set it to 600 or 400",
            path.display()
        );
    }
    std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))
}

fn write_new_key(path: &Path) -> Result<()> {
    use std::io::Write;
    let pem = super::jwt::Keys::generate_pem()?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .with_context(|| format!("create the signing key {}", path.display()))?;
    file.write_all(pem.as_bytes())?;
    eprintln!("kbl-tracker: generated a sign-in key in {}", path.display());
    Ok(())
}
