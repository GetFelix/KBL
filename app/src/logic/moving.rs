//! Why nothing is moving (docs/design/kbl-builds-kbl.md, step 9): the chain from source to
//! worker, diagnosed in order, so a person fixes an admission problem before starting more
//! agents. From the TypeScript page's `moving.ts`. Pure. Who could take what is the tracker's answer
//! (`/v1/work/eligibility`), never worked out here; until the page is signed in it has none,
//! and the Match row says so.

use crate::model::{ItemRow, Sources, WorkerRow};

/// One agent's explanation, as the tracker gives it.
#[derive(Clone, Debug, Default, serde::Deserialize, PartialEq)]
pub struct AgentEligibility {
    pub agent: String,
    #[serde(default)]
    pub asked_ms: f64,
    /// It last asked more than ten minutes ago, so the explanation may be old.
    #[serde(default)]
    pub stale: bool,
    pub eligible: u32,
    /// The first constraint that leaves it nothing, or None when it could take work.
    #[serde(default)]
    pub first_unmet: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Eligibility {
    pub ready: u32,
    /// Why claims are paused, while they are.
    pub paused: Option<String>,
    pub agents: Vec<AgentEligibility>,
}

/// The rows of the design's table, in the order they are diagnosed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainRow {
    Sync,
    Admission,
    Ready,
    Match,
    Start,
    Progress,
}

impl ChainRow {
    pub const ALL: [ChainRow; 6] = [
        ChainRow::Sync,
        ChainRow::Admission,
        ChainRow::Ready,
        ChainRow::Match,
        ChainRow::Start,
        ChainRow::Progress,
    ];

    /// The row's name on Home.
    pub fn name(self) -> &'static str {
        match self {
            ChainRow::Sync => "Sync",
            ChainRow::Admission => "Admission",
            ChainRow::Ready => "Ready",
            ChainRow::Match => "Match",
            ChainRow::Start => "Start",
            ChainRow::Progress => "Progress",
        }
    }
}

/// How a row stands: fine, the first problem, after the first problem (not looked at), or not
/// knowable from what the page has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowState {
    Ok,
    Fail,
    Skipped,
    Unknown,
}

impl RowState {
    pub fn name(self) -> &'static str {
        match self {
            RowState::Ok => "ok",
            RowState::Fail => "fail",
            RowState::Skipped => "skipped",
            RowState::Unknown => "unknown",
        }
    }
}

/// A count that opens its items.
#[derive(Clone, Debug, PartialEq)]
pub struct Count {
    pub label: &'static str,
    pub n: usize,
    /// The view that lists them, as an address search.
    pub search: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Diagnosis {
    pub row: ChainRow,
    pub state: RowState,
    /// What the row says: the explanation and next action when it fails, what is missing when unknown.
    pub text: String,
    pub counts: Vec<Count>,
}

/// A hold with no progress for this long, while its worker is alive, is stale.
pub const STALE_PROGRESS_MS: f64 = 30.0 * 60_000.0;
/// A supervisor that has not vouched for its workers for this long counts as offline.
pub const SUPERVISOR_SILENT_MS: f64 = 3.0 * 60_000.0;

fn stage_search(stage: &str) -> String {
    format!("stage={stage}")
}
// The inbox's kind is not part of the address, so admission opens Needs you, where Triage is one click.
const NEEDS_YOU: &str = "view=inbox";
const BLOCKED: &str = "view=blocked";

fn plural(n: usize, one: &str) -> String {
    super::plural(n, one, &format!("{one}s"))
}

/// What a constraint name means to a person.
pub fn constraint_text(c: &str) -> Option<&'static str> {
    Some(match c {
        "none_ready" => "nothing is ready",
        "blocked" => "every ready item is blocked",
        "refused" => "the tracker refused the ready items at this point of the log",
        "assigned_elsewhere" => "the ready items are assigned to other agents",
        "review_lane" => "the ready items are reviews in lanes it does not take, or of work it did",
        "review_full" => "the review limit is reached, so no new fix starts",
        "project" => "none of the ready items is in its project",
        "repo" => "none of the ready items is in the repository it names",
        "kinds" => "none of the ready items is a kind it takes",
        "tiers" => "none of the ready items is at a tier it takes",
        "capabilities" => "the ready items need capabilities it lacks",
        "fit" => "the ready items do not fit the hold it asked for",
        "facets" => "none of the ready items matches its type, area or size",
        "excluded" => "it excluded the roots of the ready items",
        "claims_paused" => "a person paused new claims",
        "revoked" => "its token is revoked",
        _ => return None,
    })
}

pub struct Inputs<'a> {
    pub items: &'a [ItemRow],
    pub sources: &'a Sources,
    pub workers: &'a [WorkerRow],
    /// The tracker's answer, or None when the page has none (signed out, an older tracker, a failed call).
    pub eligibility: Option<&'a Eligibility>,
    pub now: f64,
}

fn mins(ms: f64) -> i64 {
    (ms / 60_000.0).round() as i64
}

/// The chain, row by row. The first row that fails is the explanation; the rows after it are
/// `Skipped`, because they depend on it. A row the page cannot judge says which signal is missing.
pub fn diagnose(x: &Inputs) -> Vec<Diagnosis> {
    let mut rows: Vec<Diagnosis> = Vec::new();
    let mut failed = false;
    let mut push = |row, state, text: String, counts: Vec<Count>| {
        rows.push(Diagnosis {
            row,
            state: if failed && state != RowState::Unknown {
                RowState::Skipped
            } else {
                state
            },
            text,
            counts,
        });
        if state == RowState::Fail {
            failed = true;
        }
    };
    let open: Vec<&ItemRow> = x
        .items
        .iter()
        .filter(|i| i.stage != "done" && i.stage != "closed")
        .collect();
    let of = |stage: &str| -> Vec<&ItemRow> {
        open.iter().copied().filter(|i| i.stage == stage).collect()
    };

    // 1. Sync: an error or a source that never polled, before any claim about the issues.
    let synced: Vec<_> = x
        .sources
        .sources
        .iter()
        .filter(|s| s.sync.is_some())
        .collect();
    let never: Vec<&str> = synced
        .iter()
        .filter(|s| s.sync.as_ref().is_some_and(|y| y.last_ms.is_none()))
        .map(|s| s.source.as_str())
        .collect();
    if let Some(s) = x.sources.stalled.first() {
        push(
            ChainRow::Sync,
            RowState::Fail,
            format!(
                "Sync failed: {} cannot read {} (HTTP {}). Fix the source's access; until then its issue count is not known, not zero.",
                s.source, s.repo, s.status
            ),
            vec![],
        );
    } else if !never.is_empty() {
        push(
            ChainRow::Sync,
            RowState::Fail,
            format!(
                "{} has not completed a sync yet, so its issues are not in yet.",
                never.join(", ")
            ),
            vec![],
        );
    } else if x.sources.sources.is_empty() {
        push(
            ChainRow::Sync,
            RowState::Fail,
            "No source has imported anything. Add a source, or check that ingest is running."
                .into(),
            vec![],
        );
    } else if synced.is_empty() {
        push(
            ChainRow::Sync,
            RowState::Unknown,
            "The gateway reports no sync times, so a failed sync cannot be ruled out.".into(),
            vec![],
        );
    } else {
        let ago = |ms: f64| {
            if ms < 2.0 * 60_000.0 {
                "just now".to_string()
            } else if ms < 2.0 * 3_600_000.0 {
                format!("{} min ago", mins(ms))
            } else {
                format!("{} h ago", (ms / 3_600_000.0).round() as i64)
            }
        };
        let list: Vec<String> = synced
            .iter()
            .map(|s| {
                let last = s.sync.as_ref().and_then(|y| y.last_ms).unwrap_or(x.now);
                format!("{} {}", s.source, ago(x.now - last))
            })
            .collect();
        push(
            ChainRow::Sync,
            RowState::Ok,
            format!("Last sync: {}.", list.join(", ")),
            vec![],
        );
    }

    // 2. Admission: imported work that is not queued.
    let waiting = of("triage").len() + of("proposed").len();
    let queued = open
        .iter()
        .filter(|i| i.stage != "triage" && i.stage != "proposed")
        .count();
    let admission = vec![Count {
        label: "waiting for admission",
        n: waiting,
        search: NEEDS_YOU.into(),
    }];
    // The #596 case: imported issues that wait for a person, with nothing for an agent to take.
    if waiting > 0 && queued == 0 {
        push(
            ChainRow::Admission,
            RowState::Fail,
            format!(
                "{} waiting for your review; {} ready. Accept or reject them in Needs you, or queue triage for them so agents triage them.",
                plural(waiting, "issue"),
                plural(of("ready").len(), "task")
            ),
            admission,
        );
    } else {
        push(
            ChainRow::Admission,
            RowState::Ok,
            format!("{} queued.", plural(queued, "item")),
            admission,
        );
    }

    // 3. Ready: queued work that nothing can start, by what holds it.
    let ready = of("ready").len();
    let held: Vec<&ItemRow> = of("held");
    let decision = of("needs_you").len();
    let blocked = of("blocked");
    let timed = blocked.iter().filter(|i| i.block.is_some()).count();
    let dep = blocked.len() - timed;
    let ready_counts = vec![
        Count {
            label: "ready",
            n: ready,
            search: stage_search("ready"),
        },
        Count {
            label: "waiting on a person",
            n: decision,
            search: stage_search("needs_you"),
        },
        Count {
            label: "waiting on a dependency",
            n: dep,
            search: BLOCKED.into(),
        },
        Count {
            label: "blocked on a time or resource",
            n: timed,
            search: stage_search("blocked"),
        },
    ];
    if queued > 0 && ready == 0 && held.is_empty() && of("in_review").is_empty() {
        let mut parts = Vec::new();
        if decision > 0 {
            parts.push(if decision == 1 {
                "1 item waits on a person's decision".to_string()
            } else {
                format!("{decision} items wait on a person's decision")
            });
        }
        if dep > 0 {
            parts.push(format!("{dep} on a dependency"));
        }
        if timed > 0 {
            parts.push(format!("{timed} on a time or resource block"));
        }
        let why = if parts.is_empty() {
            "no queued item can start".to_string()
        } else {
            parts.join(", ")
        };
        push(
            ChainRow::Ready,
            RowState::Fail,
            format!(
                "Nothing is ready: {why}. Clear the blocker first; more agents would find nothing."
            ),
            ready_counts,
        );
    } else {
        push(
            ChainRow::Ready,
            RowState::Ok,
            format!("{} ready.", plural(ready, "item")),
            ready_counts,
        );
    }

    // 4. Match: ready work no asking agent may take, by the tracker's own tests.
    let e = x.eligibility;
    let asking: Vec<&AgentEligibility> = e
        .map(|e| e.agents.iter().filter(|a| !a.stale).collect())
        .unwrap_or_default();
    match e {
        None => push(
            ChainRow::Match,
            RowState::Unknown,
            "The tracker did not say which agents may take the ready work (sign in, or the tracker is older than this page).".into(),
            vec![],
        ),
        Some(_) if ready > 0 && !asking.is_empty() && asking.iter().all(|a| a.eligible == 0) => {
            let why: Vec<String> = asking
                .iter()
                .map(|a| {
                    let c = a.first_unmet.as_deref().unwrap_or("");
                    let text = constraint_text(c)
                        .map(str::to_string)
                        .or_else(|| a.first_unmet.clone())
                        .unwrap_or_else(|| "no reason given".into());
                    format!("{}: {text}", a.agent)
                })
                .collect();
            push(
                ChainRow::Match,
                RowState::Fail,
                format!(
                    "{} ready, but no agent asking for work may take one. {}.",
                    plural(ready, "item"),
                    why.join("; ")
                ),
                vec![],
            );
        }
        Some(_) => push(
            ChainRow::Match,
            RowState::Ok,
            if asking.is_empty() {
                "No agent has asked for work recently.".into()
            } else {
                format!(
                    "{} may take ready work.",
                    plural(asking.iter().filter(|a| a.eligible > 0).count(), "agent")
                )
            },
            vec![],
        ),
    }

    // 5. Start: work an agent may take, and no worker holding any.
    let running: Vec<&WorkerRow> = x
        .workers
        .iter()
        .filter(|w| w.stopped_ms.is_none() && !w.finished)
        .collect();
    let vouched = running
        .iter()
        .filter(|w| {
            w.alive_ms
                .is_some_and(|a| x.now - a <= SUPERVISOR_SILENT_MS)
        })
        .count();
    if ready > 0 && held.is_empty() {
        if let Some(why) = e.and_then(|e| e.paused.as_deref()) {
            push(
                ChainRow::Start,
                RowState::Fail,
                format!("Claims are paused: {why}. Take them again when the upgrade is done."),
                vec![],
            );
        } else if running.is_empty() {
            push(
                ChainRow::Start,
                RowState::Fail,
                "No worker is running. Start agents for the project, or check its supervisor; its cap and launch failures are not in the log, so `kbl-mcp supervise status` says which.".into(),
                vec![],
            );
        } else if vouched == 0 {
            let last = running
                .iter()
                .map(|w| w.alive_ms.unwrap_or(w.started_ms))
                .fold(f64::MIN, f64::max);
            push(
                ChainRow::Start,
                RowState::Fail,
                format!(
                    "The supervisor is offline: it last vouched for a worker {} min ago.",
                    mins(x.now - last)
                ),
                vec![],
            );
        } else {
            push(
                ChainRow::Start,
                RowState::Unknown,
                format!(
                    "{} running and none holds work. Its pool may be at its cap or failing to launch; that is not in the log, so check `kbl-mcp supervise status`.",
                    plural(vouched, "worker")
                ),
                vec![],
            );
        }
    } else {
        push(
            ChainRow::Start,
            RowState::Ok,
            format!("{} held by a worker.", plural(held.len(), "item")),
            vec![Count {
                label: "held",
                n: held.len(),
                search: stage_search("held"),
            }],
        );
    }

    // 6. Progress: a live worker whose hold has gone quiet. A heartbeat alone is not progress.
    let quiet: Vec<&&ItemRow> = held
        .iter()
        .filter(|i| {
            i.active_ms.is_some_and(|a| x.now - a > STALE_PROGRESS_MS)
                && i.holder_alive_ms
                    .is_some_and(|a| x.now - a <= SUPERVISOR_SILENT_MS)
        })
        .collect();
    if let Some(i) = quiet.first() {
        push(
            ChainRow::Progress,
            RowState::Fail,
            format!(
                "{} holds {}: process alive {} min ago, last progress {} min ago. Open it to steer or release it.",
                i.holder.as_deref().unwrap_or("A worker"),
                i.id,
                mins(x.now - i.holder_alive_ms.unwrap_or(x.now)),
                mins(x.now - i.active_ms.unwrap_or(x.now)),
            ),
            vec![Count {
                label: "quiet holds",
                n: quiet.len(),
                search: stage_search("held"),
            }],
        );
    } else {
        push(
            ChainRow::Progress,
            RowState::Ok,
            if held.is_empty() {
                "Nothing is held.".into()
            } else {
                "Every held item has recent progress.".into()
            },
            vec![],
        );
    }
    rows
}

/// The explanation: the first row that fails, or None when the chain is moving.
pub fn first_problem(rows: &[Diagnosis]) -> Option<&Diagnosis> {
    rows.iter().find(|r| r.state == RowState::Fail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Block, SourceCount, SourceSync, Stalled};

    const NOW: f64 = 10_000_000_000.0;
    const MIN: f64 = 60_000.0;

    fn item(id: &str, stage: &str) -> ItemRow {
        ItemRow {
            id: id.into(),
            title: id.into(),
            stage: stage.into(),
            tier: Some(1),
            ..Default::default()
        }
    }

    fn held(id: &str, active: f64, alive: f64) -> ItemRow {
        ItemRow {
            holder: Some("kbl-1".into()),
            active_ms: Some(NOW - active),
            holder_alive_ms: Some(NOW - alive),
            ..item(id, "held")
        }
    }

    fn synced() -> Sources {
        Sources {
            sources: vec![SourceCount {
                source: "github".into(),
                open: 3,
                arrived: 1,
                sync: Some(SourceSync {
                    last_ms: Some(NOW - MIN),
                    ..Default::default()
                }),
            }],
            stalled: vec![],
        }
    }

    fn worker(alive: f64) -> WorkerRow {
        WorkerRow {
            worker: "kbl-1".into(),
            supervisor: "sup".into(),
            started_ms: NOW - 60.0 * MIN,
            alive_ms: Some(NOW - alive),
            ..Default::default()
        }
    }

    fn asking(eligible: u32, first_unmet: Option<&str>) -> Eligibility {
        Eligibility {
            ready: 1,
            paused: None,
            agents: vec![AgentEligibility {
                agent: "kbl-1".into(),
                asked_ms: NOW - MIN,
                stale: false,
                eligible,
                first_unmet: first_unmet.map(Into::into),
            }],
        }
    }

    struct Case {
        items: Vec<ItemRow>,
        sources: Sources,
        workers: Vec<WorkerRow>,
        eligibility: Option<Eligibility>,
    }

    impl Case {
        fn healthy() -> Self {
            Case {
                items: vec![item("r1", "ready"), held("h1", 2.0 * MIN, MIN)],
                sources: synced(),
                workers: vec![worker(MIN)],
                eligibility: Some(asking(1, None)),
            }
        }
        fn run(&self) -> Vec<Diagnosis> {
            diagnose(&Inputs {
                items: &self.items,
                sources: &self.sources,
                workers: &self.workers,
                eligibility: self.eligibility.as_ref(),
                now: NOW,
            })
        }
        fn failing(&self) -> Vec<ChainRow> {
            self.run()
                .into_iter()
                .filter(|r| r.state == RowState::Fail)
                .map(|r| r.row)
                .collect()
        }
    }

    #[test]
    fn a_moving_chain_explains_nothing_and_judges_every_row() {
        let rows = Case::healthy().run();
        assert_eq!(
            rows.iter().map(|r| r.row).collect::<Vec<_>>(),
            ChainRow::ALL
        );
        assert!(rows.iter().all(|r| r.state == RowState::Ok));
        assert_eq!(first_problem(&rows), None);
    }

    fn explains(row: ChainRow, c: Case, says: &str) {
        assert_eq!(c.failing(), [row]);
        let rows = c.run();
        let first = first_problem(&rows).unwrap();
        assert_eq!(first.row, row);
        assert!(first.text.contains(says), "{}", first.text);
        let at = ChainRow::ALL.iter().position(|r| *r == row).unwrap();
        assert!(
            rows[at + 1..]
                .iter()
                .filter(|r| r.state != RowState::Unknown)
                .all(|r| r.state == RowState::Skipped)
        );
    }

    #[test]
    fn each_row_explains_its_own_case_and_no_other() {
        let mut c = Case::healthy();
        c.sources.stalled.push(Stalled {
            source: "github".into(),
            repo: "GetFelix/KBL".into(),
            status: 403,
        });
        explains(
            ChainRow::Sync,
            c,
            "Sync failed: github cannot read GetFelix/KBL (HTTP 403).",
        );

        let mut c = Case::healthy();
        c.items = vec![item("t1", "triage"), item("p1", "proposed")];
        c.workers = vec![];
        explains(
            ChainRow::Admission,
            c,
            "2 issues waiting for your review; 0 tasks ready.",
        );

        let mut c = Case::healthy();
        let mut b2 = item("b2", "blocked");
        b2.block = Some(Block {
            at_ms: NOW,
            by: "ana".into(),
            reason: "quota".into(),
            ..Default::default()
        });
        c.items = vec![item("n1", "needs_you"), item("b1", "blocked"), b2];
        explains(
            ChainRow::Ready,
            c,
            "Nothing is ready: 1 item waits on a person's decision, 1 on a dependency, 1 on a time or resource block",
        );

        let mut c = Case::healthy();
        c.items = vec![item("r1", "ready")];
        c.eligibility = Some(asking(0, Some("kinds")));
        explains(
            ChainRow::Match,
            c,
            "1 item ready, but no agent asking for work may take one. kbl-1: none of the ready items is a kind it takes",
        );

        let mut c = Case::healthy();
        c.items = vec![item("r1", "ready")];
        c.workers = vec![];
        explains(ChainRow::Start, c, "No worker is running");

        let mut c = Case::healthy();
        c.items = vec![held("h1", 40.0 * MIN, MIN)];
        explains(
            ChainRow::Progress,
            c,
            "kbl-1 holds h1: process alive 1 min ago, last progress 40 min ago",
        );
    }

    #[test]
    fn the_start_row_tells_paused_offline_and_capped_apart() {
        let start = |c: &Case| {
            c.run()
                .into_iter()
                .find(|r| r.row == ChainRow::Start)
                .unwrap()
        };
        let mut c = Case::healthy();
        c.items = vec![item("r1", "ready")];
        c.eligibility = Some(Eligibility {
            paused: Some("upgrading".into()),
            agents: vec![],
            ..asking(0, Some("claims_paused"))
        });
        assert!(start(&c).text.contains("Claims are paused: upgrading"));
        c.eligibility = Some(asking(1, None));
        c.workers = vec![worker(20.0 * MIN)];
        let offline = start(&c);
        assert_eq!(offline.state, RowState::Fail);
        assert!(
            offline
                .text
                .contains("supervisor is offline: it last vouched for a worker 20 min ago")
        );
        c.workers = vec![worker(MIN)];
        let capped = start(&c);
        assert_eq!(capped.state, RowState::Unknown);
        assert!(
            capped
                .text
                .contains("not in the log, so check `kbl-mcp supervise status`")
        );
    }

    #[test]
    fn with_no_answer_from_the_tracker_matching_is_unknown() {
        let mut c = Case::healthy();
        c.eligibility = None;
        let rows = c.run();
        let m = rows.iter().find(|r| r.row == ChainRow::Match).unwrap();
        assert_eq!(m.state, RowState::Unknown);
        assert!(
            m.text
                .contains("did not say which agents may take the ready work")
        );
        assert_eq!(first_problem(&rows), None);
    }

    #[test]
    fn a_quiet_hold_is_stale_only_while_its_process_is_alive() {
        let mut c = Case::healthy();
        c.items = vec![item("r1", "ready"), held("h1", 40.0 * MIN, 20.0 * MIN)];
        assert!(c.failing().is_empty());
    }

    #[test]
    fn counts_open_their_items() {
        let rows = Case::healthy().run();
        let ready = &rows[2].counts[0];
        assert_eq!((ready.n, ready.search.as_str()), (1, "stage=ready"));
    }

    #[test]
    fn the_sync_row_names_each_sources_last_sync() {
        let mut c = Case::healthy();
        let s = |name: &str, ago: f64| SourceCount {
            source: name.into(),
            open: 1,
            arrived: 0,
            sync: Some(SourceSync {
                last_ms: Some(NOW - ago),
                ..Default::default()
            }),
        };
        c.sources = Sources {
            sources: vec![s("github", 30_000.0), s("ado", 45.0 * MIN)],
            stalled: vec![],
        };
        assert_eq!(
            c.run()[0].text,
            "Last sync: github just now, ado 45 min ago."
        );
    }

    #[test]
    fn issues_waiting_for_review_with_none_ready_read_that_way() {
        let c = Case {
            items: (0..93).map(|i| item(&format!("k{i}"), "triage")).collect(),
            sources: synced(),
            workers: vec![worker(MIN)],
            eligibility: Some(asking(0, Some("none_ready"))),
        };
        let rows = c.run();
        let first = first_problem(&rows).unwrap();
        assert_eq!(first.row, ChainRow::Admission);
        assert!(
            first
                .text
                .starts_with("93 issues waiting for your review; 0 tasks ready.")
        );
    }
}
