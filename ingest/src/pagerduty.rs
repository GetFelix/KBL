//! Incidents from PagerDuty (format 60). Each poll lists the incidents of
//! the mapped services created in the last `lookback_days`, at most
//! `incident_reads_per_poll` pages of 100, and writes each one as an
//! `incident` for the environment and repos its service maps to. A service
//! with no mapping is never asked for. The title stays off the log unless
//! `keep_titles` is set, since an incident's title can hold customer data.
//!
//! Nothing is created, acknowledged or resolved in PagerDuty: the token
//! needs read access only. The fold takes the same incident again only when
//! its resolution moved, so a restart that writes every listed incident
//! again costs refusals and nothing else; a run remembers what it wrote to
//! spare those.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use kbl_core::work::{
    IncidentSource, MAX_INCIDENT_ID, MAX_INCIDENT_REPOS, MAX_INCIDENT_TITLE, MAX_INCIDENT_URL,
    Target, WorkRecord,
};
use serde::Deserialize;
use serde_json::Value;

use crate::github::parse_utc_ms;
use crate::github::transport::{Req, Res, Transport};

const DAY_MS: u64 = 86_400_000;
/// Incidents one page lists, PagerDuty's most.
const PAGE: u64 = 100;
/// The most incidents a run remembers having written.
const MAX_REMEMBERED: usize = 10_000;

fn default_api() -> String {
    "https://api.pagerduty.com".into()
}

fn default_reads() -> u32 {
    5
}

fn default_lookback() -> u64 {
    7
}

/// `pagerduty` in the ingest config.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PagerdutyConfig {
    #[serde(default = "default_api")]
    pub(crate) api: String,
    /// A read-only REST API key (`incidents:read`), from the environment or
    /// a file, never from this config.
    pub(crate) token_env: Option<String>,
    pub(crate) token_file: Option<PathBuf>,
    /// Which services to read, and the environment and repos each one's
    /// incidents concern.
    pub(crate) services: Vec<ServiceMap>,
    /// Write incident titles to the log. Off unless set.
    #[serde(default)]
    pub(crate) keep_titles: bool,
    /// Pages of 100 incidents one poll may read.
    #[serde(default = "default_reads")]
    pub(crate) incident_reads_per_poll: u32,
    /// Days back from now an incident's creation may be.
    #[serde(default = "default_lookback")]
    pub(crate) lookback_days: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ServiceMap {
    pub(crate) service_id: String,
    pub(crate) env: String,
    /// `source:owner/name`, such as `github:GetFelix/felix`.
    pub(crate) repos: Vec<String>,
}

impl PagerdutyConfig {
    /// Checks the config, before any request.
    pub(crate) fn check(&self) -> Result<()> {
        ensure!(
            self.token_env.is_some() != self.token_file.is_some(),
            "pagerduty needs exactly one of token_env and token_file"
        );
        ensure!(
            self.api.starts_with("https://"),
            "pagerduty.api must be https"
        );
        ensure!(!self.services.is_empty(), "pagerduty.services is empty");
        ensure!(
            (1..=20).contains(&self.incident_reads_per_poll),
            "pagerduty.incident_reads_per_poll is 1 to 20"
        );
        ensure!(
            (1..=90).contains(&self.lookback_days),
            "pagerduty.lookback_days is 1 to 90"
        );
        let mut seen = std::collections::HashSet::new();
        for s in &self.services {
            ensure!(
                !s.service_id.is_empty() && s.service_id.bytes().all(|b| b.is_ascii_alphanumeric()),
                "a pagerduty service id is letters and digits"
            );
            ensure!(
                seen.insert(&s.service_id),
                "the pagerduty service {} is mapped twice",
                s.service_id
            );
            ensure!(
                kbl_core::work_fold::env_ok(&s.env),
                "the environment of pagerduty service {} is not a valid name",
                s.service_id
            );
            ensure!(
                (1..=MAX_INCIDENT_REPOS).contains(&s.repos.len()),
                "pagerduty service {} maps to 1 to {MAX_INCIDENT_REPOS} repos",
                s.service_id
            );
            for r in &s.repos {
                repo_target(r)?;
            }
        }
        Ok(())
    }
}

fn repo_target(r: &str) -> Result<Target> {
    let (source, repo) = r
        .split_once(':')
        .with_context(|| format!("{r}: a repo is source:owner/name"))?;
    ensure!(
        !source.is_empty() && repo.contains('/'),
        "{r}: a repo is source:owner/name"
    );
    Ok(Target {
        source: source.to_owned(),
        repo: repo.to_owned(),
    })
}

/// PagerDuty's REST API over HTTP, with its token header.
pub(crate) struct PdHttp {
    client: reqwest::Client,
    token_env: Option<String>,
    token_file: Option<PathBuf>,
}

impl PdHttp {
    pub(crate) fn new(cfg: &PagerdutyConfig) -> Result<Self> {
        Ok(Self {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(30))
                .user_agent("kbl-ingest")
                .build()?,
            token_env: cfg.token_env.clone(),
            token_file: cfg.token_file.clone(),
        })
    }

    /// Read for every request, so a rotated key is picked up.
    fn token(&self) -> Result<String> {
        let token = match (&self.token_env, &self.token_file) {
            (Some(name), _) => std::env::var(name).with_context(|| format!("{name} is not set"))?,
            (None, Some(p)) => std::fs::read_to_string(p)
                .with_context(|| format!("read the PagerDuty token file {}", p.display()))?,
            (None, None) => bail!("no PagerDuty token"),
        };
        let token = token.trim().to_owned();
        ensure!(!token.is_empty(), "the PagerDuty token is empty");
        Ok(token)
    }
}

impl Transport for PdHttp {
    async fn send(&self, req: Req) -> Result<Res> {
        ensure!(req.method == "GET", "ingest only reads PagerDuty");
        let token = self.token()?;
        let res = self
            .client
            .get(&req.url)
            .header("authorization", format!("Token token={token}"))
            .header("accept", "application/vnd.pagerduty+json;version=2")
            .send()
            .await
            .with_context(|| format!("reach {}", req.url))?;
        let status = res.status().as_u16();
        let headers: BTreeMap<String, String> = res
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_owned(), v.to_str().ok()?.to_owned())))
            .collect();
        let body = res.json().await.unwrap_or(Value::Null);
        Ok(Res {
            status,
            headers,
            body,
        })
    }
}

/// What a poll of PagerDuty found.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Read {
    /// The records to write: incidents new to this run, or whose resolution
    /// moved, with each one's id and resolution to remember once written.
    pub(crate) records: Vec<(String, Option<u64>, WorkRecord)>,
    pub(crate) pages: u32,
    /// The budget ran out before the listing did.
    pub(crate) more: bool,
}

pub(crate) struct Pagerduty<H> {
    api: String,
    http: H,
    services: Vec<(String, String, Vec<Target>)>,
    keep_titles: bool,
    reads: u32,
    lookback_ms: u64,
    /// Incidents this run wrote, with the resolution it wrote.
    written: Mutex<HashMap<String, Option<u64>>>,
}

/// `ms` as `YYYY-MM-DDTHH:MM:SSZ`.
fn iso(ms: u64) -> String {
    let secs = ms / 1000;
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

fn cut(s: &str, max: usize) -> String {
    let mut end = max.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].chars().filter(|c| !c.is_control()).collect()
}

impl<H: Transport> Pagerduty<H> {
    pub(crate) fn new(cfg: &PagerdutyConfig, http: H) -> Result<Self> {
        cfg.check()?;
        let services = cfg
            .services
            .iter()
            .map(|s| {
                let repos = s
                    .repos
                    .iter()
                    .map(|r| repo_target(r))
                    .collect::<Result<Vec<_>>>()?;
                Ok((s.service_id.clone(), s.env.clone(), repos))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            api: cfg.api.trim_end_matches('/').to_owned(),
            http,
            services,
            keep_titles: cfg.keep_titles,
            reads: cfg.incident_reads_per_poll,
            lookback_ms: cfg.lookback_days * DAY_MS,
            written: Mutex::new(HashMap::new()),
        })
    }

    fn url(&self, now_ms: u64, offset: u64) -> String {
        let mut url = format!(
            "{}/incidents?since={}&until={}&time_zone=UTC&sort_by=created_at:asc&limit={PAGE}&offset={offset}",
            self.api,
            iso(now_ms.saturating_sub(self.lookback_ms)),
            iso(now_ms),
        );
        for (id, _, _) in &self.services {
            url.push_str("&service_ids[]=");
            url.push_str(id);
        }
        url
    }

    /// The `incident` record for one listed incident, or none when it maps
    /// to no service or lacks what the record needs.
    fn record(&self, raw: &Value) -> Option<(String, Option<u64>, WorkRecord)> {
        let id = raw["id"].as_str().filter(|s| {
            !s.is_empty() && s.len() <= MAX_INCIDENT_ID && s.bytes().all(|b| b.is_ascii_graphic())
        })?;
        let service = raw["service"]["id"].as_str()?;
        let (_, env, repos) = self.services.iter().find(|(s, _, _)| s == service)?;
        let started_ms = raw["created_at"].as_str().and_then(parse_utc_ms)?;
        let resolved_ms = (raw["status"].as_str() == Some("resolved"))
            .then(|| {
                raw["resolved_at"]
                    .as_str()
                    .or(raw["last_status_change_at"].as_str())
                    .and_then(parse_utc_ms)
            })
            .flatten()
            .map(|r| r.max(started_ms));
        let url = raw["html_url"].as_str().filter(|u| {
            u.starts_with("https://")
                && u.len() <= MAX_INCIDENT_URL
                && !u.chars().any(|c| c.is_whitespace() || c.is_control())
        });
        let title = if self.keep_titles {
            raw["title"]
                .as_str()
                .map(|t| cut(t, MAX_INCIDENT_TITLE))
                .filter(|t| !t.trim().is_empty())
        } else {
            None
        };
        let rec = WorkRecord::Incident {
            source: IncidentSource::Pagerduty,
            id: id.to_owned(),
            env: env.clone(),
            repos: repos.clone(),
            started_ms,
            resolved_ms,
            url: url.map(str::to_owned),
            title,
        };
        Some((id.to_owned(), resolved_ms, rec))
    }

    /// Lists the incidents of the mapped services created in the lookback,
    /// and returns those this run has not written as they stand now. A
    /// refusal or a rate limit ends the read with what it had.
    pub(crate) async fn read(&self, now_ms: u64) -> Result<Read> {
        let mut out = Read::default();
        let mut offset = 0;
        loop {
            if out.pages == self.reads {
                out.more = true;
                break;
            }
            out.pages += 1;
            let res = self.http.send(Req::get(self.url(now_ms, offset))).await?;
            match res.status {
                200 => {}
                429 => bail!("PagerDuty asked ingest to slow down (429)"),
                401 | 403 => bail!(
                    "PagerDuty refused the token ({}); it needs incidents:read",
                    res.status
                ),
                s => bail!("PagerDuty answered {s} listing incidents"),
            }
            let listed = res.body["incidents"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            {
                let written = self.written.lock().unwrap();
                for raw in &listed {
                    if let Some((id, resolved, rec)) = self.record(raw)
                        && written.get(&id) != Some(&resolved)
                    {
                        out.records.push((id, resolved, rec));
                    }
                }
            }
            if res.body["more"].as_bool() != Some(true) || listed.is_empty() {
                break;
            }
            offset += listed.len() as u64;
        }
        Ok(out)
    }

    /// Remembers that an incident went on the log with this resolution, or
    /// that the log already had it.
    pub(crate) fn wrote(&self, id: &str, resolved: Option<u64>) {
        let mut w = self.written.lock().unwrap();
        if w.len() >= MAX_REMEMBERED && !w.contains_key(id) {
            w.clear();
        }
        w.insert(id.to_owned(), resolved);
    }
}

/// The transport the worker runs with: PagerDuty itself, or recorded
/// answers in tests.
pub(crate) enum PdTransport {
    Live(PdHttp),
    #[cfg(test)]
    Script(crate::testing::Script),
}

impl Transport for PdTransport {
    async fn send(&self, req: Req) -> Result<Res> {
        match self {
            PdTransport::Live(h) => h.send(req).await,
            #[cfg(test)]
            PdTransport::Script(s) => s.send(req).await,
        }
    }
}

#[cfg(test)]
mod tests;
