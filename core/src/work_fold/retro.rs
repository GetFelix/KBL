//! The retro station (format 40). The log already holds a repo's failure
//! signals: attempts that failed or that a person turned back, rework a ruling
//! made, summaries a person marked not accurate, review findings, failed rules
//! checks and refusals. Once a repo collects its threshold of them since its
//! last retro, the fold opens one `retro` root for it, whose context points at
//! each signal's record, so its holder reads them with `work_context` like any
//! other context. The holder proposes one change; a person accepts or rejects
//! it. An accepted rules change is the person's rules for the repo from that
//! record on, so the next claim carries the new version; a procedure edit is
//! recorded for the person to make in the repo. KBL runs no model here either.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Budget, Closure, Item, Reject, RulesSet, State, is_false};
use crate::artifact::ArtifactId;
use crate::names::{ItemId, Key};
use crate::work::{
    Actor, FORMAT_V40, MAX_CHECK_BYTES, MAX_CHECK_NAME, MAX_OPEN_RETROS, MAX_RETRO_PROCEDURE_TEXT,
    MAX_RETRO_SCOPES, MAX_RETRO_SIGNALS, MAX_RETRO_THRESHOLD, MAX_RETRO_WHY, MAX_RULE_CHECKS,
    MAX_RULE_SCOPES, MAX_RULES_TEXT, RETRO_THRESHOLD, RetroChange, Severity, TIERS, Target,
    WorkKind, WorkLogged, valid_procedure_name,
};

/// What a signal is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalKind {
    /// An attempt an agent released as failed or gave up, or that a person
    /// closed or sent back for changes.
    FailedAttempt,
    /// A `rework` item a ruling or a person opened.
    Rework,
    /// A summary a person marked not accurate.
    InaccurateSummary,
    /// A review finding that asks for a fix or defers work.
    Finding,
    /// Check evidence on a request's head with a CI check a rules check maps
    /// to failed.
    FailedRulesCheck,
    /// An operation the tracker refused and logged.
    Refusal,
}

/// One signal: what it is, the item it is about, and the offset of the
/// record that holds it, which the retro's context points at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetroSignal {
    pub kind: SignalKind,
    pub item: ItemId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
    pub at: u64,
    /// A finding's severity, which groups findings of the same kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
}

/// A repo's retro settings and the signals it has collected toward its next
/// retro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetroScope {
    pub target: Target,
    /// A person's threshold; none is [`RETRO_THRESHOLD`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<u32>,
    /// A person turned the repo's retros off: it collects nothing.
    #[serde(default, skip_serializing_if = "is_false")]
    pub off: bool,
    /// Signals before this offset do not count: the last retro closed here.
    #[serde(default)]
    pub since: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signals: Vec<RetroSignal>,
    /// The retro open for the repo. While it is, signals are not collected:
    /// they happened under the rules it may change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<ItemId>,
    /// The last retro that closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<ItemId>,
}

impl RetroScope {
    pub fn threshold(&self) -> u32 {
        self.threshold.unwrap_or(RETRO_THRESHOLD)
    }
}

/// On a `retro` item: the repo, the signals it was opened for, and the
/// proposal its holder made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetroNote {
    pub target: Target,
    pub signals: Vec<RetroSignal>,
    /// What the signals counted, and the threshold they reached.
    pub count: u32,
    pub threshold: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<RetroProposal>,
}

/// The change a retro's holder proposed and what a person decided.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetroProposal {
    pub change: RetroChange,
    pub why: String,
    /// The offsets of the retro's signals it rests on.
    pub signals: Vec<u64>,
    pub by: Key,
    pub attempt: u32,
    pub at: u64,
    /// The version of the repo's own rules when it was proposed, none if the
    /// repo had none. A rules text proposal is refused once they moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided: Option<RetroDecision>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetroDecision {
    pub accepted: bool,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What `signals` count toward a threshold: every signal but findings, and
/// the findings of the most common severity, so findings of the same kind
/// add up and scattered ones do not.
pub fn retro_count(signals: &[RetroSignal]) -> u32 {
    let mut findings: BTreeMap<Option<Severity>, u32> = BTreeMap::new();
    let mut others = 0u32;
    for s in signals {
        if s.kind == SignalKind::Finding {
            *findings.entry(s.severity).or_default() += 1;
        } else {
            others += 1;
        }
    }
    others + findings.values().copied().max().unwrap_or(0)
}

/// The id of the retro the fold opens for a repo at `at`: the same on every replay.
fn retro_id(target: &Target, at: u64) -> ItemId {
    let hash =
        ArtifactId::of(format!("retro\n{}\n{}\n{at}", target.source, target.repo).as_bytes());
    ItemId::new(format!("w{}", &hash.as_str()[2..22])).expect("hash characters are valid")
}

/// The context entry that points a retro at its `n`th signal, from 1, padded
/// so the entries list in signal order.
fn signal_entry(n: usize) -> Key {
    Key::new(format!("signal_{n:03}")).expect("a valid key")
}

impl State {
    /// The retro scope of `target`, if it has one.
    pub fn retro_scope(&self, target: &Target) -> Option<&RetroScope> {
        self.retros.iter().find(|s| &s.target == target)
    }

    /// Notes what `rec` says about failures, once the record is applied: the
    /// signals it adds, and a retro that closed. Only on a log at format 40,
    /// so an older log folds as it always has.
    pub(super) fn track_retro(&mut self, offset: u64, rec: &WorkLogged) {
        use crate::work::{FindingVerdict, ReleaseWhy, WorkRecord as R};
        if self.format() < FORMAT_V40 {
            return;
        }
        let person = rec.actor == Actor::Person;
        let agent = rec.actor == Actor::Agent;
        let tracker = rec.actor == Actor::Tracker;
        let signal = match &rec.record {
            R::Released {
                item, attempt, why, ..
            } if agent && why.is_none_or(|w| w == ReleaseWhy::Failed) => Some((
                SignalKind::FailedAttempt,
                item.clone(),
                Some(*attempt),
                None,
            )),
            R::GaveUp { item, attempt, .. } if agent => Some((
                SignalKind::FailedAttempt,
                item.clone(),
                Some(*attempt),
                None,
            )),
            R::AttemptClosed { item, attempt } if person => Some((
                SignalKind::FailedAttempt,
                item.clone(),
                Some(*attempt),
                None,
            )),
            R::ChangesRequested { item } if person => {
                Some((SignalKind::FailedAttempt, item.clone(), None, None))
            }
            R::SummaryRated {
                item,
                attempt,
                accurate: false,
            } if person => Some((
                SignalKind::InaccurateSummary,
                item.clone(),
                Some(*attempt),
                None,
            )),
            R::Finding {
                item,
                attempt,
                severity,
                verdict: FindingVerdict::Fix | FindingVerdict::Defer,
                ..
            } if agent => {
                // About the root the review read, which is what a person knows it by.
                let root = self.items.get(item).and_then(|i| i.parent.clone());
                root.map(|r| (SignalKind::Finding, r, Some(*attempt), Some(*severity)))
            }
            R::CheckEvidence { item, checks, .. }
                if tracker && self.rules_check_failed(item, checks) =>
            {
                Some((SignalKind::FailedRulesCheck, item.clone(), None, None))
            }
            R::Refused {
                item: Some(item), ..
            } if tracker => Some((SignalKind::Refusal, item.clone(), None, None)),
            _ => None,
        };
        if let Some((kind, item, attempt, severity)) = signal {
            self.retro_signal(
                offset,
                RetroSignal {
                    kind,
                    item,
                    attempt,
                    at: offset,
                    severity,
                },
            );
        }
        self.settle_retro(offset, rec);
    }

    /// Whether `checks` show a CI check that one of the rules checks in
    /// effect for `root` maps to as failed.
    fn rules_check_failed(&self, root: &ItemId, checks: &[crate::work::CheckRun]) -> bool {
        let Some(rules) = self.rules_for(root) else {
            return false;
        };
        checks.iter().any(|c| {
            c.result == crate::work::CheckResult::Failed && rules.ci.values().any(|n| *n == c.name)
        })
    }

    /// Adds `s` to its repo's signals and opens a retro once they reach the
    /// threshold. A signal about a retro, about a verify review (whose words
    /// may carry holdout text) or about an item with no repo is dropped.
    pub(super) fn retro_signal(&mut self, offset: u64, s: RetroSignal) {
        if self.format() < FORMAT_V40 {
            return;
        }
        let Some(it) = self.items.get(&s.item) else {
            return;
        };
        let root_kind = self.items.get(&it.root).map(|r| r.work);
        if it.work == WorkKind::Retro || root_kind == Some(WorkKind::Retro) || it.verify.is_some() {
            return;
        }
        let target = match self.target_of(&s.item) {
            Some(t) => t.clone(),
            None => match it.rework_of.as_ref().and_then(|n| self.target_of(n)) {
                Some(t) => t.clone(),
                None => return,
            },
        };
        let i = match self.retros.iter().position(|r| r.target == target) {
            Some(i) => i,
            None if self.retros.len() >= MAX_RETRO_SCOPES => return,
            None => {
                self.retros.push(RetroScope {
                    target,
                    threshold: None,
                    off: false,
                    since: 0,
                    signals: Vec::new(),
                    open: None,
                    last: None,
                });
                self.retros.len() - 1
            }
        };
        let scope = &mut self.retros[i];
        if scope.off || scope.open.is_some() || s.at < scope.since {
            return;
        }
        scope.signals.push(s);
        if scope.signals.len() > MAX_RETRO_SIGNALS {
            scope.signals.remove(0);
        }
        self.maybe_open_retro(offset, i);
    }

    /// Opens a retro for scope `i` if its signals reach its threshold, none
    /// is open for it, and fewer than [`MAX_OPEN_RETROS`] are open in all.
    fn maybe_open_retro(&mut self, offset: u64, i: usize) {
        let scope = &self.retros[i];
        let count = retro_count(&scope.signals);
        let threshold = scope.threshold();
        if scope.off || scope.open.is_some() || count < threshold {
            return;
        }
        let open = (self.retros.iter()).filter(|r| r.open.is_some()).count();
        if open >= MAX_OPEN_RETROS {
            return;
        }
        let target = scope.target.clone();
        let id = retro_id(&target, offset);
        if self.items.contains_key(&id) {
            return;
        }
        let signals = std::mem::take(&mut self.retros[i].signals);
        self.retros[i].open = Some(id.clone());
        let title: String = format!("Retro: {} failures on {}", signals.len(), target.repo)
            .chars()
            .take(200)
            .collect();
        let mut r: Item = Self::blank(&id, WorkKind::Retro, &title);
        r.accepted = true;
        // Improvement, never in the way of the work it learns from.
        r.tier = Some(TIERS - 1);
        r.target = Some(target.clone());
        for (n, s) in signals.iter().enumerate() {
            r.context.insert(signal_entry(n + 1), s.at);
        }
        r.retro = Some(RetroNote {
            target,
            count,
            threshold,
            signals,
            proposal: None,
        });
        self.budgets.insert(id.clone(), Budget::for_new_root());
        self.new_item(r);
    }

    /// Frees the repo of a retro `rec` closed: the count starts again from
    /// here, and the next retro can open.
    fn settle_retro(&mut self, offset: u64, rec: &WorkLogged) {
        let Some(id) = rec.record.item() else {
            return;
        };
        let closed = self
            .items
            .get(id)
            .is_some_and(|i| i.work == WorkKind::Retro && i.closed.is_some());
        if !closed {
            return;
        }
        if let Some(scope) = self.retros.iter_mut().find(|r| r.open.as_ref() == Some(id)) {
            scope.open = None;
            scope.last = Some(id.clone());
            scope.since = offset + 1;
            scope.signals.clear();
        }
    }

    /// A person sets a repo's retro threshold, or turns its retros off.
    pub(super) fn retro_set(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        target: &Target,
        threshold: Option<u32>,
        off: bool,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        if target.source.is_empty() || target.repo.is_empty() {
            return Err(Reject::MissingField);
        }
        if threshold.is_some_and(|t| t == 0 || t > MAX_RETRO_THRESHOLD) {
            return Err(Reject::BadRetro);
        }
        let i = match self.retros.iter().position(|r| &r.target == target) {
            Some(i) => i,
            None if self.retros.len() >= MAX_RETRO_SCOPES => return Err(Reject::LimitReached),
            None => {
                self.retros.push(RetroScope {
                    target: target.clone(),
                    threshold: None,
                    off: false,
                    since: 0,
                    signals: Vec::new(),
                    open: None,
                    last: None,
                });
                self.retros.len() - 1
            }
        };
        let scope = &mut self.retros[i];
        scope.threshold = threshold;
        scope.off = off;
        if off {
            scope.signals.clear();
        }
        // A lower threshold the signals already reach opens the retro now.
        self.maybe_open_retro(offset, i);
        Ok(())
    }

    /// The holder of a retro proposes its one change.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn retro_proposed(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        attempt: u32,
        change: &RetroChange,
        why: &str,
        signals: &[u64],
    ) -> Result<(), Reject> {
        self.agent_holder(item, attempt, rec)?;
        let it = self.item(item)?;
        let note = it.retro.as_ref().ok_or(Reject::BadRetro)?;
        if note.proposal.is_some() {
            return Err(Reject::Duplicate);
        }
        if why.trim().is_empty() || signals.is_empty() {
            return Err(Reject::MissingField);
        }
        if why.len() > MAX_RETRO_WHY {
            return Err(Reject::TooLong);
        }
        let mut cited = std::collections::BTreeSet::new();
        for s in signals {
            if !cited.insert(*s) || !note.signals.iter().any(|x| x.at == *s) {
                return Err(Reject::BadRetro);
            }
        }
        let target = note.target.clone();
        let own = self
            .rules
            .iter()
            .find(|r| r.root.is_none() && r.target == target);
        match change {
            RetroChange::Rules { text } => {
                if text.trim().is_empty() {
                    return Err(Reject::MissingField);
                }
                if text.len() > MAX_RULES_TEXT {
                    return Err(Reject::TooLong);
                }
            }
            RetroChange::Check { command, ci } => {
                if command.trim().is_empty() || ci.as_ref().is_some_and(|c| c.trim().is_empty()) {
                    return Err(Reject::MissingField);
                }
                if command.len() > MAX_CHECK_BYTES
                    || ci.as_ref().is_some_and(|c| c.len() > MAX_CHECK_NAME)
                {
                    return Err(Reject::TooLong);
                }
                let checks = own.and_then(|r| r.checks.as_deref()).unwrap_or_default();
                if checks.contains(command) {
                    return Err(Reject::Duplicate);
                }
            }
            RetroChange::Procedure { procedure, text } => {
                if !valid_procedure_name(procedure) {
                    return Err(Reject::BadRetro);
                }
                if text.trim().is_empty() {
                    return Err(Reject::MissingField);
                }
                if text.len() > MAX_RETRO_PROCEDURE_TEXT {
                    return Err(Reject::TooLong);
                }
            }
        }
        let base = own.map(|r| r.version);
        let proposal = RetroProposal {
            change: change.clone(),
            why: why.to_owned(),
            signals: signals.to_vec(),
            by: rec.by.clone(),
            attempt,
            at: offset,
            base,
            decided: None,
        };
        if let Some(n) = self.item_mut(item)?.retro.as_mut() {
            n.proposal = Some(proposal);
        }
        Ok(())
    }

    /// A person accepts or rejects a retro's proposal. Accepting a rules or
    /// check change writes the repo's rules at `offset`, as a `rules_set` of
    /// the person's would; a procedure edit is theirs to make in the repo.
    /// Either way the retro closes.
    pub(super) fn retro_decided(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        accepted: bool,
        reason: Option<&String>,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        if reason.is_some_and(|r| r.len() > MAX_RETRO_WHY) {
            return Err(Reject::TooLong);
        }
        let it = self.item(item)?;
        // While an agent holds it, the proposal can still be made or the
        // attempt can still end; decide once it is let go.
        if it.hold.is_some() {
            return Err(Reject::NotReady);
        }
        let note = it.retro.as_ref().ok_or(Reject::BadRetro)?;
        let p = note.proposal.as_ref().ok_or(Reject::BadRetro)?;
        if p.decided.is_some() {
            return Err(Reject::ProposalClosed);
        }
        if accepted {
            let set = self.accepted_rules(offset, &note.target, p)?;
            if let Some(set) = set {
                match (self.rules.iter()).position(|r| r.root.is_none() && r.target == set.target) {
                    Some(i) => self.rules[i] = set,
                    None => self.rules.push(set),
                }
            }
        }
        if let Some(p) = (self.item_mut(item)?.retro.as_mut()).and_then(|n| n.proposal.as_mut()) {
            p.decided = Some(RetroDecision {
                accepted,
                at: offset,
                reason: reason.cloned().filter(|r| !r.is_empty()),
            });
        }
        if self.items.get(item).is_some_and(|i| i.closed.is_none()) {
            self.close(item, Closure::Completed);
        }
        Ok(())
    }

    /// The repo's rules once `p` is accepted at `offset`, none for a
    /// procedure edit. The repo's other keys stay as they are.
    fn accepted_rules(
        &self,
        offset: u64,
        target: &Target,
        p: &RetroProposal,
    ) -> Result<Option<RulesSet>, Reject> {
        let own = (self.rules.iter()).find(|r| r.root.is_none() && &r.target == target);
        if own.is_none() && self.rules.len() >= MAX_RULE_SCOPES {
            return Err(Reject::LimitReached);
        }
        let mut set = match own {
            Some(r) => r.clone(),
            None => RulesSet {
                target: target.clone(),
                root: None,
                text: None,
                checks: None,
                vocabulary: None,
                ci: None,
                version: offset,
            },
        };
        set.version = offset;
        match &p.change {
            RetroChange::Rules { text } => {
                // The text was written against the rules in force then.
                if own.map(|r| r.version) != p.base {
                    return Err(Reject::StaleProposal);
                }
                set.text = Some(text.clone());
            }
            RetroChange::Check { command, ci } => {
                let mut checks = set.checks.take().unwrap_or_default();
                if checks.contains(command) {
                    return Err(Reject::Duplicate);
                }
                if checks.len() >= MAX_RULE_CHECKS {
                    return Err(Reject::LimitReached);
                }
                checks.push(command.clone());
                set.checks = Some(checks);
                if let Some(name) = ci {
                    let mut map = set.ci.take().unwrap_or_default();
                    map.insert(command.clone(), name.clone());
                    set.ci = Some(map);
                }
            }
            RetroChange::Procedure { .. } => return Ok(None),
        }
        Ok(Some(set))
    }

    /// The retros open now, oldest first.
    pub fn open_retros(&self) -> impl Iterator<Item = &Item> {
        self.retros
            .iter()
            .filter_map(|r| r.open.as_ref())
            .filter_map(|id| self.items.get(id))
    }
}
