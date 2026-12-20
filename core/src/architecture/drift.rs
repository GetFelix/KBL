//! What `arch calls` finds, counted per part, for the log
//! (docs/architecture.md#drift). Only counts: no examples, no symbol names
//! and no file paths, so no code goes on the log.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::Calls;

/// The most parts one drift record lists; the rest are summed into `other`.
pub const MAX_DRIFT_PARTS: usize = 64;

/// What the files leave out, for a part or a whole repo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriftCounts {
    /// Links between parts with calls and no `uses`.
    #[serde(default)]
    pub unlinked: u32,
    /// The calls those links carry.
    #[serde(default)]
    pub unlinked_calls: u64,
    /// Files with code no component or module describes.
    #[serde(default)]
    pub undescribed: u32,
    /// `uses` no call backs. Listed, never a gate.
    #[serde(default)]
    pub unbacked: u32,
}

impl DriftCounts {
    pub fn add(&mut self, o: &DriftCounts) {
        self.unlinked = self.unlinked.saturating_add(o.unlinked);
        self.unlinked_calls = self.unlinked_calls.saturating_add(o.unlinked_calls);
        self.undescribed = self.undescribed.saturating_add(o.undescribed);
        self.unbacked = self.unbacked.saturating_add(o.unbacked);
    }

    /// What the gate fails on: links and files to add.
    pub fn gate(&self) -> u32 {
        self.unlinked.saturating_add(self.undescribed)
    }

    pub fn is_zero(&self) -> bool {
        *self == DriftCounts::default()
    }
}

/// One outermost part's counts. `part` is the id of the element just under
/// the system, or empty for what only the system holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriftPart {
    pub part: String,
    #[serde(flatten)]
    pub counts: DriftCounts,
}

/// A repo's drift, ready for `architecture_drift`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drift {
    pub calls: u64,
    pub between: u64,
    /// Sorted by part, at most [`MAX_DRIFT_PARTS`], none with all zeros.
    pub parts: Vec<DriftPart>,
    /// The parts past the cap, summed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<DriftCounts>,
}

impl Drift {
    /// The repo's totals: every part and `other`.
    pub fn totals(&self) -> DriftCounts {
        let mut t = DriftCounts::default();
        for p in &self.parts {
            t.add(&p.counts);
        }
        if let Some(o) = &self.other {
            t.add(o);
        }
        t
    }
}

/// The outermost part under the system that holds `id`.
fn outermost(id: &str) -> &str {
    id.split('/').next().unwrap_or("")
}

impl Calls {
    /// The report's counts per outermost part: a link counts where it
    /// starts, a file where it is held, a `uses` where it starts. Parts
    /// past [`MAX_DRIFT_PARTS`], in id order, are summed into `other`.
    pub fn drift(&self) -> Drift {
        let mut by: BTreeMap<&str, DriftCounts> = BTreeMap::new();
        for u in &self.unlinked {
            let c = by.entry(outermost(&u.from)).or_default();
            c.unlinked = c.unlinked.saturating_add(1);
            c.unlinked_calls = c.unlinked_calls.saturating_add(u.calls as u64);
        }
        for u in &self.undescribed {
            let c = by
                .entry(u.held_by.as_deref().map(outermost).unwrap_or(""))
                .or_default();
            c.undescribed = c.undescribed.saturating_add(1);
        }
        for u in &self.unbacked {
            let c = by.entry(outermost(&u.from)).or_default();
            c.unbacked = c.unbacked.saturating_add(1);
        }
        let mut parts = Vec::new();
        let mut other: Option<DriftCounts> = None;
        for (part, counts) in by {
            if parts.len() < MAX_DRIFT_PARTS {
                parts.push(DriftPart {
                    part: part.to_owned(),
                    counts,
                });
            } else {
                other.get_or_insert_default().add(&counts);
            }
        }
        Drift {
            calls: self.calls as u64,
            between: self.between as u64,
            parts,
            other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::architecture::{Unbacked, Undescribed, Unlinked};

    fn unlinked(from: &str, to: &str, calls: usize) -> Unlinked {
        Unlinked {
            from: from.into(),
            to: to.into(),
            calls,
            examples: vec![("secret_fn".into(), "other_fn".into())],
        }
    }

    #[test]
    fn counts_go_to_the_outermost_part_and_carry_no_names() {
        let calls = Calls {
            calls: 100,
            between: 12,
            unlinked: vec![unlinked("core/fold", "tool", 3), unlinked("core", "mcp", 2)],
            undescribed: vec![
                Undescribed {
                    file: "core/src/x.rs".into(),
                    held_by: Some("core".into()),
                    symbols: 4,
                },
                Undescribed {
                    file: "build.rs".into(),
                    held_by: None,
                    symbols: 1,
                },
            ],
            unbacked: vec![Unbacked {
                from: "tool/arch".into(),
                to: "core".into(),
            }],
            ..Calls::default()
        };
        let d = calls.drift();
        let parts: Vec<(&str, DriftCounts)> = d
            .parts
            .iter()
            .map(|p| (p.part.as_str(), p.counts))
            .collect();
        assert_eq!(
            parts,
            [
                (
                    "",
                    DriftCounts {
                        undescribed: 1,
                        ..DriftCounts::default()
                    }
                ),
                (
                    "core",
                    DriftCounts {
                        unlinked: 2,
                        unlinked_calls: 5,
                        undescribed: 1,
                        unbacked: 0
                    }
                ),
                (
                    "tool",
                    DriftCounts {
                        unbacked: 1,
                        ..DriftCounts::default()
                    }
                ),
            ]
        );
        assert_eq!((d.calls, d.between, d.other), (100, 12, None));
        assert_eq!(d.totals().gate(), 4);
        let json = serde_json::to_string(&d).unwrap();
        assert!(
            !json.contains("secret_fn") && !json.contains("x.rs"),
            "{json}"
        );
    }

    #[test]
    fn parts_past_the_cap_are_summed_into_other() {
        let calls = Calls {
            unlinked: (0..70)
                .map(|i| unlinked(&format!("p{i:02}"), "q", 1))
                .collect(),
            ..Calls::default()
        };
        let d = calls.drift();
        assert_eq!(d.parts.len(), MAX_DRIFT_PARTS);
        assert_eq!(d.parts.last().unwrap().part, "p63");
        assert_eq!(
            d.other,
            Some(DriftCounts {
                unlinked: 6,
                unlinked_calls: 6,
                ..DriftCounts::default()
            })
        );
        assert_eq!(d.totals().unlinked, 70);
    }
}
