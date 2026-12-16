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
    }
}
