//! The one shortcut registry. The key handler, the command palette and the `?` overlay all read
//! it, so a key cannot be listed in one place and work differently in another. From
//! the TypeScript page's `keys.ts`; keys follow Linear and GitHub (docs/design/dashboard-ux.md).

/// One command. `keys` are chords as people read them: `Mod` is Cmd on a Mac and Ctrl elsewhere;
/// empty for palette-only commands. `editor` commands run only while the artifact editor is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Command {
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub keys: &'static [&'static str],
    pub editor: bool,
}

#[rustfmt::skip]
pub const COMMANDS: &[Command] = &[
    Command { id: "palette", label: "Open the command palette", group: "General", keys: &["Mod+K"], editor: false },
    Command { id: "help", label: "Show keyboard shortcuts", group: "General", keys: &["?"], editor: false },
    Command { id: "search", label: "Search items", group: "Navigation", keys: &["/"], editor: false },
    Command { id: "next", label: "Next item", group: "Navigation", keys: &["J", "ArrowDown"], editor: false },
    Command { id: "previous", label: "Previous item", group: "Navigation", keys: &["K", "ArrowUp"], editor: false },
    Command { id: "first", label: "First item", group: "Navigation", keys: &["Home"], editor: false },
    Command { id: "last", label: "Last item", group: "Navigation", keys: &["End"], editor: false },
    Command { id: "left", label: "Previous column on the board", group: "Navigation", keys: &["H", "ArrowLeft"], editor: false },
    Command { id: "right", label: "Next column on the board", group: "Navigation", keys: &["L", "ArrowRight"], editor: false },
    Command { id: "open", label: "Open the selected item", group: "Navigation", keys: &["Enter"], editor: false },
    Command { id: "close", label: "Close, or clear the search", group: "Navigation", keys: &["Escape"], editor: false },
    Command { id: "spend", label: "Show spend", group: "View", keys: &[], editor: false },
    Command { id: "workers", label: "Show supervisors and their workers", group: "View", keys: &[], editor: false },
    Command { id: "metrics", label: "Show metrics", group: "View", keys: &[], editor: false },
    Command { id: "prices", label: "Models and prices", group: "View", keys: &[], editor: false },
    Command { id: "stopLine", label: "Stop a repo's line", group: "General", keys: &[], editor: false },
    Command { id: "view-home", label: "Go home: the flow, your queue and the agents working", group: "View", keys: &["O"], editor: false },
    Command { id: "sources", label: "Settings: Sources", group: "View", keys: &[], editor: false },
    Command { id: "view-all", label: "Show all work", group: "View", keys: &[], editor: false },
    Command { id: "view-inbox", label: "Show what needs you", group: "View", keys: &[], editor: false },
    Command { id: "view-blocked", label: "Show blocked work", group: "View", keys: &[], editor: false },
    Command { id: "view-map", label: "Show the work map: how open work links up", group: "View", keys: &[], editor: false },
    Command { id: "view-arch", label: "Show the architecture map: the system down to its methods", group: "View", keys: &[], editor: false },
    Command { id: "view-features", label: "Show features", group: "View", keys: &["G then F"], editor: false },
    Command { id: "goFeature", label: "Go to feature", group: "View", keys: &[], editor: false },
    Command { id: "layout", label: "Switch list and board", group: "View", keys: &["V"], editor: false },
    Command { id: "filter", label: "Filter items", group: "View", keys: &["F"], editor: false },
    Command { id: "groupBy", label: "Group by", group: "View", keys: &["G"], editor: false },
    Command { id: "collapseGroups", label: "Collapse all groups", group: "View", keys: &[], editor: false },
    Command { id: "expandGroups", label: "Expand all groups", group: "View", keys: &[], editor: false },
    Command { id: "clearFilters", label: "Clear all filters", group: "View", keys: &[], editor: false },
    Command { id: "saveView", label: "Save this view", group: "View", keys: &[], editor: false },
    Command { id: "children", label: "Show child work as cards or under its root", group: "View", keys: &["C"], editor: false },
    Command { id: "density", label: "Switch comfortable and compact density", group: "View", keys: &[], editor: false },
    Command { id: "theme", label: "Switch light and dark theme", group: "View", keys: &[], editor: false },
    Command { id: "accent", label: "Switch violet and orange accent", group: "View", keys: &[], editor: false },
    Command { id: "mark", label: "Select or unselect the item", group: "Actions", keys: &["X"], editor: false },
    Command { id: "markAll", label: "Select every item shown", group: "Actions", keys: &[], editor: false },
    Command { id: "clearMarks", label: "Clear the selection", group: "Actions", keys: &[], editor: false },
    Command { id: "accept", label: "Accept the selected items", group: "Actions", keys: &[], editor: false },
    Command { id: "closeItems", label: "Close the selected items", group: "Actions", keys: &[], editor: false },
    Command { id: "flag", label: "Flag the selected items for a person", group: "Actions", keys: &[], editor: false },
    Command { id: "unflag", label: "Unflag the selected items", group: "Actions", keys: &[], editor: false },
    Command { id: "assign", label: "Assign the selected item", group: "Actions", keys: &["A"], editor: false },
    Command { id: "needs", label: "Set what the selected item needs", group: "Actions", keys: &["N"], editor: false },
    Command { id: "redo", label: "Redo the selected item from a decision", group: "Actions", keys: &["R"], editor: false },
    Command { id: "undo", label: "Undo the last tier change", group: "Actions", keys: &["Mod+Z"], editor: false },
    Command { id: "commitDecision", label: "Commit decision", group: "Actions", keys: &["D"], editor: false },
    Command { id: "publishSpec", label: "Publish spec commit", group: "Actions", keys: &[], editor: false },
    Command { id: "featureGraph", label: "Show the dependency graph of this feature, or its overview", group: "View", keys: &[], editor: false },
    Command { id: "proposeDecision", label: "Propose a decision", group: "Actions", keys: &[], editor: false },
    Command { id: "linkProposals", label: "Show proposed links: what agents propose for this feature", group: "View", keys: &[], editor: false },
    Command { id: "flowcharts", label: "Show flowcharts: each bound step and the status of its items", group: "View", keys: &[], editor: false },
    Command { id: "signIn", label: "Sign in to the tracker", group: "Actions", keys: &[], editor: false },
    Command { id: "docSave", label: "Save artifact as pull request", group: "Editor", keys: &["Mod+S"], editor: true },
    Command { id: "docMode", label: "Switch the editor between text, form and preview", group: "Editor", keys: &["Mod+Alt+M"], editor: true },
    Command { id: "docProblem", label: "Go to the next problem in the text", group: "Editor", keys: &["F8"], editor: true },
    Command { id: "docLeave", label: "Leave the text and return to the page", group: "Editor", keys: &["Escape"], editor: true },
    Command { id: "docProblems", label: "Show problems", group: "Editor", keys: &[], editor: true },
    Command { id: "docDiscard", label: "Discard draft", group: "Editor", keys: &[], editor: true },
    Command { id: "docLink", label: "Link artifact", group: "Editor", keys: &[], editor: true },
];

/// The command with this id.
pub fn command(id: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.id == id)
}

/// The first chord bound to a command, for labels outside the palette and the overlay.
pub fn chord_for(id: &str) -> &'static str {
    command(id)
        .and_then(|c| c.keys.first().copied())
        .unwrap_or("")
}

/// The parts of a key event the matcher reads, so tests need no page.
#[derive(Clone, Debug, Default)]
pub struct KeyPress {
    pub key: String,
    pub meta: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// True when focus is in a text field, where plain letters must type.
    pub in_text: bool,
}

fn chord_matches(chord: &str, press: &KeyPress, mac: bool) -> bool {
    let mut parts: Vec<&str> = chord.split('+').collect();
    let key = parts.pop().unwrap_or("");
    let wants_mod = parts.contains(&"Mod");
    let modifier = if mac { press.meta } else { press.ctrl };
    if wants_mod != modifier || parts.contains(&"Alt") != press.alt {
        return false;
    }
    // The other platform's modifier must be up, or Ctrl+K on a Mac would open the palette and eat Emacs keys.
    if if mac { press.ctrl } else { press.meta } {
        return false;
    }
    if key.chars().count() == 1 {
        press.key.to_lowercase() == key.to_lowercase()
    } else {
        press.key == key
    }
}

/// The command a key press runs, or None. Plain keys do nothing while typing, except Escape,
/// the up and down arrows and Enter.
pub fn command_for(press: &KeyPress, mac: bool) -> Option<&'static str> {
    COMMANDS.iter().filter(|c| !c.editor).find_map(|c| {
        c.keys
            .iter()
            .find(|chord| {
                let plain = !chord.contains("Mod+");
                if press.in_text
                    && plain
                    && !["Escape", "ArrowDown", "ArrowUp", "Enter"].contains(chord)
                {
                    return false;
                }
                chord_matches(chord, press, mac)
            })
            .map(|_| c.id)
    })
}

/// How long the second key of a two-key sequence such as `G then F` may follow the first.
pub const SEQUENCE_MS: f64 = 1000.0;

/// The command a two-key sequence runs: `first` pressed, then `second` within `SEQUENCE_MS`.
/// Letters match either case.
pub fn sequence_command(first: &str, second: &str) -> Option<&'static str> {
    COMMANDS.iter().filter(|c| !c.editor).find_map(|c| {
        c.keys
            .iter()
            .any(|k| {
                k.split_once(" then ").is_some_and(|(a, b)| {
                    a.eq_ignore_ascii_case(first) && b.eq_ignore_ascii_case(second)
                })
            })
            .then_some(c.id)
    })
}

/// Whether a key starts a two-key sequence.
pub fn starts_sequence(key: &str) -> bool {
    COMMANDS.iter().filter(|c| !c.editor).any(|c| {
        c.keys.iter().any(|k| {
            k.split_once(" then ")
                .is_some_and(|(a, _)| a.eq_ignore_ascii_case(key))
        })
    })
}

/// The editor command a key press runs inside the open editor, or None.
pub fn editor_command_for(press: &KeyPress, mac: bool) -> Option<&'static str> {
    COMMANDS
        .iter()
        .filter(|c| c.editor)
        .find(|c| c.keys.iter().any(|chord| chord_matches(chord, press, mac)))
        .map(|c| c.id)
}

/// A chord as a person reads it on this platform: `Mod+K` becomes `⌘ K` or `Ctrl K`.
/// A two-key sequence reads as its keys with `then` between them.
pub fn display_chord(chord: &str, mac: bool) -> Vec<String> {
    if let Some((a, b)) = chord.split_once(" then ") {
        let mut out = display_chord(a, mac);
        out.push("then".into());
        out.extend(display_chord(b, mac));
        return out;
    }
    chord
        .split('+')
        .map(|p| {
            match p {
                "Mod" if mac => "⌘",
                "Mod" => "Ctrl",
                "ArrowDown" => "↓",
                "ArrowUp" => "↑",
                "ArrowLeft" => "←",
                "ArrowRight" => "→",
                "Escape" => "Esc",
                other => other,
            }
            .to_string()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn press(key: &str) -> KeyPress {
        KeyPress {
            key: key.into(),
            ..KeyPress::default()
        }
    }

    #[test]
    fn the_palette_opens_with_cmd_k_on_a_mac_and_ctrl_k_elsewhere() {
        let meta = KeyPress {
            meta: true,
            ..press("k")
        };
        let ctrl = KeyPress {
            ctrl: true,
            ..press("k")
        };
        assert_eq!(command_for(&meta, true), Some("palette"));
        assert_eq!(command_for(&ctrl, false), Some("palette"));
        assert_eq!(command_for(&ctrl, true), None);
        let typing = KeyPress {
            meta: true,
            in_text: true,
            ..press("K")
        };
        assert_eq!(command_for(&typing, true), Some("palette"));
    }

    #[test]
    fn the_common_single_keys_mean_what_they_mean_in_linear_and_github() {
        assert_eq!(command_for(&press("j"), false), Some("next"));
        assert_eq!(command_for(&press("k"), false), Some("previous"));
        assert_eq!(command_for(&press("/"), false), Some("search"));
        assert_eq!(command_for(&press("?"), false), Some("help"));
        assert_eq!(command_for(&press("Escape"), false), Some("close"));
    }

    #[test]
    fn the_board_keys_move_across_columns_and_type_in_a_field() {
        assert_eq!(command_for(&press("v"), false), Some("layout"));
        assert_eq!(command_for(&press("h"), false), Some("left"));
        assert_eq!(command_for(&press("l"), false), Some("right"));
        assert_eq!(command_for(&press("ArrowLeft"), false), Some("left"));
        assert_eq!(command_for(&press("ArrowRight"), false), Some("right"));
        assert_eq!(command_for(&press("f"), false), Some("filter"));
        for key in [
            "v",
            "h",
            "l",
            "f",
            "ArrowLeft",
            "ArrowRight",
            "j",
            "k",
            "/",
            "?",
        ] {
            let typing = KeyPress {
                in_text: true,
                ..press(key)
            };
            assert_eq!(command_for(&typing, false), None, "{key}");
        }
        assert_eq!(display_chord("ArrowLeft", false), ["←"]);
    }

    #[test]
    fn escape_and_the_down_arrow_still_work_while_typing() {
        let esc = KeyPress {
            in_text: true,
            ..press("Escape")
        };
        let down = KeyPress {
            in_text: true,
            ..press("ArrowDown")
        };
        assert_eq!(command_for(&esc, false), Some("close"));
        assert_eq!(command_for(&down, false), Some("next"));
    }

    #[test]
    fn alt_chords_and_unknown_keys_do_nothing() {
        assert_eq!(
            command_for(
                &KeyPress {
                    alt: true,
                    ..press("j")
                },
                false
            ),
            None
        );
        assert_eq!(command_for(&press("q"), false), None);
    }

    #[test]
    fn no_key_is_bound_to_two_commands() {
        let mut seen = BTreeMap::new();
        for c in COMMANDS {
            for k in c.keys {
                let slot = format!("{}:{}", c.editor, k.to_lowercase());
                assert!(seen.insert(slot, c.id).is_none(), "{k} is bound twice");
            }
        }
    }

    #[test]
    fn mod_reads_as_the_platform_modifier() {
        assert_eq!(display_chord("Mod+K", true), ["⌘", "K"]);
        assert_eq!(display_chord("Mod+K", false), ["Ctrl", "K"]);
        assert_eq!(display_chord("Escape", false), ["Esc"]);
        assert_eq!(display_chord("G then F", true), ["G", "then", "F"]);
    }

    #[test]
    fn labels_read_their_chord_from_the_registry() {
        assert_eq!(chord_for("palette"), "Mod+K");
        assert_eq!(chord_for("help"), "?");
        assert_eq!(chord_for("search"), "/");
        assert_eq!(chord_for("theme"), "");
    }

    #[test]
    fn g_then_f_opens_features_and_g_alone_starts_it() {
        assert_eq!(sequence_command("g", "f"), Some("view-features"));
        assert_eq!(sequence_command("G", "F"), Some("view-features"));
        assert_eq!(sequence_command("g", "j"), None);
        assert!(starts_sequence("g"));
        assert!(!starts_sequence("f"));
        // G alone still means Group by.
        assert_eq!(command_for(&press("g"), false), Some("groupBy"));
    }

    #[test]
    fn editor_keys_are_read_by_the_editor_only() {
        let save = KeyPress {
            meta: true,
            ..press("s")
        };
        assert_eq!(command_for(&save, true), None);
        assert_eq!(command_for(&press("F8"), true), None);
    }
}
