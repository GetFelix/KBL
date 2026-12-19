//! Deploy evidence (format 53). A merged root records where its merge went
//! after it merged: each environment a deployment carried it to, whether
//! that environment later went back to a commit without it, and the request
//! that reverted it, if one did. Ingest writes these from the source's
//! deployments and pull requests; a person may write them by hand. An agent
//! never does, since the evidence is about its own work.

use serde::{Deserialize, Serialize};

use super::{Closure, Item, Reject, State};
use crate::names::ItemId;
use crate::work::{Actor, MAX_DEPLOY_ENVS, MAX_ENV, MAX_PR_REF, WorkLogged};

/// One environment a merged root's merge reached.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deploy {
    pub env: String,
    /// The deployed commit, which carries the merge.
    pub sha: String,
    /// The `deployed` record's offset and time.
    pub at: u64,
    pub at_ms: u64,
    /// Set once the environment went back to a commit without the merge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rolled_back: Option<RollBack>,
}

/// An environment going back to `sha`, which does not carry the merge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollBack {
    pub sha: String,
    pub at: u64,
    pub at_ms: u64,
}

/// The request that merged and undid a root's merged request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revert {
    pub pr: String,
    pub at: u64,
    pub at_ms: u64,
}

/// An environment name: 1 to [`MAX_ENV`] bytes of ASCII letters, digits and
/// `-_./`, starting with a letter or digit.
pub fn env_ok(env: &str) -> bool {
    env.len() <= MAX_ENV
        && env
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        && env
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
}

/// A full commit id: 40 lowercase hex digits.
pub fn sha_ok(sha: &str) -> bool {
    sha.len() == 40 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl State {
    /// The merged item `item`, for a deploy, rollback or revert by `rec`.
    fn merged_mut(&mut self, item: &ItemId, rec: &WorkLogged) -> Result<&mut Item, Reject> {
        if rec.actor == Actor::Agent {
            return Err(Reject::ActorNotAllowed);
        }
        let it = self.item_mut(item)?;
        if it.closed != Some(Closure::Merged) {
            return Err(Reject::NotMerged);
        }
        Ok(it)
    }

    pub(super) fn deployed(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        env: &str,
        sha: &str,
    ) -> Result<(), Reject> {
        if !env_ok(env) || !sha_ok(sha) {
            return Err(Reject::BadDeploy);
        }
        let it = self.merged_mut(item, rec)?;
        let entry = Deploy {
            env: env.to_owned(),
            sha: sha.to_owned(),
            at: offset,
            at_ms: rec.at_ms,
            rolled_back: None,
        };
        match it.deploys.iter().position(|d| d.env == env) {
            // A deploy that still carries the merge is already known.
            Some(i) if it.deploys[i].rolled_back.is_none() => return Err(Reject::Duplicate),
            // After a rollback, a deploy that carries the merge again
            // replaces the entry; the rollback stays counted.
            Some(i) => it.deploys[i] = entry,
            None if it.deploys.len() >= MAX_DEPLOY_ENVS => return Err(Reject::LimitReached),
            None => it.deploys.push(entry),
        }
        Ok(())
    }

    pub(super) fn rolled_back(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        env: &str,
        sha: &str,
    ) -> Result<(), Reject> {
        if !env_ok(env) || !sha_ok(sha) {
            return Err(Reject::BadDeploy);
        }
        let it = self.merged_mut(item, rec)?;
        let d = it
            .deploys
            .iter_mut()
            .find(|d| d.env == env)
            .ok_or(Reject::UnknownEntry)?;
        if d.rolled_back.is_some() {
            return Err(Reject::NoChange);
        }
        if d.sha == sha {
            return Err(Reject::BadDeploy);
        }
        d.rolled_back = Some(RollBack {
            sha: sha.to_owned(),
            at: offset,
            at_ms: rec.at_ms,
        });
        it.rollbacks = it.rollbacks.saturating_add(1);
        self.trip_auto_merge(offset, rec.at_ms, item, super::TripWhy::RolledBack);
        Ok(())
    }

    pub(super) fn reverted(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        pr: &str,
    ) -> Result<(), Reject> {
        if pr.is_empty() {
            return Err(Reject::MissingField);
        }
        if pr.len() > MAX_PR_REF {
            return Err(Reject::TooLong);
        }
        let it = self.merged_mut(item, rec)?;
        // A request does not revert itself.
        if it.pr.as_deref() == Some(pr) {
            return Err(Reject::NoChange);
        }
        if it.reverted.is_some() {
            return Err(Reject::Duplicate);
        }
        it.reverted = Some(Revert {
            pr: pr.to_owned(),
            at: offset,
            at_ms: rec.at_ms,
        });
        self.trip_auto_merge(offset, rec.at_ms, item, super::TripWhy::Reverted);
        Ok(())
    }
}
