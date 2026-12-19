//! A log built into the app for screenshots and the app's own checks, read with a pinned
//! clock so the same log always draws the same page. `fixtures/make-home.mjs` writes it.

use serde::Deserialize;
use serde_json::value::RawValue;

#[derive(Deserialize)]
struct Raw<'a> {
    now_ms: f64,
    #[serde(borrow)]
    records: Vec<&'a RawValue>,
}

/// A fixture's records as the bytes a gateway would deliver, and the time it is read at.
pub struct Fixture {
    pub now_ms: f64,
    pub records: Vec<Vec<u8>>,
}

impl Fixture {
    pub fn parse(json: &str) -> Result<Self, serde_json::Error> {
        let raw: Raw = serde_json::from_str(json)?;
        Ok(Fixture {
            now_ms: raw.now_ms,
            records: raw
                .records
                .into_iter()
                .map(|r| r.get().as_bytes().to_vec())
                .collect(),
        })
    }

    /// Home's fixture: two weeks of work with every Home section filled.
    pub fn home() -> Self {
        Self::parse(include_str!("../fixtures/home.json")).expect("fixtures/home.json is a fixture")
    }
}

/// The tracker a fixture viewer signs in to. Nothing answers there but the sample below.
#[cfg_attr(not(feature = "fixture"), allow(dead_code))]
pub const TRACKER: &str = "http://tracker.invalid";

/// A sample answer to the Metrics page's trust read: a small sample, so the warning shows.
#[cfg_attr(not(feature = "fixture"), allow(dead_code))]
pub fn trust(days: u32) -> crate::logic::numbers::Trust {
    crate::logic::numbers::Trust {
        days,
        rated: 9,
        accurate: 7,
        not_accurate: 2,
        permille: Some(777),
        unrated: 12,
        min_sample: 20,
        undated: 0,
    }
}

/// A sample answer to the lane metrics read: a low lane that sorted most merges right, one
/// that a review caught and one that was reverted, and a repo short of its gate.
#[cfg_attr(not(feature = "fixture"), allow(dead_code))]
pub fn lane_metrics(days: u32) -> crate::logic::lanes::LaneMetrics {
    let body = serde_json::json!({ "days": days,
      "baselines": { "from_ms": 0, "to_ms": 1, "within_days": 14,
        "lanes": [
            { "lane": "low", "settled": 11, "reverted": 1, "reworked": 2, "pending": 3 },
            { "lane": "medium", "settled": 7, "reverted": 0, "reworked": 1, "pending": 2 },
            { "lane": "high", "settled": 4, "reverted": 0, "reworked": 1, "pending": 1 }
        ],
        "stations": [
            { "work": "architecture", "settled": 2, "reverted": 0, "reworked": 0, "pending": 0 },
            { "work": "fix", "settled": 18, "reverted": 1, "reworked": 4, "pending": 6 },
            { "work": "fix_main", "settled": 2, "reverted": 0, "reworked": 0, "pending": 0 }
        ] },
      "auto_merge": [
        { "target": { "source": "github", "repo": "GetFelix/KBL" }, "on": false,
          "tripped": { "at": 40, "at_ms": 1_765_890_000_000u64, "item": "w-fixture-reverted", "why": "reverted" } }
      ],
      "stats": {
        "lanes": [
            { "lane": "low", "merged": 14, "would_merge": 12, "open": 3,
              "disagreed": { "roots": 2, "review_fix": 1, "reverted": 1 } },
            { "lane": "medium", "merged": 9, "would_merge": 0, "open": 4,
              "disagreed": { "roots": 1, "changes_requested": 1 } },
            { "lane": "high", "merged": 5, "would_merge": 0, "open": 2 }
        ],
        "disagreed": [
            { "item": "w-fixture-reverted", "lane": "low", "signals": { "reverted": true } },
            { "item": "w-fixture-reviewed", "lane": "low", "signals": { "review_fix": true } }
        ],
        "gates": [
            { "target": { "source": "github", "repo": "GetFelix/KBL" }, "version": 7,
              "shadow": 12, "disagreed": 2, "needed": 30, "open": false,
              "roots": ["w-fixture-reverted", "w-fixture-reviewed"] }
        ]
    }});
    crate::logic::lanes::parse_lane_metrics(&body).expect("the sample reads")
}

/// A sample answer to the Workers page's pool read: the fixture's supervisor running its pool,
/// and a second one that stopped checking in.
#[cfg_attr(not(feature = "fixture"), allow(dead_code))]
pub fn pools() -> Vec<crate::logic::pools::PoolRow> {
    let body = serde_json::json!({ "supervisors": [
        { "supervisor": "sup", "project": { "source": "github", "repo": "GetFelix/KBL" },
          "online": true, "seen_ms": 1_765_899_980_000.0, "live": 6, "target": 6, "busy": 4 },
        { "supervisor": "sup-night", "project": { "source": "github", "repo": "GetFelix/KBL" },
          "online": false, "seen_ms": 1_765_892_800_000.0, "live": 0, "target": 2, "busy": 0 }
    ]});
    crate::logic::pools::parse_pools(&body).unwrap_or_default()
}

/// The fixture tracker's answer to a Sources call: a team with two connections, five sources
/// and a template, and a dry run that finishes at once. Writes are not kept, so each answers that
/// nothing was sent.
#[cfg_attr(not(feature = "fixture"), allow(dead_code))]
pub fn sources_call(
    method: &str,
    path: &str,
    _body: Option<&serde_json::Value>,
) -> (crate::tracker::Outcome, serde_json::Value) {
    use crate::tracker::Outcome;
    use serde_json::json;
    let ok = |b: serde_json::Value| (Outcome::Ok { offset: None }, b);
    let rule = |name: &str, mode: &str, labels: &[&str]| json!({ "name": name, "mode": mode, "labels_any": labels });
    let std_rules = json!([
        rule("bugs", "admit", &["bug"]),
        rule("ideas", "propose", &["idea"])
    ]);
    let sources = json!([
        { "source": "github:GetFelix/felix", "connection": "gh", "level": "read", "template": "std", "rules": 0, "changed_ms": 1_765_400_000_000.0 },
        { "source": "github:GetFelix/felix-blocks", "connection": "gh", "level": "read", "template": "std", "rules": 0, "changed_ms": 1_765_400_000_000.0 },
        { "source": "github:GetFelix/felix-gateway", "connection": "gh", "level": "read", "rules": 2, "changed_ms": 1_765_700_000_000.0 },
        { "source": "github:GetFelix/KBL", "connection": "gh", "level": "write", "template": "std", "rules": 0, "changed_ms": 1_765_850_000_000.0 },
        { "source": "ado:getfelix/Felix", "connection": "ado-main", "level": "read", "paused": true, "rules": 1, "changed_ms": 1_765_100_000_000.0 }
    ]);
    let path = path.split('?').next().unwrap_or(path);
    match (method, path) {
        ("GET", "sources") => ok(json!({ "sources": sources })),
        ("GET", "connections") => ok(json!({ "connections": [
            { "name": "gh", "vendor": "github", "group": "default", "pool": "default", "secret": "file:github-token", "sources": 4, "active_sources": 4 },
            { "name": "ado-main", "vendor": "ado", "group": "default", "pool": "ado", "secret": "file:ado-pat", "sources": 1, "active_sources": 0 }
        ] })),
        ("GET", "rule-templates") => {
            ok(json!({ "templates": [{ "name": "std", "rules": std_rules }] }))
        }
        ("GET", p) if p.starts_with("sources/") && !p.contains("/check") => {
            let id = p
                .trim_start_matches("sources/")
                .replace("%3A", ":")
                .replace("%2F", "/");
            let Some(row) = sources
                .as_array()
                .and_then(|a| a.iter().find(|s| s["source"] == id.as_str()))
            else {
                return (
                    Outcome::Refused {
                        why: "404".into(),
                        reason: "No such source.".into(),
                        signed_out: false,
                    },
                    json!({}),
                );
            };
            let mut d = row.clone();
            let n = row["rules"].as_u64().unwrap_or(0) as usize;
            let own = json!(
                [
                    rule("issues", "propose", &[]),
                    rule("docs", "admit", &["docs"])
                ]
                .into_iter()
                .take(n)
                .collect::<Vec<_>>()
            );
            d["rules"] = if row["template"].is_string() {
                json!({ "template": "std", "overrides": { "cap": 5 } })
            } else {
                json!({ "rules": own })
            };
            d["effective"] = if row["template"].is_string() {
                std_rules.clone()
            } else {
                own
            };
            ok(d)
        }
        ("POST", p) if p.ends_with("/check") => {
            let repo = p
                .trim_start_matches("sources/")
                .trim_end_matches("/check")
                .replace("%3A", ":")
                .replace("%2F", "/");
            let r = repo
                .split_once(':')
                .map_or(repo.as_str(), |x| x.1)
                .to_string();
            ok(
                json!({ "id": "check-1", "state": "done", "draft": false, "asked_ms": 1_765_899_990_000.0, "report": {
                "ok": true, "unmatched": 3,
                "findings": [{ "level": "warn", "scope": "ideas", "message": "no cap: every matching issue comes in" }],
                "rules": [
                    { "rule": "bugs", "repo": r, "mode": "admit", "cap": 5, "open_now": 2,
                      "would_import": [
                        { "issue": format!("{r}#412"), "title": "Snapshot install races with a leader change", "tier": 1, "target": r },
                        { "issue": format!("{r}#418"), "title": "Client times out before the broker answers", "tier": 2, "target": r }
                      ], "would_import_total": 3, "over_cap_total": 2, "already_imported": 6 },
                    { "rule": "ideas", "repo": r, "mode": "propose", "would_import": [
                        { "issue": format!("{r}#420"), "title": "Show lag per partition", "tier": 2, "target": null }
                      ], "would_import_total": 1, "already_imported": 1 }
                ] } }),
            )
        }
        _ => (
            Outcome::Failed {
                reason: "The built-in log has no tracker, so nothing was sent.".into(),
            },
            serde_json::Value::Null,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::Board;
    use crate::logic::home::{flow_segments, red_mains, root_blockers, stuck_items};
    use crate::logic::metrics::baselines;

    #[test]
    fn the_home_fixtures_kbl_work_sits_on_kbls_architecture() {
        let f = Fixture::home();
        let mut b = Board::new();
        for (n, r) in f.records.iter().enumerate() {
            b.apply(n as u64, r).unwrap();
        }
        let all: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/architecture.json")).unwrap();
        let tree = crate::logic::arch::parse_tree(&all["GetFelix/KBL"])
            .tree
            .unwrap();
        let places = b.architecture_places("GetFelix/KBL", &tree).unwrap();
        let at = |item: &str| -> Vec<String> {
            crate::logic::arch::spots_of(&places, item)
                .map(|p| p.spots.iter().map(|s| s.element.clone()).collect())
                .unwrap_or_default()
        };
        assert_eq!(at("gh-2230"), ["app/views"]);
        assert_eq!(at("gh-2244"), ["core/work-fold", "wasm/folder"]);
        assert_eq!(at("gh-2207"), ["core/work-fold", "wasm/metrics"]);
        // A directory with two components in it goes to what holds them.
        assert_eq!(at("gh-2261"), ["app"]);
        assert_eq!(at("gh-2263"), ["app/ui"]);
        // KBL's other open items say nothing yet, and the felix repo's work is not here.
        assert!(places.unplaced.iter().any(|u| u.item == "gh-2260"));
        assert!(places.unplaced.iter().all(|u| u.why == "undeclared"));
        assert!(at("gh-2219").is_empty() && !places.unplaced.iter().any(|u| u.item == "gh-2219"));
    }

    #[test]
    fn the_home_fixtures_agent_is_given_the_slice_its_item_sits_in() {
        let f = Fixture::home();
        let mut b = Board::new();
        for (n, r) in f.records.iter().enumerate() {
            b.apply(n as u64, r).unwrap();
        }
        let all: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/architecture.json")).unwrap();
        let tree = crate::logic::arch::parse_tree(&all["GetFelix/KBL"])
            .tree
            .unwrap();
        let s = b
            .architecture_slice("GetFelix/KBL", &tree, "gh-2244")
            .unwrap()
            .unwrap();
        let spots: Vec<&str> = s.in_role("spot").map(|e| e.id.as_str()).collect();
        assert_eq!(spots, ["core/work-fold", "wasm/folder"]);
        assert!(s.in_role("spot").all(|e| e.about.is_some()));
        assert!(s.in_role("parent").any(|e| e.id == "core"));
        assert!(s.in_role("neighbour").count() > 0);
        assert!(s.unplaced.is_none());
        // An item with no files is given no part, and says why.
        let none = b
            .architecture_slice("GetFelix/KBL", &tree, "gh-2260")
            .unwrap()
            .unwrap();
        assert!(none.unplaced_text().unwrap().contains("no files entry"));
        // An item of another repo is not in this one.
        assert!(
            b.architecture_slice("GetFelix/KBL", &tree, "gh-2219")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn the_home_fixture_folds_whole_and_fills_every_section() {
        let f = Fixture::home();
        let mut b = Board::new();
        for (n, r) in f.records.iter().enumerate() {
            assert_eq!(
                b.apply(n as u64, r),
                Ok(true),
                "record {n} is refused: {}",
                String::from_utf8_lossy(r)
            );
        }
        let s = b.snapshot(f.now_ms);
        assert_eq!(s.refused, 0);
        // The Features page has a red feature with every part of its page, a gray one and a
        // closed one.
        let views = b.feature_page("f-views").expect("f-views is a feature");
        assert_eq!(views.light.light, "red");
        assert_eq!(views.current, [1, 2]);
        assert_eq!(views.proposals.len(), 1);
        assert_eq!(views.thread.len(), 2);
        assert_eq!(views.writebacks.len(), 2);
        // Publishing split the spec and queued its analysis and the spec updates; four more
        // items wait on one another for the dependency graph.
        assert_eq!(views.items.len(), 10);
        let graph = b.feature_graph("f-views").expect("f-views has a graph");
        assert_eq!(graph.nodes.len(), 10);
        assert!(!graph.critical.is_empty());
        assert_eq!(views.light.uncovered, [2]);
        // Ingest stored a copy of both published commits, so the spec can be compared.
        assert_eq!(views.published.len(), 2);
        assert!(views.published.iter().all(|c| c.digest.is_some()));
        // The flow doc binds four steps: two whose files items change, one no item changes and
        // one whose file is not linked.
        let flow = &views.flows[0];
        let steps: Vec<_> = flow
            .steps
            .iter()
            .map(|s| (s.id.as_str(), s.a, s.items.len()))
            .collect();
        assert_eq!(
            steps,
            [
                ("Open", Some(2), 2),
                ("Save", Some(3), 1),
                ("Explain", Some(1), 0),
                ("Tell", None, 0)
            ]
        );
        let rows = &s.features;
        assert_eq!(rows.len(), 3);
        let base = baselines(&s.stage_times);
        for stage in ["triage", "ready", "held", "in_review"] {
            assert!(
                base.get(stage).is_some(),
                "{stage} has a baseline: {:?}",
                s.stage_times
            );
        }
        let segs = flow_segments(&s.items, f.now_ms, &base);
        let counts: Vec<_> = segs.iter().map(|g| (g.stage, g.count)).collect();
        assert!(
            segs.iter().all(|g| g.count > 0 || g.stage == "proposed"),
            "{counts:?}"
        );
        assert!(
            segs.iter().any(|g| g.binding),
            "a stage is past its p85: {counts:?}"
        );
        assert_eq!(red_mains(&s.mains).len(), 1);
        assert_eq!(
            root_blockers(&s.items, 3).first().map(|i| i.id.as_str()),
            Some("gh-2250")
        );
        assert!(!stuck_items(&s.items, f.now_ms, &base).is_empty());
        assert_eq!(s.workers.len(), 6);
        // The panel's story, timeline and handoff each have something to show.
        let story = &s.stories["gh-2226"];
        assert_eq!(crate::logic::story::decision_count(story), 2);
        assert_eq!(crate::logic::story::cited_steps(story).len(), 2);
        assert!(s.handoffs.contains_key("gh-2226"));
        assert!(b.activity("gh-2226").iter().any(|e| e.kind == "step"));
        // The Metrics page reads a whole report from the same fold.
        let m = b.metrics(f.now_ms, 30).expect("a metrics report");
        let t = crate::logic::numbers::metrics_text(&m);
        assert!(m.throughput.done > 0 && t.empty.is_none());
        assert_eq!(t.per_day.len(), 30);
        assert!(!t.stages.is_empty() && !t.cost_rows.is_empty());
        // Spend has a unit waiting for a price, an old price to check and one set for later.
        let sp = b.spend().expect("a spend");
        assert!(sp.unpriced.iter().any(|u| u.model == "claude-haiku-5-5"));
        let stale = crate::logic::spend::stale_prices(&sp, f.now_ms, 90);
        assert!(stale.contains_key("claude-opus-5-5") && !stale.contains_key("claude-sonnet-5-5"));
        let pm = crate::logic::spend::price_models(&sp, f.now_ms);
        assert!(
            pm.iter()
                .any(|m| m.rows.iter().any(|r| !r.scheduled.is_empty()))
        );
    }
}
