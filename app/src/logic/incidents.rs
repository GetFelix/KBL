//! Incidents as the fold keeps them (format 60): each with its suspects, the merged roots
//! deployed to its environment just before it started, and what a person confirmed caused
//! it. The suspects are ordered by deploy time only: the page ranks nothing, and the cause
//! is a person's call.

use serde::Deserialize;
use serde_json::json;

use super::activity::{abs_time, since};
use super::features::Request;
use super::lanes::lane_name;

/// An incident older than this with no cause named waits in Needs you.
pub const WAIT_FOR_CAUSE_MS: f64 = 24.0 * 3_600_000.0;
/// Incidents the Metrics page lists, newest first.
pub const SHOWN: usize = 20;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Repo {
    pub source: String,
    pub repo: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Attribution {
    pub roots: Vec<String>,
    pub at_ms: f64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct SuspectRow {
    pub item: String,
    pub title: String,
    pub pr: Option<String>,
    pub lane: Option<String>,
    pub deployed_ms: f64,
    pub sha: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Suspects {
    pub window_hours: u32,
    pub roots: Vec<SuspectRow>,
    pub left_out: u32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct IncidentRow {
    pub source: String,
    pub id: String,
    pub env: String,
    pub repos: Vec<Repo>,
    pub started_ms: f64,
    pub resolved_ms: Option<f64>,
    pub url: Option<String>,
    pub title: Option<String>,
    pub attributed: Option<Attribution>,
    pub suspects: Suspects,
}

/// An incident's key as an item row carries it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct IncidentKey {
    pub source: String,
    pub id: String,
}

/// Newest first.
pub fn newest_first(list: &[IncidentRow]) -> Vec<IncidentRow> {
    let mut v = list.to_vec();
    v.sort_by(|a, b| {
        b.started_ms
            .total_cmp(&a.started_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
    v
}

/// The incidents that started over a day ago with no cause named, oldest first: Needs you.
pub fn waiting_for_cause(list: &[IncidentRow], now_ms: f64) -> Vec<IncidentRow> {
    let mut v: Vec<IncidentRow> = list
        .iter()
        .filter(|i| i.attributed.is_none() && now_ms - i.started_ms > WAIT_FOR_CAUSE_MS)
        .cloned()
        .collect();
    v.sort_by(|a, b| a.started_ms.total_cmp(&b.started_ms));
    v
}

/// The source as the page writes it.
pub fn source_name(source: &str) -> &str {
    match source {
        "pagerduty" => "PagerDuty",
        "github" => "GitHub",
        "manual" => "Recorded by hand",
        other => other,
    }
}

/// The incident's heading: its title when the source kept one, else its reference.
pub fn heading(i: &IncidentRow) -> String {
    match i.title.as_deref() {
        Some(t) if !t.trim().is_empty() => t.to_owned(),
        _ => format!("{} {}", source_name(&i.source), i.id),
    }
}

/// Where and when, and whether it is over: "production, started 3 h ago, resolved".
pub fn when_text(i: &IncidentRow, now_ms: f64) -> String {
    let state = match i.resolved_ms {
        Some(r) => format!("resolved {}", since(r, now_ms)),
        None => "still open".into(),
    };
    format!(
        "{}, started {} ({}), {state}",
        i.env,
        since(i.started_ms, now_ms),
        abs_time(i.started_ms)
    )
}

/// What a person said caused it, in words, or None while nobody has.
pub fn cause_text(i: &IncidentRow, title_of: &dyn Fn(&str) -> String) -> Option<String> {
    let a = i.attributed.as_ref()?;
    Some(if a.roots.is_empty() {
        "A person said none of these merges caused it.".into()
    } else {
        let names: Vec<String> = a.roots.iter().map(|r| title_of(r)).collect();
        format!("Caused by: {}.", names.join(", "))
    })
}

/// How the suspects were found, so a person knows what the list is and is not.
pub fn suspects_note(i: &IncidentRow) -> String {
    let n = i.suspects.roots.len();
    let w = i.suspects.window_hours;
    let base = if n == 0 {
        format!(
            "No merge reached {} in the {w} hours before it started.",
            i.env
        )
    } else {
        format!(
            "Merges deployed to {} in the {w} hours before it started, newest first. Pick the ones that caused it.",
            i.env
        )
    };
    if i.suspects.left_out > 0 {
        format!("{base} {} more are not listed.", i.suspects.left_out)
    } else {
        base
    }
}

/// One suspect in words: lane and how long before the incident it was deployed.
pub fn suspect_text(s: &SuspectRow, started_ms: f64) -> String {
    let before = since(s.deployed_ms, started_ms).replace(" ago", " before");
    match s.lane.as_deref() {
        Some(l) => format!("{} lane, deployed {before}", lane_name(l)),
        None => format!("deployed {before}"),
    }
}

/// The record that names `roots` as the cause; none of them says no merge did.
pub fn attribute_request(i: &IncidentRow, roots: &[String]) -> Request {
    Request {
        path: "/v1/work/records".into(),
        body: json!({ "record": {
            "kind": "incident_attributed",
            "source": i.source,
            "id": i.id,
            "roots": roots,
        } }),
    }
}

/// An item's incidents in words, for its panel: each incident's heading and where.
pub fn item_lines(keys: &[IncidentKey], list: &[IncidentRow]) -> Vec<String> {
    keys.iter()
        .map(
            |k| match list.iter().find(|i| i.source == k.source && i.id == k.id) {
                Some(i) => format!("{} in {}", heading(i), i.env),
                None => format!("{} {}", source_name(&k.source), k.id),
            },
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: f64 = 3_600_000.0;

    fn row(id: &str, started_ms: f64) -> IncidentRow {
        serde_json::from_value(json!({
            "source": "pagerduty", "id": id, "env": "production",
            "repos": [{ "source": "github", "repo": "GetFelix/felix" }],
            "started_ms": started_ms, "at": 3, "at_ms": started_ms,
            "suspects": { "window_hours": 72, "roots": [
                { "item": "r2", "title": "cache the shard map", "pr": "GetFelix/felix#2",
                  "lane": "low", "deployed_ms": started_ms - 2.0 * H, "sha": "2222" }
            ], "left_out": 0 }
        }))
        .unwrap()
    }

    #[test]
    fn the_fold_s_answer_reads_and_a_title_falls_back_to_the_reference() {
        let i = row("Q1", 10.0 * H);
        assert_eq!(heading(&i), "PagerDuty Q1");
        assert_eq!(i.suspects.roots[0].lane.as_deref(), Some("low"));
        assert_eq!(
            suspect_text(&i.suspects.roots[0], i.started_ms),
            "Low lane, deployed 2 h before"
        );
        assert!(suspects_note(&i).starts_with("Merges deployed to production in the 72 hours"));
        assert!(when_text(&i, 13.0 * H).contains("started 3 h ago"));
        assert!(when_text(&i, 13.0 * H).ends_with("still open"));
    }

    #[test]
    fn an_incident_a_day_old_with_no_cause_waits_on_a_person() {
        let old = row("Q1", 0.0);
        let mut named = row("Q2", 0.0);
        named.attributed = Some(Attribution {
            roots: vec![],
            at_ms: H,
        });
        let fresh = row("Q3", 20.0 * H);
        let list = vec![fresh, named, old];
        let waiting = waiting_for_cause(&list, 25.0 * H);
        let ids: Vec<&str> = waiting.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["Q1"]);
        let newest: Vec<String> = newest_first(&list).into_iter().map(|i| i.id).collect();
        assert_eq!(newest, ["Q3", "Q1", "Q2"]);
    }

    #[test]
    fn confirming_sends_the_attribution_and_none_sends_an_empty_list() {
        let i = row("Q1", 0.0);
        let r = attribute_request(&i, &["r2".to_owned()]);
        assert_eq!(r.path, "/v1/work/records");
        assert_eq!(
            r.body,
            json!({ "record": { "kind": "incident_attributed", "source": "pagerduty", "id": "Q1", "roots": ["r2"] } })
        );
        assert_eq!(
            attribute_request(&i, &[]).body["record"]["roots"],
            json!([])
        );
    }

    #[test]
    fn a_cause_reads_in_words() {
        let mut i = row("Q1", 0.0);
        let title = |id: &str| format!("title of {id}");
        assert_eq!(cause_text(&i, &title), None);
        i.attributed = Some(Attribution {
            roots: vec!["r2".into()],
            at_ms: 0.0,
        });
        assert_eq!(cause_text(&i, &title).unwrap(), "Caused by: title of r2.");
        i.attributed = Some(Attribution {
            roots: vec![],
            at_ms: 0.0,
        });
        assert!(
            cause_text(&i, &title)
                .unwrap()
                .starts_with("A person said none")
        );
        let keys = vec![IncidentKey {
            source: "pagerduty".into(),
            id: "Q1".into(),
        }];
        assert_eq!(item_lines(&keys, &[i]), ["PagerDuty Q1 in production"]);
    }
}
