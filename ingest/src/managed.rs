//! A tracker-managed worker's rules and secret, taken from the config route.
//! The poll loop rebuilds the source when they change, so a rule edit,
//! a new source or a rotated secret file takes effect without a restart.
//! See docs/design/sources.md "Records and pickup".

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use serde_json::Value;
use tokio::sync::Notify;

use kbl_core::sealed::{Envelope, PublicKey, SecretKey, reseal_proof, seal};

use crate::config::{AppConfig, Config, Installation, Rule};
use crate::worker_key::Opened;

/// What the tracker last handed this worker, once checked.
#[derive(Default)]
pub(crate) struct Assigned {
    pub(crate) rules: Vec<Rule>,
    /// The secret file the connection names, or none to use the file's own.
    pub(crate) secret: Option<PathBuf>,
    /// The secret was pasted and sealed, not a file beside the worker: it
    /// replaces whatever credential the worker's own file names.
    pub(crate) sealed: bool,
    /// The GitHub App the connection names, whose private key the secret is.
    pub(crate) app: Option<AppConfig>,
    /// Why this worker cannot poll the connection, as the heartbeat reports
    /// it; the worker polls nothing while it is set.
    pub(crate) problem: Option<Problem>,
    /// The accepted answer as it came, to tell a change from a repeat.
    seen: Value,
}

/// Why a tracker-managed worker cannot poll. The heartbeat sends the name,
/// so the Sources page can say what to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Problem {
    /// The connection's secret is `none` and the worker's file names no
    /// credential of its own.
    NoCredential,
    /// The secret is sealed and the worker has no `key_file`.
    NoWorkerKey,
    /// The secret is sealed to other keys than this worker's.
    NotARecipient,
    /// The sealed secret does not open with this worker's key.
    SecretUnreadable,
}

impl Problem {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::NoCredential => "no_credential",
            Self::NoWorkerKey => "no_worker_key",
            Self::NotARecipient => "not_a_recipient",
            Self::SecretUnreadable => "secret_unreadable",
        }
    }

    pub(crate) fn says(self) -> &'static str {
        match self {
            Self::NoCredential => {
                "the connection has no secret and this worker's file names no credential; \
                 paste a token or set up a GitHub App on the Sources page"
            }
            Self::NoWorkerKey => {
                "the connection's secret was pasted and sealed, and this worker has no key_file \
                 to open it with; set key_file, run kbl-ingest key and register the line it prints"
            }
            Self::NotARecipient => {
                "the connection's secret is sealed to other worker keys; register this worker's \
                 key (kbl-ingest key prints it) and paste the secret again"
            }
            Self::SecretUnreadable => {
                "the connection's sealed secret does not open with this worker's key"
            }
        }
    }
}

pub(crate) struct Managed {
    /// The worker's own file, which checks each rule as `ingest.json` would.
    cfg: Config,
    current: Mutex<(u64, Arc<Assigned>)>,
    /// Wakes the poll loop when the rules or the secret change.
    pub(crate) changed: Notify,
    /// Checks the tracker queued for this worker, not yet run.
    checks: Mutex<Queue>,
    /// Wakes the check runner when a check is queued.
    pub(crate) check_queued: Notify,
    /// The worker's own key, which opens a pasted secret.
    key: Option<SecretKey>,
    /// Opened secrets, written where only this worker reads them.
    opened: Mutex<Opened>,
}

/// Checks the tracker handed over, waiting to run, and the ids already
/// taken, so the same check in the next answer is not run twice.
#[derive(Default)]
struct Queue {
    waiting: VecDeque<QueuedCheck>,
    taken: VecDeque<String>,
}

/// Checks waiting on this worker at most; the tracker queues fewer.
const MAX_WAITING: usize = 8;

/// A secret the tracker asks to have sealed again, to the group's keys.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reseal {
    pub(crate) connection: String,
    pub(crate) version: u64,
    challenge: PublicKey,
    keys: Vec<PublicKey>,
}

/// What this worker can do about a [`Reseal`].
#[derive(Debug, PartialEq)]
pub(crate) enum Pins {
    /// Every key is pinned here: fetch the secret and seal it again.
    Ready,
    /// These fingerprints are not in `trusted_keys`, so nothing is sealed.
    Missing(Vec<String>),
    /// This worker's key is not an active one of the group.
    NotMine,
}

/// The re-seals an answer asks for. One that does not parse is skipped. A
/// key's id comes from its bytes here, never from the tracker.
pub(crate) fn reseals(answer: &Value) -> Vec<Reseal> {
    let public = |v: &Value| PublicKey::from_base64(v.as_str()?).ok();
    answer["reseal"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let keys = r["keys"].as_array()?;
            Some(Reseal {
                connection: r["connection"].as_str()?.to_owned(),
                version: r["version"].as_u64()?,
                challenge: public(&r["challenge"])?,
                keys: keys
                    .iter()
                    .map(|k| public(&k["public"]))
                    .collect::<Option<_>>()?,
            })
        })
        .collect()
}

/// Ids remembered as taken: more than the tracker keeps.
const MAX_TAKEN: usize = 64;

/// A check the tracker asked this worker to run: the rules to check,
/// resolved for one source.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct QueuedCheck {
    pub(crate) id: String,
    pub(crate) source: String,
    pub(crate) rules: Value,
}

impl Managed {
    #[cfg(test)]
    pub(crate) fn new(cfg: Config) -> Arc<Self> {
        Self::with_key(cfg, None)
    }

    pub(crate) fn with_key(cfg: Config, key: Option<SecretKey>) -> Arc<Self> {
        Arc::new(Self {
            cfg,
            current: Mutex::new((0, Arc::new(Assigned::default()))),
            changed: Notify::new(),
            checks: Mutex::default(),
            check_queued: Notify::new(),
            key,
            opened: Mutex::new(Opened::new()),
        })
    }

    /// The sealed secret an answer names, by connection and version, for
    /// the caller to fetch before [`Managed::take_sealed`].
    pub(crate) fn sealed_wanted(answer: &Value) -> Option<(String, u64)> {
        let c = &answer["connection"];
        let name = c["secret"].as_str()?.strip_prefix("sealed:")?;
        Some((name.to_owned(), c["secret_version"].as_u64().unwrap_or(0)))
    }

    /// Whether this worker may seal to the keys of `r`: each is its own or
    /// one the operator pinned, so a tracker that adds a key of its own to
    /// the list gets nothing.
    pub(crate) fn pins(&self, r: &Reseal) -> Pins {
        let Some(own) = self.key.as_ref().map(SecretKey::public) else {
            return Pins::NotMine;
        };
        if !r.keys.contains(&own) {
            return Pins::NotMine;
        }
        let missing: Vec<String> = r
            .keys
            .iter()
            .filter(|k| **k != own)
            .filter(|k| !self.cfg.trusted_keys.iter().any(|t| k.has_fingerprint(t)))
            .map(PublicKey::fingerprint)
            .collect();
        if missing.is_empty() {
            Pins::Ready
        } else {
            Pins::Missing(missing)
        }
    }

    /// The body of `PUT /v1/ingest/secrets/{name}`: the secret in `envelope`
    /// sealed again to the keys of `r`, under the same version, with the
    /// proof that this worker holds its key. None when this worker may not,
    /// or the envelope is not sealed to it.
    pub(crate) fn reseal(
        &self,
        r: &Reseal,
        envelope: &Envelope,
        fill: &mut dyn FnMut(&mut [u8]),
    ) -> Result<Option<Value>> {
        anyhow::ensure!(
            envelope.connection == r.connection && envelope.version == r.version,
            "the tracker sent the sealed secret of {}@{} for {}@{}",
            envelope.connection,
            envelope.version,
            r.connection,
            r.version
        );
        let Some(key) = &self.key else {
            return Ok(None);
        };
        if self.pins(r) != Pins::Ready
            || !envelope
                .recipient_keys()
                .contains(key.public().id().as_str())
        {
            return Ok(None);
        }
        let mut plain = envelope.open(key)?;
        let sealed = seal(
            &envelope.team,
            &r.connection,
            r.version,
            &r.keys,
            &plain,
            fill,
        );
        plain.fill(0);
        let sealed = sealed?;
        let proof = reseal_proof(key, &r.challenge, &sealed)
            .context("the tracker's challenge key is not usable")?;
        Ok(Some(serde_json::json!({
            "envelope": sealed,
            "key": key.public().id(),
            "proof": proof,
        })))
    }

    /// Removes the opened secrets from disk, when the worker stops.
    pub(crate) fn forget_secrets(&self) {
        self.opened.lock().expect("opened lock").clear();
    }

    /// The generation and what it holds. Generation 0 is before the first
    /// answer.
    pub(crate) fn current(&self) -> (u64, Arc<Assigned>) {
        let c = self.current.lock().expect("managed lock");
        (c.0, c.1.clone())
    }

    pub(crate) fn generation(&self) -> u64 {
        self.current.lock().expect("managed lock").0
    }

    /// Takes a config answer. A secret reference this worker may not read
    /// refuses the whole answer, so the last good one stays. A source whose
    /// rules fail this worker's checks is left out and named; the rest run.
    /// Answers whether anything changed.
    #[cfg(test)]
    pub(crate) fn take(&self, answer: &Value) -> Result<bool> {
        self.take_sealed(answer, None)
    }

    /// Takes a config answer with the sealed secret it names, fetched.
    pub(crate) fn take_sealed(&self, answer: &Value, envelope: Option<&Envelope>) -> Result<bool> {
        self.queue_checks(answer);
        let connection = &answer["connection"];
        let reference = connection["secret"].as_str();
        let mut problem = None;
        let mut sealed = false;
        let secret = match reference {
            Some(r) if r.starts_with("sealed:") => {
                sealed = true;
                let envelope = envelope.context("the sealed secret was not fetched")?;
                match self.open(connection, envelope)? {
                    Ok(path) => Some(path),
                    Err(p) => {
                        problem = Some(p);
                        None
                    }
                }
            }
            Some(r) => self.cfg.secret_file(r)?,
            None => None,
        };
        let app = match connection.get("app").filter(|a| !a.is_null()) {
            Some(a) => Some(app_config(a, secret.clone())?),
            None => None,
        };
        if reference == Some("none") && !self.cfg.has_own_credential() {
            problem = Some(Problem::NoCredential);
        }
        let mut rules = Vec::new();
        let mut kept = Vec::new();
        for entry in answer["rules"].as_array().into_iter().flatten() {
            let source = entry["source"].as_str().unwrap_or("?");
            match self.source_rules(&entry["rules"]) {
                Ok(mut r) => {
                    rules.append(&mut r);
                    kept.push(entry.clone());
                }
                Err(e) => eprintln!("kbl-ingest: source {source} is not polled: {e:#}"),
            }
        }
        let seen = serde_json::json!({
            "secret": secret,
            "sealed": sealed,
            "app": connection.get("app"),
            "problem": problem.map(Problem::name),
            "rules": kept,
        });
        let mut current = self.current.lock().expect("managed lock");
        if current.0 > 0 && current.1.seen == seen {
            return Ok(false);
        }
        *current = (
            current.0 + 1,
            Arc::new(Assigned {
                rules,
                secret,
                sealed,
                app,
                problem,
                seen,
            }),
        );
        drop(current);
        self.changed.notify_waiters();
        Ok(true)
    }

    /// Opens a sealed secret into a private file. A problem the Sources
    /// page should show comes back as the inner error; an envelope that is
    /// not the one asked for refuses the answer.
    fn open(&self, connection: &Value, envelope: &Envelope) -> Result<Result<PathBuf, Problem>> {
        let name = connection["name"].as_str().unwrap_or_default();
        let version = connection["secret_version"].as_u64().unwrap_or(0);
        anyhow::ensure!(
            envelope.connection == name && envelope.version == version,
            "the tracker sent the sealed secret of {}@{} for {name}@{version}",
            envelope.connection,
            envelope.version
        );
        let Some(key) = &self.key else {
            return Ok(Err(Problem::NoWorkerKey));
        };
        if !envelope
            .recipient_keys()
            .contains(key.public().id().as_str())
        {
            return Ok(Err(Problem::NotARecipient));
        }
        let Ok(plain) = envelope.open(key) else {
            return Ok(Err(Problem::SecretUnreadable));
        };
        let mut plain = plain;
        // A pasted token often carries a trailing newline or spaces.
        let trimmed = std::str::from_utf8(&plain).map_or(&plain[..], |t| t.trim().as_bytes());
        let written = self
            .opened
            .lock()
            .expect("opened lock")
            .write(name, version, trimmed);
        plain.fill(0);
        Ok(Ok(written?))
    }

    /// Queues the answer's checks this worker has not taken yet.
    fn queue_checks(&self, answer: &Value) {
        let mut q = self.checks.lock().expect("checks lock");
        let mut queued = false;
        for c in answer["checks"].as_array().into_iter().flatten() {
            let (Some(id), Some(source)) = (c["id"].as_str(), c["source"].as_str()) else {
                continue;
            };
            if q.taken.iter().any(|t| t == id) || q.waiting.len() >= MAX_WAITING {
                continue;
            }
            if q.taken.len() >= MAX_TAKEN {
                q.taken.pop_front();
            }
            q.taken.push_back(id.to_owned());
            q.waiting.push_back(QueuedCheck {
                id: id.to_owned(),
                source: source.to_owned(),
                rules: c["rules"].clone(),
            });
            queued = true;
        }
        drop(q);
        if queued {
            self.check_queued.notify_one();
        }
    }

    /// The next check to run, if one waits.
    pub(crate) fn next_check(&self) -> Option<QueuedCheck> {
        self.checks.lock().expect("checks lock").waiting.pop_front()
    }

    /// The config a check of `rules` runs with: this worker's file, the
    /// connection's secret, and the rules checked as the poll would.
    pub(crate) fn check_config(&self, rules: &Value) -> Result<Config> {
        let (_, assigned) = self.current();
        if let Some(p) = assigned.problem {
            anyhow::bail!("{}", p.says());
        }
        let mut cfg = self.config(&assigned);
        cfg.rules = self.source_rules(rules)?;
        Ok(cfg)
    }

    fn source_rules(&self, rules: &Value) -> Result<Vec<Rule>> {
        let mut rules: Vec<Rule> =
            serde_json::from_value(rules.clone()).context("the rules do not parse")?;
        self.cfg.check_rules(&mut rules)?;
        Ok(rules)
    }

    /// The worker's config with the tracker's rules and secret in place.
    pub(crate) fn config(&self, assigned: &Assigned) -> Config {
        let mut cfg = self.cfg.clone();
        cfg.rules = assigned.rules.clone();
        if let Some(g) = &mut cfg.github
            && (assigned.sealed || assigned.app.is_some())
        {
            // The connection says how to sign in, in place of the file.
            g.app.clone_from(&assigned.app);
            g.token_file = None;
            g.token_env = None;
        }
        if let Some(f) = &assigned.secret {
            cfg.use_secret(f.clone());
        }
        cfg
    }
}

/// The App a connection names, with its private key in `key`.
fn app_config(app: &Value, key: Option<PathBuf>) -> Result<AppConfig> {
    let id = app["id"]
        .as_str()
        .context("the connection's app has no id")?;
    let installation = match (
        app["installation_id"].as_u64(),
        app["installation_org"].as_str(),
    ) {
        (Some(n), None) => Installation::Id(n),
        (None, Some(org)) => Installation::Org(org.to_owned()),
        _ => anyhow::bail!("the connection's app names no installation"),
    };
    Ok(AppConfig {
        id: id.to_owned(),
        installation,
        private_key_file: key.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests;
