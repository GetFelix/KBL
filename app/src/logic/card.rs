//! What a card or row says about an item, as text. The board and the list both read these,
//! so a card and a row cannot disagree.

use crate::model::ItemRow;

/// Splits `owner/repo#n` into its parts, as the TypeScript page's `REPO_REF` does.
fn repo_ref(up: &str) -> Option<(&str, &str, &str)> {
    let (path, n) = up.split_once('#')?;
    let (owner, repo) = path.split_once('/')?;
    let word = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    (word(owner) && word(repo) && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .then_some((owner, repo, n))
}

/// The upstream reference people say aloud: `GetFelix/felix#1694` is `felix#1694`. Ids with no repo stay as they are.
pub fn upstream_ref(i: &ItemRow) -> Option<String> {
    let up = i.upstream.as_deref().filter(|u| !u.is_empty())?;
    Some(match repo_ref(up) {
        Some((_, repo, n)) => format!("{repo}#{n}"),
        None => up.to_string(),
    })
}

/// The upstream issue's address, only for a GitHub id that names its repository.
pub fn upstream_url(i: &ItemRow) -> Option<String> {
    let (owner, repo, n) = repo_ref(i.upstream.as_deref()?)?;
    (i.source.as_deref() == Some("github"))
        .then(|| format!("https://github.com/{owner}/{repo}/issues/{n}"))
}

/// What leads a card: the upstream reference, with the kind of work for a child; the KBL id when there is none.
pub fn lead(i: &ItemRow) -> String {
    let Some(r) = upstream_ref(i) else {
        return i.id.clone();
    };
    match (&i.parent, &i.work) {
        (Some(_), Some(work)) if !work.is_empty() => format!("{r} {work}"),
        _ => r,
    }
}

/// Time since `ms`, coarse on purpose: a card is read at a glance.
pub fn ago(ms: f64, now: f64) -> String {
    let s = ((now - ms) / 1000.0).round().max(0.0) as i64;
    if s < 60 {
        return "just now".into();
    }
    let m = (s as f64 / 60.0).round() as i64;
    if m < 60 {
        return format!("{m} min ago");
    }
    let h = (m as f64 / 60.0).round() as i64;
    if h < 24 {
        format!("{h} h ago")
    } else {
        format!("{} d ago", (h as f64 / 24.0).round() as i64)
    }
}

/// A heartbeat older than this reads as silence: three of the supervisor's one-minute beats missed.
pub const BEAT_STALE_MS: f64 = 3.0 * 60_000.0;

/// What the supervisor's last heartbeat says about a worker's process.
#[derive(Clone, Debug, PartialEq)]
pub struct Beat {
    /// Beats stopped coming; the process may be gone or the supervisor down.
    pub silent: bool,
    pub text: String,
}

/// The recorded heartbeat as words: `process running` while beats are recent, `no heartbeat
/// for 7 min` after. None when none was ever recorded, which is also what a hosted worker has.
pub fn beat(alive_ms: Option<f64>, now: f64) -> Option<Beat> {
    let alive = alive_ms?;
    if now - alive <= BEAT_STALE_MS {
        return Some(Beat {
            silent: false,
            text: "process running".into(),
        });
    }
    let quiet = ago(alive, now);
    Some(Beat {
        silent: true,
        text: format!(
            "no heartbeat for {}",
            quiet.strip_suffix(" ago").unwrap_or(&quiet)
        ),
    })
}

/// `Root blocker, holds up 3`, or None for an item that holds nothing back.
pub fn holds_up_text(i: &ItemRow) -> Option<String> {
    let n = i.holds_up.unwrap_or(0);
    (n > 0).then(|| {
        format!(
            "{} up {n}",
            if i.root_blocker {
                "Root blocker, holds"
            } else {
                "Holds"
            }
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn up(upstream: &str, source: &str) -> ItemRow {
        ItemRow {
            id: "r1".into(),
            upstream: Some(upstream.into()),
            source: Some(source.into()),
            ..Default::default()
        }
    }

    #[test]
    fn a_repo_reference_drops_its_owner() {
        assert_eq!(
            upstream_ref(&up("GetFelix/felix#1694", "github")).as_deref(),
            Some("felix#1694")
        );
        assert_eq!(
            upstream_ref(&up("AB#4388", "ado")).as_deref(),
            Some("AB#4388")
        );
        assert_eq!(
            upstream_url(&up("GetFelix/felix#1694", "github")).as_deref(),
            Some("https://github.com/GetFelix/felix/issues/1694")
        );
        assert_eq!(upstream_url(&up("GetFelix/felix#1694", "jira")), None);
        assert_eq!(upstream_url(&up("site/FEL-300", "jira")), None);
    }

    #[test]
    fn a_child_leads_with_its_kind_of_work() {
        let mut c = up("GetFelix/felix#1694", "github");
        c.parent = Some("r0".into());
        c.work = Some("fix".into());
        assert_eq!(lead(&c), "felix#1694 fix");
        assert_eq!(
            lead(&ItemRow {
                id: "k-1".into(),
                ..Default::default()
            }),
            "k-1"
        );
    }

    #[test]
    fn ages_are_coarse() {
        assert_eq!(ago(0.0, 59_000.0), "just now");
        assert_eq!(ago(0.0, 7.0 * 60_000.0), "7 min ago");
        assert_eq!(ago(0.0, 3.0 * 3_600_000.0), "3 h ago");
        assert_eq!(ago(0.0, 50.0 * 3_600_000.0), "2 d ago");
    }

    #[test]
    fn a_heartbeat_goes_quiet_after_three_minutes() {
        assert_eq!(beat(None, 0.0), None);
        assert_eq!(
            beat(Some(0.0), 60_000.0),
            Some(Beat {
                silent: false,
                text: "process running".into()
            })
        );
        assert_eq!(
            beat(Some(0.0), 7.0 * 60_000.0),
            Some(Beat {
                silent: true,
                text: "no heartbeat for 7 min".into()
            })
        );
    }
}
