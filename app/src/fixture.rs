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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::Board;
    use crate::logic::home::{flow_segments, red_mains, root_blockers, stuck_items};
    use crate::logic::metrics::baselines;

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
