//! Why a worker gets no work: the ready set narrowed one constraint at a time,
//! with the tests claims run (docs/design/kbl-builds-kbl.md, "Explain why
//! nothing is moving"). The dashboard shows this; it runs no scheduler of its own.
use std::time::Duration;

use kbl_core::names::AgentName;
use kbl_core::work::Assignee;
use kbl_core::work_fold::{Item, Project, Stage};
use serde_json::{Value, json};

use super::selection::Filter;
use super::{Broker, TIERS, Tracker, agent_key, now_ms};

/// What an agent last asked for work with.
#[derive(Debug, Clone)]
pub(super) struct Asked {
    pub(super) filter: Filter,
    pub(super) lanes: Vec<u8>,
    pub(super) at_ms: u64,
}

/// The filter's own constraints, in `Filter::first_miss`'s order.
const FILTER_STEPS: [&str; 8] = [
    "project",
    "repo",
    "kinds",
    "tiers",
    "capabilities",
    "fit",
    "facets",
    "excluded",
];

/// An agent that has not asked for this long is still listed, with its age, so
/// the page can tell a stale explanation from a fresh one.
pub(super) const ASKED_FRESH: Duration = Duration::from_secs(10 * 60);

impl<B: Broker> Tracker<B> {
    pub(super) async fn remember_asked(&self, agent: &AgentName, filter: &Filter, lanes: &[u8]) {
        let asked = Asked {
            filter: filter.clone(),
            lanes: lanes.to_vec(),
            at_ms: now_ms(),
        };
        self.0.core.lock().await.asked.insert(agent.clone(), asked);
    }

    /// For each agent that has asked for work since this tracker started: how
    /// many ready items are left after each constraint in turn, and the first
    /// constraint that leaves none. `claims_paused` and `revoked` come before
    /// the ready set, since they stop every claim.
    pub(crate) async fn eligibility(&self) -> Result<Value, Error> {
        self.begin().await?;
        let paused = self.claims_paused();
        let core = self.0.core.lock().await;
        let s = &core.state;
        let now = now_ms();
        let ready: Vec<_> = s
            .items
            .values()
            .filter(|it| s.stage(&it.id) == Some(Stage::Ready))
            .collect();
        let mut names: Vec<&AgentName> = core.asked.keys().collect();
        names.sort();
        let agents: Vec<Value> = names
            .into_iter()
            .map(|agent| {
                let asked = &core.asked[agent];
                let key = agent_key(agent);
                let mut left: Vec<&Item> = ready.clone();
                let mut steps = vec![json!({ "constraint": "ready", "left": left.len() })];
                let mut first: Option<&str> = if left.is_empty() {
                    Some("none_ready")
                } else {
                    None
                };
                let mut narrow =
                    |name: &'static str, left: &mut Vec<&Item>, keep: &dyn Fn(&Item) -> bool| {
                        let before = left.len();
                        left.retain(|it| keep(it));
                        steps.push(json!({ "constraint": name, "left": left.len() }));
                        if first.is_none() && before > 0 && left.is_empty() {
                            first = Some(name);
                        }
                    };
                narrow("blocked", &mut left, &|it| !s.blocked_at(&it.id, now));
                // Before `refused`: a held item that came up in the lane is marked
                // refused until the log moves, and the stop is the reason.
                narrow("line_stopped", &mut left, &|it| {
                    s.line_holds(&it.id).is_none()
                });
                narrow("refused", &mut left, &|it| {
                    core.refused.get(&it.id) != Some(&s.at)
                });
                narrow("assigned_elsewhere", &mut left, &|it| match &it.assignee {
                    Some(Assignee::Agent(a)) => *a == key,
                    _ => true,
                });
                narrow(
                    "review_lane",
                    &mut left,
                    &|it| match self.0.settings.lane(it) {
                        None => false,
                        Some(lane) if lane >= TIERS => {
                            asked.lanes.contains(&lane) && !s.worked_on(&it.root, &key)
                        }
                        Some(_) => true,
                    },
                );
                narrow("review_full", &mut left, &|it| {
                    matches!(&it.assignee, Some(Assignee::Agent(_))) || !self.review_full(s, &it.id)
                });
                for name in FILTER_STEPS {
                    narrow(name, &mut left, &|it| {
                        asked.filter.first_miss(&core, it) != Some(name)
                    });
                }
                let revoked = core.revoked.contains(agent);
                let first = if revoked {
                    Some("revoked")
                } else if paused.is_some() {
                    Some("claims_paused")
                } else {
                    first
                };
                json!({
                    "agent": agent,
                    "asked_ms": asked.at_ms,
                    "stale": now.saturating_sub(asked.at_ms) > ASKED_FRESH.as_millis() as u64,
                    "project": asked.filter.project.as_ref().map(|p| Project::of(p).key),
                    "steps": steps,
                    "eligible": if revoked || paused.is_some() { 0 } else { left.len() },
                    "first_unmet": first,
                })
            })
            .collect();
        Ok(json!({ "ready": ready.len(), "paused": paused, "agents": agents, "at": s.at }))
    }
}

use super::Error;
