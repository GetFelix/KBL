//! Holdout scenarios (format 37): the verify holder reads their text and
//! records a result for each. The fold keeps only the names and the offset of
//! the `scenarios_set` that holds the text, so this is the one read that
//! serves the text to an agent, and only to the holder of a verify item that
//! never worked on the tree.

use kbl_core::names::{AgentName, ItemId};
use kbl_core::work::{
    MAX_CHECK_URL, MAX_HEAD, MAX_HOLDOUT_NAME, MAX_HOLDOUT_NOTE, ScenarioResult, WORK_EVENTS,
    WorkRecord, read,
};
use serde_json::{Value, json};

use super::tools::bounded;
use super::{Error, Tracker, agent_key, holds};
use crate::felix::Broker;

/// An optional text no longer than `max` bytes.
fn optional(name: &str, value: &str, max: usize) -> Result<(), Error> {
    if value.is_empty() {
        return Ok(());
    }
    bounded(name, value, max)
}

/// One result a verify holder records.
pub(crate) struct NewResult {
    pub(crate) head: String,
    pub(crate) scenario: String,
    pub(crate) result: ScenarioResult,
    pub(crate) note: String,
    pub(crate) url: String,
}

impl<B: Broker> Tracker<B> {
    /// Whether `item` is a feature, so a scenarios call takes the feature
    /// routes' decider check.
    pub(crate) async fn is_feature(&self, item: &ItemId) -> bool {
        self.0.core.lock().await.state.features.contains_key(item)
    }

    /// The record at `offset` of the log, read back with no lock held.
    pub(super) async fn record_at(&self, offset: u64) -> Result<Option<WorkRecord>, Error> {
        let mut from = offset;
        loop {
            let (records, next) = self
                .io(None, self.0.broker.read_page(WORK_EVENTS, from))
                .await
                .map_err(|e| {
                    Error::Unavailable(format!("reading a record from the log failed: {e:#}"))
                })?;
            for (o, payload) in records {
                if o > offset {
                    return Ok(None);
                }
                if o == offset {
                    let rec = read(&payload).map_err(|e| {
                        Error::Unavailable(format!("{WORK_EVENTS} offset {o} does not decode: {e}"))
                    })?;
                    return Ok(Some(rec.record));
                }
            }
            match next {
                Some(n) if n > from => from = n,
                _ => return Ok(None),
            }
        }
    }

    /// `work_scenarios`: the holdout scenarios of the verify item the agent
    /// holds, with their text and any result recorded so far. Refused to an
    /// agent that does not hold a verify item, and to one that worked on the
    /// tree, whatever it holds.
    pub(crate) async fn scenarios_read(
        &self,
        agent: &AgentName,
        item: &ItemId,
    ) -> Result<Value, Error> {
        self.begin().await?;
        let (at, root, pr, head, results) = {
            let core = self.0.core.lock().await;
            let state = &core.state;
            let it = state
                .items
                .get(item)
                .filter(|i| holds(i, agent) && i.closed.is_none())
                .ok_or_else(|| Error::NotHeld(format!("you do not hold {item}")))?;
            let (Some(v), Some(spec), Some(root)) = (&it.verify, &it.review, &it.parent) else {
                return Err(Error::Refused {
                    why: "not_verify".into(),
                });
            };
            if state.worked_on(root, &agent_key(agent)) {
                return Err(Error::Forbidden {
                    why: "you worked on this tree, so you may not read its holdout scenarios"
                        .into(),
                });
            }
            let h = state
                .holdouts_for(root)
                .filter(|h| h.at == v.scenarios)
                .ok_or_else(|| Error::Refused {
                    why: "scenarios_changed".into(),
                })?;
            let results = state.items[root]
                .holdout_results
                .as_ref()
                .filter(|r| r.review == *item)
                .map(|r| r.results.clone())
                .unwrap_or_default();
            (h.at, root.clone(), spec.pr.clone(), v.head.clone(), results)
        };
        let Some(WorkRecord::ScenariosSet { scenarios, .. }) = self.record_at(at).await? else {
            return Err(Error::Unavailable(format!(
                "the scenarios at offset {at} are no longer on the log"
            )));
        };
        let scenarios: Vec<Value> = scenarios
            .into_iter()
            .map(|s| {
                let result = results.get(&s.name).map(|o| o.result);
                json!({ "name": s.name, "text": s.text, "result": result })
            })
            .collect();
        Ok(json!({
            "item": item,
            "root": root,
            "pr": pr,
            "head": head,
            "version": at,
            "scenarios": scenarios,
        }))
    }

    /// `work_scenario_result`: one scenario's result on the head the verify
    /// item was opened for. A failure opens a fix for the request's author
    /// that names only the scenario.
    pub(crate) async fn scenario_result(
        &self,
        agent: &AgentName,
        item: &ItemId,
        r: NewResult,
    ) -> Result<Value, Error> {
        bounded("head", &r.head, MAX_HEAD)?;
        bounded("scenario", &r.scenario, MAX_HOLDOUT_NAME)?;
        optional("note", &r.note, MAX_HOLDOUT_NOTE)?;
        optional("url", &r.url, MAX_CHECK_URL)?;
        let failed = r.result == ScenarioResult::Failed;
        let reply = self
            .held_write(agent, item, "scenario_result", |attempt| {
                WorkRecord::ScenarioResult {
                    item: item.clone(),
                    attempt,
                    head: r.head,
                    scenario: r.scenario,
                    result: r.result,
                    note: r.note,
                    url: r.url,
                }
            })
            .await?;
        if failed {
            self.sync_ready().await;
        }
        Ok(reply)
    }
}
