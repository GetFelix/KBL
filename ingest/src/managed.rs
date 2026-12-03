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

use crate::config::{Config, Rule};

/// What the tracker last handed this worker, once checked.
#[derive(Default)]
pub(crate) struct Assigned {
    pub(crate) rules: Vec<Rule>,
    /// The secret file the connection names, or none to use the file's own.
    pub(crate) secret: Option<PathBuf>,
    /// The accepted answer as it came, to tell a change from a repeat.
    seen: Value,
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
    pub(crate) fn new(cfg: Config) -> Arc<Self> {
        Arc::new(Self {
            cfg,
            current: Mutex::new((0, Arc::new(Assigned::default()))),
            changed: Notify::new(),
            checks: Mutex::default(),
            check_queued: Notify::new(),
        })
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
    pub(crate) fn take(&self, answer: &Value) -> Result<bool> {
        self.queue_checks(answer);
        let secret = match answer["connection"]["secret"].as_str() {
            Some(r) => self.cfg.secret_file(r)?,
            None => None,
        };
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
        let seen = serde_json::json!({ "secret": secret, "rules": kept });
        let mut current = self.current.lock().expect("managed lock");
        if current.0 > 0 && current.1.seen == seen {
            return Ok(false);
        }
        *current = (
            current.0 + 1,
            Arc::new(Assigned {
                rules,
                secret,
                seen,
            }),
        );
        drop(current);
        self.changed.notify_waiters();
        Ok(true)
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
        if let Some(f) = &assigned.secret {
            cfg.use_secret(f.clone());
        }
        cfg
    }
}

#[cfg(test)]
mod tests;
