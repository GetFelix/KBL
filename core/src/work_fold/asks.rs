//! What a root's tree waits on a person for that the upstream issue should
//! be asked about. Ingest posts it there; the answer is given in KBL.

use serde::{Deserialize, Serialize};

use super::{NeedsYou, State};
use crate::names::ItemId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskKind {
    /// An agent asked a question.
    Question,
    /// Triage could not settle what the item is.
    Unclear,
    /// The attempt used its claims.
    TriesUsed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonAsk {
    pub item: ItemId,
    pub kind: AskKind,
    /// Tells one wait from the next on the same item: the offset that opened
    /// the question, or the attempt that used its tries.
    pub at: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// The question's text. The fold keeps none, so the tracker fills it in.
    #[serde(default)]
    pub question: Option<String>,
}

impl State {
    /// The waits under `root`, itself included.
    pub fn person_asks(&self, root: &ItemId) -> Vec<PersonAsk> {
        let mut asks = Vec::new();
        let mut next = vec![root];
        while let Some(id) = next.pop() {
            let Some(it) = self.items.get(id) else {
                continue;
            };
            next.extend(&it.children);
            let (kind, at) = match self.needs_you(id) {
                Some(NeedsYou::Question) => (AskKind::Question, it.open_question),
                Some(NeedsYou::Unclear) => (AskKind::Unclear, it.open_question),
                Some(NeedsYou::TriesUsed) => (
                    AskKind::TriesUsed,
                    it.open_path().map(|p| u64::from(p.attempt)),
                ),
                _ => continue,
            };
            let Some(at) = at else {
                continue;
            };
            let options = match kind {
                AskKind::Question => it.ask.as_ref().map(|a| a.options.clone()),
                _ => None,
            };
            asks.push(PersonAsk {
                item: id.clone(),
                kind,
                at,
                options: options.unwrap_or_default(),
                question: None,
            });
        }
        asks.sort_by(|a, b| (&a.item, a.at).cmp(&(&b.item, b.at)));
        asks
    }
}
