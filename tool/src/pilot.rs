//! `work pilot`: the criteria of docs/design/kbl-builds-kbl.md section 9 over a pilot
//! window, per project, as raw counts beside percentages. A criterion with no
//! observations, or too few, says untested and what it needs; zero observations are
//! never a pass.
//!
//! Some criteria are in the log: claims against each worker's binding, questions and
//! their answers, merged pull requests, which projects ran. The rest are a person's
//! observations (the onboarding clock, the comprehension exercise, out-of-band
//! prompts and answers, restarts, the repo's own merged pull requests), read from
//! `--observations`. Each row says which it came from.
//!
//! It only reads `work.events` and folds it with the core's fold. It writes nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, ValueEnum};
use kbl_core::work::{CloseWhy, WorkRecord};
use kbl_core::work_fold::{Project, State};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::felix::{Session, Target};

/// Fewer observations than this make a share untested: one routine root in two is not a rate.
pub(crate) const MIN_SHARE: u64 = 5;
const DAY_MS: u64 = 24 * 3_600_000;
const UNASSIGNED: &str = "unassigned";

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Format {
    Json,
    Markdown,
}

#[derive(Args)]
pub(crate) struct PilotArgs {
    /// Window length in days, 1 to 90, ending at `--to-ms`. The design's window is two weeks.
    #[arg(long, default_value_t = 14)]
    days: u32,
    /// End of the window in epoch milliseconds. Default: now.
    #[arg(long)]
    to_ms: Option<u64>,
    /// A JSON file of what a person observed in the window; see docs/pilot.md.
    #[arg(long)]
    observations: Option<PathBuf>,
    /// The repository whose development is measured for "managed through KBL".
    #[arg(long, default_value = "GetFelix/KBL")]
    kbl_repo: String,
    #[arg(long, value_enum, default_value = "markdown")]
    format: Format,
}

/// What a person measured in the window. Every field is optional: one left out leaves its criterion untested.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Observed {
    /// Minutes from choosing Add project to the first confirmed claim, one per repository added.
    #[serde(default)]
    pub(crate) onboarding_minutes: Vec<f64>,
    /// Seconds for someone who did not start the pool to say why a worker is idle.
    #[serde(default)]
    pub(crate) idle_reason_seconds: Vec<f64>,
    /// Seconds for the same person to say the active project, what is blocked and the next action.
    #[serde(default)]
    pub(crate) status_seconds: Vec<f64>,
    /// The first misleading label or missing link each exercise found.
    #[serde(default)]
    pub(crate) first_misleading: Vec<String>,
    /// Routine roots attempted, and those that needed an instruction outside KBL to start, redirect or resume.
    pub(crate) routine_roots: Option<u64>,
    pub(crate) routine_roots_prompted: Option<u64>,
    /// Agent questions answered outside the inbox (a chat, a terminal).
    pub(crate) answers_out_of_band: Option<u64>,
    /// Normal restarts and upgrades in the window, and the claims, questions or proposals any of them lost.
    pub(crate) restarts: Option<u64>,
    pub(crate) work_lost_in_restarts: Option<u64>,
    /// Every merged development pull request of `--kbl-repo` in the window, exclusions agreed before the pilot taken out.
    pub(crate) kbl_merged_prs: Option<u64>,
}

pub(crate) async fn pilot(target: Target, args: PilotArgs) -> Result<()> {
    ensure!((1..=90).contains(&args.days), "--days is 1 to 90");
    let observed = match &args.observations {
        Some(p) => serde_json::from_slice(
            &std::fs::read(p).with_context(|| format!("reading {}", p.display()))?,
        )
        .with_context(|| {
            format!(
                "{} is not the observations file docs/pilot.md describes",
                p.display()
            )
        })?,
        None => Observed::default(),
    };
    let broker = Session::sign_in(target).await?.broker().await?;
    let records = broker.read_all(kbl_core::work::WORK_EVENTS).await?;
    let to_ms = args.to_ms.unwrap_or_else(crate::now_ms);
    let from_ms = to_ms.saturating_sub(u64::from(args.days) * DAY_MS);
    let out = report(&records, from_ms, to_ms, &args.kbl_repo, &observed)?;
    match args.format {
        Format::Json => println!("{}", serde_json::to_string_pretty(&out)?),
        Format::Markdown => print!("{}", markdown(&out)),
    }
    Ok(())
}

/// Per project, what the log shows in the window.
#[derive(Default)]
struct Tally {
    /// Claims by a worker bound to a project, and those whose item is in another.
    bound_claims: u64,
    wrong_project: u64,
    /// Claims by a worker with no binding, which the binding check cannot judge.
    unbound_claims: u64,
    asked: u64,
    answered: u64,
    /// Asked, never answered, and no longer the item's open question: nobody can answer it now.
    ended_unanswered: u64,
    /// Still open at the window's end, with the oldest's age.
    open: u64,
    oldest_open_ms: u64,
    finished_attempts: u64,
    merged: u64,
    merged_prs: BTreeSet<String>,
}

/// The report over `records` for the window `[from_ms, to_ms)`.
pub(crate) fn report(
    records: &[(u64, Vec<u8>)],
    from_ms: u64,
    to_ms: u64,
    kbl_repo: &str,
    o: &Observed,
) -> Result<Value> {
    let mut state = State::default();
    let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
    // Questions asked in the window: offset to (project, item, asked at).
    let mut asked: BTreeMap<u64, (String, kbl_core::names::ItemId, u64)> = BTreeMap::new();
    let mut not_read = 0u64;
    let project = |s: &State, item: &kbl_core::names::ItemId| {
        s.project_of(item)
            .map_or_else(|| UNASSIGNED.to_owned(), |p| p.key)
    };
    for (offset, payload) in records {
        let rec = match kbl_core::work::read(payload) {
            Ok(r) => r,
            // Folding past a newer record would count a state its writer did not mean.
            Err(kbl_core::work::ReadError::Newer { .. }) => {
                bail!("work.events holds a record newer than this build reads; update kbl-tool")
            }
            Err(_) => {
                not_read += 1;
                continue;
            }
        };
        let before = state.rejections.len();
        state.apply(*offset, &rec);
        if state.rejections.len() != before || rec.at_ms < from_ms || rec.at_ms >= to_ms {
            continue;
        }
        match &rec.record {
            WorkRecord::Claimed { item, .. } => {
                let p = project(&state, item);
                let binding = state
                    .workers
                    .get(&rec.by)
                    .and_then(|w| w.project.as_ref())
                    .map(|t| Project::of(t).key);
                let t = tallies.entry(p.clone()).or_default();
                match binding {
                    Some(b) => {
                        t.bound_claims += 1;
                        if b != p {
                            t.wrong_project += 1;
                        }
                    }
                    None => t.unbound_claims += 1,
                }
            }
            WorkRecord::Question { item, .. } => {
                let p = project(&state, item);
                tallies.entry(p.clone()).or_default().asked += 1;
                asked.insert(*offset, (p, item.clone(), rec.at_ms));
            }
            WorkRecord::Answer { question, .. } => {
                if let Some((p, _, _)) = asked.remove(question) {
                    tallies.entry(p).or_default().answered += 1;
                }
            }
            WorkRecord::Done { item, .. } => {
                tallies
                    .entry(project(&state, item))
                    .or_default()
                    .finished_attempts += 1
            }
            WorkRecord::Closed {
                item,
                why: CloseWhy::Merged,
            } => {
                let pr = state.items.get(item).and_then(|i| i.pr.clone());
                let t = tallies.entry(project(&state, item)).or_default();
                t.merged += 1;
                t.merged_prs.extend(pr);
            }
            _ => {}
        }
    }
    for (offset, (p, item, at)) in asked {
        let t = tallies.entry(p).or_default();
        let open = state
            .items
            .get(&item)
            .is_some_and(|i| i.closed.is_none() && i.open_question == Some(offset));
        if open {
            t.open += 1;
            t.oldest_open_ms = t.oldest_open_ms.max(to_ms.saturating_sub(at));
        } else {
            t.ended_unanswered += 1;
        }
    }

    let sum = |f: fn(&Tally) -> u64| tallies.values().map(f).sum::<u64>();
    let per = |f: fn(&Tally) -> u64| -> Value {
        tallies
            .iter()
            .filter(|(_, t)| f(t) > 0)
            .map(|(k, t)| (k.clone(), json!(f(t))))
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    let kbl_key = Project::of(&kbl_core::work::Target {
        source: "github".into(),
        repo: kbl_repo.to_owned(),
    })
    .key;
    let ran: Vec<&String> = tallies
        .iter()
        .filter(|(k, t)| {
            *k != UNASSIGNED && t.bound_claims + t.unbound_claims > 0 && t.finished_attempts > 0
        })
        .map(|(k, _)| k)
        .collect();
    let kbl_linked = tallies
        .get(&kbl_key)
        .map_or(0, |t| t.merged_prs.len() as u64);

    let criteria = vec![
        timed(
            "onboarding",
            "Add a repository and start its first agent",
            "under 5 minutes after installation",
            &o.onboarding_minutes,
            5.0,
            "minutes",
            "time Add project to the first confirmed claim on a repository with a known eligible issue",
        ),
        {
            let (bound, wrong) = (sum(|t| t.bound_claims), sum(|t| t.wrong_project));
            let mut r = zero(
                "wrong_project",
                "Agent claims work from the wrong project",
                wrong,
                bound,
                "log",
                "claims by a bound worker",
            );
            r["by_project"] = json!({ "claims_checked": per(|t| t.bound_claims), "wrong_project": per(|t| t.wrong_project), "unbound_claims": per(|t| t.unbound_claims) });
            r["note"] = json!(format!(
                "{} claims by unbound workers are not checked.",
                sum(|t| t.unbound_claims)
            ));
            r
        },
        {
            let (a, lost) = (sum(|t| t.asked), sum(|t| t.ended_unanswered));
            let mut r = zero(
                "questions_lost",
                "Human questions lost or left invisible",
                lost,
                a,
                "log",
                "questions asked",
            );
            r["by_project"] = json!({ "asked": per(|t| t.asked), "answered": per(|t| t.answered), "ended_unanswered": per(|t| t.ended_unanswered), "open": per(|t| t.open) });
            r["note"] = json!(format!(
                "Ended unanswered: the attempt or item ended before anyone answered. {} still open; the oldest has waited {} hours, reported apart from lost ones. The inbox reads the same fold, so an open question in the log is one the inbox shows.",
                sum(|t| t.open),
                tallies
                    .values()
                    .map(|t| t.oldest_open_ms)
                    .max()
                    .unwrap_or(0)
                    / 3_600_000
            ));
            r
        },
        match (o.restarts, o.work_lost_in_restarts) {
            (Some(n), Some(lost)) if n > 0 => zero(
                "restart_loss",
                "Work lost during normal restarts or upgrades",
                lost,
                n,
                "observed",
                "restarts and upgrades",
            ),
            _ => untested(
                "restart_loss",
                "Work lost during normal restarts or upgrades",
                "zero",
                "count the restarts and upgrades, and what any of them lost; dev/check-restart.mjs is the drill",
            ),
        },
        timed(
            "idle_reason",
            "Identify why an agent is idle",
            "under 30 seconds",
            &o.idle_reason_seconds,
            30.0,
            "seconds",
            "the comprehension exercise: someone who did not start the pool, untimed help",
        ),
        {
            let in_kbl = sum(|t| t.answered);
            match o.answers_out_of_band {
                Some(out) => share(
                    "inbox_answers",
                    "Answer a routine agent question",
                    "directly from the inbox",
                    in_kbl,
                    in_kbl + out,
                    Goal::AtLeast(1000),
                    "log and observed",
                ),
                None => untested(
                    "inbox_answers",
                    "Answer a routine agent question",
                    "directly from the inbox",
                    &format!(
                        "count the questions answered outside the inbox; {in_kbl} were answered in KBL"
                    ),
                ),
            }
        },
        timed(
            "status",
            "Understand project status",
            "under 1 minute",
            &o.status_seconds,
            60.0,
            "seconds",
            "the comprehension exercise: the active project, what is blocked and the next action",
        ),
        match (o.routine_roots, o.routine_roots_prompted) {
            (Some(n), Some(p)) => share(
                "manual_prompting",
                "Routine work requiring manual agent prompting",
                "under 10%",
                p,
                n,
                Goal::Under(100),
                "observed",
            ),
            _ => untested(
                "manual_prompting",
                "Routine work requiring manual agent prompting",
                "under 10%",
                "count the routine roots attempted and those that needed an instruction outside KBL",
            ),
        },
        match o.kbl_merged_prs {
            Some(all) => {
                let mut r = share(
                    "kbl_adoption",
                    "KBL development managed through KBL",
                    "at least 80%",
                    kbl_linked.min(all),
                    all,
                    Goal::AtLeast(800),
                    "log and observed",
                );
                r["note"] = json!(format!(
                    "{kbl_linked} merged pull requests of {kbl_repo} were linked to a KBL attempt; the denominator is GitHub's count, not the KBL queue."
                ));
                r
            }
            None => untested(
                "kbl_adoption",
                "KBL development managed through KBL",
                "at least 80%",
                &format!(
                    "count the merged development pull requests of {kbl_repo} on GitHub; {kbl_linked} were linked to a KBL attempt"
                ),
            ),
        },
        {
            let n = ran.len() as u64;
            json!({
                "key": "concurrent_projects",
                "criterion": "Concurrent operation across repositories",
                "target": "at least two independent projects",
                "source": "log",
                "count": n,
                "status": if n >= 2 { "met" } else if n == 1 { "missed" } else { "untested" },
                "needs": if n == 0 { "a project with a claim and a finished attempt in the window" } else { "" },
                "projects": ran,
                "note": "A project counts when it had a claim and a finished attempt in the window.",
            })
        },
    ];
    Ok(json!({
        "from_ms": from_ms,
        "to_ms": to_ms,
        "records": records.len(),
        "records_not_read": not_read,
        "records_refused": state.rejections.len(),
        "criteria": criteria,
        "first_misleading": o.first_misleading,
    }))
}

fn untested(key: &str, criterion: &str, target: &str, needs: &str) -> Value {
    json!({ "key": key, "criterion": criterion, "target": target, "status": "untested", "needs": needs })
}

/// A criterion whose target is none at all: untested with nothing observed, else met only at zero.
fn zero(key: &str, criterion: &str, count: u64, of: u64, source: &str, of_what: &str) -> Value {
    if of == 0 {
        return untested(
            key,
            criterion,
            "zero",
            &format!("no {of_what} in the window"),
        );
    }
    json!({ "key": key, "criterion": criterion, "target": "zero", "source": source, "count": count, "of": of, "of_what": of_what, "status": if count == 0 { "met" } else { "missed" } })
}

/// A share's target, in permille.
#[derive(Clone, Copy)]
enum Goal {
    AtLeast(u64),
    Under(u64),
}

/// `count` of `of` against `goal`.
fn share(
    key: &str,
    criterion: &str,
    target: &str,
    count: u64,
    of: u64,
    goal: Goal,
    source: &str,
) -> Value {
    if of < MIN_SHARE {
        return untested(
            key,
            criterion,
            target,
            &format!("{count} of {of} is too few to judge; at least {MIN_SHARE} are needed"),
        );
    }
    let got = count * 1000 / of;
    let met = match goal {
        Goal::AtLeast(p) => got >= p,
        Goal::Under(p) => got < p,
    };
    json!({ "key": key, "criterion": criterion, "target": target, "source": source, "count": count, "of": of, "percent": (count as f64 * 1000.0 / of as f64).round() / 10.0, "status": if met { "met" } else { "missed" } })
}

/// A timed criterion: met when every timing is under the limit; the slowest is the number.
fn timed(
    key: &str,
    criterion: &str,
    target: &str,
    times: &[f64],
    under: f64,
    unit: &str,
    needs: &str,
) -> Value {
    if times.is_empty() {
        return untested(key, criterion, target, needs);
    }
    let slowest = times.iter().copied().fold(f64::MIN, f64::max);
    let within = times.iter().filter(|t| **t < under).count();
    json!({ "key": key, "criterion": criterion, "target": target, "source": "observed", "count": within, "of": times.len(), "slowest": slowest, "unit": unit, "status": if within == times.len() { "met" } else { "missed" } })
}

/// The criteria as a table for docs/usability-test.md: raw counts beside percentages.
pub(crate) fn markdown(out: &Value) -> String {
    let mut s = String::from("| Criterion | Target | Result | Status |\n|---|---|---|---|\n");
    for c in out["criteria"].as_array().into_iter().flatten() {
        let result = match c["status"].as_str() {
            Some("untested") => format!("Untested: {}", c["needs"].as_str().unwrap_or("")),
            _ if c["key"] == "concurrent_projects" => format!(
                "{} ({})",
                c["count"],
                c["projects"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            _ if c.get("slowest").is_some() => format!(
                "{} of {} under the target; slowest {} {}",
                c["count"],
                c["of"],
                c["slowest"],
                c["unit"].as_str().unwrap_or("")
            ),
            _ if c.get("percent").is_some() => {
                format!("{} of {} ({}%)", c["count"], c["of"], c["percent"])
            }
            _ => format!(
                "{} of {} {}",
                c["count"],
                c["of"],
                c["of_what"].as_str().unwrap_or("")
            ),
        };
        let status = match c["status"].as_str() {
            Some("met") => "Met",
            Some("missed") => "Missed",
            _ => "Untested",
        };
        s.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            c["criterion"].as_str().unwrap_or(""),
            c["target"].as_str().unwrap_or(""),
            result.replace('|', "\\|"),
            status
        ));
    }
    let misleading: Vec<&str> = out["first_misleading"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !misleading.is_empty() {
        s.push_str("\nFirst misleading label or missing link, per exercise:\n\n");
        for m in misleading {
            s.push_str(&format!("- {m}\n"));
        }
    }
    s
}

#[cfg(test)]
mod tests;
