//! Checks the tracker queues for this worker (#347): a dry run of a
//! source's saved or draft rules, asked for from the dashboard. They run
//! apart from the poll loop, one at a time, with `kbl-ingest check`'s code
//! behind its read-only transport, and the report goes back to the tracker.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::budget::Budget;
use crate::check::{Finding, Level, Report, report_of};
use crate::managed::{Managed, QueuedCheck};
use crate::tracker_api::Http;

/// The tracker refuses a report larger than 64 KiB; this leaves room.
const MAX_REPORT: usize = 60 * 1024;

/// Issues sampled per rule, for each of would import and over cap.
const SAMPLE: usize = 10;

/// Findings kept, and the longest message.
const MAX_FINDINGS: usize = 100;
const MAX_MESSAGE: usize = 500;

/// Runs each queued check as it comes, until the worker stops.
pub(crate) async fn task(managed: Arc<Managed>, tracker: Http, budget: Arc<Budget>) {
    loop {
        let queued = managed.check_queued.notified();
        while let Some(check) = managed.next_check() {
            let report = run(&managed, &budget, &check).await;
            match tracker.put_check(&check.id, &report).await {
                Ok((200, _)) => {}
                Ok((status, body)) => eprintln!(
                    "kbl-ingest: the tracker answered {status} to check {}'s report: {body}",
                    check.id
                ),
                Err(e) => eprintln!(
                    "kbl-ingest: could not send check {}'s report: {e:#}",
                    check.id
                ),
            }
        }
        queued.await;
    }
}

async fn run(managed: &Managed, budget: &Arc<Budget>, check: &QueuedCheck) -> Value {
    let report = match managed.check_config(&check.rules) {
        Ok(cfg) => {
            let parsed = Finding::new(
                Level::Ok,
                "config",
                format!("{} rule(s) for {}", cfg.rules.len(), check.source),
            );
            let start = Report {
                findings: vec![parsed],
                ..Report::default()
            };
            report_of(&cfg, budget, start).await
        }
        Err(e) => Report {
            findings: vec![Finding::new(Level::Error, "config", format!("{e:#}"))],
            ..Report::default()
        }
        .finish(),
    };
    let mut value = serde_json::to_value(&report).unwrap_or_else(|_| json!({ "ok": false }));
    value["source"] = json!(check.source);
    trim(value)
}

/// The report cut to fit the tracker's cap: a sample of each rule's issues
/// with their totals, and fewer, shorter findings. When that is still too
/// large the samples go, then all but the first findings.
pub(crate) fn trim(mut report: Value) -> Value {
    for rule in report["rules"].as_array_mut().into_iter().flatten() {
        for key in ["would_import", "over_cap"] {
            let all = rule[key].as_array().map_or(0, Vec::len);
            rule[format!("{key}_total")] = json!(all);
            if let Some(list) = rule[key].as_array_mut() {
                list.truncate(SAMPLE);
            }
        }
    }
    if let Some(findings) = report["findings"].as_array_mut() {
        findings.truncate(MAX_FINDINGS);
        for f in findings {
            if let Some(m) = f["message"].as_str()
                && m.len() > MAX_MESSAGE
            {
                let mut end = MAX_MESSAGE;
                while !m.is_char_boundary(end) {
                    end -= 1;
                }
                f["message"] = json!(format!("{}…", &m[..end]));
            }
        }
    }
    if size(&report) > MAX_REPORT {
        for rule in report["rules"].as_array_mut().into_iter().flatten() {
            rule["would_import"] = json!([]);
            rule["over_cap"] = json!([]);
        }
        report["trimmed"] = json!(true);
    }
    if size(&report) > MAX_REPORT {
        report["rules"] = json!([]);
        if let Some(findings) = report["findings"].as_array_mut() {
            findings.truncate(10);
        }
    }
    report
}

fn size(v: &Value) -> usize {
    serde_json::to_vec(v).map_or(usize::MAX, |b| b.len())
}

#[cfg(test)]
mod tests;
