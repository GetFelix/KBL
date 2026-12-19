//! Incidents (format 60). An incident says that something went wrong in an
//! environment from a time, in the words of the source that saw it: ingest
//! writes them from an incident source, a person from anywhere else. The
//! fold keeps the latest [`MAX_INCIDENTS`] and works out each one's
//! suspects: merged roots of its repos whose merge reached its environment
//! in the window before it started and was still there when it did. They
//! are derived on every read and never stored, so a deploy recorded late
//! still joins. Which of them caused it is a person's call alone
//! (`incident_attributed`); the suspects are ordered by deploy time and
//! never ranked. An attributed root carries the incident, and lane metrics
//! count it as an escaped defect.

use serde::{Deserialize, Serialize};

use super::deploys::env_ok;
use super::{Closure, Reject, State, TripWhy};
use crate::architecture::DeltaCounts;
use crate::names::ItemId;
use crate::work::{
    Actor, IncidentSource, Lane, MAX_INCIDENT_ID, MAX_INCIDENT_REPOS, MAX_INCIDENT_ROOTS,
    MAX_INCIDENT_TITLE, MAX_INCIDENT_URL, MAX_INCIDENT_WINDOW_HOURS, MAX_MAIN_REPOS, MAX_PR_REF,
    Target, WorkLogged,
};

/// Incidents the fold keeps; the oldest recorded goes first.
pub const MAX_INCIDENTS: usize = 500;
/// Suspects an incident lists; the rest are counted.
pub const MAX_SUSPECTS: usize = 20;
/// Incidents one root may be named the cause of.
pub const MAX_ROOT_INCIDENTS: usize = 16;
/// The suspect window when a repo set none.
pub const DEFAULT_WINDOW_HOURS: u32 = 72;

const HOUR_MS: u64 = 3_600_000;

/// An incident's source and reference.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct IncidentKey {
    pub source: IncidentSource,
    pub id: String,
}

/// A person's confirmation of what caused an incident.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attribution {
    /// Empty: none of the suspects, nor any other merged root.
    pub roots: Vec<ItemId>,
    pub at: u64,
    pub at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incident {
    #[serde(flatten)]
    pub key: IncidentKey,
    pub env: String,
    pub repos: Vec<Target>,
    pub started_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Its first record's offset and time.
    pub at: u64,
    pub at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attributed: Option<Attribution>,
}

/// A repo's suspect window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentWindow {
    pub target: Target,
    pub hours: u32,
}

/// A merged root whose merge reached the incident's environment in the
/// window before it started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Suspect {
    pub item: ItemId,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<String>,
    /// The lane it merged in, if a lane saw its merge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lane: Option<Lane>,
    pub deployed_ms: u64,
    pub sha: String,
    /// The architecture change that names the root among the merges it
    /// carries: its offset, where the delta is, and its counts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub architecture: Option<SuspectChange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SuspectChange {
    pub at: u64,
    pub counts: DeltaCounts,
}

/// An incident's suspects, newest deploy first, at most [`MAX_SUSPECTS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Suspects {
    pub window_hours: u32,
    pub roots: Vec<Suspect>,
    /// Suspects past the cap.
    pub left_out: usize,
}

fn text_ok(s: &str, max: usize) -> Result<(), Reject> {
    if s.trim().is_empty() {
        return Err(Reject::MissingField);
    }
    if s.len() > max {
        return Err(Reject::TooLong);
    }
    if s.chars().any(char::is_control) {
        return Err(Reject::BadIncident);
    }
    Ok(())
}

fn target_ok(t: &Target) -> Result<(), Reject> {
    if t.source.is_empty() || t.repo.is_empty() {
        return Err(Reject::MissingField);
    }
    if t.source.len() > MAX_PR_REF || t.repo.len() > MAX_PR_REF {
        return Err(Reject::TooLong);
    }
    Ok(())
}

/// A link a person can open: https, no space or control character.
fn url_ok(u: &str) -> Result<(), Reject> {
    if u.len() > MAX_INCIDENT_URL {
        return Err(Reject::TooLong);
    }
    if !u.starts_with("https://") || u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Reject::BadIncident);
    }
    Ok(())
}

/// The fields of an `incident` record.
pub(super) struct IncidentFields<'a> {
    pub source: IncidentSource,
    pub id: &'a str,
    pub env: &'a str,
    pub repos: &'a [Target],
    pub started_ms: u64,
    pub resolved_ms: Option<u64>,
    pub url: Option<&'a str>,
    pub title: Option<&'a str>,
}

impl State {
    /// The incident `source` calls `id`, if the fold keeps it.
    pub fn incident(&self, source: IncidentSource, id: &str) -> Option<&Incident> {
        self.incidents
            .iter()
            .find(|i| i.key.source == source && i.key.id == id)
    }

    /// The suspect window of `target`, in hours.
    pub fn incident_window(&self, target: &Target) -> u32 {
        self.incident_windows
            .iter()
            .find(|w| w.target == *target)
            .map_or(DEFAULT_WINDOW_HOURS, |w| w.hours)
    }

    pub(super) fn incident_recorded(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        f: IncidentFields<'_>,
    ) -> Result<(), Reject> {
        // The evidence may be about an agent's own work.
        if rec.actor == Actor::Agent {
            return Err(Reject::ActorNotAllowed);
        }
        text_ok(f.id, MAX_INCIDENT_ID)?;
        if !env_ok(f.env) {
            return Err(Reject::BadDeploy);
        }
        if f.repos.is_empty() {
            return Err(Reject::MissingField);
        }
        if f.repos.len() > MAX_INCIDENT_REPOS {
            return Err(Reject::LimitReached);
        }
        for (i, t) in f.repos.iter().enumerate() {
            target_ok(t)?;
            if f.repos[..i].contains(t) {
                return Err(Reject::Duplicate);
            }
        }
        if f.started_ms == 0 || f.resolved_ms.is_some_and(|r| r < f.started_ms) {
            return Err(Reject::BadIncident);
        }
        if let Some(u) = f.url {
            url_ok(u)?;
        }
        if let Some(t) = f.title {
            text_ok(t, MAX_INCIDENT_TITLE)?;
        }
        if let Some(known) = self
            .incidents
            .iter_mut()
            .find(|i| i.key.source == f.source && i.key.id == f.id)
        {
            // The same incident again: only its resolution moves.
            if known.resolved_ms == f.resolved_ms {
                return Err(Reject::NoChange);
            }
            known.resolved_ms = f.resolved_ms;
            return Ok(());
        }
        if self.incidents.len() >= MAX_INCIDENTS {
            let old = self.incidents.remove(0);
            self.unattribute(&old.key, old.attributed.as_ref());
        }
        self.incidents.push(Incident {
            key: IncidentKey {
                source: f.source,
                id: f.id.to_owned(),
            },
            env: f.env.to_owned(),
            repos: f.repos.to_vec(),
            started_ms: f.started_ms,
            resolved_ms: f.resolved_ms,
            url: f.url.map(str::to_owned),
            title: f.title.map(str::to_owned),
            at: offset,
            at_ms: rec.at_ms,
            attributed: None,
        });
        Ok(())
    }

    /// Takes the incident off the roots an earlier attribution named.
    fn unattribute(&mut self, key: &IncidentKey, was: Option<&Attribution>) {
        for r in was.map(|a| a.roots.as_slice()).unwrap_or_default() {
            if let Some(it) = self.items.get_mut(r) {
                it.incidents.retain(|k| k != key);
            }
        }
    }

    pub(super) fn incident_attributed(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        source: IncidentSource,
        id: &str,
        roots: &[ItemId],
    ) -> Result<(), Reject> {
        // The cause is a person's call; no rule or agent makes it.
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        if roots.len() > MAX_INCIDENT_ROOTS {
            return Err(Reject::LimitReached);
        }
        let i = self
            .incidents
            .iter()
            .position(|i| i.key.source == source && i.key.id == id)
            .ok_or(Reject::UnknownEntry)?;
        let key = self.incidents[i].key.clone();
        for (n, r) in roots.iter().enumerate() {
            if roots[..n].contains(r) {
                return Err(Reject::Duplicate);
            }
            let it = self.item(r)?;
            if it.parent.is_some() {
                return Err(Reject::NotARoot);
            }
            if it.closed != Some(Closure::Merged) {
                return Err(Reject::NotMerged);
            }
            if !it
                .target
                .as_ref()
                .is_some_and(|t| self.incidents[i].repos.contains(t))
            {
                return Err(Reject::BadIncident);
            }
            if !it.incidents.contains(&key) && it.incidents.len() >= MAX_ROOT_INCIDENTS {
                return Err(Reject::LimitReached);
            }
        }
        if self.incidents[i]
            .attributed
            .as_ref()
            .is_some_and(|a| a.roots == roots)
        {
            return Err(Reject::NoChange);
        }
        let was = self.incidents[i].attributed.take();
        self.unattribute(&key, was.as_ref());
        for r in roots {
            if let Some(it) = self.items.get_mut(r) {
                it.incidents.push(key.clone());
            }
            // An auto-merged root that caused an incident turns its repo's
            // auto-merge off, as a revert or a rollback does.
            self.trip_auto_merge(offset, rec.at_ms, r, TripWhy::Incident);
        }
        self.incidents[i].attributed = Some(Attribution {
            roots: roots.to_vec(),
            at: offset,
            at_ms: rec.at_ms,
        });
        Ok(())
    }

    pub(super) fn incident_settings_set(
        &mut self,
        rec: &WorkLogged,
        target: &Target,
        hours: u32,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        target_ok(target)?;
        if hours == 0 || hours > MAX_INCIDENT_WINDOW_HOURS {
            return Err(Reject::BadIncident);
        }
        let full = self.incident_windows.len() >= MAX_MAIN_REPOS;
        match self
            .incident_windows
            .iter_mut()
            .find(|w| w.target == *target)
        {
            Some(w) if w.hours == hours => return Err(Reject::NoChange),
            Some(w) => w.hours = hours,
            None if full => {
                return Err(Reject::LimitReached);
            }
            None => self.incident_windows.push(IncidentWindow {
                target: target.clone(),
                hours,
            }),
        }
        Ok(())
    }

    /// The incident's suspects: merged roots of its repos with a deploy to
    /// its environment in `[started - window, started]` that no rollback
    /// took away before it started. Each repo's own window applies; the
    /// widest is reported.
    pub fn incident_suspects(&self, incident: &Incident) -> Suspects {
        let start = incident.started_ms;
        let mut roots: Vec<Suspect> = Vec::new();
        for it in self.items.values() {
            if it.parent.is_some() || it.closed != Some(Closure::Merged) {
                continue;
            }
            let Some(target) = it.target.as_ref().filter(|t| incident.repos.contains(t)) else {
                continue;
            };
            let from = start.saturating_sub(u64::from(self.incident_window(target)) * HOUR_MS);
            let Some(d) = it.deploys.iter().find(|d| {
                d.env == incident.env
                    && (from..=start).contains(&d.at_ms)
                    && d.rolled_back.as_ref().is_none_or(|r| r.at_ms >= start)
            }) else {
                continue;
            };
            let architecture = self.architecture_history(target).and_then(|h| {
                h.changes
                    .iter()
                    .find(|c| c.roots.contains(&it.id))
                    .map(|c| SuspectChange {
                        at: c.at,
                        counts: c.counts,
                    })
            });
            roots.push(Suspect {
                item: it.id.clone(),
                title: it.title.clone(),
                pr: it.pr.clone(),
                lane: it.lane_at_merge.as_ref().map(|o| o.lane),
                deployed_ms: d.at_ms,
                sha: d.sha.clone(),
                architecture,
            });
        }
        roots.sort_by(|a, b| (b.deployed_ms, &a.item).cmp(&(a.deployed_ms, &b.item)));
        let left_out = roots.len().saturating_sub(MAX_SUSPECTS);
        roots.truncate(MAX_SUSPECTS);
        let window_hours = incident
            .repos
            .iter()
            .map(|t| self.incident_window(t))
            .max()
            .unwrap_or(DEFAULT_WINDOW_HOURS);
        Suspects {
            window_hours,
            roots,
            left_out,
        }
    }
}
