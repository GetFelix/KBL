//! Risk lanes in shadow mode, from the tracker's lane metrics read: per lane, the merges and
//! how many of them disagreed with the lane, and per repo whether a lane-based merge may be
//! offered. Raw counts only: a share of a handful of merges says nothing (docs/work-tracker.md
//! "Risk lanes"). A team figure: nothing here names a person or an agent.

use serde_json::Value;

use super::plural;

/// The signals a merged root can show against its lane, in the order the page lists them,
/// with the words for one and for many.
const SIGNALS: [(&str, &str, &str); 7] = [
    ("review_fix", "review fix", "review fixes"),
    ("holdout_failed", "failed holdout", "failed holdouts"),
    ("changes_requested", "send-back", "send-backs"),
    ("broke_main", "red main", "red mains"),
    ("rolled_back", "rollback", "rollbacks"),
    ("reverted", "revert", "reverts"),
    ("incident", "incident", "incidents"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct LaneLine {
    pub lane: String,
    pub merged: usize,
    pub would_merge: usize,
    pub open: usize,
    pub disagreed: usize,
    /// Merges a person named the cause of an incident: the lane's escaped defects.
    pub escaped: usize,
    /// Each signal that showed at least once, as (key, count).
    pub signals: Vec<(&'static str, usize)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GateLine {
    pub source: String,
    pub repo: String,
    pub shadow: usize,
    pub disagreed: usize,
    pub needed: usize,
    pub open: bool,
    pub roots: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DisagreedRoot {
    pub item: String,
    pub lane: String,
    pub signals: Vec<&'static str>,
}

/// A repo's auto-merge, as a person set it and as the kill switch left it.
#[derive(Clone, Debug, PartialEq)]
pub struct AutoMergeLine {
    pub repo: String,
    pub on: bool,
    /// The item and why, when the kill switch turned it off.
    pub tripped: Option<(String, String)>,
}

/// One lane's or station's revert and rework counts, over the merges whose days have passed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BaselineLine {
    /// A lane (`low`) or a station's work kind (`fix`).
    pub name: String,
    pub settled: usize,
    pub reverted: usize,
    pub reworked: usize,
    pub pending: usize,
}

/// Revert and rework within some days of each merge, per lane and per station.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Baselines {
    pub within_days: usize,
    pub lanes: Vec<BaselineLine>,
    pub stations: Vec<BaselineLine>,
}

fn parse_baseline(v: &Value, name_key: &str) -> Option<BaselineLine> {
    Some(BaselineLine {
        name: v.get(name_key)?.as_str()?.to_owned(),
        settled: whole(v.get("settled"))?,
        reverted: whole(v.get("reverted"))?,
        reworked: whole(v.get("reworked"))?,
        pending: whole(v.get("pending"))?,
    })
}

/// The tracker's baselines, or None from a tracker that sends none or one that does not read.
fn parse_baselines(v: Option<&Value>) -> Option<Baselines> {
    let v = v?;
    let list = |key: &str, name: &str| -> Option<Vec<BaselineLine>> {
        v.get(key)?
            .as_array()?
            .iter()
            .map(|l| parse_baseline(l, name))
            .collect()
    };
    Some(Baselines {
        within_days: whole(v.get("within_days"))?,
        lanes: list("lanes", "lane")?,
        stations: list("stations", "work")?,
    })
}

/// "1 of 4", or "None settled yet" when no merge's days have passed.
pub fn share_text(n: usize, settled: usize) -> String {
    if settled == 0 {
        "None settled yet".into()
    } else {
        format!("{n} of {settled}")
    }
}

/// A station's name as the page writes it: the work kind in words.
pub fn station_name(work: &str) -> String {
    let words = work.replace('_', " ");
    let mut c = words.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => words,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LaneMetrics {
    pub days: u32,
    pub lanes: Vec<LaneLine>,
    pub gates: Vec<GateLine>,
    pub disagreed: Vec<DisagreedRoot>,
    pub auto_merge: Vec<AutoMergeLine>,
    /// None from a tracker that sends no baselines.
    pub baselines: Option<Baselines>,
}

fn whole(v: Option<&Value>) -> Option<usize> {
    let n = v?.as_u64()?;
    (n <= (1u64 << 53)).then_some(n as usize)
}

/// A count the tracker may leave out, as an older tracker does: zero.
fn or_zero(v: Option<&Value>) -> Option<usize> {
    match v {
        None => Some(0),
        v => whole(v),
    }
}

/// The tracker's answer as `LaneMetrics`, or None when it is not one.
pub fn parse_lane_metrics(body: &Value) -> Option<LaneMetrics> {
    let s = body.get("stats")?.as_object()?;
    let mut lanes = Vec::new();
    for l in s.get("lanes")?.as_array()? {
        let d = l.get("disagreed");
        let mut signals = Vec::new();
        for (key, ..) in SIGNALS {
            let n = or_zero(d.and_then(|d| d.get(key)))?;
            if n > 0 {
                signals.push((key, n));
            }
        }
        lanes.push(LaneLine {
            lane: l.get("lane")?.as_str()?.to_owned(),
            merged: whole(l.get("merged"))?,
            would_merge: whole(l.get("would_merge"))?,
            open: whole(l.get("open"))?,
            disagreed: or_zero(d.and_then(|d| d.get("roots")))?,
            escaped: or_zero(l.get("escaped"))?,
            signals,
        });
    }
    let mut gates = Vec::new();
    for g in s
        .get("gates")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        gates.push(GateLine {
            source: g.get("target")?.get("source")?.as_str()?.to_owned(),
            repo: g.get("target")?.get("repo")?.as_str()?.to_owned(),
            shadow: whole(g.get("shadow"))?,
            disagreed: whole(g.get("disagreed"))?,
            needed: whole(g.get("needed"))?,
            open: g.get("open")?.as_bool()?,
            roots: g
                .get("roots")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|r| r.as_str().map(str::to_owned))
                .collect::<Option<_>>()?,
        });
    }
    let mut disagreed = Vec::new();
    for d in s
        .get("disagreed")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let on = d.get("signals")?;
        disagreed.push(DisagreedRoot {
            item: d.get("item")?.as_str()?.to_owned(),
            lane: d.get("lane")?.as_str()?.to_owned(),
            signals: SIGNALS
                .iter()
                .filter(|(k, ..)| on.get(*k).and_then(Value::as_bool) == Some(true))
                .map(|(k, ..)| *k)
                .collect(),
        });
    }
    let mut auto_merge = Vec::new();
    for a in body
        .get("auto_merge")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let tripped = match a.get("tripped") {
            None | Some(Value::Null) => None,
            Some(t) => Some((
                t.get("item")?.as_str()?.to_owned(),
                t.get("why")?.as_str()?.to_owned(),
            )),
        };
        auto_merge.push(AutoMergeLine {
            repo: a.get("target")?.get("repo")?.as_str()?.to_owned(),
            on: a.get("on")?.as_bool()?,
            tripped,
        });
    }
    Some(LaneMetrics {
        days: whole(body.get("days"))? as u32,
        lanes,
        gates,
        disagreed,
        auto_merge,
        baselines: parse_baselines(body.get("baselines")),
    })
}

fn signal_words(key: &str, n: usize) -> String {
    let (_, one, many) = SIGNALS
        .iter()
        .find(|(k, ..)| *k == key)
        .copied()
        .unwrap_or((key, key, key));
    plural(n, one, many)
}

/// The lane's name as the page writes it.
pub fn lane_name(lane: &str) -> &str {
    match lane {
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        other => other,
    }
}

/// One lane's counts as a sentence: "2 of 31 disagreed: 1 review fix, 1 revert".
pub fn disagreed_text(l: &LaneLine) -> String {
    if l.merged == 0 {
        return "No merges in this window.".into();
    }
    if l.disagreed == 0 {
        return format!("None of {} disagreed.", l.merged);
    }
    let what: Vec<String> = l.signals.iter().map(|(k, n)| signal_words(k, *n)).collect();
    format!(
        "{} of {} disagreed: {}.",
        l.disagreed,
        l.merged,
        what.join(", ")
    )
}

/// Whether a repo's lane-based merge may be offered, as the page's gate line.
pub fn gate_text(g: &GateLine) -> String {
    let merges = plural(g.shadow, "low-lane merge", "low-lane merges");
    if g.open {
        return format!(
            "Auto-merge can be offered for {}: {merges} under the current rules, none disagreed.",
            g.repo
        );
    }
    let so_far = if g.disagreed == 0 {
        format!("{} so far", g.shadow)
    } else {
        format!("{} so far, {} disagreed", g.shadow, g.disagreed)
    };
    format!(
        "{} needs {} low-lane merges with no disagreement under the current rules: {so_far}.",
        g.repo, g.needed
    )
}

/// A repo's auto-merge in words, or None for a repo a person never set it for.
pub fn auto_merge_text(m: &LaneMetrics, repo: &str) -> Option<String> {
    let a = m.auto_merge.iter().find(|a| a.repo == repo)?;
    if a.on {
        return Some(format!(
            "Auto-merge is on for {repo}: low-lane requests that are ready merge without a person."
        ));
    }
    Some(match &a.tripped {
        Some((_, why)) => {
            let what = match why.as_str() {
                "reverted" => "was reverted",
                "rolled_back" => "was rolled back",
                "broke_main" => "turned the default branch red",
                "incident" => "caused an incident",
                other => other,
            };
            format!(
                "Auto-merge turned itself off for {repo}: a request it merged {what}, and the line is stopped."
            )
        }
        None => format!("Auto-merge is off for {repo}."),
    })
}

/// Whether auto-merge is on for `repo`.
pub fn auto_merge_on(m: &LaneMetrics, repo: &str) -> bool {
    m.auto_merge.iter().any(|a| a.repo == repo && a.on)
}

/// A person's switch of `g`'s repo's auto-merge to `on`.
pub fn auto_merge_request(g: &GateLine, on: bool) -> super::features::Request {
    super::features::Request {
        path: "/v1/work/auto-merge".into(),
        body: serde_json::json!({ "source": g.source, "repo": g.repo, "on": on }),
    }
}

/// The signals a disagreeing root showed, in words.
pub fn root_signals(d: &DisagreedRoot) -> String {
    let words: Vec<String> = d.signals.iter().map(|k| signal_words(k, 1)).collect();
    let words: Vec<&str> = words.iter().map(|w| w.trim_start_matches("1 ")).collect();
    words.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({
            "days": 30,
            "stats": {
                "from_ms": 0, "to_ms": 1,
                "lanes": [
                    {"lane": "low", "merged": 31, "would_merge": 28, "open": 2, "deployed": 0,
                     "rolled_back": 0, "reverted": 1,
                     "disagreed": {"roots": 2, "review_fix": 1, "holdout_failed": 0,
                        "changes_requested": 0, "broke_main": 0, "rolled_back": 0, "reverted": 1},
                     "would_merge_disagreed": 2},
                    {"lane": "medium", "merged": 0, "would_merge": 0, "open": 1}
                ],
                "disagreed": [
                    {"item": "w1", "lane": "low", "would_merge": true, "at_ms": 5,
                     "signals": {"review_fix": true, "reverted": true}}
                ],
                "gates": [
                    {"target": {"source": "github", "repo": "GetFelix/KBL"}, "version": 4,
                     "shadow": 12, "disagreed": 1, "needed": 30, "open": false, "roots": ["w1"]}
                ]
            }
        })
    }

    #[test]
    fn counts_read_into_raw_sentences() {
        let m = parse_lane_metrics(&sample()).expect("lane metrics");
        assert_eq!(m.days, 30);
        assert_eq!(
            disagreed_text(&m.lanes[0]),
            "2 of 31 disagreed: 1 review fix, 1 revert."
        );
        // An older tracker sends no disagreement: zero, not a failure to read.
        assert_eq!(m.lanes[1].disagreed, 0);
        assert_eq!(disagreed_text(&m.lanes[1]), "No merges in this window.");
        assert_eq!(
            gate_text(&m.gates[0]),
            "GetFelix/KBL needs 30 low-lane merges with no disagreement under the current rules: 12 so far, 1 disagreed."
        );
        assert_eq!(m.gates[0].roots, ["w1"]);
        assert_eq!(root_signals(&m.disagreed[0]), "review fix, revert");
    }

    #[test]
    fn an_open_gate_says_auto_merge_can_be_offered() {
        let g = GateLine {
            source: "github".into(),
            repo: "GetFelix/KBL".into(),
            shadow: 31,
            disagreed: 0,
            needed: 30,
            open: true,
            roots: vec![],
        };
        assert_eq!(
            gate_text(&g),
            "Auto-merge can be offered for GetFelix/KBL: 31 low-lane merges under the current rules, none disagreed."
        );
        let clean = LaneLine {
            lane: "low".into(),
            merged: 5,
            would_merge: 5,
            open: 0,
            disagreed: 0,
            escaped: 0,
            signals: vec![],
        };
        assert_eq!(disagreed_text(&clean), "None of 5 disagreed.");
    }

    #[test]
    fn auto_merge_says_whether_it_is_on_and_why_it_turned_off() {
        let mut body = sample();
        body["auto_merge"] = json!([
            {"target": {"source": "github", "repo": "GetFelix/KBL"}, "on": false,
             "tripped": {"at": 9, "at_ms": 9, "item": "w1", "why": "reverted"}},
            {"target": {"source": "github", "repo": "GetFelix/felix"}, "on": true}
        ]);
        let m = parse_lane_metrics(&body).expect("lane metrics");
        assert_eq!(
            auto_merge_text(&m, "GetFelix/KBL").as_deref(),
            Some(
                "Auto-merge turned itself off for GetFelix/KBL: a request it merged was reverted, and the line is stopped."
            )
        );
        assert!(auto_merge_on(&m, "GetFelix/felix"));
        assert!(!auto_merge_on(&m, "GetFelix/KBL"));
        assert_eq!(auto_merge_text(&m, "other/repo"), None);
        let r = auto_merge_request(&m.gates[0], true);
        assert_eq!(r.path, "/v1/work/auto-merge");
        assert_eq!(
            r.body,
            json!({"source": "github", "repo": "GetFelix/KBL", "on": true})
        );
    }

    #[test]
    fn a_shape_it_does_not_know_is_not_read() {
        assert!(parse_lane_metrics(&json!({"days": 30})).is_none());
        assert!(
            parse_lane_metrics(&json!({"days": 30, "stats": {"lanes": [{"lane": "low"}]}}))
                .is_none()
        );
    }

    #[test]
    fn baselines_read_per_lane_and_station_and_an_older_tracker_sends_none() {
        let mut body = sample();
        assert!(parse_lane_metrics(&body).unwrap().baselines.is_none());
        body["baselines"] = json!({
            "within_days": 14,
            "lanes": [{ "lane": "low", "settled": 4, "reverted": 1, "reworked": 2, "pending": 3 }],
            "stations": [{ "work": "fix_main", "settled": 0, "reverted": 0, "reworked": 0, "pending": 1 }]
        });
        let b = parse_lane_metrics(&body).unwrap().baselines.unwrap();
        assert_eq!(b.within_days, 14);
        assert_eq!(b.lanes[0].name, "low");
        assert_eq!(
            share_text(b.lanes[0].reworked, b.lanes[0].settled),
            "2 of 4"
        );
        assert_eq!(share_text(0, b.stations[0].settled), "None settled yet");
        assert_eq!(station_name(&b.stations[0].name), "Fix main");
        // A baseline that does not read is left out, not the page.
        body["baselines"] =
            json!({ "within_days": 14, "lanes": [{ "lane": "low" }], "stations": [] });
        let m = parse_lane_metrics(&body).unwrap();
        assert!(m.baselines.is_none());
    }
}
