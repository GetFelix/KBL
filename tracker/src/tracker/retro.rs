//! The retro station (format 40): the holder of a `retro` item proposes one
//! rules, check or procedure change. It reads the signals behind the retro
//! with `work_context`, whose entries point at their records; this module
//! adds no read. Accepting or rejecting is a person's record, written through
//! the person routes, so no agent tool decides a proposal.

use kbl_core::names::{AgentName, ItemId};
use kbl_core::redact::redact_record;
use kbl_core::work::{MAX_RETRO_WHY, RetroChange, WorkKind, WorkRecord};
use serde_json::Value;

use super::tools::bounded;
use super::{Error, Tracker};
use crate::felix::Broker;

impl<B: Broker> Tracker<B> {
    /// `work_retro_propose`: the one change the retro the agent holds
    /// proposes, why, and the offsets of the signals it rests on.
    pub(crate) async fn retro_propose(
        &self,
        agent: &AgentName,
        item: &ItemId,
        change: RetroChange,
        why: String,
        signals: Vec<u64>,
    ) -> Result<Value, Error> {
        bounded("why", &why, MAX_RETRO_WHY)?;
        if signals.is_empty() {
            return Err(Error::Invalid(
                "signals is needed: the offsets of the signals the proposal rests on".into(),
            ));
        }
        {
            let core = self.0.core.lock().await;
            if core.state.items.get(item).map(|i| i.work) != Some(WorkKind::Retro) {
                return Err(Error::Refused {
                    why: "not_retro".into(),
                });
            }
        }
        self.held_write(agent, item, "retro_proposed", |attempt| {
            let mut record = WorkRecord::RetroProposed {
                item: item.clone(),
                attempt,
                change,
                why,
                signals,
            };
            // Agents paste secrets too.
            redact_record(&mut record);
            record
        })
        .await
    }
}
