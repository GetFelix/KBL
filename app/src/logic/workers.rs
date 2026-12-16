//! How a worker stands, from what its supervisor recorded.

use crate::model::WorkerRow;

/// Running with an item, running with nothing, over but its hold not yet given back, or over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerState {
    Working,
    Idle,
    Releasing,
    Finished,
    Stopped,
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
