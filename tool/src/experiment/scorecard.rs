//! `work scorecard`: the factory scorecard for a window, as JSON, Markdown or CSV. It only
//! reads `work.events` and folds it with the dashboard's own fold. See
//! docs/flow-metrics.md#scorecard.

use anyhow::{Result, bail, ensure};
use clap::{Args, ValueEnum};
use kbl_core::work::{ReadError, read};
use kbl_wasm::Folder;
use serde_json::{Value, json};

use crate::felix::{Session, Target};

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Format {
    Json,
    Markdown,
    Csv,
}

#[derive(Args)]
pub(crate) struct ScorecardArgs {
    /// Window length in days, 1 to 90.
    #[arg(long, default_value_t = 14)]
    days: u32,
    /// End of the window in epoch milliseconds. Default: now, or with `--at` the time of the
    /// last record read.
    #[arg(long)]
    to_ms: Option<u64>,
    /// Fold only the records up to and including this offset.
    #[arg(long)]
    at: Option<u64>,
    #[arg(long, value_enum, default_value = "json")]
    format: Format,
}

pub(crate) async fn scorecard(target: Target, args: ScorecardArgs) -> Result<()> {
    let broker = Session::sign_in(target).await?.broker().await?;
    let records = broker.read_all(kbl_core::work::WORK_EVENTS).await?;
    let out = export(&records, args.days, args.to_ms, args.at, crate::now_ms())?;
    match args.format {
        Format::Json => println!("{}", serde_json::to_string_pretty(&out)?),
        Format::Markdown => print!("{}", markdown(&out)),
        Format::Csv => print!("{}", csv(&out)),
    }
    Ok(())
}

/// The export over `records`: the scorecard with what it was computed from.
pub(crate) fn export(
    records: &[(u64, Vec<u8>)],
    days: u32,
    to_ms: Option<u64>,
    at: Option<u64>,
    now_ms: u64,
) -> Result<Value> {
    ensure!((1..=90).contains(&days), "--days is 1 to 90");
    let at_given = at.is_some();
    let last = records.last().map(|(o, _)| *o);
    if let Some(at) = at {
        ensure!(
            last.is_some_and(|l| at <= l),
            "--at {at} is past the end of work.events"
        );
    }
    let records: Vec<_> = records
        .iter()
        .filter(|(o, _)| at.is_none_or(|a| *o <= a))
        .cloned()
        .collect();
    let at = records.last().map_or(0, |(o, _)| *o);
    let mut fold = Folder::new();
    for (offset, payload) in &records {
        fold.apply(*offset as f64, payload);
    }
    if fold.newer() > 0 {
        bail!("work.events holds a record newer than this build reads; update kbl-tool");
    }
    let newest = records.iter().rev().find_map(|(_, p)| match read(p) {
        Ok(rec) => Some(rec.at_ms),
        Err(ReadError::Newer { .. } | ReadError::Malformed(_)) => None,
    });
    let end = to_ms.unwrap_or_else(|| match newest {
        Some(t) if at_given => t,
        _ => now_ms,
    });
    let card: Value = serde_json::from_str(&fold.scorecard_json(end as f64, days))?;
    if to_ms.is_some() && card["clock_behind"] == true {
        bail!("work.events has records after --to-ms; name the last offset of that time with --at");
    }
    let end = card["to_ms"].as_u64().unwrap_or(end);
    let (_, digest) = crate::backup::canonical(&crate::fold_log(&records)?)?;
    Ok(json!({
        "build": env!("CARGO_PKG_VERSION"),
        "at": at,
        "digest": digest,
        "command": format!("kbl-tool work scorecard --days {days} --to-ms {end} --at {at}"),
        "scorecard": card,
    }))
}

/// The columns of the Markdown and CSV tables: a heading and the figure's place in a cell.
const COLUMNS: [(&str, &str); 24] = [
    ("merged", "/merged"),
    ("per_day", "/per_day/value"),
    ("per_day_lo", "/per_day/lo"),
    ("per_day_hi", "/per_day/hi"),
    ("touches", "/touches"),
    ("touches_per_fix", "/touches_per_fix/value"),
    ("touches_per_fix_lo", "/touches_per_fix/lo"),
    ("touches_per_fix_hi", "/touches_per_fix/hi"),
    ("wait_p50_ms", "/wait_p50_ms"),
    ("wait_p85_ms", "/wait_p85_ms"),
    ("escaped", "/escaped"),
    ("escaped_share", "/escaped_share/value"),
    ("escaped_share_lo", "/escaped_share/lo"),
    ("escaped_share_hi", "/escaped_share/hi"),
    ("inside_14_days", "/inside_14_days"),
    ("cost_micros", "/cost_micros"),
    ("cost_is_a_floor", "/cost_is_a_floor"),
    ("cost_median_micros", "/cost_median_micros"),
    ("cost_p85_micros", "/cost_p85_micros"),
    ("cost_mean_micros", "/cost_mean_micros/value"),
    ("cost_mean_lo", "/cost_mean_micros/lo"),
    ("cost_mean_hi", "/cost_mean_micros/hi"),
    ("also_under_another_model", "/also_under_another"),
    ("min_merged", "/min_merged"),
];

/// Every group as `(group, name, cells)`; an absent or withheld figure is an empty cell.
fn rows(out: &Value) -> Vec<(&'static str, String, Vec<String>)> {
    let card = &out["scorecard"];
    let cells = |c: &Value| {
        COLUMNS
            .iter()
            .map(|(name, at)| {
                let v = if *name == "min_merged" {
                    Some(&card["min_merged"])
                } else {
                    c.pointer(at)
                };
                v.filter(|v| !v.is_null())
                    .map_or_else(String::new, Value::to_string)
            })
            .collect()
    };
    let mut rows = vec![("all", "all".to_owned(), cells(&card["overall"]))];
    for (group, list) in [("lane", "by_lane"), ("model", "by_model")] {
        for c in card[list].as_array().into_iter().flatten() {
            let name = c[group].as_str().unwrap_or_default().to_owned();
            rows.push((group, name, cells(c)));
        }
    }
    rows
}

/// The window and provenance, as `(name, value)`.
fn head(out: &Value) -> Vec<(&'static str, String)> {
    let text = |v: &Value| match v {
        Value::String(t) => t.clone(),
        other => other.to_string(),
    };
    vec![
        ("days", text(&out["scorecard"]["days"])),
        ("from_ms", text(&out["scorecard"]["from_ms"])),
        ("to_ms", text(&out["scorecard"]["to_ms"])),
        ("at", text(&out["at"])),
        ("digest", text(&out["digest"])),
        ("build", text(&out["build"])),
    ]
}

/// A CSV field. A model's name is what a worker reported, so one a spreadsheet would read as
/// a formula is prefixed with a quote.
fn field(s: &str) -> String {
    let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{s}")
    } else {
        s.to_owned()
    };
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

fn csv(out: &Value) -> String {
    let head = head(out);
    let mut names: Vec<&str> = head.iter().map(|(n, _)| *n).collect();
    names.extend(["group", "name"]);
    names.extend(COLUMNS.iter().map(|(n, _)| *n));
    let mut s = names.join(",") + "\n";
    for (group, name, cells) in rows(out) {
        let line: Vec<String> = head
            .iter()
            .map(|(_, v)| field(v))
            .chain([group.to_owned(), field(&name)])
            .chain(cells)
            .collect();
        s.push_str(&line.join(","));
        s.push('\n');
    }
    s
}

/// One table with a row per figure and a column per group.
fn markdown(out: &Value) -> String {
    let safe = |s: &str| {
        s.replace(['\n', '\r'], " ")
            .replace('\\', "\\\\")
            .replace('|', "\\|")
            .replace('<', "&lt;")
    };
    let mut s = String::from("# Factory scorecard\n\n");
    for (name, value) in head(out) {
        s.push_str(&format!("- {name}: {value}\n"));
    }
    let rows = rows(out);
    s.push_str("\n| figure |");
    for (group, name, _) in &rows {
        if *group == "all" {
            s.push_str(" all |");
        } else {
            s.push_str(&format!(" {group} {} |", safe(name)));
        }
    }
    s.push_str("\n| --- |");
    s.push_str(&" ---: |".repeat(rows.len()));
    s.push('\n');
    for (i, (column, _)) in COLUMNS.iter().enumerate() {
        s.push_str(&format!("| {column} |"));
        for (_, _, cells) in &rows {
            let v = &cells[i];
            s.push_str(&format!(" {} |", if v.is_empty() { "-" } else { v }));
        }
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod tests;
