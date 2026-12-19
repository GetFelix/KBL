//! What the top of every view says, from `shell.ts`: the tab title with the viewer's queue, the
//! review-full and red-main lines, the sources chip, and the feature lights said aloud when they
//! move. Also Needs you's count of what waits on the viewer in other projects.

use std::collections::BTreeMap;

use super::features::{FeatureRow, light_word, needs_person};
use super::inbox::inbox_for;
use crate::model::{ItemRow, LineRow, MainRow, ReviewLoad, Sources};

/// The tab's title: the viewer's queue in front, so it shows without opening the tab.
pub fn tab_title(queued: usize) -> String {
    if queued == 0 {
        "KBL".to_string()
    } else {
        format!("({queued}) KBL")
    }
}

/// The line that says the review queue is full and agents are paused, or None while it is not.
pub fn review_full(load: &ReviewLoad, limit: u32) -> Option<String> {
    if limit == 0 || load.load < limit {
        return None;
    }
    let held = load.load.saturating_sub(load.in_review);
    let parts: Vec<String> = [
        (load.in_review > 0).then(|| format!("{} in review", load.in_review)),
        (held > 0).then(|| format!("{held} in progress")),
    ]
    .into_iter()
    .flatten()
    .collect();
    Some(format!(
        "review full: agents paused, {}/{limit}: {}",
        load.load,
        parts.join(", ")
    ))
}

/// One line for every stopped line, which takes the place of its repo's red-main line, or None
/// while every line runs.
pub fn line_stopped(rows: &[LineRow]) -> Option<String> {
    let stopped: Vec<String> = rows
        .iter()
        .filter_map(|l| {
            let stop = l.stop.as_ref()?;
            let cause = match stop.cause.as_str() {
                "main_red" => "main red",
                "kill_switch" => "auto-merge turned itself off",
                _ => "stopped by a person",
            };
            let waiting = if l.waiting == 0 {
                String::new()
            } else {
                format!(", {} waiting", l.waiting)
            };
            Some(format!(
                "line stopped on {} ({cause}){waiting}",
                l.target.repo
            ))
        })
        .collect();
    (!stopped.is_empty()).then(|| stopped.join("; "))
}

/// Whether `repo`'s line is stopped.
pub fn is_stopped(lines: &[LineRow], repo: &str) -> bool {
    lines
        .iter()
        .any(|l| l.target.repo == repo && l.stop.is_some())
}

/// One line for every red default branch, or None while all are green. A repo whose line is
/// stopped says so in [`line_stopped`] instead.
pub fn main_line(rows: &[MainRow], lines: &[LineRow]) -> Option<String> {
    let red: Vec<String> = rows
        .iter()
        .filter(|m| m.state == "red" && !is_stopped(lines, &m.repo))
        .map(|m| {
            let late = m.merged.iter().filter(|x| x.while_red).count();
            let merged = if late == 0 {
                String::new()
            } else {
                format!(", {late} merged since")
            };
            let check = m
                .check
                .as_deref()
                .map(|c| format!(" ({c})"))
                .unwrap_or_default();
            format!("main red on {}{check}{merged}", m.repo)
        })
        .collect();
    (!red.is_empty()).then(|| red.join("; "))
}

/// The sources chip: what arrived today and what cannot be read, or None with no source.
pub fn sources_chip(s: &Sources) -> Option<String> {
    if s.sources.is_empty() && s.stalled.is_empty() {
        return None;
    }
    let arrived: u32 = s.sources.iter().map(|x| x.arrived).sum();
    let stalled = if s.stalled.is_empty() {
        String::new()
    } else {
        format!(", {} cannot be read", s.stalled.len())
    };
    Some(format!("Sources: {arrived} new today{stalled}"))
}

/// One line per source for the chip's list, then each stalled repository.
pub fn source_lines(s: &Sources) -> Vec<String> {
    s.sources
        .iter()
        .map(|x| {
            format!(
                "{}: {} open, {} new in the last day",
                x.source, x.open, x.arrived
            )
        })
        .chain(
            s.stalled
                .iter()
                .map(|x| format!("{} cannot read {} (HTTP {})", x.source, x.repo, x.status)),
        )
        .collect()
}

/// Under a project, how many of the viewer's Needs you wait in other projects. Zero with no
/// project chosen. `everything` is the unscoped rows.
pub fn waiting_elsewhere(
    scoped: &[ItemRow],
    everything: Option<&[ItemRow]>,
    viewer: Option<&str>,
    project: Option<&str>,
) -> usize {
    match (project, everything) {
        (Some(_), Some(all)) => inbox_for(all, viewer, None)
            .len()
            .saturating_sub(inbox_for(scoped, viewer, None).len()),
        _ => 0,
    }
}

/// The light of each of the viewer's open features, to compare the next read against.
pub fn light_map(rows: &[FeatureRow], viewer: &str, tied: &[String]) -> BTreeMap<String, String> {
    rows.iter()
        .filter(|f| !f.closed && needs_person(f, viewer, tied))
        .map(|f| (f.id.clone(), f.light.light.clone()))
        .collect()
}

/// What to say when the viewer's features change light: "Retention is now red", once each.
pub fn light_changes(
    before: &BTreeMap<String, String>,
    rows: &[FeatureRow],
    viewer: &str,
    tied: &[String],
) -> Vec<String> {
    rows.iter()
        .filter(|f| !f.closed && needs_person(f, viewer, tied))
        .filter_map(|f| {
            let was = before.get(&f.id)?;
            (*was != f.light.light).then(|| {
                format!(
                    "{} is now {}",
                    f.name(),
                    light_word(&f.light.light).to_lowercase()
                )
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{LineStopRow, Merged, RepoRef, SourceCount, Stalled};

    #[test]
    fn the_tab_title_counts_the_queue() {
        assert_eq!(tab_title(0), "KBL");
        assert_eq!(tab_title(3), "(3) KBL");
    }

    #[test]
    fn review_full_says_what_holds_the_slots() {
        let load = ReviewLoad {
            load: 4,
            in_review: 3,
        };
        assert_eq!(review_full(&load, 0), None);
        assert_eq!(review_full(&load, 5), None);
        assert_eq!(
            review_full(&load, 4).as_deref(),
            Some("review full: agents paused, 4/4: 3 in review, 1 in progress")
        );
        let all = ReviewLoad {
            load: 2,
            in_review: 2,
        };
        assert_eq!(
            review_full(&all, 2).as_deref(),
            Some("review full: agents paused, 2/2: 2 in review")
        );
    }

    #[test]
    fn a_red_main_names_its_repo_check_and_merges_since() {
        let red = MainRow {
            repo: "a/b".into(),
            state: "red".into(),
            check: Some("ci".into()),
            merged: vec![
                Merged {
                    while_red: true,
                    ..Merged::default()
                },
                Merged::default(),
            ],
            ..MainRow::default()
        };
        let green = MainRow {
            repo: "c/d".into(),
            state: "green".into(),
            ..MainRow::default()
        };
        assert_eq!(main_line(std::slice::from_ref(&green), &[]), None);
        assert_eq!(
            main_line(&[red.clone(), green.clone()], &[]).as_deref(),
            Some("main red on a/b (ci), 1 merged since")
        );
        // A stopped line says it instead.
        let stopped = LineRow {
            target: RepoRef {
                source: "github".into(),
                repo: "a/b".into(),
            },
            stop: Some(LineStopRow {
                cause: "main_red".into(),
                reason: "The default branch is red on ci.".into(),
                fix: Some("w1".into()),
            }),
            waiting: 6,
        };
        assert_eq!(
            main_line(&[red, green], std::slice::from_ref(&stopped)),
            None
        );
        assert_eq!(
            line_stopped(&[stopped]).as_deref(),
            Some("line stopped on a/b (main red), 6 waiting")
        );
        assert_eq!(line_stopped(&[]), None);
    }

    #[test]
    fn the_sources_chip_counts_arrivals_and_stalls() {
        assert_eq!(sources_chip(&Sources::default()), None);
        let s = Sources {
            sources: vec![SourceCount {
                source: "github".into(),
                open: 12,
                arrived: 3,
                sync: None,
            }],
            stalled: vec![Stalled {
                source: "github".into(),
                repo: "a/b".into(),
                status: 404,
            }],
        };
        assert_eq!(
            sources_chip(&s).as_deref(),
            Some("Sources: 3 new today, 1 cannot be read")
        );
        assert_eq!(
            source_lines(&s),
            [
                "github: 12 open, 3 new in the last day",
                "github cannot read a/b (HTTP 404)"
            ]
        );
    }

    fn feature(id: &str, owner: &str, light: &str) -> FeatureRow {
        let mut f = FeatureRow {
            id: id.into(),
            title: Some(format!("Feature {id}")),
            owner: owner.into(),
            ..FeatureRow::default()
        };
        f.light.light = light.into();
        f
    }

    #[test]
    fn a_light_that_moves_is_said_once_for_the_viewers_features() {
        let before = light_map(
            &[feature("a", "ana", "green"), feature("b", "kim", "green")],
            "ana",
            &[],
        );
        assert_eq!(before.len(), 1);
        let now = [feature("a", "ana", "red"), feature("b", "kim", "red")];
        assert_eq!(
            light_changes(&before, &now, "ana", &[]),
            ["Feature a is now red"]
        );
        // A feature first seen says nothing; one the tracker ties to the viewer counts.
        assert!(light_changes(&before, &now, "ana", &["b".into()]).len() == 1);
        assert!(light_changes(&light_map(&now, "ana", &[]), &now, "ana", &[]).is_empty());
    }

    #[test]
    fn under_a_project_the_rest_of_the_queue_is_counted() {
        let ask = |id: &str| ItemRow {
            id: id.into(),
            stage: "proposed".into(),
            ..ItemRow::default()
        };
        let all = vec![ask("a"), ask("b"), ask("c")];
        let scoped = vec![ask("a")];
        assert_eq!(
            waiting_elsewhere(&scoped, Some(&all), Some("ana"), Some("p")),
            2
        );
        assert_eq!(waiting_elsewhere(&scoped, Some(&all), Some("ana"), None), 0);
        assert_eq!(waiting_elsewhere(&scoped, None, Some("ana"), Some("p")), 0);
    }
}
