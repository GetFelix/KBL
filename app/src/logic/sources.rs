//! The Sources page's logic, kept free of the DOM: reading the tracker's sources, connections,
//! templates and dry runs, each source's status from the fold, filtering, and the words of a bulk
//! confirm or a refusal. A port of the TypeScript page's `sources.ts` and `sources-access.ts`; the rules
//! form lives in `sources_form.rs`. Rule checks run in core (`kbl_wasm::check_source_rules`), so
//! the page refuses what the tracker refuses, in the same words.

use serde_json::{Map, Value, json};

use crate::tracker::Outcome;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Github,
    Gitlab,
    Jira,
    Ado,
}

impl Vendor {
    pub const ALL: [Vendor; 4] = [Vendor::Github, Vendor::Gitlab, Vendor::Jira, Vendor::Ado];

    pub fn key(self) -> &'static str {
        match self {
            Vendor::Github => "github",
            Vendor::Gitlab => "gitlab",
            Vendor::Jira => "jira",
            Vendor::Ado => "ado",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Vendor::Github => "GitHub",
            Vendor::Gitlab => "GitLab",
            Vendor::Jira => "Jira",
            Vendor::Ado => "Azure DevOps",
        }
    }

    pub fn parse(s: &str) -> Option<Vendor> {
        Vendor::ALL.into_iter().find(|v| v.key() == s)
    }

    /// What a person types for a source of this vendor.
    pub fn hint(self) -> &'static str {
        match self {
            Vendor::Github => "owner/name, or a link to the repository",
            Vendor::Gitlab => "group/project or group/subgroup/project, or a link",
            Vendor::Jira => "site/PROJECT, such as example.atlassian.net/PROJ, or a link",
            Vendor::Ado => "organization/project, or a dev.azure.com link",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Connection {
    pub name: String,
    pub vendor: Vendor,
    pub group: String,
    pub pool: String,
    /// `none`, `file:<name>` or `sealed:<connection>`: a name, never a secret.
    pub secret: String,
    /// Moves on with each new secret; a pasted one is sealed at the next.
    pub secret_version: u64,
    /// The GitHub App the pasted private key belongs to.
    pub app: Option<ConnectionApp>,
    /// The worker keys registered for its group, which a paste is sealed to.
    pub keys: Vec<WorkerKey>,
    /// A key that could read the pasted secret was retired by force.
    pub rotate_at_vendor: bool,
    /// The day the pasted credential stops working, `YYYY-MM-DD`.
    pub expires: Option<String>,
    /// How its group's workers stand, when the tracker could tell.
    pub workers: Option<Workers>,
    /// The key ids its pasted secret is sealed to, when it is sealed.
    pub sealed_to: Option<Vec<String>>,
    pub sources: u32,
    pub active_sources: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConnectionApp {
    pub id: String,
    /// The installation's id, or the organization or user it is installed on.
    pub installation: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkerKey {
    pub id: String,
    pub public: String,
    pub fingerprint: String,
}

/// The workers of a connection's group, from their heartbeats.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workers {
    pub live: u32,
    /// Live workers that can poll: the ones the sources are leased to.
    pub ready: u32,
    /// Why the others cannot, by the name the worker reports, with a count.
    pub problems: Vec<(String, u32)>,
    /// Fingerprints a worker would not re-seal to: its `trusted_keys` lacks them.
    pub unpinned: Vec<String>,
}

impl Connection {
    /// The secret was pasted on this page and sealed to worker keys.
    pub fn sealed(&self) -> bool {
        self.secret.starts_with("sealed:")
    }

    /// What a person has to do about the pasted secret, if anything, at `now_ms`.
    pub fn attention(&self, now_ms: f64) -> Option<String> {
        if !self.sealed() {
            return None;
        }
        let vendor = self.vendor.label();
        if self.rotate_at_vendor {
            return Some(format!(
                "Needs attention: a worker key that could read this secret was retired by force. Rotate it at {vendor} and paste the new one."
            ));
        }
        let date = self.expires.as_deref()?;
        let left = days_of(date)? - (now_ms / 86_400_000.0).floor() as i64;
        match left {
            ..0 => Some(format!(
                "Needs attention: the credential expired on {date}. Make a new one at {vendor} and paste it."
            )),
            0..=EXPIRY_WARNING_DAYS => Some(format!(
                "The credential expires on {date}. Make a new one at {vendor} and paste it before then."
            )),
            _ => None,
        }
    }

    /// How the secret reads in the table: never a secret, only where it lives.
    pub fn secret_text(&self) -> String {
        if self.secret == "none" {
            return "None set; the worker's own file may name one".into();
        }
        if !self.sealed() {
            return self.secret.clone();
        }
        let what = if self.app.is_some() {
            "App key"
        } else {
            "Token"
        };
        match &self.sealed_to {
            Some(to) => {
                let current = self.keys.iter().filter(|k| to.contains(&k.id)).count();
                format!(
                    "{what} pasted, sealed to {current} of {} worker {}",
                    self.keys.len(),
                    if self.keys.len() == 1 { "key" } else { "keys" }
                )
            }
            None => format!("{what} pasted"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SourceRow {
    pub source: String,
    pub connection: String,
    pub vendor: Vendor,
    pub write: bool,
    pub paused: bool,
    pub template: Option<String>,
    /// How many rules of its own the source has.
    pub rules: usize,
    pub changed_ms: f64,
}

/// A source's rules as saved: a template with overrides, or a list of its own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuleChoice {
    pub template: Option<String>,
    pub overrides: Map<String, Value>,
    pub rules: Vec<Map<String, Value>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SourceDetail {
    pub row: SourceRow,
    pub choice: RuleChoice,
    /// The rules as the worker reads them, or None when they no longer resolve.
    pub effective: Option<Vec<Map<String, Value>>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Template {
    pub name: String,
    pub rules: Vec<Map<String, Value>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page<T> {
    pub rows: Vec<T>,
    pub next: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Ok,
    Warn,
    Error,
}

impl Level {
    pub fn key(self) -> &'static str {
        match self {
            Level::Ok => "ok",
            Level::Warn => "warn",
            Level::Error => "error",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub level: Level,
    pub scope: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub issue: String,
    pub title: String,
    pub tier: u32,
    pub target: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RulePreview {
    pub rule: String,
    pub repo: String,
    pub mode: String,
    pub skips_triage: bool,
    pub cap: Option<u32>,
    pub open_now: u32,
    pub would_import: Vec<Pick>,
    pub would_import_total: u32,
    pub over_cap: Vec<Pick>,
    pub over_cap_total: u32,
    pub already_imported: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CheckReport {
    pub ok: bool,
    pub findings: Vec<Finding>,
    pub rules: Vec<RulePreview>,
    pub unmatched: u32,
    pub trimmed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub id: String,
    pub done: bool,
    pub draft: bool,
    pub asked_ms: f64,
    pub report: Option<CheckReport>,
}

fn str_of(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or_default().to_string()
}

fn num_of(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .unwrap_or(0.0)
}

fn count_of(v: Option<&Value>) -> u32 {
    num_of(v).max(0.0) as u32
}

fn objs(v: Option<&Value>) -> Vec<Map<String, Value>> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_object().cloned()).collect())
        .unwrap_or_default()
}

fn next_of(b: &Value) -> Option<String> {
    b.get("next")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// A worker key from its public half alone. The id and the fingerprint a person compares are
/// worked out here, so a tracker cannot show one key's fingerprint beside another's bytes.
fn worker_key(public: &str) -> Option<WorkerKey> {
    let key = kbl_wasm::sealed::PublicKey::from_base64(public).ok()?;
    Some(WorkerKey {
        id: key.id(),
        public: public.to_string(),
        fingerprint: key.fingerprint(),
    })
}

/// The connections each key of `GET .../worker-keys/{group}` could read, by key id. None for a
/// key when the tracker did not say.
pub fn parse_opens(body: &Value) -> std::collections::BTreeMap<String, Vec<String>> {
    objs(body.get("keys"))
        .iter()
        .filter_map(|k| {
            let names = k.get("opens")?.as_array()?;
            Some((
                k.get("id")?.as_str()?.to_string(),
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
            ))
        })
        .collect()
}

/// The fingerprint of a typed key line, or none while it is not one.
pub fn key_line_fingerprint(line: &str) -> Option<String> {
    kbl_wasm::sealed::PublicKey::parse(line.trim())
        .ok()
        .map(|k| k.fingerprint())
}

/// Days of warning before a pasted credential stops working.
const EXPIRY_WARNING_DAYS: i64 = 14;

/// Days from 1970-01-01 to a `YYYY-MM-DD` date.
fn days_of(date: &str) -> Option<i64> {
    let mut parts = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Years that start in March put the leap day last.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

pub fn parse_connections(body: &Value) -> Page<Connection> {
    let rows = objs(body.get("connections"))
        .into_iter()
        .filter_map(|c| {
            Some(Connection {
                name: c.get("name")?.as_str()?.to_string(),
                vendor: Vendor::parse(c.get("vendor")?.as_str()?)?,
                group: str_of(c.get("group")),
                pool: str_of(c.get("pool")),
                secret: c
                    .get("secret")
                    .and_then(Value::as_str)
                    .unwrap_or("none")
                    .to_string(),
                secret_version: c.get("secret_version").and_then(Value::as_u64).unwrap_or(0),
                app: c.get("app").and_then(app_of),
                keys: objs(c.get("keys"))
                    .iter()
                    .filter_map(|k| worker_key(k.get("public")?.as_str()?))
                    .collect(),
                rotate_at_vendor: c.get("rotate_at_vendor").and_then(Value::as_bool) == Some(true),
                expires: c.get("expires").and_then(Value::as_str).map(str::to_string),
                workers: c.get("workers").and_then(workers_of),
                sealed_to: c.get("sealed_to").and_then(Value::as_array).map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                }),
                sources: count_of(c.get("sources")),
                active_sources: count_of(c.get("active_sources")),
            })
        })
        .collect();
    Page {
        rows,
        next: next_of(body),
    }
}

fn app_of(a: &Value) -> Option<ConnectionApp> {
    let installation = match (a.get("installation_id"), a.get("installation_org")) {
        (Some(n), _) if n.is_u64() => n.to_string(),
        (_, Some(Value::String(o))) => o.clone(),
        _ => return None,
    };
    Some(ConnectionApp {
        id: a.get("id")?.as_str()?.to_string(),
        installation,
    })
}

fn workers_of(w: &Value) -> Option<Workers> {
    let o = w.as_object()?;
    let mut problems: Vec<(String, u32)> = o
        .get("problems")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), count_of(Some(v))))
        .collect();
    problems.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Some(Workers {
        live: count_of(o.get("live")),
        ready: count_of(o.get("ready")),
        problems,
        unpinned: o
            .get("unpinned")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
    })
}

/// How each connection's workers stand, by connection name, as `GET .../sources` lists them.
pub fn parse_workers(body: &Value) -> std::collections::BTreeMap<String, Workers> {
    body.get("workers")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), workers_of(v)?)))
        .collect()
}

fn source_row(s: &Map<String, Value>) -> Option<SourceRow> {
    let source = s.get("source")?.as_str()?.to_string();
    let vendor = s
        .get("vendor")
        .and_then(Value::as_str)
        .and_then(Vendor::parse)
        .or_else(|| Vendor::parse(source.split(':').next().unwrap_or_default()))?;
    Some(SourceRow {
        connection: str_of(s.get("connection")),
        vendor,
        write: s.get("level").and_then(Value::as_str) == Some("write"),
        paused: s.get("paused") == Some(&Value::Bool(true)),
        template: s
            .get("template")
            .and_then(Value::as_str)
            .map(str::to_string),
        rules: count_of(s.get("rules")) as usize,
        changed_ms: num_of(s.get("changed_ms")),
        source,
    })
}

pub fn parse_sources(body: &Value) -> Page<SourceRow> {
    Page {
        rows: objs(body.get("sources"))
            .iter()
            .filter_map(source_row)
            .collect(),
        next: next_of(body),
    }
}

pub fn parse_detail(body: &Value) -> Option<SourceDetail> {
    let b = body.as_object()?;
    let mut row = source_row(b)?;
    let r = b.get("rules").and_then(Value::as_object);
    let choice = RuleChoice {
        template: r
            .and_then(|r| r.get("template"))
            .and_then(Value::as_str)
            .map(str::to_string),
        overrides: r
            .and_then(|r| r.get("overrides"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
        rules: objs(r.and_then(|r| r.get("rules"))),
    };
    row.rules = choice.rules.len();
    let effective = b
        .get("effective")
        .filter(|v| v.is_array())
        .map(|v| objs(Some(v)));
    Some(SourceDetail {
        row,
        choice,
        effective,
    })
}

pub fn parse_templates(body: &Value) -> Page<Template> {
    let rows = objs(body.get("templates"))
        .into_iter()
        .filter_map(|t| {
            Some(Template {
                name: t.get("name")?.as_str()?.to_string(),
                rules: objs(t.get("rules")),
            })
        })
        .collect();
    Page {
        rows,
        next: next_of(body),
    }
}

fn picks(v: Option<&Value>) -> Vec<Pick> {
    objs(v)
        .iter()
        .map(|p| Pick {
            issue: str_of(p.get("issue")),
            title: str_of(p.get("title")),
            tier: count_of(p.get("tier")),
            target: p.get("target").and_then(Value::as_str).map(str::to_string),
        })
        .collect()
}

fn findings(v: Option<&Value>) -> Vec<Finding> {
    objs(v)
        .iter()
        .map(|f| Finding {
            level: match f.get("level").and_then(Value::as_str) {
                Some("error") => Level::Error,
                Some("warn") => Level::Warn,
                _ => Level::Ok,
            },
            scope: str_of(f.get("scope")),
            message: str_of(f.get("message")),
        })
        .collect()
}

pub fn parse_report(body: &Value) -> Option<CheckReport> {
    let b = body.as_object()?;
    let rules = objs(b.get("rules"))
        .iter()
        .map(|r| {
            let would_import = picks(r.get("would_import"));
            let over_cap = picks(r.get("over_cap"));
            let total = |k: &str, or: usize| {
                r.get(k)
                    .and_then(Value::as_f64)
                    .map_or(or as u32, |n| n.max(0.0) as u32)
            };
            RulePreview {
                rule: str_of(r.get("rule")),
                repo: str_of(r.get("repo")),
                mode: str_of(r.get("mode")),
                skips_triage: r.get("skips_triage") == Some(&Value::Bool(true)),
                cap: r.get("cap").and_then(Value::as_f64).map(|n| n as u32),
                open_now: count_of(r.get("open_now")),
                would_import_total: total("would_import_total", would_import.len()),
                over_cap_total: total("over_cap_total", over_cap.len()),
                would_import,
                over_cap,
                already_imported: count_of(r.get("already_imported")),
            }
        })
        .collect();
    Some(CheckReport {
        ok: b.get("ok") == Some(&Value::Bool(true)),
        findings: findings(b.get("findings")),
        rules,
        unmatched: count_of(b.get("unmatched")),
        trimmed: b.get("trimmed") == Some(&Value::Bool(true)),
    })
}

pub fn parse_check(body: &Value) -> Option<Check> {
    Some(Check {
        id: body.get("id")?.as_str()?.to_string(),
        done: body.get("state").and_then(Value::as_str) == Some("done"),
        draft: body.get("draft") == Some(&Value::Bool(true)),
        asked_ms: num_of(body.get("asked_ms")),
        report: body.get("report").and_then(parse_report),
    })
}

// --- Status ---

/// Open and newly arrived roots by upstream place, from the fold's `places_json`.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Place {
    pub vendor: String,
    pub place: String,
    pub open: u32,
    pub arrived: u32,
    pub last_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    Paused,
    Failing,
    /// No worker polls it: none serves its group, or none can sign in.
    NotPolled,
}

impl State {
    pub const ALL: [State; 4] = [
        State::Running,
        State::Paused,
        State::Failing,
        State::NotPolled,
    ];

    pub fn key(self) -> &'static str {
        match self {
            State::Running => "running",
            State::Paused => "paused",
            State::Failing => "failing",
            State::NotPolled => "not-polled",
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            State::Running => "Running",
            State::Paused => "Paused",
            State::Failing => "Failing",
            State::NotPolled => "Not polled",
        }
    }

    /// The chip tone the page draws it in.
    pub fn tone(self) -> &'static str {
        match self {
            State::Running => "ok",
            State::Paused => "watch",
            State::Failing | State::NotPolled => "bad",
        }
    }
}

/// Why nothing polls a connection's sources, from its workers' heartbeats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocked {
    /// No worker serving its group has checked in for a minute.
    NoWorker,
    /// The workers have no credential: the secret is `none` and their files name none.
    NoCredential,
    /// The secret was pasted and the workers have no key to open it with.
    NoWorkerKey,
    /// The secret was sealed to other worker keys than theirs.
    NotARecipient,
    /// The pasted secret does not open.
    SecretUnreadable,
    /// The workers report something this page does not know.
    Other,
}

impl Blocked {
    /// The headline, said once on the page and on the source.
    pub fn text(self) -> &'static str {
        match self {
            Blocked::NoWorker => "No ingest worker is running for this connection",
            Blocked::NoCredential => "The worker has no access to the repository yet",
            Blocked::NoWorkerKey => "The worker cannot open the pasted secret",
            Blocked::NotARecipient => "The pasted secret was sealed to other workers",
            Blocked::SecretUnreadable => "The worker cannot open the pasted secret",
            Blocked::Other => "The worker cannot poll this connection",
        }
    }

    /// What to do about it.
    pub fn fix(self, group: &str) -> String {
        match self {
            Blocked::NoWorker => format!(
                "Start kbl-ingest with tracker.group set to {group}. In the quick start, start the stack again."
            ),
            Blocked::NoCredential => {
                "Open Connections, choose Set access on this connection and paste a token, or set up a GitHub App.".into()
            }
            Blocked::NoWorkerKey => {
                "Set key_file in the worker's config, run kbl-ingest key and register the line it prints under Connections. Then a worker that can open the secret re-seals it, or paste it again.".into()
            }
            Blocked::NotARecipient => {
                "Register the worker's key under Connections (kbl-ingest key prints it). A worker that can open the secret re-seals it once the new key is in its trusted_keys; with no such worker, paste the secret again.".into()
            }
            Blocked::SecretUnreadable => {
                "Paste the secret again under Connections.".into()
            }
            Blocked::Other => "The worker's log says why.".into(),
        }
    }

    fn of_problem(name: &str) -> Blocked {
        match name {
            "no_credential" => Blocked::NoCredential,
            "no_worker_key" => Blocked::NoWorkerKey,
            "not_a_recipient" => Blocked::NotARecipient,
            "secret_unreadable" => Blocked::SecretUnreadable,
            _ => Blocked::Other,
        }
    }
}

/// How a connection's workers read in its row.
pub fn workers_text(w: Option<&Workers>) -> String {
    match w {
        None => "Unknown".into(),
        Some(w) if w.live == 0 => "None running".into(),
        Some(w) if w.ready == w.live => format!("{} polling", w.ready),
        Some(w) => format!("{} polling, {} cannot", w.ready, w.live - w.ready),
    }
}

/// Why no worker polls a connection, or none when one does or the tracker could not tell.
pub fn blocked_of(workers: Option<&Workers>) -> Option<Blocked> {
    let w = workers?;
    if w.live == 0 {
        return Some(Blocked::NoWorker);
    }
    if w.ready > 0 {
        return None;
    }
    Some(
        w.problems
            .first()
            .map_or(Blocked::Other, |(p, _)| Blocked::of_problem(p)),
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Status {
    pub state: State,
    /// Why nothing polls it, when that is so.
    pub blocked: Option<Blocked>,
    /// The HTTP status the worker last got reading it, when it is failing.
    pub failing: Option<u32>,
    pub open: u32,
    pub arrived: u32,
    /// When the source's latest root arrived, 0 for never.
    pub last_ms: f64,
}

/// `owner/name`, `group/project`, `site/PROJ` or `org/Project`: the source id after its vendor.
pub fn repo_of(source: &str) -> &str {
    source.split_once(':').map_or(source, |(_, r)| r)
}

/// The key the work log files a source's roots under: the repository, or for Jira the project,
/// whose issue keys (`PROJ-12`) carry no site. Upstream names compare without case.
fn place_key(vendor: &str, repo: &str) -> String {
    let r = if vendor == "jira" {
        repo.rsplit('/').next().unwrap_or(repo)
    } else {
        repo
    };
    format!("{vendor}:{}", r.to_lowercase())
}

pub fn status_of(row: &SourceRow, places: &[Place], stalled: &[crate::model::Stalled]) -> Status {
    let v = row.vendor.key();
    let repo = repo_of(&row.source);
    let key = place_key(v, repo);
    let (mut open, mut arrived, mut last_ms) = (0, 0, 0.0f64);
    for p in places
        .iter()
        .filter(|p| place_key(&p.vendor, &p.place) == key)
    {
        open += p.open;
        arrived += p.arrived;
        last_ms = last_ms.max(p.last_ms);
    }
    let stall = stalled.iter().find(|s| {
        s.source == v && (place_key(&s.source, &s.repo) == key || s.repo.eq_ignore_ascii_case(repo))
    });
    let state = if row.paused {
        State::Paused
    } else if stall.is_some() {
        State::Failing
    } else {
        State::Running
    };
    Status {
        state,
        blocked: None,
        failing: stall.map(|s| s.status),
        open,
        arrived,
        last_ms,
    }
}

/// `status` with what the source's connection says of its workers: a source nothing polls reads
/// Not polled, unless it is paused.
pub fn with_workers(mut status: Status, row: &SourceRow, workers: Option<&Workers>) -> Status {
    let blocked = blocked_of(workers);
    if let Some(b) = blocked
        && !row.paused
    {
        status.state = State::NotPolled;
        status.blocked = Some(b);
    }
    status
}

/// Rows whose id, connection or template holds `query`, and in `state` when one is given.
pub fn filter_sources<'a>(
    rows: &'a [SourceRow],
    query: &str,
    state: Option<State>,
    status: impl Fn(&SourceRow) -> Status,
) -> Vec<&'a SourceRow> {
    let q = query.trim().to_lowercase();
    rows.iter()
        .filter(|r| {
            let hit = q.is_empty()
                || [
                    r.source.as_str(),
                    r.connection.as_str(),
                    r.template.as_deref().unwrap_or_default(),
                ]
                .iter()
                .any(|s| s.to_lowercase().contains(&q));
            hit && state.is_none_or(|s| status(r).state == s)
        })
        .collect()
}

// --- Access ---

#[derive(Clone, Debug, PartialEq)]
pub enum Access {
    SignedOut,
    Checking,
    Refused(String),
    NoTeam(String),
    Ready,
}

/// The team a sign-in works in: the one the link named, else the person's first.
pub fn pick_team(named: Option<&str>, teams: &[String]) -> Option<String> {
    named.map(str::to_string).or_else(|| teams.first().cloned())
}

pub fn access_message(a: &Access) -> String {
    match a {
        Access::Checking => "Checking sign-in...".into(),
        Access::Refused(r) => r.clone(),
        Access::SignedOut => "Sign in to the tracker to manage sources.".into(),
        Access::NoTeam(person) => format!(
            "You're signed in as {person} but not a member of any team. Ask an org admin to add you to one."
        ),
        Access::Ready => String::new(),
    }
}

/// Why the tracker refused a Sources call, in words that say what to change.
pub fn refusal_message(o: &Outcome) -> String {
    match o {
        Outcome::Refused { why, .. } => match why.as_str() {
            "org_admin_required" => "Only an org admin can do this.".into(),
            "team_admin_required" => {
                "Managing sources needs team admin. Ask an org admin for the role.".into()
            }
            "not_a_team_person" => {
                "You're signed in but not a member of this team. Ask an org admin to add you."
                    .into()
            }
            "config_conflict" => "This team's sources are managed by an ingest.json file. Take the rules out of it, or run the worker with a group and no rules.".into(),
            "teams_off" => "This tracker runs without teams, so it has no sources. The operator turns them on with KBL_ORG_NAMESPACE.".into(),
            "too_many_checks" => "Too many dry runs are waiting; try again in a minute.".into(),
            _ => o.reason(),
        },
        Outcome::Failed { reason } => reason.clone(),
        Outcome::Ok { .. } => String::new(),
    }
}

// --- Names ---

/// Sources one `sources_connected` may carry, and so one bulk call.
pub const MAX_CONNECT: usize = 100;

/// Why `name` cannot be a connection or template name, or an empty string.
pub fn key_problem(name: &str) -> &'static str {
    if name.is_empty() {
        "Give it a name."
    } else if name.chars().count() > 64 {
        "At most 64 characters."
    } else if name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        ""
    } else {
        "Letters, digits, - and _ only."
    }
}

/// Why `secret` cannot be a connection's secret reference, or an empty string.
pub fn secret_problem(secret: &str) -> String {
    if secret == "none" {
        return String::new();
    }
    let Some(file) = secret.strip_prefix("file:") else {
        return "Use none and paste the token afterwards with Set access, or file: and the name of a file in the worker's secrets folder.".into();
    };
    match key_problem(file) {
        "" => String::new(),
        why => format!("The file name: {why}"),
    }
}

// --- Pasted secrets ---

/// What a person pastes for a connection: a token, or a GitHub App and its private key.
#[derive(Clone, Debug, PartialEq)]
pub enum Paste {
    Token(String),
    App {
        id: String,
        /// The installation's id, or the organization or user it is installed on.
        installation: String,
        key: String,
    },
}

/// Why `paste` cannot be sealed for `c`, or an empty string.
pub fn paste_problem(c: &Connection, paste: &Paste) -> String {
    if c.keys.is_empty() {
        return format!(
            "No worker of the group {} has registered a key, so nothing could open a pasted secret. Register one first.",
            c.group
        );
    }
    match paste {
        Paste::Token(t) if t.trim().is_empty() => "Paste the token.".into(),
        Paste::Token(t) if t.trim().contains(char::is_whitespace) => {
            "A token is one word with no spaces.".into()
        }
        Paste::Token(_) => String::new(),
        Paste::App { .. } if c.vendor != Vendor::Github => {
            "Only a GitHub connection takes an App.".into()
        }
        Paste::App {
            id,
            installation,
            key,
        } => {
            let id = id.trim();
            if id.is_empty()
                || id.len() > 64
                || !id
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '.')
            {
                "The App id is the number, or client id, on the App's settings page.".into()
            } else if installation.trim().is_empty() {
                "Give the installation: its number, or the organization or user it is installed on."
                    .into()
            } else if !key.contains("PRIVATE KEY-----") {
                "Paste the whole .pem private key, BEGIN and END lines included.".into()
            } else {
                String::new()
            }
        }
    }
}

/// A worker key line as `kbl-ingest key` prints it, or the bare key: why it cannot be registered,
/// or an empty string.
pub fn key_line_problem(line: &str) -> String {
    match kbl_wasm::sealed::PublicKey::parse(line.trim()) {
        Ok(_) => String::new(),
        Err(_) => "Paste the line kbl-ingest key prints, starting kbl-ingest-key.".into(),
    }
}

/// The body of `PUT .../connections/{name}/secret`: `paste` sealed here, in the page, to exactly
/// the connection's worker keys at its next secret version, so it leaves the page sealed.
pub fn sealed_body(
    team: &str,
    c: &Connection,
    paste: &Paste,
    fill: &mut dyn FnMut(&mut [u8]),
) -> Result<Value, String> {
    use kbl_wasm::sealed::{PublicKey, seal};
    let to: Vec<PublicKey> = c
        .keys
        .iter()
        .filter_map(|k| PublicKey::from_base64(&k.public).ok())
        .collect();
    let (secret, app) = match paste {
        Paste::Token(t) => (t.trim().to_string(), Value::Null),
        Paste::App {
            id,
            installation,
            key,
        } => {
            let installation = installation.trim();
            let app = match installation.parse::<u64>() {
                Ok(n) => json!({ "id": id.trim(), "installation_id": n }),
                Err(_) => json!({ "id": id.trim(), "installation_org": installation }),
            };
            (key.trim().to_string() + "\n", app)
        }
    };
    let envelope = seal(
        team,
        &c.name,
        c.secret_version + 1,
        &to,
        secret.as_bytes(),
        fill,
    )
    .map_err(|e| format!("Could not seal it: {e}."))?;
    let mut body = json!({ "envelope": envelope });
    if !app.is_null() {
        body["app"] = app;
    }
    Ok(body)
}

/// The body of `PUT .../rules`, of a dry run's `draft`, or of a source in `POST .../sources`.
pub fn choice_body(c: &RuleChoice) -> Value {
    match &c.template {
        Some(t) if c.overrides.is_empty() => json!({ "template": t }),
        Some(t) => json!({ "template": t, "overrides": c.overrides }),
        None => json!({ "rules": c.rules }),
    }
}

// --- Dry runs ---

/// Reads of a pending check before the page gives up.
pub const CHECK_READS: u32 = 12;

/// Milliseconds before the next read of a pending check: soon at first, since the worker gets
/// it at once, then slower.
pub fn check_delay_ms(attempt: u32) -> u32 {
    (1000u32 << attempt.min(3)).min(8000)
}

/// A link to an upstream issue the check listed (`owner/name#12`), on the vendor's public host;
/// None when it cannot say.
pub fn issue_link(source: &str, issue: &str) -> Option<String> {
    let v = source.split(':').next()?;
    let (repo, n) = issue.rsplit_once('#')?;
    if repo.is_empty() || n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let path = |r: &str| {
        r.split('/')
            .map(crate::logic::signin::encode_component)
            .collect::<Vec<_>>()
            .join("/")
    };
    match v {
        "github" => Some(format!("https://github.com/{}/issues/{n}", path(repo))),
        "gitlab" => Some(format!("https://gitlab.com/{}/-/issues/{n}", path(repo))),
        "jira" => {
            let (site, project) = repo.split_once('/')?;
            let ok = !site.is_empty()
                && site
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
            (ok && !project.is_empty()).then(|| {
                format!(
                    "https://{site}/browse/{}-{n}",
                    crate::logic::signin::encode_component(project)
                )
            })
        }
        "ado" => Some(format!(
            "https://dev.azure.com/{}/_workitems/edit/{n}",
            path(repo)
        )),
        _ => None,
    }
}

/// What a dry run's count rests on: a listing that failed says the count is not known, never
/// zero; a listing that worked and matched nothing says so.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Failed(String),
    Empty,
    Found,
}

pub fn preview_verdict(r: &CheckReport) -> Verdict {
    if let Some(f) = r
        .findings
        .iter()
        .find(|f| f.level == Level::Error && f.message.contains("listing"))
    {
        return Verdict::Failed(format!(
            "The listing failed, so how many issues match is not known, not zero: {}",
            f.message
        ));
    }
    let total: u32 = r
        .rules
        .iter()
        .map(|p| p.would_import_total + p.over_cap_total + p.already_imported)
        .sum();
    if total == 0 {
        Verdict::Empty
    } else {
        Verdict::Found
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// One line for a dry run: `12 would come in, 3 held by a cap, 4 already in`.
pub fn report_summary(r: &CheckReport) -> String {
    let sum = |f: fn(&RulePreview) -> u32| r.rules.iter().map(f).sum::<u32>();
    let mut parts = vec![format!("{} would come in", sum(|p| p.would_import_total))];
    let capped = sum(|p| p.over_cap_total);
    if capped > 0 {
        parts.push(format!("{capped} held by a cap"));
    }
    let already = sum(|p| p.already_imported);
    if already > 0 {
        parts.push(format!("{already} already in"));
    }
    if r.unmatched > 0 {
        parts.push(format!("{} no rule takes", r.unmatched));
    }
    let count = |l: Level| r.findings.iter().filter(|f| f.level == l).count();
    if count(Level::Error) > 0 {
        parts.push(plural(count(Level::Error), "error", "errors"));
    }
    if count(Level::Warn) > 0 {
        parts.push(plural(count(Level::Warn), "warning", "warnings"));
    }
    parts.join(", ")
}

// --- Bulk ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bulk {
    Pause,
    Resume,
    Remove,
}

impl Bulk {
    pub fn key(self) -> &'static str {
        match self {
            Bulk::Pause => "pause",
            Bulk::Resume => "resume",
            Bulk::Remove => "remove",
        }
    }

    pub fn verb(self) -> &'static str {
        match self {
            Bulk::Pause => "Pause",
            Bulk::Resume => "Resume",
            Bulk::Remove => "Remove",
        }
    }

    pub fn done(self) -> &'static str {
        match self {
            Bulk::Pause => "Paused",
            Bulk::Resume => "Resumed",
            Bulk::Remove => "Removed",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Confirm {
    pub title: String,
    pub lines: Vec<String>,
    pub note: String,
    pub action: String,
}

/// The confirm for a bulk action, naming each source and the open items it holds.
pub fn bulk_confirm(verb: Bulk, rows: &[(String, u32)]) -> Confirm {
    let what = plural(rows.len(), "source", "sources");
    let open: u32 = rows.iter().map(|r| r.1).sum();
    let lines = rows
        .iter()
        .map(|(s, n)| format!("{s}: {}", plural(*n as usize, "open item", "open items")))
        .collect();
    let held = plural(open as usize, "open item", "open items");
    let note = match verb {
        Bulk::Pause => format!(
            "Workers stop reading them before the next repository. The {held} stay as they are."
        ),
        Bulk::Resume => {
            "Workers read them again from the next config poll, with their saved rules.".into()
        }
        Bulk::Remove => format!(
            "No worker reads them again, and the tracker refuses imports from them. The {held} stay in the tracker; close them there if they should go. Adding one again starts paused."
        ),
    };
    Confirm {
        title: format!("{} {what}?", verb.verb()),
        lines,
        note,
        action: format!("{} {what}", verb.verb()),
    }
}

/// What a finished bulk run says: how many went, and the refusal that stopped it.
pub fn bulk_result(verb: Bulk, done: usize, why: Option<&str>) -> String {
    match why {
        Some(w) => format!("{done} done; then the tracker refused: {w}"),
        None => format!("{} {}.", verb.done(), plural(done, "source", "sources")),
    }
}

/// How the rules of a source read in the list and the detail.
pub fn rules_text(row: &SourceRow) -> String {
    match &row.template {
        Some(t) => format!("Template {t}"),
        None => plural(row.rules, "rule", "rules"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Stalled;

    fn row(source: &str, paused: bool) -> SourceRow {
        parse_sources(&json!({ "sources": [{ "source": source, "connection": "gh", "paused": paused, "rules": 2 }] }))
            .rows
            .remove(0)
    }

    #[test]
    fn rows_read_their_vendor_from_the_id_and_leave_out_what_they_cannot_read() {
        let p = parse_sources(&json!({
            "sources": [
                { "source": "github:GetFelix/KBL", "connection": "gh", "level": "write", "template": "std" },
                { "source": "nope:x" },
                { "connection": "gh" }
            ],
            "next": "github:GetFelix/KBL"
        }));
        assert_eq!(p.rows.len(), 1);
        assert_eq!(p.rows[0].vendor, Vendor::Github);
        assert!(p.rows[0].write);
        assert_eq!(rules_text(&p.rows[0]), "Template std");
        assert_eq!(p.next.as_deref(), Some("github:GetFelix/KBL"));
        let c = parse_connections(
            &json!({ "connections": [{ "name": "gh", "vendor": "github", "sources": 3, "active_sources": 2 }, { "name": "x", "vendor": "svn" }] }),
        );
        assert_eq!(c.rows.len(), 1);
        assert_eq!(c.rows[0].secret, "none");
        let d = parse_detail(&json!({ "source": "jira:acme.atlassian.net/OPS", "rules": { "template": "t", "overrides": { "cap": 5 } }, "effective": [{ "name": "a" }] })).unwrap();
        assert_eq!(d.row.vendor, Vendor::Jira);
        assert_eq!(
            choice_body(&d.choice),
            json!({ "template": "t", "overrides": { "cap": 5 } })
        );
        assert_eq!(d.effective.map(|e| e.len()), Some(1));
        let d = parse_detail(
            &json!({ "source": "github:a/b", "rules": { "rules": [{ "name": "x" }] } }),
        )
        .unwrap();
        assert!(d.effective.is_none());
        assert_eq!(d.row.rules, 1);
    }

    #[test]
    fn status_counts_the_places_of_the_source_and_marks_a_stalled_repository() {
        let places = vec![
            Place {
                vendor: "github".into(),
                place: "getfelix/kbl".into(),
                open: 4,
                arrived: 1,
                last_ms: 9.0,
            },
            Place {
                vendor: "github".into(),
                place: "GetFelix/KBL".into(),
                open: 1,
                arrived: 0,
                last_ms: 3.0,
            },
            Place {
                vendor: "github".into(),
                place: "other/x".into(),
                open: 7,
                arrived: 7,
                last_ms: 99.0,
            },
        ];
        let r = row("github:GetFelix/KBL", false);
        let s = status_of(&r, &places, &[]);
        assert_eq!(
            (s.state, s.open, s.arrived, s.last_ms),
            (State::Running, 5, 1, 9.0)
        );
        let stalled = [Stalled {
            source: "github".into(),
            repo: "getfelix/kbl".into(),
            status: 403,
        }];
        let s = status_of(&r, &places, &stalled);
        assert_eq!((s.state, s.failing), (State::Failing, Some(403)));
        assert_eq!(
            status_of(&row("github:GetFelix/KBL", true), &places, &stalled).state,
            State::Paused
        );
        // A Jira project's roots are filed under the project alone.
        let j = row("jira:acme.atlassian.net/OPS", false);
        let p = [Place {
            vendor: "jira".into(),
            place: "OPS".into(),
            open: 2,
            arrived: 0,
            last_ms: 1.0,
        }];
        assert_eq!(status_of(&j, &p, &[]).open, 2);
        let rows = vec![r.clone(), row("github:other/x", true)];
        let st = |x: &SourceRow| status_of(x, &places, &[]);
        assert_eq!(filter_sources(&rows, "KBL", None, st).len(), 1);
        assert_eq!(
            filter_sources(&rows, "", Some(State::Paused), st)[0].source,
            "github:other/x"
        );
        assert_eq!(filter_sources(&rows, "gh", None, st).len(), 2);
    }

    #[test]
    fn a_dry_run_reads_its_counts_and_never_calls_a_failed_listing_zero() {
        let c = parse_check(&json!({
            "id": "c1", "state": "done", "draft": true, "asked_ms": 5,
            "report": {
                "ok": false, "unmatched": 2,
                "findings": [{ "level": "warn", "scope": "issues", "message": "no cap" }],
                "rules": [{ "rule": "issues", "repo": "a/b", "mode": "propose", "would_import": [{ "issue": "a/b#3", "title": "t", "tier": 1 }], "would_import_total": 12, "over_cap_total": 3, "already_imported": 4 }]
            }
        }))
        .unwrap();
        assert!(c.done && c.draft);
        let r = c.report.unwrap();
        assert_eq!(
            report_summary(&r),
            "12 would come in, 3 held by a cap, 4 already in, 2 no rule takes, 1 warning"
        );
        assert_eq!(preview_verdict(&r), Verdict::Found);
        let failed = parse_report(&json!({ "findings": [{ "level": "error", "scope": "a/b", "message": "the listing got HTTP 401" }] })).unwrap();
        assert!(matches!(preview_verdict(&failed), Verdict::Failed(t) if t.contains("not zero")));
        assert_eq!(
            preview_verdict(&parse_report(&json!({ "ok": true })).unwrap()),
            Verdict::Empty
        );
        assert!(parse_check(&json!({ "state": "done" })).is_none());
        assert_eq!(check_delay_ms(0), 1000);
        assert_eq!(check_delay_ms(2), 4000);
        assert_eq!(check_delay_ms(9), 8000);
    }

    #[test]
    fn issue_links_go_to_each_vendors_public_host() {
        assert_eq!(
            issue_link("github:a/b", "a/b#12").as_deref(),
            Some("https://github.com/a/b/issues/12")
        );
        assert_eq!(
            issue_link("gitlab:g/s/p", "g/s/p#3").as_deref(),
            Some("https://gitlab.com/g/s/p/-/issues/3")
        );
        assert_eq!(
            issue_link("jira:acme.atlassian.net/OPS", "acme.atlassian.net/OPS#7").as_deref(),
            Some("https://acme.atlassian.net/browse/OPS-7")
        );
        assert_eq!(
            issue_link("ado:org/Proj", "org/Proj#9").as_deref(),
            Some("https://dev.azure.com/org/Proj/_workitems/edit/9")
        );
        assert_eq!(issue_link("jira:x", "bad site!/P#1"), None);
        assert_eq!(issue_link("github:a/b", "a/b#x"), None);
        assert_eq!(issue_link("github:a/b", "#1"), None);
    }

    #[test]
    fn names_secrets_refusals_and_confirms_read_as_the_typescript_page() {
        assert_eq!(key_problem(""), "Give it a name.");
        assert_eq!(key_problem("gh-main_2"), "");
        assert_eq!(key_problem("a b"), "Letters, digits, - and _ only.");
        assert_eq!(secret_problem("none"), "");
        assert_eq!(secret_problem("file:gh-token"), "");
        assert!(secret_problem("ghp_abc").starts_with("Use none"));
        assert!(secret_problem("file:a/b").starts_with("The file name"));
        let r = |why: &str| Outcome::Refused {
            why: why.into(),
            reason: "no".into(),
            signed_out: false,
        };
        assert_eq!(
            refusal_message(&r("org_admin_required")),
            "Only an org admin can do this."
        );
        assert_eq!(refusal_message(&r("other")), "no (other)");
        assert_eq!(
            pick_team(None, &["a".into(), "b".into()]).as_deref(),
            Some("a")
        );
        assert_eq!(pick_team(Some("b"), &[]).as_deref(), Some("b"));
        assert!(access_message(&Access::NoTeam("ana".into())).contains("ana"));
        let c = bulk_confirm(
            Bulk::Remove,
            &[("github:a/b".into(), 3), ("github:c/d".into(), 1)],
        );
        assert_eq!(c.title, "Remove 2 sources?");
        assert_eq!(c.lines[0], "github:a/b: 3 open items");
        assert!(c.note.contains("The 4 open items stay in the tracker"));
        assert_eq!(
            bulk_confirm(Bulk::Pause, &[("x".into(), 1)]).action,
            "Pause 1 source"
        );
        assert_eq!(bulk_result(Bulk::Resume, 2, None), "Resumed 2 sources.");
        assert_eq!(
            bulk_result(Bulk::Pause, 100, Some("Only an org admin can do this.")),
            "100 done; then the tracker refused: Only an org admin can do this."
        );
    }

    fn github_conn(keys: &[&kbl_wasm::sealed::SecretKey]) -> Connection {
        let body = json!({ "connections": [{
            "name": "gh", "vendor": "github", "group": "g1", "pool": "p1",
            "secret": "none", "secret_version": 2,
            "keys": keys.iter().map(|k| {
                let p = k.public();
                json!({ "id": p.id(), "public": p.to_base64(), "fingerprint": p.fingerprint() })
            }).collect::<Vec<_>>(),
            "workers": { "live": 1, "ready": 0, "problems": { "no_credential": 1 } },
            "sources": 1, "active_sources": 1,
        }] });
        parse_connections(&body).rows.remove(0)
    }

    #[test]
    fn a_connection_nothing_polls_says_why_and_what_to_do() {
        let c = github_conn(&[]);
        assert_eq!(blocked_of(c.workers.as_ref()), Some(Blocked::NoCredential));
        let none = Workers::default();
        assert_eq!(blocked_of(Some(&none)), Some(Blocked::NoWorker));
        assert!(
            Blocked::NoWorker
                .fix("g1")
                .contains("tracker.group set to g1")
        );
        let ok = Workers {
            live: 2,
            ready: 1,
            problems: vec![("no_credential".into(), 1)],
            unpinned: Vec::new(),
        };
        assert_eq!(blocked_of(Some(&ok)), None, "one ready worker polls it");
        assert_eq!(blocked_of(None), None, "unknown is not claimed");

        let r = row("github:o/a", false);
        let s = with_workers(status_of(&r, &[], &[]), &r, c.workers.as_ref());
        assert_eq!(
            (s.state, s.blocked),
            (State::NotPolled, Some(Blocked::NoCredential))
        );
        let paused = row("github:o/a", true);
        let s = with_workers(status_of(&paused, &[], &[]), &paused, c.workers.as_ref());
        assert_eq!(s.state, State::Paused);

        let listed = parse_workers(
            &json!({ "workers": { "gh": { "live": 0, "ready": 0, "problems": {} } } }),
        );
        assert_eq!(blocked_of(listed.get("gh")), Some(Blocked::NoWorker));
    }

    #[test]
    fn a_pasted_token_is_sealed_in_the_page_to_the_groups_keys() {
        use kbl_wasm::sealed::{Envelope, SecretKey};
        let (a, b) = (
            SecretKey::from_bytes([1; 32]),
            SecretKey::from_bytes([2; 32]),
        );
        let c = github_conn(&[&a, &b]);
        assert!(
            paste_problem(&github_conn(&[]), &Paste::Token("t".into()))
                .contains("registered a key")
        );
        assert_eq!(
            paste_problem(&c, &Paste::Token(" ".into())),
            "Paste the token."
        );
        assert_eq!(paste_problem(&c, &Paste::Token("ghp_x\n".into())), "");
        let mut n = 0u8;
        let mut fill = |buf: &mut [u8]| {
            buf.iter_mut().for_each(|x| {
                n = n.wrapping_add(3);
                *x = n;
            })
        };
        let body = sealed_body("t1", &c, &Paste::Token("ghp_x\n".into()), &mut fill).unwrap();
        assert!(body.get("app").is_none());
        assert!(
            !body.to_string().contains("ghp_x"),
            "the token leaves sealed"
        );
        let e: Envelope = serde_json::from_value(body["envelope"].clone()).unwrap();
        assert_eq!(
            (e.team.as_str(), e.connection.as_str(), e.version),
            ("t1", "gh", 3)
        );
        assert_eq!(e.open(&a).unwrap(), b"ghp_x");
        assert_eq!(e.open(&b).unwrap(), b"ghp_x");

        let app = Paste::App {
            id: "123".into(),
            installation: "GetFelix".into(),
            key: "-----BEGIN RSA PRIVATE KEY-----\nx\n-----END RSA PRIVATE KEY-----".into(),
        };
        assert_eq!(paste_problem(&c, &app), "");
        let body = sealed_body("t1", &c, &app, &mut fill).unwrap();
        assert_eq!(
            body["app"],
            json!({ "id": "123", "installation_org": "GetFelix" })
        );
        assert!(key_line_problem(&a.public().line()).is_empty());
        assert!(!key_line_problem("hello").is_empty());
    }

    #[test]
    fn a_sealed_secret_reads_as_where_it_lives_never_the_secret() {
        let a = kbl_wasm::sealed::SecretKey::from_bytes([1; 32]);
        let mut c = github_conn(&[&a]);
        assert_eq!(
            c.secret_text(),
            "None set; the worker's own file may name one"
        );
        c.secret = "sealed:gh".into();
        c.sealed_to = Some(vec![a.public().id()]);
        assert_eq!(c.secret_text(), "Token pasted, sealed to 1 of 1 worker key");
        c.sealed_to = Some(vec![]);
        assert_eq!(c.secret_text(), "Token pasted, sealed to 0 of 1 worker key");
    }

    #[test]
    fn a_key_is_shown_by_the_fingerprint_of_its_bytes_not_the_one_claimed() {
        let k = kbl_wasm::sealed::SecretKey::from_bytes([1; 32]).public();
        let body = json!({ "connections": [{
            "name": "gh", "vendor": "github",
            "keys": [{ "id": "kother", "public": k.to_base64(), "fingerprint": "0000" }],
        }] });
        let c = parse_connections(&body).rows.remove(0);
        assert_eq!(c.keys[0].id, k.id());
        assert_eq!(c.keys[0].fingerprint, k.fingerprint());
        assert_eq!(key_line_fingerprint(&k.line()), Some(k.fingerprint()));
    }

    #[test]
    fn a_pasted_secret_asks_for_attention_when_exposed_or_expiring() {
        assert_eq!(days_of("1970-01-01"), Some(0));
        assert_eq!(days_of("2024-03-01"), Some(19_783));
        let mut c = github_conn(&[]);
        c.secret = "sealed:gh".into();
        let now = days_of("2027-01-01").unwrap() as f64 * 86_400_000.0;
        assert_eq!(c.attention(now), None);
        c.expires = Some("2027-01-16".into());
        assert_eq!(c.attention(now), None);
        c.expires = Some("2027-01-15".into());
        assert!(
            c.attention(now)
                .unwrap()
                .starts_with("The credential expires")
        );
        c.expires = Some("2026-12-31".into());
        assert!(c.attention(now).unwrap().contains("expired on 2026-12-31"));
        c.rotate_at_vendor = true;
        assert!(c.attention(now).unwrap().contains("retired by force"));
    }
}
