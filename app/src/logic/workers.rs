//! Supervisors and the workers they started, from the fold's `workers_json` and the item rows.
//! Recorded fields only: who started whom, what each worker holds now, and how it ended. A
//! port of the TypeScript page's `workers.ts`; the Workers page draws it and app.rs sends the stops.

use std::collections::{BTreeMap, HashMap};

use serde_json::json;

use super::writes::Request;
use crate::model::{ItemRow, WorkerRow};

/// Running with an item, running with nothing, over but its hold not yet given back, or over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerState {
    Working,
    Idle,
    Releasing,
    Finished,
    Stopped,
}

impl WorkerState {
    pub const ALL: [WorkerState; 5] = [
        WorkerState::Working,
        WorkerState::Idle,
        WorkerState::Releasing,
        WorkerState::Finished,
        WorkerState::Stopped,
    ];

    pub fn text(self) -> &'static str {
        match self {
            WorkerState::Working => "Working",
            WorkerState::Idle => "Idle",
            WorkerState::Releasing => "Releasing",
            WorkerState::Finished => "Finished",
            WorkerState::Stopped => "Stopped",
        }
    }

    /// The name the page's styles and data attributes use.
    pub fn key(self) -> &'static str {
        match self {
            WorkerState::Working => "working",
            WorkerState::Idle => "idle",
            WorkerState::Releasing => "releasing",
            WorkerState::Finished => "finished",
            WorkerState::Stopped => "stopped",
        }
    }

    /// Working or idle: a stop still means something.
    pub fn live(self) -> bool {
        matches!(self, WorkerState::Working | WorkerState::Idle)
    }

    fn rank(self) -> u8 {
        self as u8
    }
}

pub fn state_of(w: &WorkerRow) -> WorkerState {
    match (w.stopped_ms, &w.holds) {
        (None, Some(_)) => WorkerState::Working,
        (None, None) => WorkerState::Idle,
        // The stop or finish is logged and the release follows; until it lands the item is still held.
        (Some(_), Some(_)) => WorkerState::Releasing,
        (Some(_), None) if w.finished => WorkerState::Finished,
        (Some(_), None) => WorkerState::Stopped,
    }
}

/// What a worker holds, with the item's recorded title, stage and last write.
#[derive(Clone, Debug, PartialEq)]
pub struct Hold {
    pub item: String,
    pub attempt: u32,
    pub title: Option<String>,
    pub stage: Option<String>,
    /// When the holder last wrote on the item, from the item's `active_ms`.
    pub active_ms: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkerLine {
    pub row: WorkerRow,
    pub state: WorkerState,
    pub hold: Option<Hold>,
}

/// A supervisor and every worker it started, live ones first.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub supervisor: String,
    pub workers: Vec<WorkerLine>,
    /// Workers that can still be stopped: working or idle.
    pub live: usize,
}

/// `anthropic · sonnet`, from the fields the supervisor recorded when it started the worker;
/// empty when none.
pub fn launch_text(w: &WorkerRow) -> String {
    [
        w.vendor.as_deref(),
        w.model.as_deref().or(w.profile.as_deref()),
    ]
    .into_iter()
    .flatten()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

/// Groups workers under the supervisor that started them. Groups with a live worker come first,
/// then by name; inside a group live workers come first, then the most recently started. A
/// worker that is over keeps its row, so the group still says how the pool ended.
pub fn groups(rows: &[WorkerRow], items: &[ItemRow]) -> Vec<Group> {
    let by_id: HashMap<&str, &ItemRow> = items.iter().map(|i| (i.id.as_str(), i)).collect();
    let mut by: BTreeMap<String, Vec<WorkerLine>> = BTreeMap::new();
    for w in rows {
        let hold = w.holds.as_ref().map(|h| {
            let item = by_id.get(h.item.as_str());
            Hold {
                item: h.item.clone(),
                attempt: h.attempt,
                title: item.map(|i| i.title.clone()),
                stage: item.map(|i| i.stage.clone()),
                active_ms: item.and_then(|i| i.active_ms),
            }
        });
        by.entry(w.supervisor.clone())
            .or_default()
            .push(WorkerLine {
                row: w.clone(),
                state: state_of(w),
                hold,
            });
    }
    let mut out: Vec<Group> = by
        .into_iter()
        .map(|(supervisor, mut list)| {
            list.sort_by(|a, b| {
                a.state
                    .rank()
                    .cmp(&b.state.rank())
                    .then(b.row.started_ms.total_cmp(&a.row.started_ms))
                    .then(a.row.worker.cmp(&b.row.worker))
            });
            let live = list.iter().filter(|w| w.state.live()).count();
            Group {
                supervisor,
                workers: list,
                live,
            }
        })
        .collect();
    // Stable, and the map is already in name order.
    out.sort_by_key(|g| g.live == 0);
    out
}

/// The workers that can be stopped now, across every group.
pub fn live_count(gs: &[Group]) -> usize {
    gs.iter().map(|g| g.live).sum()
}

/// `3 working, 1 idle, 2 finished`: only the states that occur.
pub fn summary(g: &Group) -> String {
    WorkerState::ALL
        .iter()
        .filter_map(|s| {
            let n = g.workers.iter().filter(|w| w.state == *s).count();
            (n > 0).then(|| format!("{n} {}", s.text().to_lowercase()))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The tracker request that stops one worker. A person may stop any worker; the tracker decides.
pub fn stop_request(worker: &str) -> Request {
    Request {
        path: "/v1/work/workers/stop".into(),
        body: json!({ "worker": worker }),
        note: None,
        then: None,
    }
}

/// Names of the live workers of a group, or of every group when `supervisor` is None.
pub fn live_names(gs: &[Group], supervisor: Option<&str>) -> Vec<String> {
    gs.iter()
        .filter(|g| supervisor.is_none_or(|s| g.supervisor == s))
        .flat_map(|g| {
            g.workers
                .iter()
                .filter(|w| w.state.live())
                .map(|w| w.row.worker.clone())
        })
        .collect()
}

/// `1 worker`, `3 workers`.
pub fn workers_noun(n: usize) -> String {
    format!("{n} {}", if n == 1 { "worker" } else { "workers" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::WorkerHold;

    fn row(worker: &str, sup: &str, started: f64, stopped: Option<f64>, holds: bool) -> WorkerRow {
        WorkerRow {
            worker: worker.into(),
            supervisor: sup.into(),
            started_ms: started,
            stopped_ms: stopped,
            holds: holds.then(|| WorkerHold {
                item: "KBL-1".into(),
                attempt: 2,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn groups_put_live_first() {
        let rows = vec![
            row("a-1", "alpha", 1.0, Some(5.0), false),
            row("b-1", "beta", 1.0, None, true),
            row("b-2", "beta", 3.0, None, false),
            row("b-3", "beta", 4.0, Some(6.0), true),
        ];
        let items = vec![ItemRow {
            id: "KBL-1".into(),
            title: "Fix it".into(),
            stage: "held".into(),
            ..Default::default()
        }];
        let gs = groups(&rows, &items);
        assert_eq!(gs[0].supervisor, "beta");
        assert_eq!(gs[0].live, 2);
        let order: Vec<_> = gs[0]
            .workers
            .iter()
            .map(|w| w.row.worker.as_str())
            .collect();
        assert_eq!(order, ["b-1", "b-2", "b-3"]);
        assert_eq!(
            gs[0].workers[0].hold.as_ref().unwrap().title.as_deref(),
            Some("Fix it")
        );
        assert_eq!(summary(&gs[0]), "1 working, 1 idle, 1 releasing");
        assert_eq!(summary(&gs[1]), "1 stopped");
        assert_eq!(live_count(&gs), 2);
        assert_eq!(live_names(&gs, None), ["b-1", "b-2"]);
        assert!(live_names(&gs, Some("alpha")).is_empty());
        assert_eq!(stop_request("b-1").body["worker"], "b-1");
    }

    #[test]
    fn launch_text_prefers_model() {
        let w = WorkerRow {
            vendor: Some("anthropic".into()),
            profile: Some("default".into()),
            model: Some("sonnet".into()),
            ..Default::default()
        };
        assert_eq!(launch_text(&w), "anthropic · sonnet");
        assert_eq!(launch_text(&WorkerRow::default()), "");
    }
}
