//! The light and dark themes, as `main.ts` picks them: `?theme=light` or `?theme=dark` in the
//! link wins, then the system's setting, and the palette's "Switch light and dark theme" flips
//! it for the run. `assets/tokens.css` carries both; dark is the default.
//!
//! The accent is a second choice beside it: violet (specimen-dark's) or orange. `?accent=` in the
//! link wins, then the viewer's last choice, kept like the density; violet is the default.

use super::views::parse_query;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    /// The value of `data-theme` on the root element.
    pub fn key(self) -> &'static str {
        match self {
            Theme::Dark => "dark",
            Theme::Light => "light",
        }
    }

    pub fn other(self) -> Theme {
        match self {
            Theme::Dark => Theme::Light,
            Theme::Light => Theme::Dark,
        }
    }
}

/// The accent colour the tokens and the logo's bite take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Accent {
    #[default]
    Violet,
    Orange,
}

impl Accent {
    /// The value of `data-accent` on the root element, and what is kept for the viewer.
    pub fn key(self) -> &'static str {
        match self {
            Accent::Violet => "violet",
            Accent::Orange => "orange",
        }
    }

    pub fn other(self) -> Accent {
        match self {
            Accent::Violet => Accent::Orange,
            Accent::Orange => Accent::Violet,
        }
    }

    fn parse(v: &str) -> Option<Accent> {
        match v {
            "violet" => Some(Accent::Violet),
            "orange" => Some(Accent::Orange),
            _ => None,
        }
    }
}

/// The accent to start in: the link's, else the one kept for the viewer, else violet.
pub fn first_accent(search: &str, kept: Option<&str>) -> Accent {
    parse_query(search)
        .into_iter()
        .find(|(k, _)| k == "accent")
        .and_then(|(_, v)| Accent::parse(&v))
        .or_else(|| kept.and_then(Accent::parse))
        .unwrap_or_default()
}

/// The theme the link asks for, if it asks for one the page knows.
pub fn theme_param(search: &str) -> Option<Theme> {
    parse_query(search)
        .into_iter()
        .find(|(k, _)| k == "theme")
        .and_then(|(_, v)| match v.as_str() {
            "light" => Some(Theme::Light),
            "dark" => Some(Theme::Dark),
            _ => None,
        })
}

/// The theme to start in: the link's, else light when the system prefers light.
pub fn first_theme(search: &str, system_light: bool) -> Theme {
    theme_param(search).unwrap_or(if system_light {
        Theme::Light
    } else {
        Theme::Dark
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_link_wins_then_the_system() {
        assert_eq!(first_theme("?theme=light", false), Theme::Light);
        assert_eq!(first_theme("?room=r&theme=dark", true), Theme::Dark);
        assert_eq!(first_theme("?theme=sepia", true), Theme::Light);
        assert_eq!(first_theme("", false), Theme::Dark);
        assert_eq!(Theme::Dark.other().key(), "light");
    }

    #[test]
    fn the_link_wins_then_the_kept_accent() {
        assert_eq!(
            first_accent("?accent=orange", Some("violet")),
            Accent::Orange
        );
        assert_eq!(first_accent("?theme=light", Some("orange")), Accent::Orange);
        assert_eq!(first_accent("?accent=teal", Some("orange")), Accent::Orange);
        assert_eq!(first_accent("?accent=teal", Some("mauve")), Accent::Violet);
        assert_eq!(first_accent("", None), Accent::Violet);
        assert_eq!(Accent::Violet.other().key(), "orange");
    }
}
