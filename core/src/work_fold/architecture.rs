//! The architecture station (format 54). A repo's `architecture/` files say
//! what its parts are and how they call each other; agents keep them up as
//! part of ordinary work. This station opens an `architecture` root when they
//! need more than that: ingest finds a repo with no files (a first draft from
//! its call graph), or finds the code moved on its head since the last pass
//! and the repo is due for a sweep, or a person asks for a review. The holder
//! runs `kbl-tool arch check` and `kbl-tool arch calls` and proposes the edit
//! as an ordinary change request. KBL runs no model here either.

use serde::{Deserialize, Serialize};

use super::{Budget, Item, Reject, State, is_false};
use crate::artifact::ArtifactId;
use crate::names::ItemId;
use crate::work::{
    ARCHITECTURE_EVERY_DAYS, Actor, ArchitectureReason, MAX_ARCHITECTURE_EVERY_DAYS,
    MAX_ARCHITECTURE_SCOPES, MAX_OPEN_ARCHITECTURE, TIERS, Target, WorkKind, WorkLogged,
};

const DAY_MS: u64 = 86_400_000;
const MAX_COMMIT: usize = 64;

/// A repo's architecture settings and where its last pass left it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchitectureScope {
    pub target: Target,
    /// A person's sweep interval in days; none is [`ARCHITECTURE_EVERY_DAYS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every_days: Option<u32>,
    /// A person turned the station off for the repo: ingest opens nothing,
    /// though a person can still ask for a review.
    #[serde(default, skip_serializing_if = "is_false")]
    pub off: bool,
    /// The pass open for the repo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<ItemId>,
    /// The last pass that closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<ItemId>,
    /// When the last pass opened, so a sweep waits out the interval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_opened_ms: Option<u64>,
    /// When ingest first asked for a sweep of a repo that had no pass yet.
    /// That ask opens nothing; it starts the interval, so a sweep falls due
    /// one interval later and a raise of the format does not open a pass in
    /// every repo at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_seen_ms: Option<u64>,
    /// The head the last sweep or draft was opened for, or first seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_commit: Option<String>,
    /// A first draft was opened once: a repo still with no files after it
    /// waits for a sweep or a person.
    #[serde(default, skip_serializing_if = "is_false")]
    pub drafted: bool,
    /// The repo's drift when its last pass closed, which a rise is measured
    /// from. Format 62.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swept: Option<SweptDrift>,
    /// When drift last opened a pass, so it opens at most one a day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift_opened_ms: Option<u64>,
}

/// A repo's drift when a pass closed: what the gate counts (links with no
/// `uses` plus undescribed files), in total and per part with any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SweptDrift {
    pub gate: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<(String, u32)>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub other: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl ArchitectureScope {
    fn new(target: Target) -> Self {
        ArchitectureScope {
            target,
            every_days: None,
            off: false,
            open: None,
            last: None,
            last_opened_ms: None,
            first_seen_ms: None,
            last_commit: None,
            drafted: false,
            swept: None,
            drift_opened_ms: None,
        }
    }

    pub fn every_days(&self) -> u32 {
        self.every_days.unwrap_or(ARCHITECTURE_EVERY_DAYS)
    }

    /// When the next sweep may open, if a pass has opened or a sweep has
    /// been asked for before.
    pub fn next_sweep_ms(&self) -> Option<u64> {
        let at = self.last_opened_ms.or(self.first_seen_ms)?;
        Some(at.saturating_add(u64::from(self.every_days()) * DAY_MS))
    }
}

/// On an `architecture` item: the repo, why it opened, and the head it was
/// opened for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchitectureNote {
    pub target: Target,
    pub reason: ArchitectureReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// For a pass drift opened: the parts whose count rose since the last
    /// pass, by id (`""` for the system's own files, `other` for the parts
    /// past the record's cap).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rose: Vec<String>,
}

/// The id of the pass the fold opens for a repo at `at`: the same on every replay.
fn architecture_id(target: &Target, at: u64) -> ItemId {
    let hash = ArtifactId::of(
        format!("architecture\n{}\n{}\n{at}", target.source, target.repo).as_bytes(),
    );
    ItemId::new(format!("w{}", &hash.as_str()[2..22])).expect("hash characters are valid")
}

impl State {
    /// The architecture scope of `target`, if it has one.
    pub fn architecture_scope(&self, target: &Target) -> Option<&ArchitectureScope> {
        self.architectures.iter().find(|s| &s.target == target)
    }

    /// The architecture passes open now, in scope order.
    pub fn open_architecture(&self) -> impl Iterator<Item = &Item> {
        self.architectures
            .iter()
            .filter_map(|r| r.open.as_ref())
            .filter_map(|id| self.items.get(id))
    }

    fn architecture_scope_index(&mut self, target: &Target) -> Result<usize, Reject> {
        match self.architectures.iter().position(|r| &r.target == target) {
            Some(i) => Ok(i),
            None if self.architectures.len() >= MAX_ARCHITECTURE_SCOPES => {
                Err(Reject::LimitReached)
            }
            None => {
                self.architectures
                    .push(ArchitectureScope::new(target.clone()));
                Ok(self.architectures.len() - 1)
            }
        }
    }

    /// Ingest found a repo with no files or a head that moved, or a person
    /// asks for a review: open a pass if the repo is due for one.
    pub(super) fn architecture_requested(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        target: &Target,
        reason: ArchitectureReason,
        commit: Option<&str>,
    ) -> Result<(), Reject> {
        if target.source.is_empty() || target.repo.is_empty() {
            return Err(Reject::MissingField);
        }
        let by_person = rec.actor == Actor::Person;
        let by_tracker = rec.actor == Actor::Tracker;
        match reason {
            ArchitectureReason::Asked if !by_person => return Err(Reject::ActorNotAllowed),
            ArchitectureReason::Missing | ArchitectureReason::Sweep if !by_tracker => {
                return Err(Reject::ActorNotAllowed);
            }
            // Only the fold opens a drift pass, from the tracker's count.
            ArchitectureReason::Drift => return Err(Reject::ActorNotAllowed),
            _ => {}
        }
        if let Some(c) = commit
            && (c.is_empty() || c.len() > MAX_COMMIT || !c.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(Reject::BadArchitecture);
        }
        if reason == ArchitectureReason::Sweep && commit.is_none() {
            return Err(Reject::MissingField);
        }
        // Check before a scope is made, so a refused record leaves no trace.
        if let Some(scope) = self.architecture_scope(target) {
            if scope.open.is_some() {
                return Err(Reject::Duplicate);
            }
            if scope.off && reason != ArchitectureReason::Asked {
                return Err(Reject::StationOff);
            }
            match reason {
                ArchitectureReason::Missing if scope.drafted => return Err(Reject::Duplicate),
                ArchitectureReason::Sweep => {
                    if scope.last_commit.as_deref() == commit {
                        return Err(Reject::Duplicate);
                    }
                    if scope.next_sweep_ms().is_some_and(|due| rec.at_ms < due) {
                        return Err(Reject::NotDue);
                    }
                }
                _ => {}
            }
        }
        // The first sweep ask of a repo with no pass behind it starts the
        // clock and opens nothing.
        if reason == ArchitectureReason::Sweep
            && self
                .architecture_scope(target)
                .is_none_or(|s| s.next_sweep_ms().is_none())
        {
            let i = self.architecture_scope_index(target)?;
            let scope = &mut self.architectures[i];
            scope.first_seen_ms = Some(rec.at_ms);
            scope.last_commit = commit.map(str::to_string);
            return Ok(());
        }
        self.open_pass(
            offset,
            rec.at_ms,
            target,
            reason,
            commit,
            by_person,
            Vec::new(),
        )
    }

    /// Opens a pass for `target`, under the cap on open passes.
    #[allow(clippy::too_many_arguments)]
    fn open_pass(
        &mut self,
        offset: u64,
        at_ms: u64,
        target: &Target,
        reason: ArchitectureReason,
        commit: Option<&str>,
        by_person: bool,
        rose: Vec<String>,
    ) -> Result<(), Reject> {
        let open = self
            .architectures
            .iter()
            .filter(|r| r.open.is_some())
            .count();
        if open >= MAX_OPEN_ARCHITECTURE {
            return Err(Reject::LimitReached);
        }
        let id = architecture_id(target, offset);
        if self.items.contains_key(&id) {
            return Err(Reject::Duplicate);
        }
        let i = self.architecture_scope_index(target)?;
        let scope = &mut self.architectures[i];
        scope.open = Some(id.clone());
        scope.last_opened_ms = Some(at_ms);
        if commit.is_some() {
            scope.last_commit = commit.map(str::to_string);
        }
        if reason == ArchitectureReason::Missing {
            scope.drafted = true;
        }
        if reason == ArchitectureReason::Drift {
            scope.drift_opened_ms = Some(at_ms);
        }
        let what = match reason {
            ArchitectureReason::Missing => "Draft the architecture files for",
            ArchitectureReason::Sweep => "Bring the architecture files up to date on",
            ArchitectureReason::Asked => "Review the architecture files of",
            ArchitectureReason::Drift => "Describe the new calls and files in the architecture of",
        };
        let title: String = format!("{what} {}", target.repo)
            .chars()
            .take(200)
            .collect();
        let mut r: Item = Self::blank(&id, WorkKind::Architecture, &title);
        r.accepted = true;
        // Upkeep, never in the way of the work it describes; a person's
        // request goes ahead of the station's own.
        r.tier = Some(if by_person { TIERS - 2 } else { TIERS - 1 });
        r.target = Some(target.clone());
        r.architecture = Some(ArchitectureNote {
            target: target.clone(),
            reason,
            commit: commit.map(str::to_string),
            rose,
        });
        self.budgets.insert(id.clone(), Budget::for_new_root());
        self.new_item(r);
        Ok(())
    }

    /// A person sets a repo's sweep interval, or turns the station off for it.
    pub(super) fn architecture_set(
        &mut self,
        rec: &WorkLogged,
        target: &Target,
        every_days: Option<u32>,
        off: bool,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        if target.source.is_empty() || target.repo.is_empty() {
            return Err(Reject::MissingField);
        }
        if every_days.is_some_and(|d| d == 0 || d > MAX_ARCHITECTURE_EVERY_DAYS) {
            return Err(Reject::BadArchitecture);
        }
        let i = self.architecture_scope_index(target)?;
        let scope = &mut self.architectures[i];
        scope.every_days = every_days;
        scope.off = off;
        Ok(())
    }

    /// Frees the repo of a pass `rec` closed, so the next one can open.
    pub(super) fn settle_architecture(&mut self, rec: &WorkLogged) {
        let Some(id) = rec.record.item() else {
            return;
        };
        let closed = self
            .items
            .get(id)
            .is_some_and(|i| i.work == WorkKind::Architecture && i.closed.is_some());
        if !closed {
            return;
        }
        let Some(i) = self
            .architectures
            .iter()
            .position(|r| r.open.as_ref() == Some(id))
        else {
            return;
        };
        let swept = self
            .architecture_drift_of(&self.architectures[i].target)
            .map(|d| SweptDrift {
                gate: d.totals.gate(),
                parts: d
                    .parts
                    .iter()
                    .filter(|p| p.counts.gate() > 0)
                    .map(|p| (p.part.clone(), p.counts.gate()))
                    .collect(),
                other: d.other.map_or(0, |o| o.gate()),
            });
        let scope = &mut self.architectures[i];
        scope.open = None;
        scope.last = Some(id.clone());
        scope.swept = swept;
    }

    /// After `architecture_drift` for `target`: opens a pass when the gate's
    /// count rose above the one at the repo's last pass, at most one a day,
    /// under the station's own limits. A pass not opened is no rejection;
    /// the drift itself stands.
    pub(super) fn drift_sweep(&mut self, offset: u64, rec: &WorkLogged, target: &Target) {
        let (Some(scope), Some(d)) = (
            self.architecture_scope(target),
            self.architecture_drift_of(target),
        ) else {
            return;
        };
        let Some(swept) = &scope.swept else {
            return;
        };
        if scope.open.is_some()
            || scope.off
            || d.totals.gate() <= swept.gate
            || scope
                .drift_opened_ms
                .is_some_and(|t| rec.at_ms < t.saturating_add(DAY_MS))
        {
            return;
        }
        let before = |part: &str| {
            swept
                .parts
                .iter()
                .find(|(p, _)| p == part)
                .map_or(0, |(_, g)| *g)
        };
        let mut rose: Vec<String> = d
            .parts
            .iter()
            .filter(|p| p.counts.gate() > before(&p.part))
            .map(|p| p.part.clone())
            .collect();
        if d.other.is_some_and(|o| o.gate() > swept.other) {
            rose.push("other".into());
        }
        let commit = d.commit.clone();
        // A full station leaves it to the next rise or the interval.
        let _ = self.open_pass(
            offset,
            rec.at_ms,
            target,
            ArchitectureReason::Drift,
            Some(&commit),
            false,
            rose,
        );
    }
}
