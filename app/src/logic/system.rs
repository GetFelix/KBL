//! The System card: where each source and agent token stand, from recorded timestamps only.
//! From `systemHealth` in `dashboard/src/home.ts`. Spec freshness, which reads feature rows,
//! joins with sign-in: Home reads feature rows only for a signed-in person.

use super::metrics::dur;
use crate::model::{Sources, WorkerRow};

/// How often a source polls when it does not say.
pub const DEFAULT_POLL_MS: f64 = 5.0 * 60_000.0;
/// Polls a source may miss before it is flagged stale.
pub const STALE_POLLS: f64 = 3.0;
/// Ingest lag past which a source is flagged, the same 5 minutes the lag SLO names.
pub const LAG_LIMIT_MS: f64 = 5.0 * 60_000.0;
/// A token expiring within this long is flagged.
pub const TOKEN_WINDOW_MS: f64 = 2.0 * 60_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlagKind {
    Stale,
    Never,
    Lag,
    Unreadable,
    Token,
}

impl FlagKind {
    pub fn name(self) -> &'static str {
        match self {
            FlagKind::Stale => "stale",
            FlagKind::Never => "never",
            FlagKind::Lag => "lag",
            FlagKind::Unreadable => "unreadable",
            FlagKind::Token => "token",
        }
    }
}

/// Where a flag leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlagTo {
    Sources,
    Workers,
}

/// One thing the System card flags. It names a source or a worker, never a score.
#[derive(Clone, Debug, PartialEq)]
pub struct SystemFlag {
    pub kind: FlagKind,
    /// The source id, or the worker whose token it is.
    pub subject: String,
    pub to: FlagTo,
    /// The whole sentence, so the warning does not rest on colour.
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SystemHealth {
    pub flags: Vec<SystemFlag>,
    /// Sources the gateway reported a sync for. Fewer than `total` means freshness is not known
    /// for the rest, not that it is fine.
    pub reported: usize,
    pub total: usize,
    /// The one quiet line when nothing is flagged, or None when there is nothing to say.
    pub quiet: Option<String>,
    /// True only when every source reports a sync, so the line may carry a check.
    pub all_reported: bool,
}

/// A source is stale when its last good poll is older than `STALE_POLLS` of its own interval,
/// never-synced when it reports none, lagging past `LAG_LIMIT_MS`; a repository it cannot read
/// is flagged as the fold records it. A source or token with no report is left out rather than
/// guessed at.
pub fn system_health(src: &Sources, workers: &[WorkerRow], now: f64) -> SystemHealth {
    let mut flags = Vec::new();
    let mut reported = 0;
    let mut lag_checked = 0;
    let flag = |kind, subject: &str, to, text: String| SystemFlag {
        kind,
        subject: subject.into(),
        to,
        text,
    };
    for s in &src.sources {
        let Some(sync) = &s.sync else { continue };
        reported += 1;
        if sync.lag_ms.is_some() {
            lag_checked += 1;
        }
        let Some(last) = sync.last_ms else {
            flags.push(flag(
                FlagKind::Never,
                &s.source,
                FlagTo::Sources,
                format!("{} has not synced yet", s.source),
            ));
            continue;
        };
        let age = (now - last).max(0.0);
        let poll = sync.poll_ms.filter(|p| *p > 0.0).unwrap_or(DEFAULT_POLL_MS);
        if age > STALE_POLLS * poll {
            flags.push(flag(
                FlagKind::Stale,
                &s.source,
                FlagTo::Sources,
                format!(
                    "{} last synced {} ago, over {STALE_POLLS} polls of {}",
                    s.source,
                    dur(age),
                    dur(poll)
                ),
            ));
        }
        if let Some(lag) = sync.lag_ms.filter(|l| *l > LAG_LIMIT_MS) {
            flags.push(flag(
                FlagKind::Lag,
                &s.source,
                FlagTo::Sources,
                format!("{} is {} behind upstream", s.source, dur(lag)),
            ));
        }
    }
    for x in &src.stalled {
        flags.push(flag(
            FlagKind::Unreadable,
            &x.source,
            FlagTo::Sources,
            format!("{} cannot read {} (HTTP {})", x.source, x.repo, x.status),
        ));
    }
    for w in workers {
        if w.stopped_ms.is_some() || w.finished {
            continue;
        }
        let Some(expires) = w.token_expires_ms else {
            continue;
        };
        let left = expires - now;
        if left > TOKEN_WINDOW_MS {
            continue;
        }
        flags.push(flag(
            FlagKind::Token,
            &w.worker,
            FlagTo::Workers,
            if left <= 0.0 {
                format!("The token of {} has expired", w.worker)
            } else {
                format!("The token of {} expires in {}", w.worker, dur(left))
            },
        ));
    }
    let total = src.sources.len();
    let quiet = (flags.is_empty() && total > 0).then(|| {
        if reported == total {
            if lag_checked == total {
                "All sources synced".to_string()
            } else {
                "All sources report a sync time. Lag is not reported for every source.".to_string()
            }
        } else if reported == 0 {
            format!(
                "{total} {}, no sync reported yet",
                if total == 1 { "source" } else { "sources" }
            )
        } else {
            format!("{reported} of {total} sources report sync times.")
        }
    });
    SystemHealth {
        flags,
        reported,
        total,
        quiet,
        all_reported: reported == total && total > 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{SourceCount, SourceSync, Stalled};

    const M: f64 = 60_000.0;
    const NOW: f64 = 100.0 * 60.0 * M;

    fn src(source: &str, sync: Option<SourceSync>) -> SourceCount {
        SourceCount {
            source: source.into(),
            open: 1,
            arrived: 0,
            sync,
        }
    }

    fn sync(last: Option<f64>, poll: Option<f64>, lag: Option<f64>) -> Option<SourceSync> {
        Some(SourceSync {
            last_ms: last,
            poll_ms: poll,
            lag_ms: lag,
        })
    }

    fn w(worker: &str, token: Option<f64>) -> WorkerRow {
        WorkerRow {
            worker: worker.into(),
            supervisor: "s".into(),
            token_expires_ms: token,
            ..Default::default()
        }
    }

    #[test]
    fn flags_stale_never_lagging_unreadable_and_expiring() {
        let sources = Sources {
            sources: vec![
                src(
                    "github:fresh",
                    sync(Some(NOW - 2.0 * M), Some(5.0 * M), None),
                ),
                src(
                    "github:stale",
                    sync(Some(NOW - 20.0 * M), Some(5.0 * M), None),
                ),
                src("gitlab:new", sync(None, None, None)),
                src("jira:slow", sync(Some(NOW - M), None, Some(9.0 * M))),
                src("ado:unreported", None),
            ],
            stalled: vec![Stalled {
                source: "github:fresh".into(),
                repo: "o/gone".into(),
                status: 404,
            }],
        };
        let mut stopped = w("stopped", Some(NOW + M));
        stopped.stopped_ms = Some(1.0);
        let workers = [
            w("soon", Some(NOW + M)),
            w("later", Some(NOW + 10.0 * M)),
            w("gone", Some(NOW - M)),
            w("unknown", None),
            stopped,
        ];
        let h = system_health(&sources, &workers, NOW);
        assert_eq!(
            h.flags
                .iter()
                .map(|f| (f.kind, f.subject.as_str(), f.to))
                .collect::<Vec<_>>(),
            [
                (FlagKind::Stale, "github:stale", FlagTo::Sources),
                (FlagKind::Never, "gitlab:new", FlagTo::Sources),
                (FlagKind::Lag, "jira:slow", FlagTo::Sources),
                (FlagKind::Unreadable, "github:fresh", FlagTo::Sources),
                (FlagKind::Token, "soon", FlagTo::Workers),
                (FlagKind::Token, "gone", FlagTo::Workers),
            ]
        );
        assert_eq!(h.reported, 4);
        assert_eq!(h.quiet, None);
        assert_eq!(
            h.flags[0].text,
            "github:stale last synced 20m ago, over 3 polls of 5m"
        );
        assert_eq!(h.flags[4].text, "The token of soon expires in 1m");
        assert_eq!(h.flags[5].text, "The token of gone has expired");
    }

    #[test]
    fn a_healthy_system_is_one_quiet_line_and_a_partial_one_does_not_claim_synced() {
        let none = Sources::default();
        let full = |s: &str| src(s, sync(Some(NOW - M), None, Some(1000.0)));
        let one = |v: Vec<SourceCount>| Sources {
            sources: v,
            stalled: vec![],
        };
        let healthy = system_health(&one(vec![full("github:a")]), &[], NOW);
        assert!(healthy.flags.is_empty());
        assert_eq!(healthy.quiet.as_deref(), Some("All sources synced"));
        assert!(healthy.all_reported);
        let partial = system_health(
            &one(vec![full("github:a"), src("github:b", None)]),
            &[],
            NOW,
        );
        assert_eq!(
            partial.quiet.as_deref(),
            Some("1 of 2 sources report sync times.")
        );
        assert!(!partial.all_reported);
        let mute = system_health(&one(vec![src("github:a", None)]), &[], NOW);
        assert_eq!(
            mute.quiet.as_deref(),
            Some("1 source, no sync reported yet")
        );
        let nolag = system_health(
            &one(vec![src("github:a", sync(Some(NOW - M), None, None))]),
            &[],
            NOW,
        );
        assert_eq!(
            nolag.quiet.as_deref(),
            Some("All sources report a sync time. Lag is not reported for every source.")
        );
        assert_eq!(system_health(&none, &[], NOW).quiet, None);
        let edge = system_health(
            &one(vec![
                src("github:a", sync(Some(NOW - 15.0 * M), None, None)),
                src("github:b", sync(Some(NOW - 16.0 * M), None, None)),
            ]),
            &[],
            NOW,
        );
        assert_eq!(
            edge.flags
                .iter()
                .map(|f| f.subject.as_str())
                .collect::<Vec<_>>(),
            ["github:b"],
            "exactly three polls is not yet stale"
        );
    }

    #[test]
    fn a_finished_or_stopped_worker_has_no_token_to_flag() {
        let mut done = w("done", Some(NOW - 1.0));
        done.stopped_ms = Some(5.0);
        done.finished = true;
        let mut finishing = w("finishing", Some(NOW - 1.0));
        finishing.finished = true;
        let h = system_health(
            &Sources::default(),
            &[w("live", Some(NOW - 1.0)), done, finishing],
            NOW,
        );
        assert_eq!(
            h.flags
                .iter()
                .map(|f| f.subject.as_str())
                .collect::<Vec<_>>(),
            ["live"]
        );
    }
}
