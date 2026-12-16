//! Text that came from upstream, an agent or another person is shown, never trusted. A bidi
//! override reorders the characters around it (a title that reads "gnp.exe"), and a control
//! character can hide or move text. Dioxus never reads text as markup, so this is about what
//! the reader sees, not about injection.

fn bidi(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}')
}

fn control(c: char, multiline: bool) -> bool {
    match c {
        '\n' | '\t' if multiline => false,
        '\u{0000}'..='\u{001F}' | '\u{007F}'..='\u{009F}' => true,
        _ => false,
    }
}

/// `s` without bidi control characters and C0/C1 controls. A multi-line text keeps its
/// newlines and tabs; a carriage return goes.
pub fn plain(s: &str) -> String {
    s.chars()
        .filter(|&c| !bidi(c) && !control(c, false))
        .collect()
}

/// The same for a text that may run over several lines.
pub fn plain_multiline(s: &str) -> String {
    s.chars()
        .filter(|&c| !bidi(c) && !control(c, true))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bidi_overrides_and_controls_go() {
        assert_eq!(plain("a\u{202E}gnp.exe\u{0007}"), "agnp.exe");
        assert_eq!(plain("one\ntwo"), "onetwo");
    }

    #[test]
    fn multi_line_text_keeps_newlines_and_tabs_but_not_carriage_returns() {
        assert_eq!(plain_multiline("one\r\n\ttwo\u{2066}"), "one\n\ttwo");
    }
}
