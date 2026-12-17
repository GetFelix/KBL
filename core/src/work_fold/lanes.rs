//! Risk lanes in shadow mode (format 38). A person gives a repo lane rules
//! over changed paths and labels; ingest records the paths and labels of each
//! request's head as `pr_changes`. The fold reads a root's lane from the two
//! on every read, so a replay gives the same lane, and keeps on a merged root
//! the lane it merged in and whether a lane-based merge would have merged it.
//! Nothing here changes `merge_ready`, arming or any other read: the lane is
//! evidence for a later decision to let low-lane requests merge on their own.

use serde::{Deserialize, Serialize};

use super::{Reject, State};
use crate::names::ItemId;
use crate::overlap::{WHOLE_REPO, normalise};
use crate::work::{
    Actor, Lane, LaneRule, MAX_CHANGED_PATH, MAX_CHANGED_PATHS, MAX_HEAD, MAX_LABEL_LEN,
    MAX_LABELS, MAX_LANE_GLOB, MAX_LANE_GLOBS, MAX_LANE_LABELS, MAX_LANE_RULES, MAX_LANE_SCOPES,
    MAX_PR_REF, Target, WorkLogged,
};

/// Paths that are always `high`, whatever a repo's rules say: CI's own
/// configuration. A request that changes it changes the checks whose
/// evidence a low lane would trust, so no rule may lower it.
pub const BUILT_IN_HIGH: [&str; 7] = [
    ".github/workflows/",
    ".github/actions/",
    ".gitlab-ci.yml",
    ".circleci/",
    ".buildkite/",
    "azure-pipelines.yml",
    "Jenkinsfile",
];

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
}

impl LaneWhy {
    fn by(by: LaneBy) -> Self {
        LaneWhy {
            by,
            rule: None,
            path: None,
            label: None,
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
}

/// The shadow record of the lanes over a window: one count per lane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneStats {
    pub from_ms: u64,
    pub to_ms: u64,
    pub lanes: Vec<LaneCount>,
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
fn file_path(path: &str) -> Option<String> {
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

impl State {
    /// The lane rules for a repo, if a person set any.
    pub fn lanes_for(&self, target: &Target) -> Option<&LaneRules> {
        self.lanes.iter().find(|l| l.target == *target)
    }

    /// The lane of the request a root reports, from its newest changes and
    /// the lane rules of its repo now. None for an item that is not a root or
    /// reports no request. Changes for another request, or for another head
    /// than CI's evidence is on, are no changes: the lane is `high`.
    pub fn lane(&self, root: &ItemId) -> Option<LaneView> {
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
        // `merge_ready` stands on the evidence's head, which the changes are
        // on whenever both are known.
        let would_merge = lane == Lane::Low && changes.is_some() && self.merge_ready(root);
        Some(LaneView {
            pr,
            head,
            lane,
            why,
            would_merge,
            rules: rules.map(|l| l.version),
        })
    }

    /// Merges per lane whose `pr_status` was written in `from_ms..to_ms`,
    /// and the open roots in each lane now.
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
            })
            .collect();
        // `Lane::ALL` is in the enum's order, so a lane is its own index.
        for it in self.items.values() {
            if let Some(o) = &it.lane_at_merge
                && (from_ms..to_ms).contains(&o.at_ms)
            {
                let c = &mut lanes[o.lane as usize];
                c.merged += 1;
                c.would_merge += u64::from(o.would_merge);
                c.deployed += u64::from(!it.deploys.is_empty());
                c.rolled_back += u64::from(it.rollbacks > 0);
                c.reverted += u64::from(it.reverted.is_some());
            }
            if it.closed.is_none()
                && let Some(v) = self.lane(&it.id)
            {
                lanes[v.lane as usize].open += 1;
            }
        }
        LaneStats {
            from_ms,
            to_ms,
            lanes,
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
        if target.source.is_empty() || target.repo.is_empty() {
            return Err(Reject::MissingField);
        }
        if target.source.len() > MAX_PR_REF || target.repo.len() > MAX_PR_REF {
            return Err(Reject::TooLong);
        }
        if rules.len() > MAX_LANE_RULES
            || rules
                .iter()
                .any(|r| r.paths.len() > MAX_LANE_GLOBS || r.labels.len() > MAX_LANE_LABELS)
        {
            return Err(Reject::LimitReached);
        }
        if rules.iter().any(|r| {
            r.paths.iter().any(|g| g.len() > MAX_LANE_GLOB)
                || r.labels.iter().any(|l| l.len() > MAX_LABEL_LEN)
        }) {
            return Err(Reject::TooLong);
        }
        let mut kept = Vec::with_capacity(rules.len());
        for r in rules {
            if r.paths.is_empty() && r.labels.is_empty() {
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
                lane: r.lane,
            });
        }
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
