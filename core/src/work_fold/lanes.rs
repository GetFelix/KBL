//! Risk lanes in shadow mode (format 38). A person gives a repo lane rules
//! over changed paths and labels; ingest records the paths and labels of each
//! request's head as `pr_changes`. The fold reads a root's lane from the two
//! on every read, so a replay gives the same lane, and keeps on a merged root
//! the lane it merged in and whether a lane-based merge would have merged it.
//! Nothing here changes `merge_ready`, arming or any other read: the lane is
//! evidence for a later decision to let low-lane requests merge on their own.

use serde::{Deserialize, Serialize};

use std::collections::BTreeSet;

use super::{Reject, State, derived_id};
use crate::names::ItemId;
use crate::overlap::{WHOLE_REPO, normalise};
use crate::work::{
    Actor, LANE_GATE_MERGES, Lane, LaneRule, MAX_CHANGED_PATH, MAX_CHANGED_PATHS, MAX_HEAD,
    MAX_LABEL_LEN, MAX_LABELS, MAX_LANE_ELEMENTS, MAX_LANE_GLOB, MAX_LANE_GLOBS, MAX_LANE_LABELS,
    MAX_LANE_RULES, MAX_LANE_SCOPES, MAX_PR_REF, Target, WorkKind, WorkLogged,
};

/// Paths that are always `high`, whatever a repo's rules say: CI's own
/// configuration. A request that changes it changes the checks whose
/// evidence a low lane would trust, so no rule may lower it.
pub const BUILT_IN_HIGH: [&str; 8] = [
    // What `kbl-tool revert-check` runs and how.
    ".kbl/",
    ".github/workflows/",
    ".github/actions/",
    ".gitlab-ci.yml",
    ".circleci/",
    ".buildkite/",
    "azure-pipelines.yml",
    "Jenkinsfile",
];

pub(super) struct LaneReached {
    pr: String,
    head: Option<String>,
    pub(super) lane: Lane,
    why: LaneWhy,
    changes: bool,
    /// The version of the repo's lane rules, when it has some.
    rules: Option<u64>,
}

/// A repo's lane rules, globs normalised, and the offset of the `lanes_set`
/// that set them, which is their version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneRules {
    pub target: Target,
    pub rules: Vec<LaneRule>,
    /// The lane of a path no rule matches.
    pub default: Lane,
    pub version: u64,
}

/// The paths and labels ingest read on the head of a root's request, paths
/// normalised and both sorted, and the offset of the `pr_changes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangesNote {
    pub pr: String,
    pub head: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    pub at: u64,
}

/// What decided a lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneBy {
    /// One of the repo's rules, by a path or a label.
    Rule,
    /// A path no rule matches took the repo's default, `high` without rules.
    Default,
    /// A path in [`BUILT_IN_HIGH`].
    BuiltIn,
    /// No changes are recorded for the head CI is on, or none at all, or the
    /// request changes no path.
    NoChanges,
    /// Upstream listed more paths or labels than the record keeps.
    Truncated,
    /// The request adds a link between components, or adds, removes or
    /// moves a component or container. Format 61.
    Structure,
    /// The request touches an element a rule's element globs name.
    /// Format 61.
    Element,
}

/// Why a request is in its lane: what decided it, and the rule (its index in
/// the repo's list), path or label that did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneWhy {
    pub by: LaneBy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The link (`from -> to`), part or element that made it structural.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
}

impl LaneWhy {
    pub(super) fn by(by: LaneBy) -> Self {
        LaneWhy {
            by,
            rule: None,
            path: None,
            label: None,
            element: None,
        }
    }
}

/// A root's request as the lanes read it now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneView {
    pub pr: String,
    /// The head the lane is for: the one CI's evidence is on, else the one the
    /// changes were read on. None when neither is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    pub lane: Lane,
    pub why: LaneWhy,
    /// The lane is low and the request is `merge_ready` on that head: what a
    /// lane-based merge would merge. Nothing does.
    pub would_merge: bool,
    /// The version of the repo's lane rules read, if it has any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<u64>,
}

/// A merged root's lane as it stood just before the merge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneOutcome {
    pub pr: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    pub lane: Lane,
    pub why: LaneWhy,
    pub would_merge: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<u64>,
    /// The offset of the `pr_status` that showed the merge, and its time.
    pub at: u64,
    pub at_ms: u64,
}

impl LaneOutcome {
    pub(super) fn of(v: LaneView, at: u64, at_ms: u64) -> Self {
        LaneOutcome {
            pr: v.pr,
            head: v.head,
            lane: v.lane,
            why: v.why,
            would_merge: v.would_merge,
            rules: v.rules,
            at,
            at_ms,
        }
    }
}

/// Merges in one lane over a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneCount {
    pub lane: Lane,
    /// Requests that merged in this lane.
    pub merged: u64,
    /// Of those, the ones a lane-based merge would have merged.
    pub would_merge: u64,
    /// Open requests in this lane now, whatever the window.
    pub open: u64,
    /// Of those merged, the ones deployed to at least one environment, the
    /// ones an environment rolled back, and the ones a later request
    /// reverted (format 53). The last two over `merged` are the lane's
    /// rollback and revert rates.
    #[serde(default)]
    pub deployed: u64,
    #[serde(default)]
    pub rolled_back: u64,
    #[serde(default)]
    pub reverted: u64,
    /// Of those merged, the ones a person confirmed caused an incident: the
    /// lane's escaped defects (format 60).
    #[serde(default)]
    pub escaped: u64,
    /// Of those merged, the ones something on or after the request showed
    /// the lane misjudged, and how many showed each signal.
    #[serde(default)]
    pub disagreed: DisagreementCount,
    /// Of those a lane-based merge would have merged, the ones that
    /// disagreed: the lane's shadow misses.
    #[serde(default)]
    pub would_merge_disagreed: u64,
}

/// What showed, on a merged root's request or after its merge, that the
/// lane it merged in misjudged it. Read from the root's tree and records;
/// none of it is written for the purpose.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disagreement {
    /// A review of the request found something it sent back as a fix.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub review_fix: bool,
    /// A holdout scenario failed on a head of the request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub holdout_failed: bool,
    /// A person sent the request back for changes. Counted from format 55.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changes_requested: bool,
    /// The default branch went red with this merge as the only suspect.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub broke_main: bool,
    /// An environment went back to a commit without the merge.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rolled_back: bool,
    /// A later request reverted it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reverted: bool,
    /// A person confirmed it caused an incident (format 60).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub incident: bool,
}

impl Disagreement {
    pub fn any(&self) -> bool {
        self.review_fix
            || self.holdout_failed
            || self.changes_requested
            || self.broke_main
            || self.rolled_back
            || self.reverted
            || self.incident
    }
}

/// Merged roots that disagreed with their lane, and how many showed each
/// signal. A root with several signals counts once in `roots`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisagreementCount {
    pub roots: u64,
    pub review_fix: u64,
    pub holdout_failed: u64,
    pub changes_requested: u64,
    pub broke_main: u64,
    pub rolled_back: u64,
    pub reverted: u64,
    #[serde(default)]
    pub incident: u64,
}

impl DisagreementCount {
    fn add(&mut self, d: Disagreement) {
        if !d.any() {
            return;
        }
        self.roots += 1;
        self.review_fix += u64::from(d.review_fix);
        self.holdout_failed += u64::from(d.holdout_failed);
        self.changes_requested += u64::from(d.changes_requested);
        self.broke_main += u64::from(d.broke_main);
        self.rolled_back += u64::from(d.rolled_back);
        self.reverted += u64::from(d.reverted);
        self.incident += u64::from(d.incident);
    }
}

/// A merged root in the window that disagreed with its lane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disagreed {
    pub item: ItemId,
    pub lane: Lane,
    pub would_merge: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<u64>,
    pub at_ms: u64,
    pub signals: Disagreement,
}

/// Whether a lane-based merge may be offered for a repo: enough low-lane
/// merges a lane-based merge would have taken, under the repo's current
/// rules, with none that disagreed. A change of rules starts the count
/// again, since the earlier merges were sorted by other rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneGate {
    pub target: Target,
    /// The current rules' version: the offset of their `lanes_set`.
    pub version: u64,
    /// Low-lane merges under these rules that a lane-based merge would have taken.
    pub shadow: u64,
    /// Of those, the ones that disagreed.
    pub disagreed: u64,
    pub needed: u64,
    pub open: bool,
    /// The disagreeing roots, newest first, at most [`MAX_GATE_ROOTS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<ItemId>,
}

/// Disagreeing roots a gate names, and disagreeing merges the window lists.
pub const MAX_GATE_ROOTS: usize = 20;
pub const MAX_DISAGREED: usize = 50;

/// The shadow record of the lanes over a window: one count per lane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneStats {
    pub from_ms: u64,
    pub to_ms: u64,
    pub lanes: Vec<LaneCount>,
    /// Merges in the window that disagreed with their lane, newest first, at
    /// most [`MAX_DISAGREED`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disagreed: Vec<Disagreed>,
    /// One gate per repo with lane rules, whatever the window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gates: Vec<LaneGate>,
}

/// Whether the normalised `glob` matches the normalised `path`. Both are repo
/// paths from the root; `*` matches any run of bytes within a segment, `?` one
/// byte, a `**` segment any number of segments, a trailing `/` everything
/// under a directory and `./` the whole repo. Bytes compare as they are, with
/// no case folding.
pub fn glob_matches(glob: &str, path: &str) -> bool {
    if glob == WHOLE_REPO {
        return true;
    }
    let mut g: Vec<&str> = glob.trim_end_matches('/').split('/').collect();
    if glob.ends_with('/') {
        g.push("**");
    }
    // Repeated `**` match what one does, and would only cost time.
    g.dedup_by(|a, b| *a == "**" && *b == "**");
    let p: Vec<&str> = path.split('/').collect();
    // `fit[j]`: the glob's segments from `i` match the path's from `j`.
    let mut fit = vec![false; p.len() + 1];
    fit[p.len()] = true;
    for seg in g.iter().rev() {
        let mut next = vec![false; p.len() + 1];
        if *seg == "**" {
            let mut any = false;
            for j in (0..=p.len()).rev() {
                any |= fit[j];
                next[j] = any;
            }
        } else {
            for j in 0..p.len() {
                next[j] = fit[j + 1] && segment_matches(seg.as_bytes(), p[j].as_bytes());
            }
        }
        fit = next;
    }
    fit[0]
}

/// One segment against a glob segment of `*` and `?`, greedy with one
/// backtrack point, so it stays linear in practice.
fn segment_matches(g: &[u8], s: &[u8]) -> bool {
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while j < s.len() {
        match g.get(i) {
            Some(b'*') => {
                star = Some((i, j));
                i += 1;
            }
            Some(c) if *c == b'?' || *c == s[j] => {
                i += 1;
                j += 1;
            }
            _ => match star {
                Some((si, sj)) => {
                    i = si + 1;
                    j = sj + 1;
                    star = Some((si, sj + 1));
                }
                None => return false,
            },
        }
    }
    g[i..].iter().all(|c| *c == b'*')
}

/// A changed path normalised, or none when it names no file in the repo.
pub(super) fn file_path(path: &str) -> Option<String> {
    normalise(path).filter(|p| p != WHOLE_REPO && !p.ends_with('/'))
}

/// One path's lane and why: a built-in path is high, else the highest rule
/// that matches it (the earliest of equals), else the default.
fn path_lane(rules: Option<&LaneRules>, path: &str) -> (Lane, LaneWhy) {
    let at = |by| LaneWhy {
        path: Some(path.to_owned()),
        ..LaneWhy::by(by)
    };
    if BUILT_IN_HIGH.iter().any(|g| glob_matches(g, path)) {
        return (Lane::High, at(LaneBy::BuiltIn));
    }
    let Some(rules) = rules else {
        return (Lane::High, at(LaneBy::Default));
    };
    let mut best: Option<(Lane, usize)> = None;
    for (i, r) in rules.rules.iter().enumerate() {
        if r.paths.iter().any(|g| glob_matches(g, path))
            && best.is_none_or(|(lane, _)| r.lane > lane)
        {
            best = Some((r.lane, i));
        }
    }
    match best {
        Some((lane, i)) => (
            lane,
            LaneWhy {
                rule: Some(i),
                ..at(LaneBy::Rule)
            },
        ),
        None => (rules.default, at(LaneBy::Default)),
    }
}

/// The lane a request's changes reach: the highest any path or label reaches.
/// Labels only add rules that fire, so they can raise the lane, never lower
/// it. The first path, then label, to reach that lane is the reason.
fn lane_of(rules: Option<&LaneRules>, c: &ChangesNote) -> (Lane, LaneWhy) {
    if c.truncated {
        return (Lane::High, LaneWhy::by(LaneBy::Truncated));
    }
    if c.paths.is_empty() {
        return (Lane::High, LaneWhy::by(LaneBy::NoChanges));
    }
    let mut best: Option<(Lane, LaneWhy)> = None;
    let mut take = |lane: Lane, why: LaneWhy| {
        if best.as_ref().is_none_or(|(b, _)| lane > *b) {
            best = Some((lane, why));
        }
    };
    for p in &c.paths {
        let (lane, why) = path_lane(rules, p);
        take(lane, why);
    }
    for (i, r) in rules.iter().flat_map(|r| r.rules.iter()).enumerate() {
        if let Some(l) = c
            .labels
            .iter()
            .find(|l| r.labels.iter().any(|x| x.eq_ignore_ascii_case(l)))
        {
            take(
                r.lane,
                LaneWhy {
                    rule: Some(i),
                    label: Some(l.clone()),
                    ..LaneWhy::by(LaneBy::Rule)
                },
            );
        }
    }
    best.unwrap_or((Lane::High, LaneWhy::by(LaneBy::NoChanges)))
}

/// The lane rules a `lanes_set` for `target` would keep, checked as the fold
/// checks them: bounds, globs normalised, every rule naming a path or a
/// label. The replay judges a candidate with the same checks, so it never
/// judges rules that could not be set.
pub fn check_lane_rules(target: &Target, rules: &[LaneRule]) -> Result<Vec<LaneRule>, Reject> {
    if target.source.is_empty() || target.repo.is_empty() {
        return Err(Reject::MissingField);
    }
    if target.source.len() > MAX_PR_REF || target.repo.len() > MAX_PR_REF {
        return Err(Reject::TooLong);
    }
    if rules.len() > MAX_LANE_RULES
        || rules.iter().any(|r| {
            r.paths.len() > MAX_LANE_GLOBS
                || r.labels.len() > MAX_LANE_LABELS
                || r.elements.len() > MAX_LANE_ELEMENTS
        })
    {
        return Err(Reject::LimitReached);
    }
    if rules.iter().any(|r| {
        r.paths
            .iter()
            .chain(&r.elements)
            .any(|g| g.len() > MAX_LANE_GLOB)
            || r.labels.iter().any(|l| l.len() > MAX_LABEL_LEN)
    }) {
        return Err(Reject::TooLong);
    }
    let mut kept = Vec::with_capacity(rules.len());
    for r in rules {
        if r.paths.is_empty() && r.labels.is_empty() && r.elements.is_empty() {
            return Err(Reject::BadLane);
        }
        let elements: Vec<String> = r.elements.iter().map(|g| g.trim().to_owned()).collect();
        if elements
            .iter()
            .any(|g| g.is_empty() || g.chars().any(|c| c.is_whitespace() || c.is_control()))
        {
            return Err(Reject::BadLane);
        }
        let mut paths = Vec::with_capacity(r.paths.len());
        for g in &r.paths {
            paths.push(normalise(g.trim()).ok_or(Reject::BadLane)?);
        }
        if r.labels
            .iter()
            .any(|l| l.trim().is_empty() || l.chars().any(char::is_control))
        {
            return Err(Reject::BadLane);
        }
        kept.push(LaneRule {
            paths,
            labels: r.labels.clone(),
            elements,
            lane: r.lane,
        });
    }
    Ok(kept)
}

impl State {
    /// The lane rules for a repo, if a person set any.
    pub fn lanes_for(&self, target: &Target) -> Option<&LaneRules> {
        if let Some(c) = self.lane_candidate.as_ref().filter(|c| c.target == *target) {
            return Some(c);
        }
        self.lanes.iter().find(|l| l.target == *target)
    }

    /// Puts `rules` in force for their repo for the rest of this fold, over
    /// any `lanes_set`: what a policy replay folds the log with
    /// (docs/work-tracker.md#replaying-a-policy). No record sets it and it is
    /// not part of the state's serialized form.
    pub fn with_lane_candidate(&mut self, rules: LaneRules) {
        self.lane_candidate = Some(rules);
    }

    /// [`State::lane`] without what it would have done, so `merge_ready` can
    /// read a root's lane.
    pub(super) fn lane_reached(&self, root: &ItemId) -> Option<LaneReached> {
        let r = self.items.get(root)?;
        if r.parent.is_some() {
            return None;
        }
        let pr = r.pr.clone()?;
        let rules = r.target.as_ref().and_then(|t| self.lanes_for(t));
        let evidence = self.current_evidence(root).map(|e| e.head.clone());
        let changes = r
            .changes
            .as_ref()
            .filter(|c| c.pr == pr && evidence.as_ref().is_none_or(|h| *h == c.head));
        let head = evidence.or_else(|| changes.map(|c| c.head.clone()));
        let (lane, why) = match changes {
            Some(c) => lane_of(rules, c),
            None => (Lane::High, LaneWhy::by(LaneBy::NoChanges)),
        };
        // From format 61 a structural request is high, whatever its paths.
        let (lane, why) = match self.structure_lane(root) {
            Some(s) => (Lane::High, s),
            None => (lane, why),
        };
        Some(LaneReached {
            pr,
            head,
            lane,
            why,
            changes: changes.is_some(),
            rules: rules.map(|l| l.version),
        })
    }

    /// The lane of the request a root reports, from its newest changes and
    /// the lane rules of its repo now. None for an item that is not a root or
    /// reports no request. Changes for another request, or for another head
    /// than CI's evidence is on, are no changes: the lane is `high`.
    pub fn lane(&self, root: &ItemId) -> Option<LaneView> {
        let LaneReached {
            pr,
            head,
            lane,
            why,
            changes,
            rules,
        } = self.lane_reached(root)?;
        // `merge_ready` stands on the evidence's head, which the changes are
        // on whenever both are known.
        let would_merge = lane == Lane::Low && changes && self.merge_ready(root);
        Some(LaneView {
            pr,
            head,
            lane,
            why,
            would_merge,
            rules,
        })
    }

    /// Merges per lane whose `pr_status` was written in `from_ms..to_ms`,
    /// and the open roots in each lane now; the merges in the window that
    /// disagreed with their lane; and each repo's gate for a lane-based merge.
    pub fn lane_stats(&self, from_ms: u64, to_ms: u64) -> LaneStats {
        let mut lanes: Vec<LaneCount> = Lane::ALL
            .iter()
            .map(|&lane| LaneCount {
                lane,
                merged: 0,
                would_merge: 0,
                open: 0,
                deployed: 0,
                rolled_back: 0,
                reverted: 0,
                escaped: 0,
                disagreed: DisagreementCount::default(),
                would_merge_disagreed: 0,
            })
            .collect();
        let broke = self.sole_suspects();
        let mut disagreed = Vec::new();
        // `Lane::ALL` is in the enum's order, so a lane is its own index.
        for it in self.items.values() {
            if let Some(o) = &it.lane_at_merge
                && (from_ms..to_ms).contains(&o.at_ms)
            {
                let d = self.disagreement_with(&it.id, &broke);
                let c = &mut lanes[o.lane as usize];
                c.merged += 1;
                c.would_merge += u64::from(o.would_merge);
                c.deployed += u64::from(!it.deploys.is_empty());
                c.rolled_back += u64::from(it.rollbacks > 0);
                c.reverted += u64::from(it.reverted.is_some());
                c.escaped += u64::from(!it.incidents.is_empty());
                c.disagreed.add(d);
                c.would_merge_disagreed += u64::from(o.would_merge && d.any());
                if d.any() {
                    disagreed.push(Disagreed {
                        item: it.id.clone(),
                        lane: o.lane,
                        would_merge: o.would_merge,
                        rules: o.rules,
                        at_ms: o.at_ms,
                        signals: d,
                    });
                }
            }
            if it.closed.is_none()
                && let Some(v) = self.lane(&it.id)
            {
                lanes[v.lane as usize].open += 1;
            }
        }
        disagreed.sort_by(|a, b| b.at_ms.cmp(&a.at_ms).then_with(|| a.item.cmp(&b.item)));
        disagreed.truncate(MAX_DISAGREED);
        let gates = self
            .lanes
            .iter()
            .map(|r| self.gate_with(r, &broke, LANE_GATE_MERGES))
            .collect();
        LaneStats {
            from_ms,
            to_ms,
            lanes,
            disagreed,
            gates,
        }
    }

    /// What showed that a merged root's lane misjudged it, or None for a
    /// root that did not merge with a lane.
    pub fn disagreement(&self, root: &ItemId) -> Option<Disagreement> {
        self.items.get(root)?.lane_at_merge.as_ref()?;
        Some(self.disagreement_with(root, &self.sole_suspects()))
    }

    /// The gate for a lane-based merge in `target`, or None for a repo with
    /// no lane rules.
    pub fn lane_gate(&self, target: &Target) -> Option<LaneGate> {
        let rules = self.lanes_for(target)?;
        Some(self.gate_with(rules, &self.sole_suspects(), LANE_GATE_MERGES))
    }

    /// Roots that were the only merge since green when a `fix_main` opened:
    /// the red is theirs.
    pub(super) fn sole_suspects(&self) -> BTreeSet<&ItemId> {
        self.items
            .values()
            .filter_map(|it| match it.fix_main.as_ref()?.suspects.as_slice() {
                [one] => Some(one),
                _ => None,
            })
            .collect()
    }

    fn disagreement_with(&self, root: &ItemId, broke: &BTreeSet<&ItemId>) -> Disagreement {
        let Some(r) = self.items.get(root) else {
            return Disagreement::default();
        };
        let mut d = Disagreement {
            changes_requested: r.changes_asked > 0,
            broke_main: broke.contains(root),
            rolled_back: r.rollbacks > 0,
            reverted: r.reverted.is_some(),
            incident: !r.incidents.is_empty(),
            ..Disagreement::default()
        };
        // A review's fix and a holdout's fix are both children of the root
        // that carry the offset they came from; a holdout's id is derived
        // from the root and that offset.
        for c in r.children.iter().filter_map(|c| self.items.get(c)) {
            if c.work != WorkKind::Fix {
                continue;
            }
            let Some(at) = c.finding else { continue };
            if c.id == derived_id("holdout-fix", root, at) {
                d.holdout_failed = true;
            } else {
                d.review_fix = true;
            }
        }
        d
    }

    pub(super) fn gate_with(
        &self,
        rules: &LaneRules,
        broke: &BTreeSet<&ItemId>,
        needed: u64,
    ) -> LaneGate {
        let mut shadow = 0;
        let mut roots: Vec<(u64, &ItemId)> = Vec::new();
        for it in self.items.values() {
            let Some(o) = &it.lane_at_merge else { continue };
            if o.lane != Lane::Low
                || !o.would_merge
                || o.rules != Some(rules.version)
                || it.target.as_ref() != Some(&rules.target)
            {
                continue;
            }
            shadow += 1;
            if self.disagreement_with(&it.id, broke).any() {
                roots.push((o.at, &it.id));
            }
        }
        roots.sort_by(|a, b| b.cmp(a));
        let disagreed = roots.len() as u64;
        LaneGate {
            target: rules.target.clone(),
            version: rules.version,
            shadow,
            disagreed,
            needed,
            open: shadow >= needed && disagreed == 0,
            roots: roots
                .into_iter()
                .take(MAX_GATE_ROOTS)
                .map(|(_, i)| i.clone())
                .collect(),
        }
    }

    /// Folds `lanes_set`: a person's lane rules for one repo. Every check
    /// runs before the first change.
    pub(super) fn lanes_set(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        target: &Target,
        rules: &[LaneRule],
        default: Option<Lane>,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        let kept = check_lane_rules(target, rules)?;
        let at = self.lanes.iter().position(|l| l.target == *target);
        if kept.is_empty() {
            // An empty list removes the repo's rules; a default alone would
            // make every path one lane with no rule saying so.
            if default.is_some() {
                return Err(Reject::BadLane);
            }
            let Some(i) = at else {
                return Err(Reject::NoChange);
            };
            self.lanes.remove(i);
            return Ok(());
        }
        let set = LaneRules {
            target: target.clone(),
            rules: kept,
            default: default.unwrap_or(Lane::High),
            version: offset,
        };
        match at {
            Some(i) => self.lanes[i] = set,
            None if self.lanes.len() >= MAX_LANE_SCOPES => return Err(Reject::LimitReached),
            None => self.lanes.push(set),
        }
        Ok(())
    }

    /// Folds `pr_changes`: the paths and labels ingest read on the head of a
    /// root's request. Only the tracker writes it. The same contents again
    /// are a duplicate; newer ones replace the older.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn pr_changes(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        [pr, head]: [&String; 2],
        paths: &[String],
        truncated: bool,
        labels: &[String],
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Tracker {
            return Err(Reject::ActorNotAllowed);
        }
        if pr.is_empty() || head.is_empty() {
            return Err(Reject::MissingField);
        }
        if paths.len() > MAX_CHANGED_PATHS || labels.len() > MAX_LABELS {
            return Err(Reject::LimitReached);
        }
        if pr.len() > MAX_PR_REF
            || head.len() > MAX_HEAD
            || paths.iter().any(|p| p.len() > MAX_CHANGED_PATH)
            || labels.iter().any(|l| l.len() > MAX_LABEL_LEN)
        {
            return Err(Reject::TooLong);
        }
        if labels.iter().any(|l| l.is_empty()) {
            return Err(Reject::MissingField);
        }
        let mut kept = Vec::with_capacity(paths.len());
        for p in paths {
            kept.push(file_path(p).ok_or(Reject::MissingField)?);
        }
        kept.sort();
        kept.dedup();
        let mut labels = labels.to_vec();
        labels.sort();
        labels.dedup();
        let it = self.upstream_sync(item, rec)?;
        if it.pr.as_deref() != Some(pr.as_str()) {
            return Err(Reject::WrongPr);
        }
        let note = ChangesNote {
            pr: pr.clone(),
            head: head.clone(),
            paths: kept,
            truncated,
            labels,
            at: offset,
        };
        if it.changes.as_ref().is_some_and(|c| {
            ChangesNote {
                at: c.at,
                ..note.clone()
            } == *c
        }) {
            return Err(Reject::Duplicate);
        }
        it.changes = Some(note);
        Ok(())
    }
}
