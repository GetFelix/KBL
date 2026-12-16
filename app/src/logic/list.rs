//! What the list view groups and nests.

use std::collections::BTreeSet;

use crate::model::ItemRow;

/// The rows shown under their parent rather than on their own: a child whose parent is
/// shown too, unless it needs a person.
pub fn nested_ids(shown: &[&ItemRow]) -> BTreeSet<String> {
    let ids: BTreeSet<&str> = shown.iter().map(|i| i.id.as_str()).collect();
    shown
        .iter()
        .filter(|i| i.parent.as_deref().is_some_and(|p| ids.contains(p)) && i.stage != "needs_you")
        .map(|i| i.id.clone())
        .collect()
}
