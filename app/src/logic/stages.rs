//! The stages the fold reports, in the order the board and the list show them.

/// Board order: what needs a person first, finished work last. Mirrors `Stage` in core/src/work_fold.rs.
pub const STAGES: [(&str, &str); 9] = [
    ("needs_you", "Needs you"),
    ("triage", "Triage"),
    ("proposed", "Proposed"),
    ("in_review", "In review"),
    ("ready", "Ready"),
    ("blocked", "Blocked"),
    ("held", "Working"),
    ("done", "Done"),
    ("closed", "Closed"),
];

/// A stage the page does not know yet still shows, under its own name, after the known ones.
pub fn stage_label(stage: &str) -> String {
    if let Some((_, label)) = STAGES.iter().find(|(s, _)| *s == stage) {
        return (*label).to_string();
    }
    let words = stage.replace('_', " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_stages_use_their_board_names() {
        assert_eq!(stage_label("held"), "Working");
        assert_eq!(stage_label("in_review"), "In review");
    }

    #[test]
    fn an_unknown_stage_shows_under_its_own_name() {
        assert_eq!(stage_label("waiting_on_vendor"), "Waiting on vendor");
    }
}
