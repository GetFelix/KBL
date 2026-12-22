//! A person asks for an agent to fix a failed check or a red default branch
//! (docs/work-tracker.md#asking-for-a-fix). The fold opens the fix; one that
//! is open already takes the note instead, and another set of tries when it
//! had used them up.

use kbl_core::content::Content;
use kbl_core::names::{ItemId, Key};
use kbl_core::work::{Actor, HumanKind, Target, WorkRecord};
use kbl_core::work_fold::State;
use serde_json::{Value, json};

use super::{Broker, Error, Tracker, tools};

/// What a person wants fixed.
pub(crate) enum FixOf {
    /// The check that fails on the item's open request.
    Check(ItemId),
    /// A repo's red default branch.
    Main(Target),
}

impl FixOf {
    fn open(&self, state: &State) -> Option<ItemId> {
        match self {
            Self::Check(item) => state.open_check_fix(state.fix_root(item)),
            Self::Main(target) => state.main_of(target).and_then(|m| state.open_fix_main(m)),
        }
        .map(|f| f.id.clone())
    }

    fn record(&self, note: Option<Content>) -> WorkRecord {
        match self {
            Self::Check(item) => WorkRecord::FixAsked {
                item: item.clone(),
                note,
            },
            Self::Main(target) => WorkRecord::MainFixAsked {
                target: target.clone(),
                note,
            },
        }
    }
}

impl<B: Broker> Tracker<B> {
    /// Opens the fix a person asks for, or gives `note` to the one that is
    /// open. `opened` says which.
    pub(crate) async fn person_fix(
        &self,
        person: Key,
        what: FixOf,
        note: Option<Content>,
    ) -> Result<Value, Error> {
        let mut ask = what.record(note);
        kbl_core::redact::redact_record(&mut ask);
        tools::check_sizes(&ask)?;
        self.begin().await?;
        let reply = {
            let mut core = self.0.core.lock().await;
            if let Some(fix) = what.open(&core.state) {
                if let WorkRecord::FixAsked {
                    note: Some(text), ..
                }
                | WorkRecord::MainFixAsked {
                    note: Some(text), ..
                } = ask
                {
                    let note = WorkRecord::HumanInput {
                        item: fix.clone(),
                        attempt: None,
                        input: HumanKind::Note,
                        text,
                        file: None,
                    };
                    self.append(&mut core, Actor::Person, person.clone(), note)
                        .await?;
                }
                if core.state.fix_stopped(&fix) {
                    let again = WorkRecord::Retried { item: fix.clone() };
                    self.append(&mut core, Actor::Person, person, again).await?;
                }
                json!({ "fix": fix, "opened": false })
            } else {
                let offset = self.append(&mut core, Actor::Person, person, ask).await?;
                json!({ "fix": what.open(&core.state), "opened": true, "offset": offset })
            }
        };
        self.sync_ready().await;
        Ok(reply)
    }
}
