//! A tracker-managed worker's rules and secret, taken from the config route.
//! The poll loop rebuilds the source when they change, so a rule edit,
//! a new source or a rotated secret file takes effect without a restart.
//! See docs/design/sources.md "Records and pickup".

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
}

impl Managed {
    pub(crate) fn new(cfg: Config) -> Arc<Self> {
        Arc::new(Self {
            cfg,
            current: Mutex::new((0, Arc::new(Assigned::default()))),
            changed: Notify::new(),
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
