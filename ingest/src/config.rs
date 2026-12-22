//! The ingest worker's settings: where the tracker is, how to sign in to
//! GitHub, and the intake rules.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

pub(crate) use kbl_core::intake::{Mode, Rule, Triage};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Config {
    pub(crate) tracker: TrackerConfig,
    /// Exactly one of `github`, `jira`, `ado` and `gitlab`: a worker serves
    /// one source.
    pub(crate) github: Option<GithubConfig>,
    pub(crate) jira: Option<JiraConfig>,
    pub(crate) ado: Option<AdoConfig>,
    pub(crate) gitlab: Option<GitlabConfig>,
    /// Incidents from PagerDuty, written beside the source's own records.
    #[serde(default)]
    pub(crate) pagerduty: Option<crate::pagerduty::PagerdutyConfig>,
    /// The least seconds between polls when no webhook wakes it, and never
    /// below 60. The worker stretches the gap when the request budget needs it.
    #[serde(default = "default_poll")]
    pub(crate) poll_seconds: u64,
    /// Hours for one pass that re-reads every open imported issue, to notice
    /// a transfer or a deletion, which no listing shows. Each poll reads its share.
    #[serde(default = "default_reconcile_hours")]
    pub(crate) reconcile_hours: u64,
    /// The removed polls-between-passes setting. It is read only to refuse
    /// the config with the replacement named.
    #[serde(default)]
    reconcile_every: Option<u64>,
    /// Requests per hour this worker may spend. Unset, it is `budget_share`
    /// of the limit the vendor reports. A worker that serves a connection
    /// takes its share of the pool's budget from the tracker instead.
    #[serde(default)]
    pub(crate) budget_per_hour: Option<u64>,
    /// The part of the vendor's reported hourly limit this worker may spend,
    /// when `budget_per_hour` is unset.
    #[serde(default = "default_budget_share")]
    pub(crate) budget_share: f64,
    /// The most release compares one poll makes looking for the release
    /// that carries a merged root. The rest wait for the next poll.
    #[serde(default = "default_release_compares")]
    pub(crate) release_compares_per_poll: u32,
    /// The most requests one poll makes reading deployments and reverts of
    /// recently merged roots. The rest wait for the next poll.
    #[serde(default = "default_deploy_reads")]
    pub(crate) deploy_reads_per_poll: u32,
    /// The most inline comment listings one poll reads across agents'
    /// requests, for retro. The rest wait for the next poll.
    #[serde(default = "default_review_comment_reads")]
    pub(crate) review_comment_reads_per_poll: u32,
    /// Whether ingest merges the pull requests the tracker says a lane-based
    /// merge would merge now (auto-merge, format 57). Off unless set, so a
    /// person turning auto-merge on for a repo merges nothing until the
    /// deployment also allows it; the credential then needs pull request and
    /// contents write.
    #[serde(default)]
    pub(crate) merge_due: bool,
    /// Whether ingest reads `/decide` and `/kbl-link` comments on a
    /// feature's issue and relays them. Off unless set: proposals still sync.
    #[serde(default)]
    pub(crate) decide_commands: bool,
    /// The intake rules. A worker with a `tracker.group` and no rules is
    /// tracker-managed: it takes each source's rules from the config route.
    #[serde(default)]
    pub(crate) rules: Vec<Rule>,
    /// The folder holding the secret files a connection's `file:<name>`
    /// reference may name.
    #[serde(default)]
    pub(crate) secrets_dir: Option<std::path::PathBuf>,
    /// The `file:` names a connection may point this worker at. Any other
    /// is refused, so a team admin cannot name another team's secret.
    #[serde(default)]
    pub(crate) allowed_secrets: Vec<String>,
    /// The worker's own key, which opens a secret an org admin pastes on
    /// the Sources page. `kbl-ingest key --file` makes it and prints the
    /// line to register for the worker group.
    #[serde(default)]
    pub(crate) key_file: Option<std::path::PathBuf>,
    /// The fingerprints of the group's worker keys, as `kbl-ingest key`
    /// prints them. This worker re-seals a pasted secret only to these and
    /// its own.
    #[serde(default)]
    pub(crate) trusted_keys: Vec<String>,
}

fn default_poll() -> u64 {
    300
}

fn default_reconcile_hours() -> u64 {
    24
}

/// Half the limit the vendor reports. GitHub counts per account, so a personal
/// token shares it with the person's own tools; a bot account or App can go higher.
fn default_budget_share() -> f64 {
    0.5
}

/// The least gap between interval polls, whatever `poll_seconds` says.
const MIN_POLL_SECONDS: u64 = 60;

fn default_release_compares() -> u32 {
    20
}

fn default_deploy_reads() -> u32 {
    20
}

fn default_review_comment_reads() -> u32 {
    20
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TrackerConfig {
    pub(crate) url: String,
    /// The environment variable holding ingest's tracker token.
    pub(crate) token_env: String,
    /// The worker group this worker serves. Set, the worker takes its sources
    /// by lease once a connection names the group; unset, it polls every
    /// configured repo as before.
    #[serde(default)]
    pub(crate) group: Option<String>,
}

/// How ingest signs in to Jira. The secret is read from the environment or a
/// file, never from this config, and only ingest holds it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JiraConfig {
    /// The name rule repos and upstream ids use for the site: `site/PROJ`.
    pub(crate) site: String,
    /// The site, such as `https://acme.atlassian.net`. With `oauth` it is
    /// `https://api.atlassian.com/ex/jira/<cloud id>`.
    pub(crate) api: String,
    /// The site's browser address, the base of issue links. Defaults to
    /// `api`; set it with `oauth`, whose `api` is not a site people open.
    pub(crate) browse_url: Option<String>,
    /// API token sign-in: the account email and the token.
    pub(crate) email: Option<String>,
    pub(crate) token_env: Option<String>,
    pub(crate) token_file: Option<std::path::PathBuf>,
    /// OAuth app sign-in: a bearer token in a file that something beside the
    /// worker refreshes. Read again for every request.
    pub(crate) oauth_token_file: Option<std::path::PathBuf>,
    /// Display names or account ids the credential writes as.
    #[serde(default)]
    pub(crate) own_logins: Vec<String>,
    /// Where the agents' pull requests live, for the link written back.
    #[serde(default = "default_pr_base")]
    pub(crate) pr_url_base: String,
}

/// How ingest signs in to Azure DevOps. The secret is read from the
/// environment or a file, never from this config, and only ingest holds it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AdoConfig {
    /// The Azure DevOps organization. Rule repos are `<organization>/<project>`.
    pub(crate) organization: String,
    /// The service address; `dev.azure.com` unless it is a proxy or a server.
    #[serde(default = "default_ado_api")]
    pub(crate) api: String,
    /// Rule-repo project name to the project's real name, for a name that has
    /// spaces or other characters an item id cannot hold.
    #[serde(default)]
    pub(crate) projects: BTreeMap<String, String>,
    /// Personal access token sign-in. It needs Work Items (Read), and
    /// (Read & write) only when a rule writes back.
    pub(crate) pat_env: Option<String>,
    pub(crate) pat_file: Option<std::path::PathBuf>,
    /// Microsoft Entra service principal sign-in (client credentials).
    pub(crate) entra: Option<EntraConfig>,
    /// Display names the credential writes as.
    #[serde(default)]
    pub(crate) own_logins: Vec<String>,
    /// Where the agents' pull requests live, for the link written back.
    #[serde(default = "default_pr_base")]
    pub(crate) pr_url_base: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EntraConfig {
    pub(crate) tenant_id: String,
    pub(crate) client_id: String,
    pub(crate) client_secret_env: Option<String>,
    pub(crate) client_secret_file: Option<std::path::PathBuf>,
    /// The sign-in service; `login.microsoftonline.com` unless a sovereign cloud.
    #[serde(default = "default_authority")]
    pub(crate) authority: String,
}

/// How ingest signs in to GitLab. The token is read from the environment or a
/// file, never from this config, and only ingest holds it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GitlabConfig {
    /// The instance's address. Set it for a self-managed GitLab. Plain http
    /// is refused except on loopback.
    #[serde(default = "default_gitlab_api")]
    pub(crate) api: String,
    /// Rule-repo `group/project` to the project's full path, for a project in
    /// a subgroup (`group/sub/project`), which an issue id cannot hold.
    #[serde(default)]
    pub(crate) projects: BTreeMap<String, String>,
    /// A group or project access token (a bot user) with `read_api`, and
    /// `api` only where a rule writes back.
    pub(crate) token_env: Option<String>,
    pub(crate) token_file: Option<std::path::PathBuf>,
    /// Usernames the credential writes as, besides the one GitLab reports.
    #[serde(default)]
    pub(crate) own_logins: Vec<String>,
}

fn default_gitlab_api() -> String {
    "https://gitlab.com".into()
}

fn default_ado_api() -> String {
    "https://dev.azure.com".into()
}

fn default_authority() -> String {
    "https://login.microsoftonline.com".into()
}

fn default_pr_base() -> String {
    "https://github.com".into()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GithubConfig {
    #[serde(default = "default_api")]
    pub(crate) api: String,
    /// A file holding a token, read again for every request so an App
    /// installation token can be refreshed beside the worker.
    pub(crate) token_file: Option<std::path::PathBuf>,
    /// A GitHub App ingest mints installation tokens for itself.
    pub(crate) app: Option<AppConfig>,
    pub(crate) token_env: Option<String>,
    /// Logins the credential writes as, such as `kbl[bot]`.
    #[serde(default)]
    pub(crate) own_logins: Vec<String>,
}

/// Which installation of the App ingest acts as.
#[derive(Debug, Clone)]
pub(crate) enum Installation {
    Id(u64),
    /// Looked up from this `owner/name` repository's installation.
    Repo(String),
    /// Looked up from this organization's installation.
    Org(String),
}

/// A GitHub App: its id, the installation to act as, and the file holding
/// its private key. The key itself never enters the config.
#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "RawApp")]
pub(crate) struct AppConfig {
    pub(crate) id: String,
    pub(crate) installation: Installation,
    pub(crate) private_key_file: std::path::PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawApp {
    /// The App id or client id; GitHub accepts either as the JWT issuer.
    id: serde_json::Value,
    installation_id: Option<u64>,
    installation_repo: Option<String>,
    installation_org: Option<String>,
    private_key_file: std::path::PathBuf,
}

impl TryFrom<RawApp> for AppConfig {
    type Error = String;

    fn try_from(r: RawApp) -> Result<Self, String> {
        let id = match &r.id {
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::String(s) if !s.is_empty() => s.clone(),
            _ => return Err("github.app.id is the App's id".into()),
        };
        let installation = match (r.installation_id, r.installation_repo, r.installation_org) {
            (Some(i), None, None) => Installation::Id(i),
            (None, Some(repo), None) if repo.contains('/') => Installation::Repo(repo),
            (None, None, Some(org)) if !org.contains('/') => Installation::Org(org),
            _ => {
                return Err("github.app needs exactly one of installation_id, \
                            installation_repo (owner/name) or installation_org"
                    .into());
            }
        };
        Ok(Self {
            id,
            installation,
            private_key_file: r.private_key_file,
        })
    }
}

fn default_api() -> String {
    "https://api.github.com".into()
}

impl Config {
    /// The source's vendor word, as its sources' ids start: `github` in
    /// `github:o/r`. The same as the adapter's `Source::name`.
    pub(crate) fn vendor(&self) -> &'static str {
        match (&self.github, &self.jira, &self.ado, &self.gitlab) {
            (_, Some(_), _, _) => "jira",
            (_, _, Some(_), _) => "ado",
            (_, _, _, Some(_)) => "gitlab",
            _ => "github",
        }
    }

    /// The pass length of the spread reconcile.
    pub(crate) fn reconcile_period(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.reconcile_hours * 3600)
    }

    /// The least gap between interval polls: `poll_seconds`, but not under a minute.
    pub(crate) fn poll_floor(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.poll_seconds.max(MIN_POLL_SECONDS))
    }

    pub(crate) fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("read the config {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("parse the config {}", path.display()))
    }

    pub(crate) fn parse(text: &str) -> Result<Self> {
        let mut cfg: Config = serde_json::from_str(text)?;
        ensure!(
            !cfg.rules.is_empty() || cfg.tracker.group.is_some(),
            "there are no intake rules; a worker takes them from the tracker only with tracker.group set"
        );
        if let Some(pd) = &cfg.pagerduty {
            pd.check().context("pagerduty")?;
        }
        for name in &cfg.allowed_secrets {
            ensure!(
                is_secret_name(name),
                "allowed_secrets: {name:?} is a plain file name"
            );
        }
        for f in &cfg.trusted_keys {
            ensure!(
                kbl_core::sealed::normalize_fingerprint(f).is_some(),
                "trusted_keys: {f:?} is not a fingerprint as `kbl-ingest key` prints one"
            );
        }
        ensure!(
            cfg.allowed_secrets.is_empty() || cfg.secrets_dir.is_some(),
            "allowed_secrets needs secrets_dir"
        );
        ensure!(cfg.poll_seconds >= 1, "poll_seconds must be at least 1");
        if cfg.poll_seconds < MIN_POLL_SECONDS {
            eprintln!(
                "kbl-ingest: warning: poll_seconds {} is below the {MIN_POLL_SECONDS}s floor; polling every {MIN_POLL_SECONDS}s (a webhook still wakes a poll sooner)",
                cfg.poll_seconds
            );
        }
        if let Some(n) = cfg.reconcile_every {
            // Not mapped on its own: the old pass was every N polls, and the
            // poll gap now stretches with the budget, so no fixed hours match.
            let hours = (n.saturating_mul(cfg.poll_seconds)).div_ceil(3600).max(1);
            anyhow::bail!(
                "reconcile_every is no longer accepted; use reconcile_hours (hours for one pass over every open imported issue, default 24). \
                 {n} polls of {}s is about reconcile_hours: {hours}",
                cfg.poll_seconds
            );
        }
        ensure!(
            cfg.reconcile_hours >= 1,
            "reconcile_hours must be at least 1"
        );
        ensure!(
            cfg.budget_per_hour != Some(0),
            "budget_per_hour must be above 0"
        );
        ensure!(
            cfg.budget_share > 0.0 && cfg.budget_share <= 1.0,
            "budget_share must be above 0 and at most 1"
        );
        match (&cfg.github, &cfg.jira, &cfg.ado, &cfg.gitlab) {
            // A tracker-managed worker may wait for the credential an org
            // admin pastes on the Sources page.
            (Some(g), None, None, None) => ensure!(
                g.token_file.is_some()
                    || g.app.is_some()
                    || g.token_env.is_some()
                    || cfg.tracker_managed(),
                "github needs a token_file, an app or a token_env"
            ),
            (None, Some(j), None, None) => cfg.check_jira(j)?,
            (None, None, Some(a), None) => cfg.check_ado(a)?,
            (None, None, None, Some(g)) => cfg.check_gitlab(g)?,
            _ => anyhow::bail!("set exactly one of github, jira, ado and gitlab"),
        }
        let mut rules = std::mem::take(&mut cfg.rules);
        cfg.check_rules(&mut rules)?;
        cfg.rules = rules;
        Ok(cfg)
    }

    /// Checks a rule list for this worker, from the file or from the
    /// tracker, and marks each rule with the worker's vendor. The checks
    /// every vendor's rules share are core's; the ones that need this
    /// worker's own settings are here.
    pub(crate) fn check_rules(&self, rules: &mut [Rule]) -> Result<()> {
        let (is_ado, is_gitlab) = (self.ado.is_some(), self.gitlab.is_some());
        for r in rules.iter_mut() {
            r.ado = is_ado;
            r.gitlab = is_gitlab;
        }
        for r in rules.iter() {
            if let Some(g) = &self.gitlab {
                ensure!(
                    crate::source::IssueRef::parse(&format!("{}#1", r.repo)).is_some()
                        && crate::gitlab::project_path(&g.projects, &r.repo).is_some(),
                    "rule {:?}: repo is group/project, with the full path of a subgroup \
                     project under gitlab.projects",
                    r.name
                );
            }
            if let Some(j) = &self.jira {
                let project = r.repo.strip_prefix(&format!("{}/", j.site));
                ensure!(
                    project.is_some_and(|p| !p.is_empty() && !p.contains('/')),
                    "rule {:?}: repo is {}/PROJECT for this site",
                    r.name,
                    j.site
                );
            }
            if let Some(a) = &self.ado {
                let project = r.repo.strip_prefix(&format!("{}/", a.organization));
                ensure!(
                    project.is_some_and(|p| !p.is_empty() && !p.contains('/')),
                    "rule {:?}: repo is {}/PROJECT for this organization",
                    r.name,
                    a.organization
                );
            }
        }
        kbl_core::intake::check_rules(self.vendor(), rules).map_err(anyhow::Error::msg)
    }

    fn check_jira(&self, j: &JiraConfig) -> Result<()> {
        ensure!(
            !j.site.is_empty() && !j.site.contains(['/', '#']),
            "jira.site is a plain name"
        );
        let token = j.token_env.is_some() || j.token_file.is_some();
        ensure!(
            (token && j.email.is_some() && j.oauth_token_file.is_none())
                || (!token && j.email.is_none() && j.oauth_token_file.is_some()),
            "jira signs in with email plus token_env or token_file, or with oauth_token_file"
        );
        Ok(())
    }

    fn check_ado(&self, a: &AdoConfig) -> Result<()> {
        ensure!(
            !a.organization.is_empty() && !a.organization.contains(['/', '#']),
            "ado.organization is a plain name"
        );
        let pat = a.pat_env.is_some() || a.pat_file.is_some();
        ensure!(
            pat != a.entra.is_some(),
            "ado signs in with pat_env or pat_file, or with entra, not both"
        );
        if let Some(e) = &a.entra {
            ensure!(
                e.client_secret_env.is_some() != e.client_secret_file.is_some(),
                "ado.entra needs exactly one of client_secret_env and client_secret_file"
            );
            ensure!(
                !e.tenant_id.is_empty()
                    && e.tenant_id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')),
                "ado.entra.tenant_id is a tenant id or domain"
            );
            ensure!(!e.client_id.is_empty(), "ado.entra.client_id is empty");
        }
        Ok(())
    }

    fn check_gitlab(&self, g: &GitlabConfig) -> Result<()> {
        crate::gitlab::base_url(&g.api).map_err(|e| anyhow::anyhow!("gitlab.api: {e}"))?;
        ensure!(
            g.token_env.is_some() != g.token_file.is_some(),
            "gitlab needs exactly one of token_env and token_file"
        );
        for (alias, real) in &g.projects {
            ensure!(
                crate::gitlab::project_path(&g.projects, alias).is_some()
                    && crate::source::IssueRef::parse(&format!("{alias}#1")).is_some(),
                "gitlab.projects: {alias:?} is group/project and {real:?} a project path"
            );
        }
        Ok(())
    }

    /// Whether the tracker hands this worker its rules: it serves a group
    /// and its file has none.
    pub(crate) fn tracker_managed(&self) -> bool {
        self.tracker.group.is_some() && self.rules.is_empty()
    }

    /// Whether the worker's own file names a credential, for a connection
    /// whose secret is `none`.
    pub(crate) fn has_own_credential(&self) -> bool {
        match &self.github {
            Some(g) => g.token_file.is_some() || g.app.is_some() || g.token_env.is_some(),
            // The other vendors' files must name one to load.
            None => true,
        }
    }

    /// The file a connection's secret reference names, or none for `none`.
    /// A `file:` name must be in `allowed_secrets`.
    pub(crate) fn secret_file(&self, reference: &str) -> Result<Option<std::path::PathBuf>> {
        if reference == "none" {
            return Ok(None);
        }
        let Some(name) = reference.strip_prefix("file:") else {
            anyhow::bail!("this worker cannot read the secret reference {reference:?}");
        };
        ensure!(
            is_secret_name(name) && self.allowed_secrets.iter().any(|a| a == name),
            "the connection's secret file:{name} is not in this worker's allowed_secrets"
        );
        let dir = self
            .secrets_dir
            .as_ref()
            .context("secrets_dir is not set")?;
        Ok(Some(dir.join(name)))
    }

    /// Reads the vendor's credential from `file` in place of the file the
    /// config names: a token, a GitHub App's private key, a Jira OAuth token,
    /// an Azure DevOps PAT or Entra client secret, or a GitLab token.
    pub(crate) fn use_secret(&mut self, file: std::path::PathBuf) {
        if let Some(g) = &mut self.github {
            match &mut g.app {
                Some(app) => app.private_key_file = file,
                None => {
                    g.token_file = Some(file);
                    g.token_env = None;
                }
            }
        } else if let Some(j) = &mut self.jira {
            if j.oauth_token_file.is_some() {
                j.oauth_token_file = Some(file);
            } else {
                j.token_file = Some(file);
                j.token_env = None;
            }
        } else if let Some(a) = &mut self.ado {
            match &mut a.entra {
                Some(e) => {
                    e.client_secret_file = Some(file);
                    e.client_secret_env = None;
                }
                None => {
                    a.pat_file = Some(file);
                    a.pat_env = None;
                }
            }
        } else if let Some(g) = &mut self.gitlab {
            g.token_file = Some(file);
            g.token_env = None;
        }
    }

    /// The repositories the rules read.
    pub(crate) fn repos(&self) -> Vec<String> {
        let mut repos: Vec<String> = self.rules.iter().map(|r| r.repo.clone()).collect();
        repos.sort();
        repos.dedup();
        repos
    }
}

/// A file name inside the secrets folder: no path, nothing hidden.
fn is_secret_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

#[cfg(test)]
mod tests;
