//! `work replay`: what a repo's past would have looked like under a candidate
//! policy, before a person sets it (docs/work-tracker.md#replaying-a-policy).
//!
//! It reads `work.events`, from Felix or from a backup file with no network,
//! folds it once as it is and once with the candidate in force, and prints
//! the difference. It writes nothing to Felix or the tracker. It replays lane
//! rules or review checks; a candidate file takes the body of
//! `POST /v1/work/lanes` or `POST /v1/work/review-checks`, and one the fold
//! would refuse is refused here with the fold's reason.

use std::path::PathBuf;

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, ValueEnum};
use kbl_core::replay::{
    CheckReplay, LaneReplay, checks_candidate, lane_candidate, last_merges_from, replay_checks,
    replay_lanes,
};
use kbl_core::work::{Lane, LaneRule, ReadError, ReviewCheck, Target, WorkLogged, read};
use serde::Deserialize;

use crate::felix::{Session, Target as FelixTarget};

const DAY_MS: u64 = 24 * 3_600_000;

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Format {
    Json,
    Markdown,
}

#[derive(Args)]
#[command(group(clap::ArgGroup::new("candidate").required(true).args(["lanes", "review_checks"])))]
pub(crate) struct ReplayArgs {
    /// The repo, as `source:owner/name`, such as `github:GetFelix/KBL`.
    #[arg(long)]
    repo: String,
    /// Candidate lane rules: a JSON file with the body of `POST /v1/work/lanes`.
    #[arg(long)]
    lanes: Option<PathBuf>,
    /// Candidate review checks: a JSON file with the body of
    /// `POST /v1/work/review-checks`.
    #[arg(long)]
    review_checks: Option<PathBuf>,
    /// The window: merges in the last this many days, 1 to 366.
    #[arg(long, default_value_t = 90, conflicts_with = "last")]
    days: u64,
    /// The window: the repo's last this many merged roots, 1 to 2000.
    #[arg(long)]
    last: Option<usize>,
    /// End of the window in epoch milliseconds. Default: now.
    #[arg(long)]
    to_ms: Option<u64>,
    /// Read the log from a `work export` backup file instead of Felix.
    #[arg(long)]
    backup: Option<PathBuf>,
    /// Also print the repo's gate for a lane-based merge under the candidate.
    #[arg(long)]
    gate: bool,
    #[arg(long, value_enum, default_value = "markdown")]
    format: Format,
}

/// The body of `POST /v1/work/lanes`. `source` and `repo` may be left out;
/// when given they must name the replayed repo.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LanesFile {
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    rules: Vec<LaneRule>,
    #[serde(default)]
    default: Option<Lane>,
}

/// The body of `POST /v1/work/review-checks`, `source` and `repo` optional.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChecksFile {
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    checks: Vec<ReviewCheck>,
}

fn reason(why: kbl_core::work_fold::Reject) -> String {
    serde_json::to_value(why)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("{why:?}"))
}

fn same_repo(source: Option<&String>, repo: Option<&String>, target: &Target) -> Result<()> {
    if let Some(s) = source {
        ensure!(
            *s == target.source,
            "the file is for source {s}, not {}",
            target.source
        );
    }
    if let Some(r) = repo {
        ensure!(
            *r == target.repo,
            "the file is for {r}, not {}",
            target.repo
        );
    }
    Ok(())
}

/// The candidate checks from their file, checked as the fold checks a
/// `review_checks_set`.
pub(crate) fn read_checks(text: &str, target: &Target) -> Result<Vec<ReviewCheck>> {
    let file: ChecksFile = serde_json::from_str(text)
        .context("the checks file is not a POST /v1/work/review-checks body")?;
    same_repo(file.source.as_ref(), file.repo.as_ref(), target)?;
    checks_candidate(target, &file.checks)
        .map_err(|why| anyhow::anyhow!("the tracker would refuse these checks: {}", reason(why)))
}

fn parse_repo(s: &str) -> Result<Target> {
    let (source, repo) = s
        .split_once(':')
        .context("--repo is source:owner/name, such as github:GetFelix/KBL")?;
    ensure!(
        !source.is_empty() && repo.contains('/'),
        "--repo is source:owner/name, such as github:GetFelix/KBL"
    );
    Ok(Target {
        source: source.to_owned(),
        repo: repo.to_owned(),
    })
}

/// The log's records decoded, offsets kept. A record of a newer format stops
/// the replay; a payload that is not a record is skipped, as the fold does.
pub(crate) fn decode(records: &[(u64, Vec<u8>)]) -> Result<Vec<(u64, WorkLogged)>> {
    let mut out = Vec::with_capacity(records.len());
    for (offset, payload) in records {
        match read(payload) {
            Ok(rec) => out.push((*offset, rec)),
            Err(ReadError::Newer { v }) => {
                bail!("work.events has a format {v} record at offset {offset}; update kbl-tool")
            }
            Err(ReadError::Malformed(_)) => {}
        }
    }
    Ok(out)
}

/// The candidate from its file, checked as the fold checks a `lanes_set`.
pub(crate) fn read_lanes(text: &str, target: &Target) -> Result<kbl_core::work_fold::LaneRules> {
    let file: LanesFile =
        serde_json::from_str(text).context("the lanes file is not a POST /v1/work/lanes body")?;
    same_repo(file.source.as_ref(), file.repo.as_ref(), target)?;
    lane_candidate(target, &file.rules, file.default)
        .map_err(|why| anyhow::anyhow!("the tracker would refuse these rules: {}", reason(why)))
}

pub(crate) async fn replay(target: FelixTarget, args: ReplayArgs) -> Result<()> {
    ensure!((1..=366).contains(&args.days), "--days is 1 to 366");
    if let Some(n) = args.last {
        ensure!((1..=2000).contains(&n), "--last is 1 to 2000");
    }
    let repo = parse_repo(&args.repo)?;
    let read_file =
        |p: &PathBuf| std::fs::read_to_string(p).with_context(|| format!("read {}", p.display()));
    // Checked before the log is read, so a bad file costs no sign-in.
    let candidate = match (&args.lanes, &args.review_checks) {
        (Some(p), _) => Candidate::Lanes(read_lanes(&read_file(p)?, &repo)?),
        (None, Some(p)) => Candidate::Checks(read_checks(&read_file(p)?, &repo)?),
        (None, None) => bail!("give --lanes or --review-checks"),
    };
    let records = match &args.backup {
        Some(path) => crate::backup::work_records(path)?,
        None => {
            let broker = Session::sign_in(target).await?.broker().await?;
            broker.read_all(kbl_core::work::WORK_EVENTS).await?
        }
    };
    let log = decode(&records)?;
    let to_ms = args.to_ms.unwrap_or_else(crate::now_ms).saturating_add(1);
    let from_ms = match args.last {
        Some(n) => last_merges_from(&log, &repo, n).unwrap_or(to_ms),
        None => to_ms.saturating_sub(args.days.saturating_mul(DAY_MS)),
    };
    match candidate {
        Candidate::Lanes(rules) => {
            let r = replay_lanes(&log, rules, from_ms, to_ms);
            match args.format {
                Format::Json => println!("{}", serde_json::to_string_pretty(&r)?),
                Format::Markdown => print!("{}", markdown(&r, args.gate)),
            }
        }
        Candidate::Checks(checks) => {
            let r = replay_checks(&log, &repo, &checks, from_ms, to_ms);
            match args.format {
                Format::Json => println!("{}", serde_json::to_string_pretty(&r)?),
                Format::Markdown => print!("{}", checks_markdown(&r)),
            }
        }
    }
    Ok(())
}

enum Candidate {
    Lanes(kbl_core::work_fold::LaneRules),
    Checks(Vec<ReviewCheck>),
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// A check replay as a report a person reads.
pub(crate) fn checks_markdown(r: &CheckReplay) -> String {
    let mut out = format!(
        "# Review check replay for {}:{}\n\n{} had changes recorded from {} to {}.\n\n",
        r.target.source,
        r.target.repo,
        plural(r.requests as usize, "request", "requests"),
        day(r.from_ms),
        day(r.to_ms.saturating_sub(1))
    );
    if r.checks.is_empty() {
        out.push_str("The candidate would have reviewed the same requests by the same checks.\n");
        return out;
    }
    for c in &r.checks {
        out.push_str(&format!("## {}\n\n", c.name));
        if c.added_count > 0 {
            out.push_str(&format!(
                "Would have reviewed {} more:\n\n",
                plural(c.added_count, "request", "requests")
            ));
            for q in &c.added {
                out.push_str(&format!("- {} {} ({})\n", q.root, q.title, q.pr));
            }
            out.push('\n');
        }
        if c.dropped_count > 0 {
            out.push_str(&format!(
                "Would not have reviewed {} it did, losing {}:\n\n",
                plural(c.dropped_count, "request", "requests"),
                plural(c.dropped_fixes, "fix finding", "fix findings")
            ));
            for q in &c.dropped {
                let fixes: Vec<String> = q.fixes.iter().map(ToString::to_string).collect();
                let raised = if fixes.is_empty() {
                    String::new()
                } else {
                    format!(": raised {}", fixes.join(", "))
                };
                out.push_str(&format!("- {} {} ({}){raised}\n", q.root, q.title, q.pr));
            }
            out.push('\n');
        }
    }
    out
}

fn lane(l: Lane) -> &'static str {
    match l {
        Lane::Low => "low",
        Lane::Medium => "medium",
        Lane::High => "high",
    }
}

fn day(ms: u64) -> String {
    // Days since the epoch, as a date, without a time-zone library.
    let days = (ms / DAY_MS) as i64;
    let (y, m, d) = civil(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Howard Hinnant's days-to-civil.
fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The replay as a report a person reads.
pub(crate) fn markdown(r: &LaneReplay, gate: bool) -> String {
    let mut out = String::new();
    let w = |out: &mut String, s: String| {
        out.push_str(&s);
        out.push('\n');
    };
    w(
        &mut out,
        format!(
            "# Lane replay for {}:{}\n\n{} merged roots from {} to {}.\n",
            r.target.source,
            r.target.repo,
            r.merged,
            day(r.from_ms),
            day(r.to_ms.saturating_sub(1))
        ),
    );
    w(
        &mut out,
        "| | Would auto-merge | Reverted | Rolled back | Disagreed |".into(),
    );
    w(&mut out, "| --- | ---: | ---: | ---: | ---: |".into());
    for (name, c) in [
        ("Rules in force", r.would_merge_now),
        ("Candidate", r.would_merge_candidate),
    ] {
        w(
            &mut out,
            format!(
                "| {name} | {} | {} | {} | {} |",
                c.merged, c.reverted, c.rolled_back, c.disagreed
            ),
        );
    }
    w(&mut out, String::new());
    if let Some(at) = r.first_auto_merge_ms {
        w(
            &mut out,
            format!(
                "Auto-merge acted from {} on: from then the log shows what merged, and the candidate's counts say only which of those it would have taken.\n",
                day(at)
            ),
        );
    }
    w(
        &mut out,
        format!(
            "## Merged roots whose lane changes ({})\n",
            r.changed_merged_count
        ),
    );
    if r.changed_merged.is_empty() {
        w(&mut out, "None.\n".into());
    } else {
        w(
            &mut out,
            "| Item | Request | Merged | Now | Candidate |".into(),
        );
        w(&mut out, "| --- | --- | --- | --- | --- |".into());
        for c in &r.changed_merged {
            w(
                &mut out,
                format!(
                    "| {} {} | {} | {} | {}{} | {}{} |",
                    c.item,
                    c.title.replace('|', "\\|"),
                    c.pr,
                    c.merged_ms.map(day).unwrap_or_default(),
                    lane(c.now.lane),
                    if c.now.would_merge {
                        ", would merge"
                    } else {
                        ""
                    },
                    lane(c.candidate.lane),
                    if c.candidate.would_merge {
                        ", would merge"
                    } else {
                        ""
                    },
                ),
            );
        }
        if r.changed_merged_count > r.changed_merged.len() {
            w(
                &mut out,
                format!(
                    "\n{} more not listed.",
                    r.changed_merged_count - r.changed_merged.len()
                ),
            );
        }
        w(&mut out, String::new());
    }
    w(
        &mut out,
        format!(
            "## Open roots whose lane changes ({})\n",
            r.changed_open_count
        ),
    );
    if r.changed_open.is_empty() {
        w(&mut out, "None.\n".into());
    } else {
        for c in &r.changed_open {
            w(
                &mut out,
                format!(
                    "- {} {} ({}): {} now, {} under the candidate{}",
                    c.item,
                    c.title,
                    c.pr,
                    lane(c.now.lane),
                    lane(c.candidate.lane),
                    if c.candidate.would_merge {
                        ", and it would merge"
                    } else {
                        ""
                    }
                ),
            );
        }
        w(&mut out, String::new());
    }
    if gate {
        let g = &r.gate_candidate;
        w(
            &mut out,
            "## Gate for auto-merge under the candidate\n".into(),
        );
        w(
            &mut out,
            format!(
                "{} shadow low-lane merges, {} disagreed, {} needed: {}.\n",
                g.shadow,
                g.disagreed,
                g.needed,
                if g.open { "open" } else { "closed" }
            ),
        );
    }
    if r.refused.now != r.refused.candidate {
        w(
            &mut out,
            format!(
                "The log refuses {} records as it is and {} under the candidate: a record that depends on the lanes, such as an auto-merge, was judged differently.",
                r.refused.now, r.refused.candidate
            ),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lanes_file_is_checked_as_the_route_checks_it() {
        let felix = parse_repo("github:GetFelix/felix").unwrap();
        let ok = read_lanes(
            r#"{"rules": [{"paths": ["docs/"], "lane": "low"}], "default": "high"}"#,
            &felix,
        )
        .unwrap();
        assert_eq!(ok.rules[0].lane, Lane::Low);
        // Named for another repo, empty, or a rule with nothing to match.
        assert!(
            read_lanes(
                r#"{"repo": "o/r", "rules": [{"paths": ["docs/"], "lane": "low"}]}"#,
                &felix
            )
            .is_err()
        );
        let e = read_lanes(r#"{"rules": [{"lane": "low"}]}"#, &felix).unwrap_err();
        assert!(e.to_string().contains("bad_lane"), "{e}");
        assert!(read_lanes(r#"{"rules": []}"#, &felix).is_err());
        assert!(read_lanes(r#"{"rulez": []}"#, &felix).is_err());
        assert!(parse_repo("GetFelix/felix").is_err());
    }

    #[test]
    fn a_checks_file_is_checked_as_the_route_checks_it() {
        let felix = parse_repo("github:GetFelix/felix").unwrap();
        let ok = read_checks(
            r#"{"checks": [{"name": "migrations", "paths": ["./db/migrations/"], "text": "Rollback safe?"}]}"#,
            &felix,
        )
        .unwrap();
        assert_eq!(ok[0].paths, ["db/migrations/"]);
        let e = read_checks(
            r#"{"checks": [{"name": "migrations", "paths": [], "text": "x"}]}"#,
            &felix,
        )
        .unwrap_err();
        assert!(e.to_string().contains("bad_review_check"), "{e}");
        assert!(read_checks(r#"{"source": "gitlab", "checks": []}"#, &felix).is_err());
    }

    #[test]
    fn dates_print_as_days() {
        assert_eq!(day(0), "1970-01-01");
        assert_eq!(day(1_766_102_400_000), "2025-12-19");
    }

    #[test]
    fn a_check_report_names_what_a_dropped_check_found() {
        use kbl_core::names::ItemId;
        use kbl_core::replay::{CheckChange, CheckRequest};
        let id = |s: &str| ItemId::new(s.to_owned()).unwrap();
        let r = CheckReplay {
            target: parse_repo("github:GetFelix/felix").unwrap(),
            from_ms: 0,
            to_ms: 1,
            requests: 3,
            checks: vec![CheckChange {
                name: "migrations".into(),
                added: vec![],
                added_count: 0,
                dropped: vec![CheckRequest {
                    root: id("r1"),
                    title: "Add index".into(),
                    pr: "GetFelix/felix#4".into(),
                    fixes: vec![id("f1")],
                }],
                dropped_count: 1,
                dropped_fixes: 1,
            }],
        };
        let text = checks_markdown(&r);
        assert!(text.contains("3 requests had changes recorded"), "{text}");
        assert!(text.contains("Would not have reviewed 1 request it did, losing 1 fix finding:"));
        assert!(text.contains("- r1 Add index (GetFelix/felix#4): raised f1"));
    }
}
