//! What a card or row says about an item, as text. The board and the list both read these,
//! so a card and a row cannot disagree.

use std::collections::BTreeMap;

use crate::model::ItemRow;

/// Splits `owner/repo#n` into its parts, as the TypeScript page's `REPO_REF` does.
fn repo_ref(up: &str) -> Option<(&str, &str, &str)> {
    let (path, n) = up.split_once('#')?;
    let (owner, repo) = path.split_once('/')?;
    let word = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    (word(owner) && word(repo) && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .then_some((owner, repo, n))
}

/// The upstream reference people say aloud: `GetFelix/felix#1694` is `felix#1694`. Ids with no repo stay as they are.
pub fn upstream_ref(i: &ItemRow) -> Option<String> {
    let up = i.upstream.as_deref().filter(|u| !u.is_empty())?;
    Some(match repo_ref(up) {
        Some((_, repo, n)) => format!("{repo}#{n}"),
        None => up.to_string(),
    })
}

/// The upstream issue's address, only for a GitHub id that names its repository.
pub fn upstream_url(i: &ItemRow) -> Option<String> {
    let (owner, repo, n) = repo_ref(i.upstream.as_deref()?)?;
    (i.source.as_deref() == Some("github"))
        .then(|| format!("https://github.com/{owner}/{repo}/issues/{n}"))
}

/// What leads a card: the upstream reference, with the kind of work for a child; the KBL id when there is none.
pub fn lead(i: &ItemRow) -> String {
    let Some(r) = upstream_ref(i) else {
        return i.id.clone();
    };
    match (&i.parent, &i.work) {
        (Some(_), Some(work)) if !work.is_empty() => format!("{r} {work}"),
        _ => r,
    }
}

/// Time since `ms`, coarse on purpose: a card is read at a glance.
pub fn ago(ms: f64, now: f64) -> String {
    let s = ((now - ms) / 1000.0).round().max(0.0) as i64;
    if s < 60 {
        return "just now".into();
    }
    let m = (s as f64 / 60.0).round() as i64;
    if m < 60 {
        return format!("{m} min ago");
    }
    let h = (m as f64 / 60.0).round() as i64;
    if h < 24 {
        format!("{h} h ago")
    } else {
        format!("{} d ago", (h as f64 / 24.0).round() as i64)
    }
}

/// A heartbeat older than this reads as silence: three of the supervisor's one-minute beats missed.
pub const BEAT_STALE_MS: f64 = 3.0 * 60_000.0;

/// What the supervisor's last heartbeat says about a worker's process.
#[derive(Clone, Debug, PartialEq)]
pub struct Beat {
    /// Beats stopped coming; the process may be gone or the supervisor down.
    pub silent: bool,
    pub text: String,
}

/// The recorded heartbeat as words: `process running` while beats are recent, `no heartbeat
/// for 7 min` after. None when none was ever recorded, which is also what a hosted worker has.
pub fn beat(alive_ms: Option<f64>, now: f64) -> Option<Beat> {
    let alive = alive_ms?;
    if now - alive <= BEAT_STALE_MS {
        return Some(Beat {
            silent: false,
            text: "process running".into(),
        });
    }
    let quiet = ago(alive, now);
    Some(Beat {
        silent: true,
        text: format!(
            "no heartbeat for {}",
            quiet.strip_suffix(" ago").unwrap_or(&quiet)
        ),
    })
}

/// `Root blocker, holds up 3`, or None for an item that holds nothing back.
pub fn holds_up_text(i: &ItemRow) -> Option<String> {
    let n = i.holds_up.unwrap_or(0);
    (n > 0).then(|| {
        format!(
            "{} up {n}",
            if i.root_blocker {
                "Root blocker, holds"
            } else {
                "Holds"
            }
        )
    })
}

/// A screen reader's name for an item: its lead, the id when the log has no such item.
pub fn name_of(items: &[ItemRow], id: &str) -> String {
    items
        .iter()
        .find(|i| i.id == id)
        .map_or_else(|| id.to_string(), lead)
}

/// Who holds the item, on which attempt, and how long it has been quiet. None when no agent holds it.
pub fn working_line(i: &ItemRow, now: f64) -> Option<String> {
    let holder = i.holder.as_deref()?;
    let attempt = i.held_attempt.filter(|a| *a > 0)?;
    let quiet = i
        .active_ms
        .filter(|ms| *ms != 0.0)
        .map(|ms| format!(", last tracker write {}", ago(ms, now)))
        .unwrap_or_default();
    let alive = beat(i.holder_alive_ms, now)
        .map(|b| format!(", {}", b.text))
        .unwrap_or_default();
    Some(format!("{holder} working, attempt {attempt}{quiet}{alive}"))
}

/// The work under a root, for its chip and strip.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChildSummary {
    pub total: usize,
    pub done: usize,
    /// Children a person has to answer for.
    pub needs_you: usize,
    /// The first child an agent holds.
    pub working: Option<ItemRow>,
    pub kids: Vec<ItemRow>,
}

/// The work under each root, grandchildren included, from every item the log has (not only
/// the ones shown).
pub fn child_index(items: &[ItemRow]) -> BTreeMap<String, Vec<ItemRow>> {
    let by_id: BTreeMap<&str, &ItemRow> = items.iter().map(|i| (i.id.as_str(), i)).collect();
    let mut by: BTreeMap<String, Vec<ItemRow>> = BTreeMap::new();
    for i in items {
        let mut top = i;
        let mut hops = 0;
        while let Some(p) = top.parent.as_deref().and_then(|p| by_id.get(p)) {
            if hops >= 8 {
                break;
            }
            top = p;
            hops += 1;
        }
        if top.id != i.id {
            by.entry(top.id.clone()).or_default().push(i.clone());
        }
    }
    by
}

pub fn summarize(kids: &[ItemRow]) -> ChildSummary {
    ChildSummary {
        total: kids.len(),
        done: kids
            .iter()
            .filter(|k| k.stage == "done" || k.stage == "closed")
            .count(),
        needs_you: kids.iter().filter(|k| k.stage == "needs_you").count(),
        working: kids.iter().find(|k| k.holder.is_some()).cloned(),
        kids: kids.to_vec(),
    }
}

/// The chip on a root: `2 of 3 done`, plus what in there needs a person.
pub fn chip_text(c: &ChildSummary) -> String {
    let n = if c.total == 1 {
        "1 sub-task".to_string()
    } else {
        format!("{} sub-tasks", c.total)
    };
    let extra = if c.needs_you > 0 {
        format!(", {} need you", c.needs_you)
    } else {
        String::new()
    };
    format!("{n}, {} done{extra}", c.done)
}

/// Why an item waits on a person, as the page says it.
pub fn needs_text(needs: Option<&str>) -> String {
    let Some(n) = needs.filter(|n| !n.is_empty()) else {
        return String::new();
    };
    match n {
        "question" => "An agent asked a question",
        "unclear" => "Triage could not settle what it is",
        "over_budget" => "Over its budget",
        "dependency_dropped" => "Something it waits on was dropped",
        "tries_used" => "Its attempt used its tries",
        "no_open_attempt" => "No attempt is open",
        "left_scope" => "The issue left its intake rule",
        "check_failed" => "A check failed",
        "flagged" => "A person moved it here",
        "merge_disputed" => "Marked merged, but upstream shows it open",
        "taken" => "Taken by a person",
        "plan_waiting" => "Its plan waits for approval",
        "structure_ruling" => "It adds links between components that a person has not approved",
        other => return other.replace('_', " "),
    }
    .to_string()
}

/// Why the item waits on a person, naming who took it when that is the reason.
pub fn needs_line(i: &ItemRow) -> String {
    if let (Some("flagged"), Some(w)) = (i.needs.as_deref(), &i.wait) {
        return if w.why == "waits_on_outside" {
            "An agent released it: it waits on something outside".into()
        } else {
            "An agent released it: it waits on a person".into()
        };
    }
    match (i.needs.as_deref(), i.assignee_person()) {
        (Some("taken"), Some(who)) => format!("Taken by {who}"),
        (needs, _) => needs_text(needs),
    }
}

/// Up to two initials for an assignee chip: `ana lopez` is AL, `ana` is AN.
pub fn initials(name: &str) -> String {
    let parts: Vec<&str> = name
        .split(|c: char| c.is_whitespace() || matches!(c, '.' | '_' | '-'))
        .filter(|p| !p.is_empty())
        .collect();
    let letters: String = match parts.as_slice() {
        [a, b, ..] => a.chars().take(1).chain(b.chars().take(1)).collect(),
        [a] => a.chars().take(2).collect(),
        [] => "?".into(),
    };
    letters.to_uppercase()
}

/// Why a card is not moving: what it waits on, the failed check, or the person it waits for.
/// Empty when nothing holds it.
pub fn reason_line(i: &ItemRow, waits: Option<&str>) -> String {
    if let Some(w) = waits.filter(|w| !w.is_empty()) {
        return format!("waits on {w}");
    }
    if i.needs.as_deref().is_none_or(str::is_empty) {
        return String::new();
    }
    if let (Some("check_failed"), Some(check)) = (i.needs.as_deref(), i.failing_check.as_deref()) {
        return format!("Check failed: {check}");
    }
    needs_line(i)
}

/// The items this one is related to, as `Related: felix#376, felix#1505`; None when it has none.
pub fn related_line(i: &ItemRow, items: &[ItemRow], shown: usize) -> Option<String> {
    if i.related.is_empty() {
        return None;
    }
    let names: Vec<String> = i
        .related
        .iter()
        .take(shown)
        .map(|id| name_of(items, id))
        .collect();
    let more = if i.related.len() > shown {
        format!(" and {} more", i.related.len() - shown)
    } else {
        String::new()
    };
    Some(format!("Related: {}{more}", names.join(", ")))
}

/// A pull request reference as recorded, `owner/repo#N` or a pull request address, as a label
/// and its address.
pub fn parse_pr(pr: &str) -> (String, Option<String>) {
    if let Some((owner, repo, n)) = repo_ref(pr) {
        return (
            format!("#{n}"),
            Some(format!("https://github.com/{owner}/{repo}/pull/{n}")),
        );
    }
    if let Some(rest) = pr
        .strip_prefix("https://")
        .or_else(|| pr.strip_prefix("http://"))
    {
        let scheme = &pr[..pr.len() - rest.len()];
        let parts: Vec<&str> = rest.splitn(5, '/').collect();
        let word = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        };
        if parts.len() >= 4
            && !parts[0].is_empty()
            && word(parts[1])
            && word(parts[2])
            && parts[3] == "pull"
        {
            let tail = parts.get(4).copied().unwrap_or("");
            let n: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
            let after = &tail[n.len()..];
            if !n.is_empty()
                && (after.is_empty() || after.starts_with(['/', '?', '#']))
                && !pr.contains(char::is_whitespace)
            {
                let url = format!("{scheme}{}/{}/{}/pull/{n}", parts[0], parts[1], parts[2]);
                return (format!("{}/{}#{n}", parts[1], parts[2]), Some(url));
            }
        }
    }
    match pr.rsplit_once('#') {
        Some((_, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => {
            (format!("#{n}"), None)
        }
        _ => (pr.to_string(), None),
    }
}

/// The two open-request states the board badges, from core's `pr_waits`. None for any other.
pub fn pr_waits_text(i: &ItemRow) -> Option<&'static str> {
    match i.pr_waits.as_deref() {
        Some("ci_green_no_reviewer") => Some("CI green, no reviewer"),
        Some("approved_not_merged") => Some("Approved, not merged"),
        _ => None,
    }
}

/// The pull request as `PR #2300` with what upstream shows: merged, closed, or the checks.
pub fn pr_text(i: &ItemRow) -> Option<String> {
    let pr = i.pr.as_deref()?;
    let n = parse_pr(pr).0;
    // The badge says these two, so the line does not say them again.
    if pr_waits_text(i).is_some() {
        return Some(format!("PR {n}"));
    }
    // Open is said, so a finished item whose request is still open never reads as merged.
    let phase = i
        .pr_phase
        .as_deref()
        .filter(|p| matches!(*p, "merged" | "closed" | "open"))
        .unwrap_or("");
    let open = phase == "open" || phase.is_empty();
    // A failed check stays on the line with the fix opened for it, whatever stage the item is in.
    let fix = i.check_tries.last().and_then(|t| t.fix.as_deref());
    let checks = if !open {
        String::new()
    } else {
        match i.pr_checks.as_deref() {
            Some("green") => "checks pass".into(),
            Some("red") => fix.map_or("checks fail".into(), |f| format!("checks fail, fix {f}")),
            Some("pending") => "checks running".into(),
            _ => String::new(),
        }
    };
    let who = match i.pr_review.as_deref() {
        Some("requested") => "waiting on the reviewer",
        Some("changes_requested") => "changes requested, waiting on the author",
        _ => "",
    };
    let conflicts = if phase == "open" && i.pr_mergeable.as_deref() == Some("conflicting") {
        "conflicts"
    } else {
        ""
    };
    let label = format!("PR {n}");
    Some(
        [label.as_str(), phase, &checks, conflicts, who]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
    )
}

/// What a person blocked the item on, such as `Blocked on azure-vms until 21 Nov: no credit`.
/// None when it has no block that still holds.
pub fn block_text(i: &ItemRow, now: f64) -> Option<String> {
    let b = i.block.as_ref()?;
    if b.until_ms.is_some_and(|u| u <= now) {
        return None;
    }
    let on = b
        .resource
        .as_deref()
        .map(|r| format!(" on {r}"))
        .unwrap_or_default();
    let until = b
        .until_ms
        .map(|u| format!(" until {}", crate::net::day_month(u)))
        .unwrap_or_default();
    Some(format!("Blocked{on}{until}: {}", b.reason))
}

/// The milestone and the class values a card shows. A value triage or a rule chose reads the
/// same as a person's: provenance is in the item panel.
fn class_text(i: &ItemRow) -> Vec<String> {
    let c = i.class_.as_ref();
    let needs = c
        .and_then(|c| c.needs.as_ref())
        .filter(|n| !n.values.is_empty())
        .map(|n| format!("Needs {}", n.values.join(", ")));
    [
        i.milestone.clone(),
        c.and_then(|c| c.item_type.as_ref())
            .map(|t| t.value.clone()),
        c.and_then(|c| c.area.as_ref()).map(|t| t.value.clone()),
        c.and_then(|c| c.size.as_ref()).map(|t| t.value.clone()),
        needs,
    ]
    .into_iter()
    .flatten()
    .filter(|s| !s.is_empty())
    .collect()
}

/// The small properties a card carries: tier, source, milestone, type, area, size, what the
/// work needs, pull request, and a block that still holds. The assignee has its own chip.
pub fn properties(i: &ItemRow, now: Option<f64>) -> Vec<String> {
    let tier = i.tier.or(i.proposed_tier).map(|t| format!("Tier {t}"));
    let mut out: Vec<String> = tier.into_iter().collect();
    out.extend(i.source.clone().filter(|s| !s.is_empty()));
    out.extend(class_text(i));
    out.extend(pr_text(i));
    if i.semantic_conflict {
        out.push("Semantic conflict".into());
    }
    if i.merge_ready {
        out.push("KBL review and checks clear".into());
    }
    out.extend(now.and_then(|n| block_text(i, n)));
    out
}

/// A root's stage as the panel and cards name it: a ready root is ready to fix, once triage is accepted.
pub fn root_stage_label(i: &ItemRow) -> String {
    if i.root && i.stage == "ready" {
        "Ready to fix".into()
    } else {
        crate::logic::stages::stage_label(&i.stage)
    }
}

/// Why a root skipped triage, or None: the rule that skipped it.
pub fn triage_skip_reason(i: &ItemRow) -> Option<String> {
    i.triage_skipped
        .as_ref()
        .filter(|_| i.root)
        .map(|r| format!("triage skipped by rule {r}"))
}

/// Why a root was accepted without a person, or None: the triage policy rule that did it.
pub fn admission_note(i: &ItemRow) -> Option<String> {
    i.admitted_by
        .as_ref()
        .filter(|_| i.root)
        .map(|r| format!("Admitted by policy {r}"))
}

/// The panel's Stage line: the stage, with how triage went when that still says something.
pub fn stage_line(i: &ItemRow) -> String {
    let stage = root_stage_label(i);
    if let Some(a) = admission_note(i) {
        return format!("{stage} ({})", a.to_lowercase());
    }
    if let Some(why) = triage_skip_reason(i) {
        return format!("{stage} ({why})");
    }
    // Once a fix is linked, triage's state is history and would contradict the pull request.
    match triage_chip(i).filter(|_| i.pr.is_none()) {
        Some(chip) => format!("{stage} ({})", chip.to_lowercase()),
        None => stage,
    }
}

/// The small chip text for a root's triage child, or None when it has none.
pub fn triage_chip(i: &ItemRow) -> Option<String> {
    if !i.root {
        return None;
    }
    if i.triage_skipped.is_some() {
        return Some("Triage skipped".into());
    }
    if i.admitted_by.is_some() {
        return Some("Admitted by policy".into());
    }
    i.triage.as_deref().map(|t| {
        format!(
            "Triage: {}",
            crate::logic::stages::stage_label(t).to_lowercase()
        )
    })
}

/// What a Blocked row waits on, as the list shows it after "waits on": each blocker's id, with
/// where it lives when that is not the row's own repo or source, and `release` when it waits
/// on a release.
pub fn waits_on(row: &crate::model::BlockedRow) -> String {
    row.waits_on
        .iter()
        .map(|b| {
            let r#where = match (&b.repo, &row.repo) {
                (Some(br), Some(own)) if br.source == own.source && br.repo == own.repo => {
                    String::new()
                }
                (Some(br), _) => format!("{}:{}", br.source, br.repo),
                (None, _) => match (&b.source, &row.source) {
                    (Some(bs), rs) if Some(bs) != rs.as_ref() => bs.clone(),
                    _ => String::new(),
                },
            };
            let note = [
                (!r#where.is_empty()).then(|| format!("({where})")),
                b.awaiting_release.then(|| "release".to_string()),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
            if note.is_empty() {
                b.id.clone()
            } else {
                format!("{} {note}", b.id)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::logic::group_by::tests_support::item;
    use crate::model::{Block, CheckTry, ClassNeeds, ItemClass, Tag};

    fn gh_root() -> ItemRow {
        ItemRow {
            id: "g0378517ddd9edf0f".into(),
            title: "Reads miss".into(),
            upstream: Some("GetFelix/felix#1694".into()),
            source: Some("github".into()),
            root: true,
            ..item("x")
        }
    }

    #[test]
    fn children_roll_up_under_their_top_root_with_a_progress_chip() {
        let root = gh_root();
        let triage = ItemRow {
            id: "g0378-t".into(),
            stage: "done".into(),
            parent: Some(root.id.clone()),
            work: Some("triage".into()),
            ..item("t")
        };
        let augment = ItemRow {
            id: "g0378-a".into(),
            stage: "needs_you".into(),
            parent: Some(root.id.clone()),
            needs: Some("question".into()),
            ..item("a")
        };
        let grand = ItemRow {
            parent: Some(triage.id.clone()),
            work: Some("fix".into()),
            ..item("g")
        };
        let idx = child_index(&[root.clone(), triage.clone(), augment, grand]);
        let ids: Vec<&str> = idx[&root.id].iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["g0378-t", "g0378-a", "g"]);
        assert_eq!(
            chip_text(&summarize(&idx[&root.id])),
            "3 sub-tasks, 1 done, 1 need you"
        );
        assert_eq!(chip_text(&summarize(&[triage])), "1 sub-task, 1 done");
    }

    #[test]
    fn the_working_line_names_the_agent_attempt_and_time_since_it_last_wrote() {
        let held = ItemRow {
            holder: Some("agent-1".into()),
            held_attempt: Some(2),
            active_ms: Some(1_000_000.0),
            ..gh_root()
        };
        assert_eq!(
            working_line(&held, 1_000_000.0 + 180_000.0).unwrap(),
            "agent-1 working, attempt 2, last tracker write 3 min ago"
        );
        let now = 1_000_000.0 + 360_000.0;
        let alive = ItemRow {
            holder_alive_ms: Some(now - 30_000.0),
            ..held.clone()
        };
        assert_eq!(
            working_line(&alive, now).unwrap(),
            "agent-1 working, attempt 2, last tracker write 6 min ago, process running"
        );
        let quiet = ItemRow {
            holder_alive_ms: Some(now - 300_000.0),
            ..held
        };
        assert_eq!(
            working_line(&quiet, now).unwrap(),
            "agent-1 working, attempt 2, last tracker write 6 min ago, no heartbeat for 5 min"
        );
        assert_eq!(working_line(&gh_root(), 0.0), None);
    }

    #[test]
    fn a_card_says_what_it_waits_on_an_edge_a_failed_check_or_a_person() {
        let root = gh_root();
        assert_eq!(reason_line(&root, Some("gw-31")), "waits on gw-31");
        let failed = ItemRow {
            needs: Some("check_failed".into()),
            failing_check: Some("clippy".into()),
            ..gh_root()
        };
        assert_eq!(reason_line(&failed, None), "Check failed: clippy");
        let asked = ItemRow {
            needs: Some("question".into()),
            ..gh_root()
        };
        assert_eq!(reason_line(&asked, None), "An agent asked a question");
        assert_eq!(reason_line(&root, None), "");
        let taken = ItemRow {
            needs: Some("taken".into()),
            assignee: Some(crate::model::Assignee::Person {
                person: "ana".into(),
            }),
            ..gh_root()
        };
        assert_eq!(reason_line(&taken, None), "Taken by ana");
    }

    fn pr(phase: &str, checks: &str) -> ItemRow {
        ItemRow {
            pr: Some("GetFelix/felix#2300".into()),
            pr_phase: Some(phase.into()),
            pr_checks: Some(checks.into()),
            ..gh_root()
        }
    }

    #[test]
    fn properties_list_tier_source_class_and_the_pull_request_with_its_checks() {
        assert_eq!(
            properties(
                &ItemRow {
                    tier: Some(2),
                    ..pr("open", "red")
                },
                None
            ),
            ["Tier 2", "github", "PR #2300, open, checks fail"]
        );
        assert_eq!(
            properties(
                &ItemRow {
                    merge_ready: true,
                    ..pr("open", "green")
                },
                None
            ),
            [
                "github",
                "PR #2300, open, checks pass",
                "KBL review and checks clear"
            ]
        );
        assert!(properties(&item("a"), None).is_empty());
        assert_eq!(
            properties(
                &ItemRow {
                    pr_mergeable: Some("conflicting".into()),
                    ..pr("open", "green")
                },
                None
            ),
            ["github", "PR #2300, open, checks pass, conflicts"]
        );
        assert_eq!(
            properties(
                &ItemRow {
                    pr_mergeable: Some("conflicting".into()),
                    pr_checks: None,
                    ..pr("merged", "")
                },
                None
            ),
            ["github", "PR #2300, merged"]
        );
        assert_eq!(
            properties(
                &ItemRow {
                    semantic_conflict: true,
                    ..item("f")
                },
                None
            ),
            ["Semantic conflict"]
        );
        let tag = |v: &str| {
            Some(Tag {
                value: v.into(),
                by: "person".into(),
            })
        };
        let classed = ItemRow {
            tier: Some(1),
            milestone: Some("0.8".into()),
            class_: Some(ItemClass {
                item_type: tag("bug"),
                size: tag("M"),
                ..ItemClass::default()
            }),
            ..item("a")
        };
        assert_eq!(properties(&classed, None), ["Tier 1", "0.8", "bug", "M"]);
        let needs = |v: Vec<String>| ItemRow {
            class_: Some(ItemClass {
                needs: Some(ClassNeeds {
                    values: v,
                    by: "person".into(),
                }),
                ..ItemClass::default()
            }),
            ..item("a")
        };
        assert_eq!(
            properties(&needs(vec!["gpu".into(), "azure".into()]), None),
            ["Needs gpu, azure"]
        );
        assert!(properties(&needs(vec![]), None).is_empty());
    }

    #[test]
    fn a_block_shows_its_resource_its_end_and_its_reason_until_it_ends() {
        let now = 1_763_467_200_000.0; // 2025-11-18T12:00:00Z
        let until = now + 3.0 * 86_400_000.0;
        let row = ItemRow {
            block: Some(Block {
                at_ms: now,
                by: "gab".into(),
                until_ms: Some(until),
                resource: Some("azure-vms".into()),
                reason: "no credit".into(),
            }),
            ..gh_root()
        };
        assert_eq!(
            block_text(&row, now).unwrap(),
            "Blocked on azure-vms until 21 Nov: no credit"
        );
        let open = ItemRow {
            block: Some(Block {
                at_ms: now,
                by: "gab".into(),
                until_ms: None,
                resource: Some("gpu".into()),
                reason: "busy".into(),
            }),
            ..gh_root()
        };
        assert_eq!(block_text(&open, now).unwrap(), "Blocked on gpu: busy");
        assert_eq!(block_text(&row, until), None);
        assert_eq!(
            properties(&row, Some(now)).last(),
            block_text(&row, now).as_ref()
        );
        assert!(
            !properties(&row, None)
                .iter()
                .any(|x| x.starts_with("Blocked"))
        );
    }

    #[test]
    fn a_pull_request_address_reads_owner_repo_n() {
        assert_eq!(
            parse_pr("https://github.com/GetFelix/felix/pull/2859"),
            (
                "GetFelix/felix#2859".into(),
                Some("https://github.com/GetFelix/felix/pull/2859".into())
            )
        );
        assert_eq!(
            parse_pr("GetFelix/felix#2300"),
            (
                "#2300".into(),
                Some("https://github.com/GetFelix/felix/pull/2300".into())
            )
        );
        assert_eq!(parse_pr("not a reference").1, None);
    }

    #[test]
    fn an_open_request_names_its_badge_state_once_and_otherwise_who_it_waits_on() {
        let base = ItemRow {
            pr: Some("GetFelix/felix#9".into()),
            pr_phase: Some("open".into()),
            pr_checks: Some("green".into()),
            pr_review: Some("unreviewed".into()),
            pr_waits: Some("ci_green_no_reviewer".into()),
            ..item("r1")
        };
        assert_eq!(pr_waits_text(&base), Some("CI green, no reviewer"));
        assert_eq!(pr_text(&base).unwrap(), "PR #9");
        let waiting = ItemRow {
            pr_waits: None,
            pr_review: Some("requested".into()),
            pr_checks: Some("pending".into()),
            ..base.clone()
        };
        assert_eq!(
            pr_text(&waiting).unwrap(),
            "PR #9, open, checks running, waiting on the reviewer"
        );
        let changes = ItemRow {
            pr_waits: None,
            pr_review: Some("changes_requested".into()),
            ..base
        };
        assert_eq!(
            pr_text(&changes).unwrap(),
            "PR #9, open, checks pass, changes requested, waiting on the author"
        );
    }

    #[test]
    fn a_finished_item_says_pr_open_apart_from_merged_and_keeps_a_failed_check_with_its_fix() {
        let done = ItemRow {
            stage: "done".into(),
            pr: Some("GetFelix/KBL#9".into()),
            pr_phase: Some("open".into()),
            pr_checks: Some("red".into()),
            ..item("r1")
        };
        assert_eq!(pr_text(&done).unwrap(), "PR #9, open, checks fail");
        let tries = vec![CheckTry {
            fix: Some("r1-fc1".into()),
            ..CheckTry::default()
        }];
        assert_eq!(
            pr_text(&ItemRow {
                check_tries: tries,
                ..done.clone()
            })
            .unwrap(),
            "PR #9, open, checks fail, fix r1-fc1"
        );
        assert_eq!(
            pr_text(&ItemRow {
                pr_phase: Some("merged".into()),
                pr_checks: Some("green".into()),
                ..done.clone()
            })
            .unwrap(),
            "PR #9, merged"
        );
        assert_eq!(
            pr_text(&ItemRow {
                pr_phase: None,
                pr_checks: None,
                ..done
            })
            .unwrap(),
            "PR #9"
        );
    }

    #[test]
    fn related_items_and_names_and_initials() {
        let a = ItemRow {
            upstream: Some("GetFelix/felix#1505".into()),
            related: vec!["b".into()],
            ..item("a")
        };
        let b = ItemRow {
            upstream: Some("GetFelix/felix#376".into()),
            related: vec!["a".into()],
            ..item("b")
        };
        let items = [a.clone(), b];
        assert_eq!(related_line(&a, &items, 3).unwrap(), "Related: felix#376");
        assert_eq!(related_line(&item("x"), &items, 3), None);
        let many = ItemRow {
            related: ["w", "x", "y", "z", "q"].map(String::from).to_vec(),
            ..item("m")
        };
        assert_eq!(
            related_line(&many, &[], 3).unwrap(),
            "Related: w, x, y and 2 more"
        );
        assert_eq!(name_of(&items, "a"), "felix#1505");
        assert_eq!(name_of(&items, "gone"), "gone");
        assert_eq!(initials("ana lopez"), "AL");
        assert_eq!(initials("ana"), "AN");
    }

    #[test]
    fn a_blocked_row_names_where_each_blocker_lives() {
        use crate::model::{BlockedRow, Blocker, Repo};
        let repo = |r: &str| {
            Some(Repo {
                source: "github".into(),
                repo: r.into(),
            })
        };
        let row = BlockedRow {
            id: "a".into(),
            repo: repo("GetFelix/felix"),
            source: Some("github".into()),
            waits_on: vec![
                Blocker {
                    id: "gw".into(),
                    repo: repo("GetFelix/felix-gateway"),
                    ..Blocker::default()
                },
                Blocker {
                    id: "f1".into(),
                    repo: repo("GetFelix/felix"),
                    ..Blocker::default()
                },
                Blocker {
                    id: "j1".into(),
                    source: Some("jira".into()),
                    ..Blocker::default()
                },
                Blocker {
                    id: "p1".into(),
                    source: Some("github".into()),
                    awaiting_release: true,
                    ..Blocker::default()
                },
            ],
            ..BlockedRow::default()
        };
        assert_eq!(
            waits_on(&row),
            "gw (github:GetFelix/felix-gateway), f1, j1 (jira), p1 release"
        );
    }

    #[test]
    fn a_root_names_its_triage() {
        let r = ItemRow {
            root: true,
            triage: Some("in_review".into()),
            ..item("r")
        };
        assert_eq!(triage_chip(&r).unwrap(), "Triage: in review");
        assert_eq!(
            triage_chip(&ItemRow {
                triage_skipped: Some("r1".into()),
                ..r.clone()
            })
            .unwrap(),
            "Triage skipped"
        );
        assert_eq!(triage_chip(&item("x")), None);
        assert_eq!(root_stage_label(&r), "Ready to fix");
    }

    fn up(upstream: &str, source: &str) -> ItemRow {
        ItemRow {
            id: "r1".into(),
            upstream: Some(upstream.into()),
            source: Some(source.into()),
            ..Default::default()
        }
    }

    #[test]
    fn a_repo_reference_drops_its_owner() {
        assert_eq!(
            upstream_ref(&up("GetFelix/felix#1694", "github")).as_deref(),
            Some("felix#1694")
        );
        assert_eq!(
            upstream_ref(&up("AB#4388", "ado")).as_deref(),
            Some("AB#4388")
        );
        assert_eq!(
            upstream_url(&up("GetFelix/felix#1694", "github")).as_deref(),
            Some("https://github.com/GetFelix/felix/issues/1694")
        );
        assert_eq!(upstream_url(&up("GetFelix/felix#1694", "jira")), None);
        assert_eq!(upstream_url(&up("site/FEL-300", "jira")), None);
    }

    #[test]
    fn a_child_leads_with_its_kind_of_work() {
        let mut c = up("GetFelix/felix#1694", "github");
        c.parent = Some("r0".into());
        c.work = Some("fix".into());
        assert_eq!(lead(&c), "felix#1694 fix");
        assert_eq!(
            lead(&ItemRow {
                id: "k-1".into(),
                ..Default::default()
            }),
            "k-1"
        );
    }

    #[test]
    fn ages_are_coarse() {
        assert_eq!(ago(0.0, 59_000.0), "just now");
        assert_eq!(ago(0.0, 7.0 * 60_000.0), "7 min ago");
        assert_eq!(ago(0.0, 3.0 * 3_600_000.0), "3 h ago");
        assert_eq!(ago(0.0, 50.0 * 3_600_000.0), "2 d ago");
    }

    #[test]
    fn a_heartbeat_goes_quiet_after_three_minutes() {
        assert_eq!(beat(None, 0.0), None);
        assert_eq!(
            beat(Some(0.0), 60_000.0),
            Some(Beat {
                silent: false,
                text: "process running".into()
            })
        );
        assert_eq!(
            beat(Some(0.0), 7.0 * 60_000.0),
            Some(Beat {
                silent: true,
                text: "no heartbeat for 7 min".into()
            })
        );
    }
}
