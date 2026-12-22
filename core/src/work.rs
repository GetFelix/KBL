//! What `work.events` holds, and the keys the tracker keeps beside it.
//!
//! The stream is the record: an item's state is a fold of it ([`crate::work_fold`]).
//! The keys are written by the tracker with `cache_put_if`, so a person and an
//! agent editing one item cannot overwrite each other. No record here is
//! written by a model call, and the fold makes none.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

use crate::codec::{Codec, DecodeError};
use crate::content::Content;
use crate::names::{InvalidName, ItemId, Key};

/// The one stream every change to work goes on.
pub const WORK_EVENTS: &str = "work.events";

/// The format every record had before records carried a version. A record
/// with no `v` field is this format. Frozen: a change an older reader would
/// fold differently gets a higher format instead. See `docs/upgrades.md`.
pub const FORMAT_V1: u32 = 1;

/// The format that added `returned_to_scope`.
pub const FORMAT_V2: u32 = 2;

/// The format that added a prerequisite posted from triage.
pub const FORMAT_V3: u32 = 3;

/// The format from which a waiting redo outranks a failed check, so the redo
/// is handed out while the request is still red. It adds no record or field.
pub const FORMAT_V4: u32 = 4;

/// The format from which a prerequisite may name a finished item that has no
/// release yet when it waits for the release, and a link that waits for a
/// release keeps waiting for it when a later prerequisite asks only for the
/// merge. It adds no record or field.
pub const FORMAT_V5: u32 = 5;

/// The format from which `imported` may name an open prerequisite a person
/// accepted, with no upstream issue yet, in the repo it targets: ingest opened
/// the issue for it, and the item becomes an imported root. It adds no record
/// or field.
pub const FORMAT_V6: u32 = 6;

/// The format that added `flagged`: a person moves an item into or out of
/// Needs you.
pub const FORMAT_V7: u32 = 7;

/// The format that records spend as usage per model (`usage`, `floor_micros`)
/// and prices it from `price_set` records, instead of a reported `cost_micros`.
pub const FORMAT_V8: u32 = 8;

/// The format from which a `price_set` may carry `as_of`, the day its table
/// was copied. The fold reads it and refuses a malformed day.
pub const FORMAT_V9: u32 = 9;

/// The format that added `retried`, `snoozed`, `parked` and `unblocked`: the
/// card actions a person takes on My queue.
pub const FORMAT_V10: u32 = 10;

/// The format that added `review_requested`, `changes_requested`,
/// `merge_marked` and `summary_rated`: a person's moves on a pull request and
/// on the agent's summary.
pub const FORMAT_V11: u32 = 11;

/// The format that added `taken`, `reassigned` and `steered`: who works an
/// item, and a note sent to the agent holding it.
pub const FORMAT_V12: u32 = 12;

/// No record or field: a log at 13 accepts an agent assignee, and refuses
/// `claimed` from any other agent. Readers below 13 stop at the raise.
pub const FORMAT_V13: u32 = 13;

/// The format from which a question ends the asker's hold, a `released` may
/// say the item waits on a person or an outside resource (`why`), and an agent
/// whose claim lapsed may still ask or release with such a `why`.
pub const FORMAT_V14: u32 = 14;

/// The format from which a `claimed` says whether the tracker handed the item
/// over directly, so a restart can tell a direct claim from one made through
/// the item's ready record. Readers below 15 stop at the first such claim.
pub const FORMAT_V15: u32 = 15;

/// The format that added `block_set` and `block_cleared`: a person holds an
/// item back until a time or on a named outside resource.
pub const FORMAT_V16: u32 = 16;

/// The format from which a person's `edited` may carry `depends_on`, `split`
/// and the `proposal` offset it was read at, so a person adjusts triage's
/// advice. Readers below 17 would ignore them and apply a blind edit.
pub const FORMAT_V17: u32 = 17;

/// The format from which an item may be related to another: a soft link that
/// never holds either one back (`related`, `unrelated`, and `related` on a
/// triage answer). Readers below 18 stop at the first such record.
pub const FORMAT_V18: u32 = 18;

/// The format that added upstream labels and milestone on an item, and
/// triage's classification (type, area, size) with its vocabulary.
pub const FORMAT_V19: u32 = 19;

/// The format that added `needs` on an item (set by triage, a person or an
/// ingest rule), the vocabulary's `needs` list, and `resource_lifted`.
pub const FORMAT_V20: u32 = 20;

/// Most needs an item carries.
pub const MAX_NEEDS: usize = 8;

/// The format that added delegated workers: `worker_started` and
/// `worker_stopped`, and `sup` on a record a worker wrote.
pub const FORMAT_V21: u32 = 21;

/// The format that added the team's flake list (`flake_set`, `flake_cleared`)
/// and `flake_retried`: ingest re-ran a known flaky check once.
pub const FORMAT_V22: u32 = 22;

/// Longest flake log pattern and tracking issue, in bytes.
pub const MAX_FLAKE_PATTERN: usize = 200;
pub const MAX_FLAKE_ISSUE: usize = 200;

/// Most entries on the flake list.
pub const MAX_FLAKES: usize = 100;

/// The format that added `check_failed`: ingest's report of a failed check
/// with an excerpt of its log, which can open `fix_check` work.
pub const FORMAT_V23: u32 = 23;

/// Longest log excerpt a `check_failed` carries, and longest head commit, in bytes.
pub const MAX_CHECK_LOG: usize = 4096;
pub const MAX_HEAD: usize = 64;

/// The format that added `worker_finished`: a hosted worker's own report that
/// it is done, which ends it like a stop.
pub const FORMAT_V24: u32 = 24;

/// The format that added the triage acceptance policy: an `accepted` the
/// tracker writes for a rule (`admitted_by`), and `admission_undone`, a
/// person's take-back of it.
pub const FORMAT_V25: u32 = 25;

/// The format that added `worker_alive`: a supervisor's periodic note that
/// the processes of its workers are still running.
pub const FORMAT_V26: u32 = 26;

/// The format from which an unclear triage answer frees the agent that holds
/// the item it opens a question on, as any question does. No new record.
pub const FORMAT_V27: u32 = 27;

/// The format that added `main_status`: ingest's report that a repo's
/// default branch went red or green, which opens and closes `fix_main` work.
pub const FORMAT_V28: u32 = 28;

/// Most repos whose default branch the fold follows.
pub const MAX_MAIN_REPOS: usize = 64;

/// Most merges kept as suspects for one repo's red default branch.
pub const MAX_MAIN_SUSPECTS: usize = 50;

/// The format that added a pull request's `mergeable` to `pr_status`, which
/// opens and closes `update_branch` work, and `semantic_conflict` on
/// `check_failed`.
pub const FORMAT_V29: u32 = 29;

/// Most `update_branch` items one root may have, across its pull requests.
pub const MAX_BRANCH_UPDATES: usize = 16;

/// The format that added feature spaces: a `feature` root with a spec link,
/// a thread, committed rulings and proposals (docs/design/feature-spaces.md).
pub const FORMAT_V30: u32 = 30;

/// Longest repo, path, upstream issue or source on a feature record, in bytes.
pub const MAX_FEATURE_FIELD: usize = 256;
/// Largest spec file ingest stores a copy of, in bytes.
pub const MAX_SPEC_BYTES: usize = 256 * 1024;
/// Longest ruling or proposal title, in bytes.
pub const MAX_RULING_TITLE: usize = 120;
/// Longest ruling or proposal text, in bytes.
pub const MAX_RULING_TEXT: usize = 2048;
/// Most current rulings a feature holds. Every claim under it carries them inline.
pub const MAX_RULINGS: usize = 40;
/// Most ruling numbers one published spec commit may cover.
pub const MAX_COVERS: usize = 40;
/// Published commits a feature keeps. Past it the oldest is folded into the next.
pub const MAX_PUBLISHED: usize = 200;
/// Longest commit string a `spec_published` may carry before the fold reads it, in bytes.
pub const MAX_COMMIT: usize = 64;
/// Longest thread entry, in bytes.
pub const MAX_THREAD_TEXT: usize = 4096;
/// Most thread entries one feature keeps.
pub const MAX_THREAD_ENTRIES: u32 = 500;
/// Most unresolved `finding` entries agents have on one feature. Resolving one frees room.
pub const MAX_THREAD_FINDINGS: usize = 100;
/// Most `finding` entries one agent ever writes on one feature, resolved or not, so one agent
/// cannot fill the feature-wide room for the rest.
pub const MAX_FINDINGS_PER_AGENT: usize = 20;
/// Most `finding` entries one attempt writes.
pub const MAX_THREAD_FINDINGS_PER_ATTEMPT: usize = 5;
/// Most proposals one feature keeps, whoever made them.
pub const MAX_PROPOSALS: usize = 500;
/// Most proposals one agent ever makes on one feature, decided or not. With the 500-proposal
/// list bound, it takes 25 agents to fill the list.
pub const MAX_PROPOSALS_PER_AGENT: usize = 20;
/// Most open proposals one agent has on one feature.
pub const MAX_OPEN_PER_AGENT: usize = 3;
/// Most open proposals all agents have on one feature, so a decider's queue stays short.
pub const MAX_OPEN_AGENT_PROPOSALS: usize = 30;
/// Most proposals one person ever makes on one feature, decided or not, so one person cannot
/// use up the list. With the 500-proposal list bound, it takes 25 people to fill the list.
pub const MAX_PROPOSALS_PER_PERSON: usize = 20;
/// Most open proposals one person has on one feature.
pub const MAX_OPEN_PER_PERSON: usize = 5;
/// Most open proposals all people together have on one feature. Counted apart from the
/// agents' and upstream's, so none of the three can fill a decider's queue for the others.
pub const MAX_OPEN_PERSON_PROPOSALS: usize = 30;
/// Most proposals upstream comments ever make on one feature from one marking
/// writer, decided or not. Counted apart from the agents', so a noisy issue
/// cannot use up their room, and per writer, so one writer's marks cannot
/// use up another's. Decided proposals free open room, never this share.
pub const MAX_UPSTREAM_PROPOSALS_PER_MARKER: usize = 20;
/// Most upstream proposals open on one feature at a time.
pub const MAX_OPEN_UPSTREAM_PROPOSALS: usize = 10;
/// Longest upstream author, comment id or marker account on a proposal, in bytes.
pub const MAX_UPSTREAM_NAME: usize = 128;
/// Longest upstream link on a proposal, in bytes.
pub const MAX_UPSTREAM_URL: usize = 512;
/// Times a person may retry one failed write-back, so a ruling that can never
/// be posted does not loop through ingest for good.
pub const MAX_WRITEBACK_RETRIES: u8 = 5;
/// Longest upstream login, in bytes. Letters, digits and `-_.` only.
pub const MAX_LOGIN: usize = 64;
/// Most logins one person has mapped in a team, and most a team holds.
pub const MAX_LOGINS_PER_PERSON: usize = 5;
pub const MAX_LOGINS: usize = 500;
/// Most pending login challenges one person holds, and a team in all.
pub const MAX_CHALLENGES_PER_PERSON: usize = 3;
pub const MAX_CHALLENGES: usize = 100;
/// How long a login challenge can be proven after it is made.
pub const LOGIN_CHALLENGE_TTL_MS: u64 = 60 * 60 * 1000;
/// How long a `/decide` command stays valid after its comment was written.
pub const DECIDE_MAX_AGE_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// The shortest digest prefix a `/decide` command may carry, in hex digits.
pub const MIN_DECIDE_DIGEST: usize = 16;
/// How long a refused `/decide` note counts toward the caps below. A commit
/// never counts, so a decider who rules often is not shut out.
pub const DECIDE_WINDOW_MS: u64 = 24 * 60 * 60 * 1000;
/// Refused notes a feature takes in one window: all in all, one account's
/// share of them, and the room for accounts nobody mapped, so strangers
/// cannot fill the log or crowd out a mapped person's.
pub const MAX_REFUSED_DECIDES: usize = 200;
pub const MAX_REFUSED_PER_USER: usize = 10;
pub const MAX_UNMAPPED_DECIDES: usize = 20;
/// Notes saying a cap was reached a feature takes in one window. Past it a
/// command writes nothing.
pub const MAX_LIMITED_NOTES: usize = 20;
/// How long a command that a cap kept from getting a note waits before it
/// gets a `rate_limited` one anyway. Those late notes have their own room of
/// [`MAX_LIMITED_NOTES`] a window, on top of the ordinary one.
pub const DECIDE_HOLD_MS: u64 = 72 * 60 * 60 * 1000;
/// Longest reason on a rejected proposal or a feature closed or reopened, in bytes.
pub const MAX_FEATURE_REASON: usize = 1024;
/// The most items and the deepest tree a feature's budget may be raised to.
pub const MAX_FEATURE_ITEMS: u32 = 200;
pub const MAX_FEATURE_DEPTH: u8 = 6;
/// Most items one ruling or one hand-marking may make stale.
pub const MAX_AFFECTS: usize = 100;
/// The work budget a feature gets when its creator names none.
pub const DEFAULT_FEATURE_ITEMS: u32 = 60;
pub const DEFAULT_FEATURE_DEPTH: u8 = 4;

/// The format that added a feature's docs: repo files linked to a feature,
/// typed links between them, links from items to docs, and the edges the fold
/// derives from them (docs/design/spec-editor.md).
pub const FORMAT_V31: u32 = 31;

/// Longest repo or path on a doc, in bytes.
pub const MAX_DOC_FIELD: usize = 256;
/// Longest doc title, in bytes.
pub const MAX_DOC_TITLE: usize = 120;
/// Most docs one feature has linked at a time.
pub const MAX_DOCS: usize = 60;
/// Most rels a person adds by hand to one feature.
pub const MAX_RELS: usize = 300;
/// Longest section on an item-doc link or a proposal, in bytes.
pub const MAX_SECTION: usize = 128;
/// Most docs one item links.
pub const MAX_ITEM_DOCS: usize = 10;
/// Most item-doc links one feature has.
pub const MAX_FEATURE_ITEM_DOCS: usize = 1000;
/// Longest reason on a hand-added edge, in bytes.
pub const MAX_EDGE_WHY: usize = 200;
/// Most dismissed derived edges one feature has at a time.
pub const MAX_DISMISSALS: usize = 200;
/// Most derived edges the fold applies to one item.
pub const MAX_DERIVED_PER_ITEM: usize = 20;
/// Longest pull request URL a saved doc records, in bytes.
pub const MAX_SAVE_PR: usize = 512;
/// Longest reason a failed save records, in bytes.
pub const MAX_SAVE_WHY: usize = 1024;
/// Most open link proposals one agent has on one feature.
pub const MAX_OPEN_LINKS_PER_AGENT: usize = 40;
/// Most open link proposals all agents have on one feature, so a person's queue stays short.
pub const MAX_OPEN_AGENT_LINKS: usize = 100;
/// Most link proposals one agent ever makes on one feature, decided or not.
pub const MAX_LINKS_PER_AGENT: usize = 200;
/// Most link proposals one feature keeps, decided or not.
pub const MAX_LINK_PROPOSALS: usize = 1000;
/// Longest reason on a link proposal, in bytes.
pub const MAX_LINK_REASON: usize = 200;
/// Most docs a link proposal says it rests on.
pub const MAX_LINK_DOCS: usize = 4;
/// Longest code symbol a link names, in bytes.
pub const MAX_SYMBOL: usize = 256;
/// Most code symbols one item links.
pub const MAX_ITEM_CODE: usize = 50;
/// Most code links one feature's items have.
pub const MAX_FEATURE_ITEM_CODE: usize = 1000;

/// The format that binds a supervised worker to a project: `project` on
/// `worker_started` (docs/design/kbl-builds-kbl.md, step 5).
pub const FORMAT_V32: u32 = 32;

/// Sources a worker can be bound to a project on.
pub const PROJECT_SOURCES: [&str; 3] = ["github", "gitlab", "ado"];
/// Longest repo a worker's project names, in bytes.
pub const MAX_PROJECT_REPO: usize = 256;

/// The format that records the work procedure a claim was made under:
/// `procedure` on `claimed` (docs/design/kbl-builds-kbl.md, step 6).
pub const FORMAT_V33: u32 = 33;

/// Longest procedure name a claim records, in bytes.
pub const MAX_PROCEDURE_NAME: usize = 64;
/// Longest procedure revision a claim records, in bytes.
pub const MAX_PROCEDURE_REVISION: usize = 64;

/// The format that lets a person start and stop a project's agents from the
/// dashboard: `pool_requested` and its `pool_acknowledged`
/// (docs/design/kbl-builds-kbl.md, step 10).
pub const FORMAT_V34: u32 = 34;

/// Longest reason a supervisor gives for refusing a pool request, in bytes.
pub const MAX_POOL_REASON: usize = 500;

/// The format that records CI results per check on the exact head of a pull
/// request (`check_evidence`), and the head a final review's verdict is on.
pub const FORMAT_V35: u32 = 35;

/// Most checks one `check_evidence` record carries.
pub const MAX_EVIDENCE_CHECKS: usize = 50;

/// The format whose standing rules can name the CI check that verifies a
/// rules check (`ci` on `rules_set`), so a merge waits for CI to pass it.
pub const FORMAT_V36: u32 = 36;

/// The format of holdout acceptance scenarios: a person's `scenarios_set` on
/// a root or a feature, and the verify holder's `scenario_result` per
/// scenario on the head CI passed on.
pub const FORMAT_V37: u32 = 37;

/// Most holdout scenarios one root or feature has.
pub const MAX_HOLDOUTS: usize = 20;

/// Longest holdout scenario name and text, and the note on a result, in bytes.
pub const MAX_HOLDOUT_NAME: usize = 120;
pub const MAX_HOLDOUT_TEXT: usize = 2048;
pub const MAX_HOLDOUT_NOTE: usize = 500;

/// Most verify items one root may have, across its pull requests and heads.
pub const MAX_VERIFIES_PER_ROOT: usize = 8;

/// The format of risk lanes in shadow mode: a person's `lanes_set` per repo,
/// and ingest's `pr_changes`, the paths and labels of a request's head. The
/// fold sorts each request into a lane and records what a lane-based merge
/// would have done; nothing merges by it.
pub const FORMAT_V38: u32 = 38;

/// Most lane rules one repo has, globs and labels one rule lists, and the
/// longest glob, in bytes.
pub const MAX_LANE_RULES: usize = 50;
pub const MAX_LANE_GLOBS: usize = 20;
pub const MAX_LANE_LABELS: usize = 10;
/// Element globs one lane rule may name. Format 61.
pub const MAX_LANE_ELEMENTS: usize = 20;
pub const MAX_LANE_GLOB: usize = 200;

/// Most repos with lane rules.
pub const MAX_LANE_SCOPES: usize = 500;

/// Most changed paths one `pr_changes` carries, and the longest, in bytes.
/// A request that changes more is recorded as `truncated`.
pub const MAX_CHANGED_PATHS: usize = 300;
pub const MAX_CHANGED_PATH: usize = 400;

/// The format of a worker's execution environment: `environment` on
/// `worker_started`, naming the container image and network a supervisor ran
/// the worker in.
pub const FORMAT_V39: u32 = 39;

/// Longest container image reference and network name a `worker_started`
/// records, in bytes.
pub const MAX_ENV_IMAGE: usize = 255;
pub const MAX_ENV_NETWORK: usize = 64;

/// The format of the retro station: the fold opens a `retro` item for a repo
/// once its failure signals reach a threshold, a person's `retro_set` changes
/// the threshold or turns it off, the holder's `retro_proposed` proposes one
/// rules, check or procedure change, and a person's `retro_accepted` or
/// `retro_rejected` decides it. An accepted rules change is the person's
/// rules for the repo from then on.
pub const FORMAT_V40: u32 = 40;

/// Signals a repo collects before the fold opens a retro, unless a person set
/// another threshold, and the most a person may set.
pub const RETRO_THRESHOLD: u32 = 5;
pub const MAX_RETRO_THRESHOLD: u32 = 50;
/// Review comments about one concern that open a retro on their own, unless
/// a person set another number, and the most they may set. Format 63.
pub const RETRO_COMMENTS: u32 = 5;
pub const MAX_RETRO_COMMENTS: u32 = 50;
/// One `review_comments` record's comments, and each comment's bounds.
pub const MAX_REVIEW_COMMENTS: usize = 20;
pub const MAX_REVIEW_COMMENT_ID: usize = 100;
pub const MAX_REVIEW_COMMENT_PATH: usize = 400;
pub const MAX_REVIEW_COMMENT_BODY: usize = 2048;

/// Signals one repo keeps toward its next retro. Past it the oldest goes, so
/// a full list never stops the count.
pub const MAX_RETRO_SIGNALS: usize = 100;

/// Repos with retro settings or signals, and retro items open at once across
/// the team.
pub const MAX_RETRO_SCOPES: usize = 500;
pub const MAX_OPEN_RETROS: usize = 20;

/// Longest reason on a retro proposal or its rejection, and longest procedure
/// edit, in bytes.
pub const MAX_RETRO_WHY: usize = 2048;
pub const MAX_RETRO_PROCEDURE_TEXT: usize = 8 * 1024;

/// The format of usage reported on a claim's extension: the tracker's
/// `usage_reported`, what the holder used so far, charged as it arrives, and
/// its release of a claim whose root's cost budget is spent (`over_budget`).
pub const FORMAT_V41: u32 = 41;

/// The reason on a tracker's release of a claim it ended because the root's
/// cost budget is spent. From format 41 it gives the try back and puts the
/// root in Needs you as over budget.
pub const OVER_BUDGET: &str = "over_budget";

/// The least time between two `usage_reported` records for one claim, in
/// milliseconds. Usage is the whole so far, so a report held back is carried
/// by the next.
pub const USAGE_REPORT_EVERY_MS: u64 = 60_000;

/// The format of a saved doc's pull request as ingest reads it: the
/// tracker's `doc_pr_read`, whether the pull request a doc was last saved to
/// is open, merged (with its merge commit) or closed without a merge.
pub const FORMAT_V42: u32 = 42;

/// The format of the readiness gate at publish: a Markdown `doc_read`'s
/// `proofs` and `unproven`, and a `spec_published` the fold refuses unless
/// ingest read that commit of the spec doc and every requirement in it names
/// a proof (docs/design/spec-editor.md#requirements-and-their-proof).
pub const FORMAT_V43: u32 = 43;

/// The format of plan approval: the children an agent posts under a feature's
/// `split` wait as a plan until a person approves it with `plan_approved`
/// (docs/design/feature-spaces.md#approving-the-plan).
pub const FORMAT_V44: u32 = 44;

/// The format of inherited failures: a check that fails on a pull request
/// while its repo's default branch is red on the same check opens no
/// `fix_check`; the root waits on the `fix_main`, and when the branch goes
/// green an `update_branch` merges it in (docs/work-tracker.md#failures-inherited-from-the-default-branch).
pub const FORMAT_V45: u32 = 45;

/// The format of the ask budget: each root may put a bounded number of
/// questions to a person, and past it an agent records its choice as an
/// assumed `decision` that the handoff and the review show
/// (docs/work-tracker.md#the-ask-budget-and-assumptions).
pub const FORMAT_V46: u32 = 46;

/// The format of review checks: a person gives a repo named checks scoped
/// by path, and the fold opens one `check` review for each check a
/// request's changed paths match, which the request's final review waits on
/// (docs/work-tracker.md#review-checks).
pub const FORMAT_V47: u32 = 47;

/// Most review checks a repo may have, the longest name, glob list and text
/// of one, and the most `check` reviews one request and one root may get.
pub const MAX_REVIEW_CHECKS: usize = 16;
pub const MAX_REVIEW_CHECK_NAME: usize = 64;
pub const MAX_REVIEW_CHECK_GLOBS: usize = 20;
pub const MAX_REVIEW_CHECK_TEXT: usize = 2000;
pub const MAX_CHECK_REVIEWS_PER_REQUEST: usize = 4;
pub const MAX_CHECK_REVIEWS_PER_ROOT: usize = 12;

/// The format of flake detection from history: a check that failed on a
/// head commit and then passed on the same commit counts as a flip, the fold
/// keeps each repo's flips per check, and a check with
/// `FLAKE_SUSPECT_FLIPS` flips that is not on the flake list is a suspect a
/// new `fix_check` is warned about (docs/work-tracker.md#flake-suspects).
pub const FORMAT_V48: u32 = 48;

/// Flips that make a check a flake suspect, the most checks the fold keeps
/// flips for, and the most recent flipped heads kept per check.
pub const FLAKE_SUSPECT_FLIPS: u32 = 2;
pub const MAX_CHECK_FLIPS: usize = 200;
pub const MAX_FLIP_HEADS: usize = 5;

/// The format of the outside-author gate: ingest marks a root `outside`
/// when its issue's author has no write access to the repo, and only a
/// person may accept such a root, never ingest's admit or the tracker's
/// triage policy (docs/work-tracker.md#outside-authors).
pub const FORMAT_V49: u32 = 49;

/// The format of the merge commit: a merged `pr_status` may name the commit
/// the request merged as, so a root's provenance statement can name the
/// commit it is about (docs/work-tracker.md#provenance).
pub const FORMAT_V50: u32 = 50;

/// The format of best of N: a person sets a fix root to be tried by up to
/// four contenders, each on its own branch, and a select review picks the one
/// the root goes on from (docs/work-tracker.md#best-of-n).
pub const FORMAT_V51: u32 = 51;

/// The format of the requirement shape: a spec read may list the sections
/// whose requirements are in no EARS shape, for a doc that asks for them, and
/// name a property-based test as a proof; a spec with an unshaped section
/// publishes no more (docs/design/spec-editor.md#requirement-shape).
pub const FORMAT_V52: u32 = 52;

/// The format of deploy evidence: a merged root may record that its merge
/// reached an environment, that the environment went back to a commit
/// without it, and that a later request reverted it
/// (docs/work-tracker.md#deploys-and-reverts).
pub const FORMAT_V53: u32 = 53;

/// The format of the architecture station: the fold opens an `architecture`
/// root for a repo that has no architecture files, for a sweep of one whose
/// default branch moved since its files were last checked, and when a person
/// asks for a review (`architecture_requested`); a person sets how often a
/// repo is swept, or turns its sweeps off (`architecture_set`)
/// (docs/work-tracker.md#architecture-station).
pub const FORMAT_V54: u32 = 54;

/// The format of shadow disagreement: a root keeps how many times a person
/// sent its request back for changes, which lane metrics count with the other
/// signals that the lane misjudged a merge (docs/work-tracker.md#risk-lanes).
pub const FORMAT_V55: u32 = 55;

/// The format of the line stop: a person stops a repo's line, or a red
/// default branch stops it for a repo that opted in, and claims of work that
/// would push to the repo wait until a person restarts it
/// (docs/work-tracker.md#stopping-the-line).
pub const FORMAT_V56: u32 = 56;

/// The format of auto-merge: a person turns a lane-based merge on for a repo
/// whose gate is open, the tracker records that it is merging a low-lane
/// request that is `merge_ready`, and a revert, a rollback or a red default
/// branch from an auto-merged request turns it off and stops the repo's line
/// (docs/work-tracker.md#auto-merge).
pub const FORMAT_V57: u32 = 57;

/// The format of architecture history: each read of a repo's architecture
/// files whose tree differs from the last goes on the log as
/// `architecture_changed`, with what changed and the roots merged since the
/// last change (docs/work-tracker.md#architecture-history).
pub const FORMAT_V58: u32 = 58;

/// The format of architecture backfill: a person sends a repo's architecture
/// files as they were at each commit of its history, and the tracker writes
/// them as `architecture_changed` with `backfill` and the commit's time,
/// before the repo's first read from ingest
/// (docs/work-tracker.md#backfill-from-git).
pub const FORMAT_V59: u32 = 59;

/// The format of incidents: an incident or alert recorded by ingest or a
/// person, the merged roots a person confirms caused it, and a repo's
/// window for the deploys that count as suspects
/// (docs/work-tracker.md#incidents).
pub const FORMAT_V60: u32 = 60;

/// The format of structure rulings: ingest's read of a request's own
/// architecture delta (`pr_architecture`), a person's approval of the links
/// between components it adds (`structure_approved`), and lane rules over
/// element ids. A structural request is `high`, never merges by its lane,
/// and is not `merge_ready` until a person covered every link it adds
/// (docs/work-tracker.md#structural-changes).
pub const FORMAT_V61: u32 = 61;

/// The format of architecture drift: the tracker's count, per outermost
/// part, of what `arch calls` finds the files leave out, whenever it holds
/// a repo's tree and call graph for the same commit
/// (docs/architecture.md#drift).
pub const FORMAT_V62: u32 = 62;

/// The format of review comments: what people with write access said on an
/// agent's request (`review_comments`), a note's `file`, and the retro they
/// can open on their own, which may propose a review check
/// (docs/work-tracker.md#retro).
pub const FORMAT_V63: u32 = 63;

/// The format of fixes a person asks for (`fix_asked`, `main_fix_asked`) and
/// of the jobs behind a failure: `jobs` on `check_failed` and `main_status`,
/// which decide whether a request inherited its failure from the default branch
/// (docs/work-tracker.md#asking-for-a-fix).
pub const FORMAT_V64: u32 = 64;

/// Most failed jobs one `check_failed` or `main_status` names. A full list
/// may be cut, so a failure with one is never read as inherited.
pub const MAX_FAILED_JOBS: usize = 50;

/// The format of a wait on workflow runs: `runs` on `done`, and ingest's
/// `run_ended`, which says how one of them ended.
pub const FORMAT_V65: u32 = 65;

/// Runs one completion may wait on, and the longest note on what each must
/// show, in bytes. A run's link is at most [`MAX_CHECK_URL`] bytes.
pub const MAX_WAIT_RUNS: usize = 8;
pub const MAX_RUN_WANTS: usize = 200;
/// Longest conclusion a `run_ended` carries, in bytes.
pub const MAX_RUN_CONCLUSION: usize = 40;

/// The conclusion that satisfies a wait.
pub const RUN_SUCCESS: &str = "success";
/// The conclusion of a run ingest could not find. No fix work follows it.
pub const RUN_NOT_FOUND: &str = "not_found";

/// A workflow run an attempt waits on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunWanted {
    /// The run's page: `https://<host>/<owner>/<repo>/actions/runs/<id>`.
    pub url: String,
    /// What the run shows when it passes, for people to read. The run's
    /// conclusion alone decides.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub wants: String,
}

/// Whether `url` is the page of an Actions run in `repo` (`owner/name`).
pub fn is_run_url(repo: &str, url: &str) -> bool {
    let id = url
        .strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
        .filter(|(host, _)| !host.is_empty() && !host.contains('@'))
        .and_then(|(_, path)| path.get(..repo.len()).zip(path.get(repo.len()..)))
        .filter(|(at, _)| at.eq_ignore_ascii_case(repo))
        .and_then(|(_, rest)| rest.strip_prefix("/actions/runs/"));
    url.len() <= MAX_CHECK_URL
        && id.is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

/// The format of tracker-verified test checks: a person's `verification_set`
/// says which lanes' requests need their revert checks confirmed by CI, and
/// which a mutation check (docs/work-tracker.md#verified-tests).
pub const FORMAT_V66: u32 = 66;

/// The highest record format this build reads and writes.
pub const FORMAT: u32 = FORMAT_V66;

/// What a CI check that verifies one revert check is named, before the test's
/// name.
pub const REVERT_CHECK_PREFIX: &str = "kbl-revert: ";

/// The most links one `structure_approved` names, and its longest reason.
pub const MAX_APPROVED_EDGES: usize = 20;
pub const MAX_APPROVAL_WHY: usize = 1000;
/// The most links one ruling or proposal names.
pub const MAX_RULING_EDGES: usize = 20;

/// The longest incident reference, url and title an `incident` takes.
pub const MAX_INCIDENT_ID: usize = 200;
pub const MAX_INCIDENT_URL: usize = 400;
pub const MAX_INCIDENT_TITLE: usize = 200;
/// The most repos an incident may concern, and the most roots a person may
/// name as its cause.
pub const MAX_INCIDENT_REPOS: usize = 8;
pub const MAX_INCIDENT_ROOTS: usize = 8;
/// The longest suspect window a repo may set, in hours.
pub const MAX_INCIDENT_WINDOW_HOURS: u32 = 720;

/// Where an incident came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentSource {
    Pagerduty,
    Github,
    Manual,
}

/// The longest reason a line stop and its restart take, and how many ended
/// stops a repo's line keeps.
pub const MAX_LINE_REASON: usize = 500;
pub const MAX_LINE_HISTORY: usize = 20;

/// Low-lane merges under a repo's current lane rules, with no disagreement,
/// before a lane-based merge may be offered for the repo.
pub const LANE_GATE_MERGES: u64 = 30;

/// Days between two sweeps of a repo's architecture files unless a person
/// set another, and the most a person may set.
pub const ARCHITECTURE_EVERY_DAYS: u32 = 7;
pub const MAX_ARCHITECTURE_EVERY_DAYS: u32 = 90;
/// Repos with architecture station settings or history, and architecture
/// items open at once across the team.
pub const MAX_ARCHITECTURE_SCOPES: usize = 500;
pub const MAX_OPEN_ARCHITECTURE: usize = 20;

/// The longest environment name a deploy record takes.
pub const MAX_ENV: usize = 64;
/// Most environments a merged root keeps a deploy for.
pub const MAX_DEPLOY_ENVS: usize = 8;

/// Most live workers one supervisor may have, whatever the tracker's config says.
pub const MAX_WORKERS_PER_SUPERVISOR: usize = 64;

/// The reason on a tracker's release of a worker's hold when its supervisor
/// was removed, or the worker was stopped or finished. From format 21 it gives
/// the try back.
pub const SUPERVISOR_GONE: &str = "supervisor_gone";

/// Most labels an item keeps, and the longest label or milestone, in bytes.
/// What upstream sends beyond them is cut, not refused.
pub const MAX_LABELS: usize = 32;
pub const MAX_LABEL_LEN: usize = 64;
pub const MAX_MILESTONE_LEN: usize = 100;

/// Most values a vocabulary lists per dimension, and the longest value.
pub const MAX_VOCAB_VALUES: usize = 32;
pub const MAX_CLASS_LEN: usize = 40;

/// What a size is when the rule lists none.
pub const DEFAULT_SIZES: [&str; 3] = ["S", "M", "L"];

/// The values triage may choose from for one team, in a `rules_set`. A value
/// outside the list is refused, so grouping on it stays closed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vocabulary {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub types: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub areas: Vec<String>,
    /// Left empty, sizes are `S`, `M` and `L`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sizes: Vec<String>,
    /// What an item may need, such as `azure`, `gpu` or `network`. Format 20.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
}

impl Vocabulary {
    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
            && self.areas.is_empty()
            && self.sizes.is_empty()
            && self.needs.is_empty()
    }

    /// Whether every list fits its bounds and holds plain, distinct values.
    pub fn fits(&self) -> bool {
        [&self.types, &self.areas, &self.sizes, &self.needs]
            .iter()
            .all(|l| {
                l.len() <= MAX_VOCAB_VALUES
                    && l.iter().all(|v| plain_class_value(v))
                    && l.iter()
                        .enumerate()
                        .all(|(i, v)| !l[..i].iter().any(|w| w.eq_ignore_ascii_case(v)))
            })
    }
}

/// A class value: 1 to [`MAX_CLASS_LEN`] letters, digits, `-`, `_`, `.` or `/`.
pub fn plain_class_value(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= MAX_CLASS_LEN
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
}

/// The three classification dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassDim {
    Type,
    Area,
    Size,
}

/// Most items one item may be related to.
pub const MAX_RELATED: usize = 20;

/// Longest reason a `block_set` carries.
pub const MAX_BLOCK_REASON: usize = 300;

/// Longest resource name a `block_set` carries.
pub const MAX_BLOCK_RESOURCE: usize = 64;

/// Longest reviewer name a `review_requested` carries.
pub const MAX_REVIEWER: usize = 100;

/// Usage entries one report may carry: one per model.
pub const MAX_USAGE_ENTRIES: usize = 16;

/// What one model used during an attempt, in the unit its agent is billed in.
/// The agent reports it and the tracker cannot verify it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "unit", rename_all = "snake_case")]
pub enum Usage {
    Tokens {
        model: String,
        #[serde(default, skip_serializing_if = "is_zero")]
        input: u64,
        #[serde(default, skip_serializing_if = "is_zero")]
        output: u64,
        #[serde(default, skip_serializing_if = "is_zero")]
        cache_read: u64,
        #[serde(default, skip_serializing_if = "is_zero")]
        cache_write: u64,
    },
    /// AI credits, in thousandths of a credit.
    Aic { model: String, milli: u64 },
}

impl Usage {
    pub fn model(&self) -> &str {
        match self {
            Usage::Tokens { model, .. } | Usage::Aic { model, .. } => model,
        }
    }

    /// Each unit this entry used, with its count.
    pub fn amounts(&self) -> Vec<(PriceUnit, u64)> {
        match self {
            Usage::Tokens {
                input,
                output,
                cache_read,
                cache_write,
                ..
            } => vec![
                (PriceUnit::Input, *input),
                (PriceUnit::Output, *output),
                (PriceUnit::CacheRead, *cache_read),
                (PriceUnit::CacheWrite, *cache_write),
            ],
            Usage::Aic { milli, .. } => vec![(PriceUnit::Aic, *milli)],
        }
    }
}

/// The cost fields of a record that ends or pauses a claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Charge<'a> {
    /// The attempt the claim was on.
    pub attempt: u32,
    /// A cost the agent reported, below format 8.
    pub cost_micros: u64,
    pub usage: &'a [Usage],
    pub floor_micros: u64,
}

/// What a `price_set` prices. Token units are priced per million tokens,
/// `aic` per credit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriceUnit {
    Input,
    Output,
    CacheRead,
    CacheWrite,
    Aic,
}

impl PriceUnit {
    /// The cost in micros of `amount` at `price_micros`, rounded up so many
    /// small reports cannot each round to nothing. `amount` is in tokens, or
    /// in thousandths of a credit for `aic`.
    pub fn cost_micros(self, amount: u64, price_micros: u64) -> u64 {
        let per = match self {
            PriceUnit::Aic => 1_000u128,
            _ => 1_000_000u128,
        };
        let cost = (u128::from(amount) * u128::from(price_micros)).div_ceil(per);
        u64::try_from(cost).unwrap_or(u64::MAX)
    }
}

/// The ready stream for a lane. Lanes `0..TIERS` are the priority tiers
/// `work_next` polls from `p0` up. The lanes after them are one per reviewer
/// tier, polled only by an agent that names that tier.
pub fn ready_stream(lane: u8) -> String {
    match lane.checked_sub(TIERS) {
        None => format!("work.ready.p{lane}"),
        Some(r) => format!("work.review.r{r}"),
    }
}

/// The consumer group on every ready stream. One group, so a claim on any tier
/// is a delivery to one agent, named as a member.
pub const READY_GROUP: &str = "agents";

/// How many ready tiers there are: `work.ready.p0` to `p3`.
pub const TIERS: u8 = 4;

/// How many reviewer tiers there are: `work.review.r0` to `r3`.
pub const REVIEW_LANES: u8 = 4;

/// Priority lanes and reviewer lanes together.
pub const LANES: u8 = TIERS + REVIEW_LANES;

/// What goes on a ready stream. `stamp` makes each publish distinct, so a
/// delivery can be told from an older record of the same item that a tier
/// change or a restart left behind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadyRecord {
    pub item: ItemId,
    pub tier: u8,
    pub stamp: u64,
}

/// The head branch an agent opens an item's pull request from. Upstream sync
/// links a request to an item by this name (or a closing reference), so the
/// claim reply hands it to the agent.
pub fn pr_branch(item: &ItemId) -> String {
    format!("kbl/{item}")
}

/// The cache key of an item's fields.
pub fn item_key(item: &ItemId) -> Result<Key, InvalidName> {
    Key::new(format!("i-{item}"))
}

/// Longest rules text, in bytes. Rules are always inline.
pub const MAX_RULES_TEXT: usize = 8 * 1024;

/// Most checks one rules record may list.
pub const MAX_RULE_CHECKS: usize = 20;

/// Longest single check, in bytes.
pub const MAX_CHECK_BYTES: usize = 500;

/// Most distinct scopes (a repo, or a root in a repo) that may have rules.
pub const MAX_RULE_SCOPES: usize = 500;

/// The cache key of the edge "`from` waits on `to`".
pub fn edge_key(from: &ItemId, to: &ItemId) -> Result<Key, InvalidName> {
    Key::new(format!("e-{from}-{to}"))
}

/// The cache key of one context entry on an item.
pub fn context_key(item: &ItemId, entry: &Key) -> Result<Key, InvalidName> {
    Key::new(format!("c-{item}-{entry}"))
}

/// The cache key of a root's work budget. Compare-and-set on it enforces the
/// budget, since Felix has no bounded add.
pub fn budget_key(root: &ItemId) -> Result<Key, InvalidName> {
    Key::new(format!("b-{root}"))
}

/// The cache key that makes a child's creation idempotent: the parent plus the
/// agent's own key, written only if absent.
pub fn child_key(parent: &ItemId, key: &Key) -> Result<Key, InvalidName> {
    Key::new(format!("k-{parent}-{key}"))
}

/// The cache key that dedupes an upstream bug, written only if absent.
pub fn upstream_key(source: &str, id: &str) -> Result<Key, InvalidName> {
    Key::new(format!("u-{source}-{id}"))
}

/// Who a record is attributed to. The tracker sets it from the token that
/// made the call, never from the payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    Agent,
    Person,
    Tracker,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// What an item asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkKind {
    Fix,
    Triage,
    Augment,
    Split,
    Question,
    Test,
    /// Work that carries on from an answered question. Only the fold creates it.
    Resume,
    /// A first-pass or final review of an item's pull request. Only the
    /// tracker creates it, when the request opens.
    Review,
    /// Make a failed check on an item's pull request pass, pushing to the
    /// same request. Only the fold creates it, from a `check_failed`. Format 23.
    FixCheck,
    /// Make a repo's red default branch green again. A root only the fold
    /// creates, from a red `main_status`. Format 28.
    FixMain,
    /// Merge the default branch into an item's conflicting pull request and
    /// push to the same request. Only the fold creates it, from a `pr_status`
    /// that shows the request conflicting. Format 29.
    UpdateBranch,
    /// A feature: a root a person creates that owns a spec, a thread and
    /// rulings. Never claimed; only the items under it are. Format 30.
    Feature,
    /// Write a ruling into the feature's spec as a pull request. Only the
    /// fold creates it, under the feature, when a ruling is committed.
    /// Format 30.
    SpecUpdate,
    /// Redo the work of an item a ruling made stale. Only the fold creates
    /// it, beside the stale item. Format 30.
    Rework,
    /// Map a feature's docs, edges and code as proposals a person decides.
    /// Only the fold opens it, under the feature, on the spec's first publish
    /// and on `analysis_requested`. Format 31.
    Analysis,
    /// Read a repo's repeated failures and propose one rules, check or
    /// procedure change a person decides. A root only the fold opens, once
    /// the repo's signals reach its threshold. Format 40.
    Retro,
    /// Draft a repo's architecture files, or bring them up to its code, as a
    /// pull request. A root only the fold opens, from an
    /// `architecture_requested`. Format 54.
    Architecture,
}

impl WorkKind {
    /// Kinds an agent may create live under an item it holds.
    pub fn is_live_child(self) -> bool {
        matches!(
            self,
            WorkKind::Split | WorkKind::Augment | WorkKind::Question | WorkKind::Test
        )
    }
}

/// Longest reviewer tier name, in bytes.
pub const MAX_REVIEW_TIER: usize = 32;

/// Most review items one root may have, across its pull requests.
pub const MAX_REVIEWS_PER_ROOT: usize = 8;

/// Most findings one review attempt may record.
pub const MAX_FINDINGS: u32 = 40;

/// Longest finding title, file path, scenario, verdict reason and tested
/// name, in bytes.
pub const MAX_FINDING_TITLE: usize = 200;
pub const MAX_FINDING_FILE: usize = 400;
pub const MAX_SCENARIO: usize = 4096;
pub const MAX_VERDICT_WHY: usize = 2048;
pub const MAX_REVERT_TEST: usize = 400;

/// Whether `tier` is a name a reviewer tier may have: lowercase letters,
/// digits and dashes. KBL never runs a model, so the tier only says which
/// kind of reviewer should claim the review.
pub fn valid_review_tier(tier: &str) -> bool {
    !tier.is_empty()
        && tier.len() <= MAX_REVIEW_TIER
        && tier
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Which review of a pull request an item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewPass {
    First,
    /// The last review. It ends with a [`MergeVerdict`].
    Final,
    /// Runs a root's holdout scenarios on one head and records a result for
    /// each. Only the fold opens it, so no record carries it. Format 37.
    Verify,
    /// Reads a request against one of its repo's review checks, the one its
    /// changed paths matched. Only the fold opens it. Format 47.
    Check,
    /// Reads the branches a root's contenders pushed and picks the one the
    /// root goes on from. It has no request yet, so its `pr` is empty. Only
    /// the fold opens it. Format 51.
    Select,
}

/// Fewest and most contenders a person may set on a root. Format 51.
pub const MIN_CONTENDERS: u8 = 2;
pub const MAX_CONTENDERS: u8 = 4;

/// One review check of a repo: a name, the paths it covers, the reviewer
/// tier it wants (the final review's when left out) and what to look for.
/// Format 47.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewCheck {
    pub name: String,
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    pub text: String,
}

/// One comment a person with write access left on a request: the source's
/// id, the file and line it is on (none for a review's own body), what it
/// says (redacted, at most 2 KiB) and when. No author: it counts that a
/// person said something, not who. Format 63.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    pub body: String,
    pub at_ms: u64,
}

/// One holdout acceptance scenario: a short name and what to check. Agents
/// that worked on the tree never read the text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holdout {
    pub name: String,
    pub text: String,
}

/// What a verifier found when it ran one holdout scenario.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScenarioResult {
    Passed,
    Failed,
    /// It could not tell, for instance because the scenario could not be run.
    Unknown,
}

/// How much a change could hurt, as a repo's lane rules read it. Ordered, so
/// the highest lane a request reaches is its lane. Format 38.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    Low,
    Medium,
    High,
}

impl Lane {
    pub const ALL: [Lane; 3] = [Lane::Low, Lane::Medium, Lane::High];
}

/// One lane rule: a request that changes a path one of `paths` matches, or
/// carries one of `labels`, reaches `lane`. Globs are repo paths from the
/// root, where `*` and `?` stay within a segment, `**` spans segments and a
/// trailing `/` covers a directory. Labels compare without ASCII case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneRule {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    /// Full architecture element ids, as globs with `/` between levels. A
    /// request that adds, removes, moves or edits a matching element is
    /// `high` whatever `lane` says, and no lane-based merge takes it.
    /// Format 61.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<String>,
    pub lane: Lane,
}

/// The one change a retro proposes. A person accepts it; KBL applies a rules
/// change itself and records a procedure edit for the person to make in the
/// repo, where procedures live. Format 40.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RetroChange {
    /// New text for the repo's rules, in place of the text in effect.
    Rules { text: String },
    /// A new rules check, and optionally the CI check that runs it.
    Check {
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ci: Option<String>,
    },
    /// An edit to the work procedure `procedure` (such as `kbl-fix`), as text
    /// the person applies to the procedures the repo's pools load.
    Procedure { procedure: String, text: String },
    /// A new review check for the repo, added to its checks when a person
    /// accepts it. Format 63.
    ReviewCheck {
        name: String,
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tier: Option<String>,
        text: String,
    },
}

/// Why the architecture station opened work for a repo. Format 54.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchitectureReason {
    /// Ingest found no `architecture/` at the default branch's head: draft
    /// the files.
    Missing,
    /// The default branch moved since the files were last checked: run the
    /// checks and bring the files up to the code.
    Sweep,
    /// A person asked for a review of the files.
    Asked,
    /// The tracker's drift count for the repo rose above the count at its
    /// last pass. Only the fold opens it, from `architecture_drift`; no
    /// record may name it. Format 62.
    Drift,
}

impl ArchitectureReason {
    pub fn as_str(self) -> &'static str {
        match self {
            ArchitectureReason::Missing => "missing",
            ArchitectureReason::Sweep => "sweep",
            ArchitectureReason::Asked => "asked",
            ArchitectureReason::Drift => "drift",
        }
    }
}

impl RetroChange {
    pub fn what(&self) -> &'static str {
        match self {
            RetroChange::Rules { .. } => "rules",
            RetroChange::Check { .. } => "check",
            RetroChange::Procedure { .. } => "procedure",
            RetroChange::ReviewCheck { .. } => "review_check",
        }
    }
}

/// Whether `name` reads as a work procedure's name: `kbl-` and then lowercase
/// letters, digits and dashes.
pub fn valid_procedure_name(name: &str) -> bool {
    name.len() <= MAX_PROCEDURE_NAME
        && name.strip_prefix("kbl-").is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

/// What a review item is: which pass, for which tier of reviewer, of which
/// pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewSpec {
    pub pass: ReviewPass,
    pub tier: String,
    /// The `pr` of the root this review reads, so a review of an older
    /// request cannot speak for a newer one.
    pub pr: String,
}

/// How much a finding matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Low,
    Medium,
    High,
    Critical,
}

/// What a finding leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingVerdict {
    /// Becomes a child of the pull request's root, for its author.
    Fix,
    /// Becomes a proposal a person accepts.
    Defer,
    /// Recorded and nothing more.
    Dismiss,
}

/// What a final review recommends. Merging stays a person's action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeVerdict {
    Merge,
    Block,
}

/// A revert check on a fix's decision: the test, and whether it failed with
/// the fix reverted and passed with it restored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevertCheck {
    pub test: String,
    pub failed_without_fix: bool,
    pub passed_with_fix: bool,
}

impl RevertCheck {
    /// Whether the check shows the test guards the fix.
    pub fn proves(&self) -> bool {
        self.failed_without_fix && self.passed_with_fix
    }
}

/// The lanes whose requests are `merge_ready` only once CI confirmed every
/// revert check their decisions claim. Format 66.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifyRevert {
    pub lanes: Vec<Lane>,
}

/// The CI check that holds a repo's mutation score on changed lines, and the
/// lanes whose requests need it passed to be `merge_ready`. Format 66.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifyMutation {
    pub check: String,
    pub lanes: Vec<Lane>,
}

/// Most options a question may offer.
pub const MAX_ASK_OPTIONS: usize = 8;

/// Longest option, default or chosen option, in bytes.
pub const MAX_ASK_OPTION_LEN: usize = 200;

/// Longest title a record carries, in bytes.
pub const MAX_TITLE: usize = 4096;

/// What a feature's thread entry is. Only a `question` holds the light red
/// until it is resolved. A `finding` is an agent's, never a person's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadKind {
    Comment,
    Question,
    Finding,
}

/// Who a thread entry or proposal speaks for. An agent's names the agent, the
/// item it holds under the feature and the attempt it holds it on: the tracker
/// takes all three from the token and the claim, never from a body, and the
/// fold checks them against the hold. An upstream one comes from ingest alone.
/// Format 30.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    Agent {
        agent: Key,
        item: ItemId,
        attempt: u32,
    },
    /// A comment on the feature's upstream issue that someone with write
    /// access marked. Written only by ingest. `digest` is the artifact id of
    /// the comment body as it was read, `comment` its id upstream (the key
    /// that keeps a re-sync from proposing it twice), `author` who wrote it
    /// and `marked_by` who added the marker.
    Upstream {
        source: String,
        repo: String,
        issue: String,
        comment: String,
        author: String,
        url: String,
        digest: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        marked_by: String,
    },
}

/// How an upstream proposal's source differs now from when it was read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SourceChange {
    /// The comment was edited; `digest` is the artifact id of its body now.
    Edited { digest: String },
    /// The comment is gone.
    Removed,
}

/// Why a `/decide` command committed nothing. A fixed set, so no text from
/// the comment reaches the log. Format 30.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecideWhy {
    /// No person is mapped to the comment's account.
    Unmapped,
    /// The account or the feature reached its share of refused commands in
    /// the last day. Nothing else about the command was checked.
    RateLimited,
    /// The login was mapped only after the comment was written.
    BeforeMapping,
    /// The mapped person is no longer a member, or holds no decider grant
    /// for the feature's repo.
    NotDecider,
    /// The command is not `/decide <proposal> <digest>`.
    BadCommand,
    UnknownProposal,
    /// The proposal was already accepted or rejected.
    AlreadyDecided,
    /// The comment was edited after it was written.
    EditedCommand,
    /// The comment is older than the allowed age.
    TooOld,
    /// The comment was written before the proposal existed.
    BeforeProposal,
    /// The proposal's source comment changed after it was read.
    SourceChanged,
    /// The digest is not the proposal's title and text.
    DigestMismatch,
}

/// What became of a `/decide` command. Format 30.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum DecideOutcome {
    /// It committed ruling `ruling` as `person`.
    Committed { ruling: u32, person: Key },
    /// It committed nothing. `person` is who the account maps to, if anyone.
    Refused {
        why: DecideWhy,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        person: Option<Key>,
    },
}

/// What a doc is. `spec`, `design` and `component` are Markdown, `api` is
/// OpenAPI, `model` is JSON Schema and `flow` is Mermaid. Format 31.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocKind {
    Spec,
    Design,
    Component,
    Api,
    Model,
    Flow,
}

/// How an item uses a doc: it edits it or only reads it. Format 31.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocRole {
    Changes,
    Reads,
}

/// A typed link between two docs. `from` depends on `to` for every kind but
/// `covers`, where `to` depends on `from`: the design comes first. Format 31.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelKind {
    Uses,
    Accepts,
    Returns,
    References,
    Covers,
}

/// What an analysis proposal would add, with the fields of the record a
/// person's accept makes of it: an edge "`item` waits for `on`", an item's
/// link to doc `a`, a doc to link, a rel between two docs, or the code
/// symbol an item changes. Format 31.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum LinkProposal {
    Edge {
        item: ItemId,
        on: ItemId,
    },
    ItemDoc {
        item: ItemId,
        a: u32,
        role: DocRole,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        section: Option<String>,
    },
    Doc {
        doc_kind: DocKind,
        repo: String,
        path: String,
        title: String,
    },
    DocRel {
        from: u32,
        to: u32,
        rel: RelKind,
    },
    ItemCode {
        item: ItemId,
        repo: String,
        symbol: String,
    },
}

impl LinkProposal {
    /// The word the record's `what` carries.
    pub fn what(&self) -> &'static str {
        match self {
            LinkProposal::Edge { .. } => "edge",
            LinkProposal::ItemDoc { .. } => "item_doc",
            LinkProposal::Doc { .. } => "doc",
            LinkProposal::DocRel { .. } => "doc_rel",
            LinkProposal::ItemCode { .. } => "item_code",
        }
    }
}

/// "`item` waits for `on`", derived by ingest from the call graph: code `item`
/// links calls code `on` links. Format 31.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodeEdge {
    pub item: ItemId,
    pub on: ItemId,
}

/// Two items, `a` before `b`, that link one code symbol. Format 31.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodeOverlap {
    pub a: ItemId,
    pub b: ItemId,
}

/// How a save writes a doc: a new branch and pull request at `base`, or one
/// more commit on the doc's branch, whose head must be `base`. Format 31.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveMode {
    NewPr,
    UpdatePr,
}

/// Why a save failed. Format 31.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveCode {
    /// The branch exists already, or its head is not the one the save named.
    Conflict,
    /// The person's token may not read or write the repo.
    NoAccess,
    /// The App is not installed on the repo, or the person did not authorize it.
    NoGrant,
    /// The save was not finished before the tracker that held it stopped.
    Expired,
    /// GitHub refused the save for another reason.
    Refused,
}

impl SaveCode {
    pub fn as_str(self) -> &'static str {
        match self {
            SaveCode::Conflict => "conflict",
            SaveCode::NoAccess => "no_access",
            SaveCode::NoGrant => "no_grant",
            SaveCode::Expired => "expired",
            SaveCode::Refused => "refused",
        }
    }
}

/// What triage could not settle by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unclear {
    /// What the item asks for is not clear.
    Scope,
    /// Which repository the work belongs in is not clear.
    Repo,
    /// What would count as done is not clear.
    Acceptance,
}

/// What an answer leads to. An answer without one only closes the question,
/// which is how every answer logged before this field existed folds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "then", rename_all = "snake_case")]
pub enum Then {
    /// Claimable work under the asking item, carrying the question, the answer
    /// and what the asker knew.
    Resume,
    /// The work belongs in another repo: a proposal in its Triage that the
    /// asking item waits on. Only a person may answer this way, and the
    /// answer's text is the reason shown with the proposal.
    Prerequisite { target: Target, title: String },
}

/// The part of a fix a decision belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Understand,
    Reproduce,
    Cause,
    Fix,
    Verify,
}

/// A step a decision rests on, by stream and offset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub stream: String,
    pub offset: u64,
}

/// What a person added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HumanKind {
    Note,
    Answer,
    ReviewComment,
    PriorityChange,
}

/// Why an item was closed by upstream sync or a person.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseWhy {
    /// The fix landed upstream.
    Merged,
    /// Closed upstream as completed or fixed (GitHub `completed`, ADO resolved, Jira Done or Fixed).
    /// It counts as done, so dependents are freed.
    Completed,
    Dismissed,
    /// Closed upstream as not planned, a duplicate or won't fix, or for a reason this version does
    /// not know. It counts as dropped, so dependents go to Needs you.
    #[default]
    #[serde(other)]
    Upstream,
}

/// Where an item's work lands: a source and a repository in it, such as
/// `github` and `GetFelix/felix-gateway`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Target {
    pub source: String,
    pub repo: String,
}

impl Target {
    /// Whether a worker can be bound to this as its project: a known source and
    /// an `owner/name` (or ADO `org/project`) with no space or control character.
    pub fn is_project(&self) -> bool {
        PROJECT_SOURCES.contains(&self.source.as_str())
            && !self.repo.is_empty()
            && self.repo.len() <= MAX_PROJECT_REPO
            && self.repo.contains('/')
            && !self.repo.starts_with('/')
            && !self.repo.ends_with('/')
            && !self
                .repo
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
    }
}

/// Where a supervisor ran a worker's process. Format 39.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentKind {
    /// A process on the supervisor's own host.
    Host,
    /// A container the supervisor started with a container runtime.
    Container,
}

/// A worker's execution environment as its `worker_started` records it: the
/// kind, and for a container the image as the profile pinned it and the
/// network it ran on (`none` for no network). Format 39.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerEnvironment {
    pub kind: EnvironmentKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
}

impl WorkerEnvironment {
    /// Whether the fields fit the kind: a host names no image and no network,
    /// a container names a pinned image and a network.
    pub fn is_valid(&self) -> bool {
        match self.kind {
            EnvironmentKind::Host => self.image.is_none() && self.network.is_none(),
            EnvironmentKind::Container => {
                self.image.as_deref().is_some_and(image_is_pinned)
                    && self.network.as_deref().is_some_and(network_name_ok)
            }
        }
    }
}

/// Whether `image` is a container image pinned to its content: a local image
/// id `sha256:<hex>`, or `name[:tag]@sha256:<hex>`, at most
/// [`MAX_ENV_IMAGE`] bytes. A tag alone can move, so it is not pinned.
pub fn image_is_pinned(image: &str) -> bool {
    let digest = |d: &str| {
        d.strip_prefix("sha256:").is_some_and(|h| {
            h.len() == 64
                && h.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
    };
    if image.len() > MAX_ENV_IMAGE {
        return false;
    }
    if digest(image) {
        return true;
    }
    let Some((name, d)) = image.split_once('@') else {
        return false;
    };
    !name.is_empty()
        && !name.starts_with(['-', '/', ':', '.'])
        && !name.ends_with(['/', ':'])
        && !name.contains("//")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._/:-".contains(c))
        && digest(d)
}

/// Whether `network` names a container network a worker may run on: `none`,
/// or a plain name of at most [`MAX_ENV_NETWORK`] bytes that starts with a
/// letter or digit. `host` is refused: it shares the host's network,
/// loopback included.
pub fn network_name_ok(network: &str) -> bool {
    network.len() <= MAX_ENV_NETWORK
        && network != "host"
        && network
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && network
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

/// The work procedure a claim was made under: its name, such as `kbl-fix`, and
/// the revision of its text, so a bad outcome can be reproduced with the same
/// instructions. Format 33.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcedureRef {
    pub name: String,
    pub revision: String,
}

impl ProcedureRef {
    /// A name of lowercase letters, digits and `-`, and a revision of
    /// lowercase hex, each non-empty and bounded.
    pub fn is_valid(&self) -> bool {
        !self.name.is_empty()
            && self.name.len() <= MAX_PROCEDURE_NAME
            && self
                .name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !self.revision.is_empty()
            && self.revision.len() <= MAX_PROCEDURE_REVISION
            && self
                .revision
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }
}

/// The revision of a procedure's text: the first 16 hex digits of its SHA-256,
/// so the same text always has the same revision and any change has another.
pub fn procedure_revision(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// What a dependent waits for before an edge stops holding it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoneWhen {
    /// The prerequisite is merged (or closed as completed).
    #[default]
    Merged,
    /// It is merged and a `shipped` record says which release carries it.
    Released,
}

/// The proposal a prerequisite creates in another repo's Triage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewPrerequisite {
    pub target: Target,
    pub title: String,
    /// Why the held item cannot go on without it.
    pub why: Content,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
}

/// Why the tracker refused an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefusalReason {
    /// Over the root's work budget. The root goes to Needs you.
    Budget,
    /// Over a per-attempt or per-agent cap.
    Limit,
    Invalid,
}

/// Where an agent's pull request stands upstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrPhase {
    Open,
    Merged,
    /// Closed without a merge.
    Closed,
}

/// The reviews on a pull request, from people who may review it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrReview {
    Unreviewed,
    /// A reviewer was asked and has not answered.
    Requested,
    Approved,
    ChangesRequested,
}

/// How the checks on a default branch's head commit settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MainState {
    Green,
    Red,
}

/// Whether a pull request merges into its base branch without conflicts, as
/// upstream last computed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mergeable {
    Clean,
    Conflicting,
}

/// The check results on a pull request's head commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrChecks {
    NoChecks,
    /// Some check has not finished, or there are more than were read.
    Pending,
    Green,
    Red,
}

/// A check that failed, as upstream names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedCheck {
    pub name: String,
    pub url: String,
}

/// What one check concluded on a head commit. Skipped and neutral checks did
/// not run the code, so they are `not_run`, never a pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckResult {
    Passed,
    Failed,
    NotRun,
}

/// One check's result on a head commit, as upstream names the check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRun {
    pub name: String,
    pub result: CheckResult,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
}

/// Longest pull request reference, check name, check URL, source name and
/// repository name kept in a record, in bytes.
pub const MAX_PR_REF: usize = 200;
pub const MAX_CHECK_NAME: usize = 200;
pub const MAX_CHECK_URL: usize = 400;

/// What upstream says about the pull request an item reports in `pr`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrSnapshot {
    /// `owner/repo#number`, the `pr` it describes.
    pub pr: String,
    pub phase: PrPhase,
    pub review: PrReview,
    pub checks: PrChecks,
    /// Set exactly when `checks` is red.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failing: Option<FailedCheck>,
    /// Whether an open request merges cleanly. None while upstream has not
    /// computed it, for a request that is not open, and below format 29.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mergeable: Option<Mergeable>,
    /// The commit a merged request landed as on its base branch: 40 hex
    /// characters. Only with `Merged`. Format 50.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_as: Option<String>,
}

impl PrSnapshot {
    /// Whether the text fields fit a record.
    pub fn fits(&self) -> bool {
        self.pr.len() <= MAX_PR_REF
            && self
                .failing
                .as_ref()
                .is_none_or(|f| f.name.len() <= MAX_CHECK_NAME && f.url.len() <= MAX_CHECK_URL)
    }

    /// Whether `failing` agrees with `checks`, and a merge commit is a
    /// commit id on a merged request.
    pub fn consistent(&self) -> bool {
        self.failing.is_some() == (self.checks == PrChecks::Red)
            && self.merged_as.as_deref().is_none_or(|m| {
                self.phase == PrPhase::Merged
                    && m.len() == 40
                    && m.bytes().all(|b| b.is_ascii_hexdigit())
            })
    }
}

/// Who an item is assigned to. Written `{"person": "ana"}` or `{"agent": "a1"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Assignee {
    Person(Key),
    /// Only this agent may claim the item. Format 13.
    Agent(Key),
}

/// Why an agent hands an item back. Only a failure uses up a try.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseWhy {
    Failed,
    /// The item needs a person: an answer, access, a decision.
    WaitsOnPerson,
    /// The item needs something outside KBL: credit, an outage to end.
    WaitsOnOutside,
}

impl ReleaseWhy {
    /// Whether the release is a wait, which parks the item instead of failing a try.
    pub fn waits(self) -> bool {
        self != ReleaseWhy::Failed
    }
}

/// What a record says happened. `kind` is the variant name in snake case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkRecord {
    /// A root pulled from an upstream tracker. `(source, upstream_id)` is imported once.
    Imported {
        item: ItemId,
        source: String,
        upstream_id: String,
        title: String,
        /// Upstream's labels (tags) when imported. Format 19.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        labels: Vec<String>,
        /// Upstream's milestone (fix version, iteration). Format 19.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        milestone: Option<String>,
        /// The issue's author has no write access to the repo, so only a
        /// person may accept the root. Format 49.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        outside: bool,
    },
    /// A new item. With a live kind, an agent needs to hold `parent`; an agent's
    /// `fix` is a proposal that a person accepts. `key` makes a retry a no-op.
    Proposed {
        item: ItemId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<ItemId>,
        key: Key,
        work: WorkKind,
        title: String,
        /// Set exactly on a review item, which only the tracker creates.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        review: Option<ReviewSpec>,
    },
    /// The answer to an item's triage work: a proposal for a person.
    Triaged {
        item: ItemId,
        tier: u8,
        why: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duplicate_of: Option<ItemId>,
        /// Triage could not settle the item. It goes to a person as a question.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unclear: Option<Unclear>,
        /// Items this one should wait on, as advice: a person links them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        depends_on: Vec<ItemId>,
        /// Items to schedule with this one, as advice: a person relates them.
        /// Unlike `depends_on`, a relation never holds either item back.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        related: Vec<ItemId>,
        /// Titles this one should be split into, as advice: nothing is created.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        split: Vec<String>,
        /// Triage's classification, each from the team's vocabulary. Format 19.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item_type: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        area: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<String>,
        /// What the work needs, from the team's vocabulary. Empty clears
        /// triage's earlier choice. Format 20.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        needs: Option<Vec<String>>,
    },
    /// The holder cannot go on until `prerequisite` is done. With `new`, the
    /// record also creates that prerequisite as a proposal in the target
    /// repo's Triage; without it, `prerequisite` is an existing item. Either
    /// way `item` then waits on it and the claim ends without costing a try.
    ///
    /// With `triage`, the writer holds that triage item instead: `item` is
    /// the item under triage, `attempt` is the triage item's, and the claim
    /// goes on.
    Prerequisite {
        item: ItemId,
        attempt: u32,
        prerequisite: ItemId,
        /// Makes a retry a no-op, like a proposal's key.
        key: Key,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new: Option<NewPrerequisite>,
        #[serde(default)]
        done_when: DoneWhen,
        /// What the attempt cost so far, charged like a release.
        #[serde(default)]
        cost_micros: u64,
        /// What each model used. From format 8 cost is derived from it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        usage: Vec<Usage>,
        /// The least this report is charged, set by the tracker.
        #[serde(default, skip_serializing_if = "is_zero")]
        floor_micros: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        triage: Option<ItemId>,
    },
    /// A person or upstream sync says a release carries a finished item, which
    /// frees dependents whose edge waits for a release.
    Shipped { item: ItemId, release: String },
    /// A person (or the tracker for them) accepts the item into the queue.
    Accepted {
        item: ItemId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tier: Option<u8>,
        /// The ingest rule that admitted this root without triage or augment
        /// children. Only the tracker's own ingest path may set it, and it
        /// changes no stage: it is shown so a person sees why no triage ran.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        triage_skipped: Option<String>,
        /// The triage policy rule that accepted this root after its triage.
        /// Only the tracker writes it, and the fold takes it only when the
        /// triage answer is complete and plain (see `State::policy_blocker`).
        /// A person's own `accepted` clears it. Format 25.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        admitted_by: Option<String>,
    },
    /// The tier the intake rule gave an admitted root. It is the last choice: a
    /// person's tier and triage's both outrank it when the root is accepted.
    /// Only the tracker writes it, for an unaccepted root. Format 25.
    IntakeTier { item: ItemId, tier: u8 },
    /// A person takes back an acceptance the triage policy made, before any
    /// work started: the root goes back to Triage with its proposal, and the
    /// policy leaves it alone from then on. Format 25.
    AdmissionUndone { item: ItemId },
    /// `item` waits on `to`.
    Linked { item: ItemId, to: ItemId },
    /// A person removes the edge, for example after a dependency was dropped.
    Unlinked { item: ItemId, to: ItemId },
    /// A person relates two items so they are scheduled together. The relation
    /// is symmetric and never blocks claiming, unlike `Linked`.
    Related { item: ItemId, to: ItemId },
    /// A person removes a relation.
    Unrelated { item: ItemId, to: ItemId },
    /// A context entry; the same `entry` again replaces it.
    Context {
        item: ItemId,
        entry: Key,
        text: Content,
    },
    Claimed {
        item: ItemId,
        attempt: u32,
        deadline_ms: u64,
        /// The tracker handed the item over from its state, with no ready
        /// record in Felix behind it. Format 15; absent on older claims, where
        /// an item assigned to the claimer is the only direct claim.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        direct: bool,
        /// The version of the ruling set the claim carried, for an item under
        /// a feature: what the item is built on. Format 30.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rulings_version: Option<u64>,
        /// The work procedure the claimer's client attached for the item's
        /// kind. Format 33.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        procedure: Option<ProcedureRef>,
    },
    Progress {
        item: ItemId,
        attempt: u32,
        note: Content,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pr: Option<String>,
    },
    /// `cost_micros` is what the agent reports and the tracker cannot verify.
    Done {
        item: ItemId,
        attempt: u32,
        #[serde(default)]
        cost_micros: u64,
        /// What each model used. From format 8 cost is derived from it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        usage: Vec<Usage>,
        /// The least this report is charged, set by the tracker.
        #[serde(default, skip_serializing_if = "is_zero")]
        floor_micros: u64,
        /// Workflow runs whose success the item waits on before it moves on.
        /// Format 65.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        runs: Vec<RunWanted>,
    },
    Released {
        item: ItemId,
        attempt: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        /// Why the item went back. Left out means a failure. Format 14.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        why: Option<ReleaseWhy>,
        #[serde(default)]
        cost_micros: u64,
        /// What each model used. From format 8 cost is derived from it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        usage: Vec<Usage>,
        /// The least this report is charged, set by the tracker.
        #[serde(default, skip_serializing_if = "is_zero")]
        floor_micros: u64,
    },
    GaveUp {
        item: ItemId,
        attempt: u32,
        reason: String,
        #[serde(default)]
        cost_micros: u64,
        /// What each model used. From format 8 cost is derived from it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        usage: Vec<Usage>,
        /// The least this report is charged, set by the tracker.
        #[serde(default, skip_serializing_if = "is_zero")]
        floor_micros: u64,
    },
    /// The holder asks a person; the item waits in Needs you.
    Question {
        item: ItemId,
        attempt: u32,
        text: Content,
        /// Choices to pick from. A person may always answer with free text instead.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        options: Vec<String>,
        /// The option taken when a person answers without choosing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        default: Option<String>,
        /// What the attempt cost so far, charged when the question is asked: the
        /// answer ends the hold, so a later release cannot report it.
        #[serde(default, skip_serializing_if = "is_zero")]
        cost_micros: u64,
        /// What each model used. From format 8 cost is derived from it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        usage: Vec<Usage>,
        /// The least this report is charged, set by the tracker.
        #[serde(default, skip_serializing_if = "is_zero")]
        floor_micros: u64,
    },
    /// `question` is the offset of the `question` record it answers. An agent
    /// may answer only while it holds a `question` work item under `item`.
    Answer {
        item: ItemId,
        question: u64,
        text: Content,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        evidence: Vec<Evidence>,
        /// The option picked, one of the question's. Free text goes in `text` and is never read.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chosen: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        then: Option<Then>,
    },
    Decision {
        item: ItemId,
        attempt: u32,
        phase: Phase,
        so_far: String,
        question: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        options: Vec<String>,
        chosen: String,
        why: String,
        commit: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        evidence: Vec<Evidence>,
        /// Whether a test was shown to fail without this fix and pass with it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revert_check: Option<RevertCheck>,
        /// The agent chose without asking a person, and a person should check
        /// the choice at handoff. Format 46.
        #[serde(default, skip_serializing_if = "is_false")]
        assumed: bool,
    },
    /// One finding of a review, written by the agent holding the review item.
    /// A `fix` becomes a child of the root, a `defer` a proposal.
    Finding {
        item: ItemId,
        attempt: u32,
        severity: Severity,
        file: String,
        line: u32,
        title: String,
        scenario: String,
        verdict: FindingVerdict,
    },
    /// How a final review ends. A recommendation: a person merges. `head` is
    /// the commit the reviewer read; the fold refuses it when the root's
    /// evidence is already on another head (format 35).
    ReviewVerdict {
        item: ItemId,
        attempt: u32,
        verdict: MergeVerdict,
        why: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        head: Option<String>,
    },
    /// A person has a fix root tried `n` times in parallel: the fold opens `n`
    /// contender items under it, each pushing its own branch, and a select
    /// review for `tier` that waits on them. The root waits on the review.
    /// Format 51.
    ContendersSet { item: ItemId, n: u8, tier: String },
    /// The holder of a select review picks the contender the root goes on
    /// from, and why. Format 51.
    Selected {
        item: ItemId,
        attempt: u32,
        winner: ItemId,
        why: String,
    },
    /// A deployment to `env` at commit `sha` carries a merged root's merge.
    /// Ingest writes it from the source's deployments, or a person by hand.
    /// Format 53.
    Deployed {
        item: ItemId,
        env: String,
        sha: String,
    },
    /// `env`, where the root was deployed, went back to commit `sha`, which
    /// does not carry the root's merge. Format 53.
    RolledBack {
        item: ItemId,
        env: String,
        sha: String,
    },
    /// The request `pr` merged and undid the root's merged request.
    /// Format 53.
    Reverted { item: ItemId, pr: String },
    Step {
        item: ItemId,
        attempt: u32,
        command: String,
        exit_code: i32,
        output: Content,
    },
    /// `decision` is the offset of the decision this edit carries out.
    Edit {
        item: ItemId,
        attempt: u32,
        file: String,
        hunk: Content,
        decision: u64,
    },
    /// `attempt` names the path it steers; none means the item as a whole.
    HumanInput {
        item: ItemId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        attempt: Option<u32>,
        input: HumanKind,
        text: Content,
        /// The file a review comment is about. Format 63.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<String>,
    },
    /// A redo: a new attempt starts from the decision at `at` on `from_attempt`.
    /// `note` is the offset of the `human_input` that steers it; it may have
    /// been written after the decision.
    ForkedFrom {
        item: ItemId,
        from_attempt: u32,
        at: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<u64>,
    },
    /// A person or upstream sync closes the item and cancels its open descendants.
    Closed {
        item: ItemId,
        #[serde(default)]
        why: CloseWhy,
    },
    /// A person rejects a proposal that was never accepted.
    Rejected { item: ItemId },
    /// The upstream issue's title, body or labels changed. The item shows
    /// "changed upstream since triage" until its next `triaged`; no new work
    /// follows. `title` is the new title when it changed.
    Updated {
        item: ItemId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// The upstream issue no longer matches the rule that admitted it. A
    /// holder finishes or releases, then the item stops in Needs you.
    LeftScope { item: ItemId },
    /// The upstream issue matches its rule again, or a person says the item
    /// still belongs: `left_scope` is cleared and the item goes back to its
    /// stage. Format 2.
    ReturnedToScope { item: ItemId },
    /// A person moves an open item into Needs you (`flagged: true`), so it is
    /// not handed out until a person moves it back out (`flagged: false`). A
    /// holder finishes or releases first. Format 7.
    Flagged { item: ItemId, flagged: bool },
    /// A person gives an item that used its tries a fresh set of claims on
    /// the attempt it was working. Format 10.
    Retried { item: ItemId },
    /// A person hides an item from My queue until `until_ms`, or until its
    /// reason for waiting changes. Format 10.
    Snoozed { item: ItemId, until_ms: u64 },
    /// A person hides an item from My queue (`parked: true`) until its reason
    /// for waiting changes, or shows it again (`parked: false`). Format 10.
    Parked { item: ItemId, parked: bool },
    /// A person marks what an item waits on as resolved: the link is dropped
    /// and the item no longer waits on `to`. Format 10.
    Unblocked { item: ItemId, to: ItemId },
    /// A person holds an open item back from every claim until `until_ms`
    /// passes or a person lifts it, whichever is first. With `resource` and no
    /// time it lasts until lifted. A holder keeps its claim. Format 16.
    BlockSet {
        item: ItemId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resource: Option<String>,
        reason: String,
    },
    /// A person lifts an item's block before its time. Format 16.
    BlockCleared { item: ItemId },
    /// A person lifts every block that is still holding and names `resource`.
    /// Format 20.
    ResourceLifted { resource: String },
    /// A person asks `reviewer` to review the item's open pull request. It
    /// records the ask; upstream's own review state stays in `pr_status`.
    /// Format 11.
    ReviewRequested { item: ItemId, reviewer: String },
    /// A person sends the item's open pull request back for changes. Format 11.
    ChangesRequested { item: ItemId },
    /// A person records that the item's pull request was merged upstream, and
    /// the item closes as merged. Format 11.
    MergeMarked { item: ItemId },
    /// A person marks the summary an attempt handed off as accurate or not.
    /// The latest mark for an attempt stands. Format 11.
    SummaryRated {
        item: ItemId,
        attempt: u32,
        accurate: bool,
    },
    /// The person writing it takes the item: no agent claims it while it is
    /// theirs. Format 12.
    Taken { item: ItemId },
    /// A person assigns the item to someone, or to nobody. Format 12; a log
    /// below 13 refuses an agent. The tracker writes one to nobody when an agent assignee
    /// stays away.
    Reassigned { item: ItemId, to: Option<Assignee> },
    /// A person sends a note to the agent holding `attempt`. It steers that
    /// attempt like a `human_input` on it. Format 12.
    Steered {
        item: ItemId,
        attempt: u32,
        text: Content,
    },
    /// The upstream issue was reopened: the same root goes back to Triage with
    /// its history and its remaining budget.
    Reopened { item: ItemId },
    /// A person closes or abandons one attempt, which frees one of the two open slots.
    AttemptClosed { item: ItemId, attempt: u32 },
    /// A person moves an item to another tier.
    TierChanged { item: ItemId, tier: u8 },
    /// A person edits a proposal before accepting it. From format 17 it may
    /// replace the dependencies and split titles in triage's answer;
    /// `proposal` is then the offset of the answer the person read, and the
    /// edit is refused if triage has answered again since. From format 19 it
    /// also carries a person's classification of any open item (empty clears
    /// a value), and, written by the tracker for ingest, upstream's labels
    /// and milestone as they are now (an empty milestone clears it) or a class
    /// a rule mapped.
    Edited {
        item: ItemId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tier: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        labels: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        milestone: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item_type: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        area: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<String>,
        /// What the work needs. A person's empty list clears it; the tracker
        /// writes a rule's mapping. Format 20.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        needs: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        depends_on: Option<Vec<ItemId>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        split: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        proposal: Option<u64>,
    },
    /// Sets a root's budget outright. Only a person may; this is how it is raised.
    BudgetSet {
        root: ItemId,
        items_left: u32,
        max_depth: u8,
        cost_left_micros: u64,
        redos_per_item: u8,
        /// Questions the tree may still put to a person. Left out, the count
        /// stands. Format 46.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asks: Option<u32>,
    },
    /// Prices one unit of a model from `effective_from_ms` (the record's own
    /// time when left out). Only a person may. Prices are never edited: a later
    /// record for the same model and unit takes over from its time on, and usage
    /// is priced with the price in effect when it was logged.
    PriceSet {
        model: String,
        unit: PriceUnit,
        /// Micros per million tokens, or per credit for `aic`.
        price_micros: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effective_from_ms: Option<u64>,
        /// `YYYY-MM-DD`: the day the price was copied from a vendor. Only an
        /// import sets it; a price a person typed has none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        as_of: Option<String>,
    },
    /// Upstream's view of the pull request in the item's `pr`: its phase,
    /// reviews and checks. Only upstream sync writes it, on roots.
    PrStatus { item: ItemId, status: PrSnapshot },
    /// A source cannot read a repository (`status` is the HTTP code) or can
    /// again (`None`). The rest of the source keeps going; a person sees the
    /// stall in Needs you. Only the tracker writes it.
    SourceStalled {
        source: String,
        repo: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<u16>,
    },
    /// Sets the standing rules for a repo, or for one root in it. The latest
    /// record for a scope replaces the earlier one; `text` and `checks` are
    /// separate keys, and a root's key overrides the repo's. Only a person may.
    RulesSet {
        target: Target,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root: Option<ItemId>,
        /// What the agent must follow, inline and at most [`MAX_RULES_TEXT`] bytes.
        /// Empty text with no checks clears the scope.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        /// Commands to run before pushing. The agent runs them; the tracker never does.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        checks: Option<Vec<String>>,
        /// The values triage may classify with. Format 19.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vocabulary: Option<Vocabulary>,
        /// The CI check that verifies a rules check, by the check's command:
        /// each key is one of this record's `checks`, each value a check name
        /// as CI reports it. A merge waits for CI to pass every one on the
        /// reviewed head. Format 36.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ci: Option<BTreeMap<String, String>>,
    },
    /// Raises the log's format: records of formats up to `to` may follow.
    /// Only a person may, once every reader of the log is a build that reads
    /// `to`. It never goes down.
    FormatRaised { to: u32 },
    /// A supervisor registers a worker named `<supervisor>-<suffix>` that acts
    /// for it. Only SHA-256 hashes of tokens are logged: the worker's, and the
    /// supervisor's at the time, so the worker dies with that identity even
    /// if the name comes back with another token. Format 21.
    WorkerStarted {
        worker: Key,
        token_sha256: String,
        supervisor_token_sha256: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vendor: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// The project the worker may take work in, and only there; none for a
        /// worker that may take any. Format 32.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<Target>,
        /// Where the supervisor runs the worker, such as a container image on
        /// no network; none for a process on its host, as before. Format 39.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        environment: Option<WorkerEnvironment>,
    },
    /// The worker's token stops working and its name is never reused. Format 21.
    WorkerStopped { worker: Key },
    /// A worker says it is done. Only the worker itself writes it, with its
    /// supervisor on the record; it ends the worker as a stop does, so its
    /// token dies and its name is never reused. Format 24.
    WorkerFinished,
    /// A supervisor says the processes of these workers of its own are still
    /// running. Recorded at most once a minute; a worker nothing is written for
    /// has no process the supervisor watches, or its supervisor is down.
    /// Format 26.
    WorkerAlive { workers: Vec<Key> },
    /// A person asks `supervisor`, the one serving `project`, for `count`
    /// workers; 0 stops its pool. `request` names the ask once: a replay is
    /// refused and starts nothing. Format 34.
    PoolRequested {
        request: Key,
        supervisor: Key,
        project: Target,
        count: u32,
    },
    /// The named supervisor's answer to its latest request, once: applied, with
    /// how many workers it had live then, or refused with why. Format 34.
    PoolAcknowledged {
        request: Key,
        applied: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default)]
        live: u32,
    },
    /// A person adds or replaces an entry on the team's flake list: a failed
    /// check named `check`, whose job log contains `pattern` when one is
    /// given, is a known flake tracked by `issue`. Format 22.
    FlakeSet {
        flake: Key,
        check: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<String>,
        issue: String,
    },
    /// A person takes an entry off the flake list. Format 22.
    FlakeCleared { flake: Key },
    /// Ingest re-ran the failed `check` on the item's pull request once,
    /// because it matched `flake`, and the re-run passed or failed. Format 22.
    FlakeRetried {
        item: ItemId,
        flake: Key,
        check: String,
        passed: bool,
    },
    /// Ingest saw `check` fail on the head commit `head` of the item's pull
    /// request `pr`, after any flake re-run. `log` is a bounded excerpt of the
    /// job's log. With `fix` the fold opens a `fix_check` child for it; the
    /// tracker sets it under the team's `auto_fix_tries`. Format 23.
    /// `semantic_conflict` says the same head was green before the default
    /// branch moved, so the failure comes from what main changed (format 29).
    CheckFailed {
        item: ItemId,
        pr: String,
        check: String,
        url: String,
        head: String,
        log: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fix: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        semantic_conflict: bool,
        /// Every job behind the failure, sorted, `check` among them: the
        /// required checks that failed and the jobs that failed before them in
        /// the same run. Format 64.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        jobs: Vec<String>,
    },
    /// A person asks for an agent to fix the check that fails on the item's
    /// open request, whatever the automatic tries left. The fold opens a
    /// `fix_check` that carries the note. Format 64.
    FixAsked {
        item: ItemId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<Content>,
    },
    /// A person asks for an agent to fix a repo's red default branch. The
    /// fold opens a `fix_main` that carries the note. Format 64.
    MainFixAsked {
        target: Target,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<Content>,
    },
    /// Ingest saw the workflow run `url`, which the item waits on, end.
    /// `head` is the commit it ran on and `failed` names its failing jobs
    /// with a bounded excerpt of a log. With `fix` the fold opens a
    /// `fix_check` child for a failure; the tracker sets it under the team's
    /// `auto_fix_tries`. Format 65.
    RunEnded {
        item: ItemId,
        url: String,
        conclusion: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        head: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        failed: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fix: bool,
    },
    /// Ingest saw every counted check on the head commit `head` of the item's
    /// pull request `pr` settle, and records each one's result. Written once
    /// per request, head and results. KBL holds it as evidence the author did
    /// not produce. Format 35.
    CheckEvidence {
        item: ItemId,
        pr: String,
        head: String,
        checks: Vec<CheckRun>,
    },
    /// A person sets the holdout acceptance scenarios of a root or a
    /// feature; an empty list clears them. The fold keeps the names and this
    /// record's offset, never the text, and no agent read serves the text
    /// except to the holder of a verify item. Format 37.
    ScenariosSet {
        item: ItemId,
        scenarios: Vec<Holdout>,
    },
    /// The holder of a verify item ran one holdout scenario on `head`, the
    /// head the item was opened for. Format 37.
    ScenarioResult {
        item: ItemId,
        attempt: u32,
        head: String,
        scenario: String,
        result: ScenarioResult,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        note: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        url: String,
    },
    /// A person sets a repo's risk lane rules: a request reaches the highest
    /// lane any rule gives one of its changed paths or labels, and a path no
    /// rule matches takes `default`, `high` when left out. The latest record
    /// for a repo replaces the earlier; an empty list with no default removes
    /// them. Shadow only: nothing merges by a lane. Format 38.
    LanesSet {
        target: Target,
        #[serde(default)]
        rules: Vec<LaneRule>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        default: Option<Lane>,
    },
    /// Ingest read the paths the head commit `head` of the item's pull request
    /// `pr` changes, and its labels. `truncated` says upstream listed more
    /// than the record keeps, so the lane cannot be read from them. Written
    /// once per request, head and contents, only by the tracker. Format 38.
    PrChanges {
        item: ItemId,
        pr: String,
        head: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        truncated: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        labels: Vec<String>,
    },
    /// A person sets a repo's review checks. The latest record for a repo
    /// replaces the earlier; an empty list removes them. Format 47.
    ReviewChecksSet {
        target: Target,
        #[serde(default)]
        checks: Vec<ReviewCheck>,
    },
    /// A person sets how many failure signals `target` collects before the
    /// fold opens a retro for it, or turns its retros off. The latest record
    /// for a repo replaces the earlier; no threshold means the default.
    /// Format 40.
    RetroSet {
        target: Target,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        threshold: Option<u32>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        off: bool,
        /// Review comments about one concern that open a retro on their own;
        /// none is [`RETRO_COMMENTS`]. Format 63.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        comments: Option<u32>,
    },
    /// The agent holding retro item `item` on `attempt` proposes one change,
    /// says why, and cites the offsets of the item's signals it rests on. One
    /// per retro. Format 40.
    RetroProposed {
        item: ItemId,
        attempt: u32,
        change: RetroChange,
        why: String,
        signals: Vec<u64>,
    },
    /// Comments people with write access to the repo left on root `item`'s
    /// request `pr`, which ingest read: 1 to 20, each a new id. Only the
    /// tracker writes it. Each counts toward the repo's retro. Format 63.
    ReviewComments {
        item: ItemId,
        pr: String,
        comments: Vec<ReviewComment>,
    },
    /// A person accepts the proposal on retro item `item`. A rules change
    /// becomes the repo's rules at this record's offset; a procedure edit is
    /// recorded for the person to make. The retro closes. Format 40.
    RetroAccepted { item: ItemId },
    /// A person turns the proposal on retro item `item` down. The retro
    /// closes. Format 40.
    RetroRejected { item: ItemId, reason: String },
    /// Work on `target`'s architecture files: ingest, as the tracker's role,
    /// for a repo with none (`missing`) or one whose default branch moved to
    /// `commit` (`sweep`), or a person (`asked`). The fold opens an
    /// `architecture` root unless one is open, the repo's sweeps are off, or
    /// a sweep is not yet due. Format 54.
    ArchitectureRequested {
        target: Target,
        reason: ArchitectureReason,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
    },
    /// A person sets how many days pass between two sweeps of `target`'s
    /// architecture files, or turns its sweeps and drafts off. The latest
    /// record for a repo replaces the earlier; no days means the default.
    /// Format 54.
    ArchitectureSet {
        target: Target,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        every_days: Option<u32>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        off: bool,
    },
    /// The tracker read `target`'s architecture files at `commit`, and the tree
    /// differs from the one the fold holds for the repo (`from_digest`, none
    /// for its first record). `delta` says what changed; `digest` names the
    /// new tree in the team cache, none when the repo has no files now. The
    /// fold adds the roots merged in the repo since the last change. Format 58.
    /// From format 59 a person's backfill writes it too, with `backfill` set
    /// and the commit's time in `committed_ms`, written by that person.
    ArchitectureChanged {
        target: Target,
        commit: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_digest: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        digest: Option<String>,
        delta: crate::architecture::Delta,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        committed_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        backfill: bool,
    },
    /// The tracker held `target`'s architecture tree (`tree`, its digest)
    /// and call graph (`index`, its digest) for the same `commit` and
    /// counted what the files leave out: the graph's `calls`, those
    /// `between` parts, and per outermost part the links with no `uses`,
    /// the calls they carry, the files no part describes and the `uses` no
    /// call backs. Parts past 64 are summed into `other`. Counts only, no
    /// names. Only the tracker writes it, once per commit and only when a
    /// count changed. Format 62.
    ArchitectureDrift {
        target: Target,
        commit: String,
        tree: String,
        index: String,
        calls: u64,
        between: u64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        parts: Vec<crate::architecture::DriftPart>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        other: Option<crate::architecture::DriftCounts>,
    },
    /// A person turns a lane-based merge on or off for `target`. On needs the
    /// repo's lane gate open; turning it on again after the kill switch
    /// tripped is a person's choice. Format 57.
    AutoMergeSet { target: Target, on: bool },
    /// A person sets which lanes' requests in `target` need CI to confirm
    /// their tests. The latest record for a repo replaces the earlier;
    /// neither field removes it. Format 66.
    VerificationSet {
        target: Target,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revert: Option<VerifyRevert>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mutation: Option<VerifyMutation>,
    },
    /// Something went wrong in `env` from `started_ms`, in the source's own
    /// words: `id` is its reference, unique per source. `repos` are the repos
    /// it may concern. Ingest writes it as the tracker; a person may write
    /// one by hand. A second record with the same source and id changes only
    /// `resolved_ms`. Format 60.
    Incident {
        source: IncidentSource,
        id: String,
        env: String,
        repos: Vec<Target>,
        started_ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// A person confirms which merged roots caused an incident; none says
    /// none of them did. A later record replaces the earlier. Format 60.
    IncidentAttributed {
        source: IncidentSource,
        id: String,
        roots: Vec<ItemId>,
    },
    /// A person sets how many hours before an incident a deploy to its
    /// environment counts as a suspect, for `target`. Format 60.
    IncidentSettingsSet { target: Target, window_hours: u32 },
    /// The tracker read the architecture files of `item`'s request `pr` at
    /// `head` and compared them with the tree at `base`, the merge base:
    /// what the request does to the repo's structure. Only the tracker
    /// writes it, for ingest, from files it parsed itself. Format 61.
    PrArchitecture {
        item: ItemId,
        pr: String,
        head: String,
        base: String,
        structure: crate::architecture::Structure,
    },
    /// A person approves the links between components that `item`'s request
    /// adds, by their lifted ids, and says why. It names links, not a head,
    /// so a later push that adds no other link stays covered. Format 61.
    StructureApproved {
        item: ItemId,
        edges: Vec<crate::architecture::Edge>,
        why: String,
    },
    /// The tracker is merging `item`'s request `pr` at `head` by its lane: the
    /// root is low, `merge_ready` on `head`, its repo has auto-merge on and its
    /// line runs. Format 57.
    AutoMergeStarted {
        item: ItemId,
        pr: String,
        head: String,
    },
    /// A person stops `target`'s line: new claims of work that would push to
    /// the repo wait until a person restarts it. `fix` names the item that
    /// fixes the cause, which stays claimable. Format 56.
    LineStopped {
        target: Target,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fix: Option<ItemId>,
    },
    /// A person restarts `target`'s line. Format 56.
    LineRestarted { target: Target, why: String },
    /// A person sets whether a red default branch stops `target`'s line.
    /// Format 56.
    LineSet {
        target: Target,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        on_main_red: bool,
    },
    /// The holder of `item` on `attempt` reported, with an extension of its
    /// claim, what each model used since the claim or its last ask: the whole
    /// so far, not the change. The fold charges the rise over the claim's
    /// last report against the root's budget, and the report that ends the
    /// claim is charged only for what is beyond it. Written only by the
    /// tracker, when the usage rose and at most once a minute per claim.
    /// Format 41.
    UsageReported {
        item: ItemId,
        attempt: u32,
        usage: Vec<Usage>,
    },
    /// Ingest saw the checks on the head commit `head` of `repo`'s default
    /// branch settle `state`. A red one names the first failing `check`, its
    /// `url` and a bounded excerpt of its `log`. Written only when the state
    /// changes, or a red one's `jobs` do. Format 28.
    MainStatus {
        source: String,
        repo: String,
        head: String,
        state: MainState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        check: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        log: Option<String>,
        /// Every job behind a red one, as on `check_failed`. Format 64.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        jobs: Vec<String>,
    },
    /// A person creates a feature: a root of kind `feature` in `repo` with its
    /// own work budget. Never claimed. `upstream` names an issue that seeded
    /// it; it is a link only, so upstream sync never edits or closes the
    /// feature. Format 30.
    FeatureCreated {
        item: ItemId,
        title: String,
        owner: Key,
        source: String,
        repo: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        upstream: Option<String>,
        items: u32,
        max_depth: u8,
    },
    /// A person names another owner for a feature. Format 30.
    FeatureOwnerSet { item: ItemId, owner: Key },
    /// A person names the file in a repo that holds the feature's spec. Format 30.
    SpecLinked {
        item: ItemId,
        repo: String,
        path: String,
    },
    /// A person publishes a commit of the linked spec as ready to build, and
    /// says which rulings it writes in. The record's `by` is the publisher.
    /// Format 30.
    SpecPublished {
        item: ItemId,
        commit: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        covers: Vec<u32>,
        /// Ask for a new `split` item for this commit. The first commit of a
        /// spec opens one without asking.
        #[serde(default, skip_serializing_if = "is_false")]
        resplit: bool,
    },
    /// A person approves the plan of `split`, a `split` item of feature
    /// `item`: its agent has finished, the children it posted become live, and
    /// the split ends. Format 44.
    PlanApproved { item: ItemId, split: ItemId },
    /// Entry `n` on a feature's thread, numbered from 1. Format 30.
    ThreadEntry {
        item: ItemId,
        n: u32,
        entry_kind: ThreadKind,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_to: Option<u32>,
        /// Set on an agent's `finding`, and only there.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<Source>,
    },
    /// A person marks thread entry `entry` resolved. Format 30.
    ThreadResolved { item: ItemId, entry: u32 },
    /// A person commits ruling `n` on a feature, numbered from 1. The text is
    /// frozen: a ruling changes only by a later one that `supersedes` it.
    /// `expected_version` is the ruling set's version the committer read; the
    /// fold refuses the record if the set has moved since. With
    /// `from_proposal` it is the ruling a `proposal_accepted` just reserved.
    /// Format 30.
    RulingCommitted {
        item: ItemId,
        n: u32,
        title: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        supersedes: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_proposal: Option<u32>,
        expected_version: u64,
        /// Built items the committer says this ruling invalidates, at most
        /// [`MAX_AFFECTS`]. Each turns stale and gets a `rework` item.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        affects: Vec<ItemId>,
        /// Links between components this ruling decides, by their lifted
        /// ids, at most [`MAX_RULING_EDGES`]. While it is current it covers
        /// each in the feature's requests. Format 61.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        edges: Vec<crate::architecture::Edge>,
    },
    /// A person, an agent or ingest suggests a ruling as proposal `p`,
    /// numbered from one. It commits nothing until a person accepts it. An
    /// agent's carries an agent `source`, ingest's an upstream one and a
    /// person's none. Format 30.
    RulingProposed {
        item: ItemId,
        p: u32,
        title: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<Source>,
        /// The heading slug or JSON pointer of a doc the proposal is about.
        /// Format 31.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        section: Option<String>,
        /// Links between components the proposal would decide, at most
        /// [`MAX_RULING_EDGES`]. An accept carries them to the ruling.
        /// Format 61.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        edges: Vec<crate::architecture::Edge>,
    },
    /// Ingest read the spec file at published `commit` and stored it under
    /// `digest`, an artifact id. Written only by ingest. Format 30.
    SpecFetched {
        item: ItemId,
        commit: String,
        digest: String,
    },
    /// Ingest saw that the comment behind upstream proposal `p` changed or
    /// went away after it was read. Written only by ingest. The proposal
    /// keeps the text it was made with. Format 30.
    ProposalSourceChanged {
        item: ItemId,
        p: u32,
        change: SourceChange,
    },
    /// Ingest posted the comment that tells the feature's upstream issue about
    /// committed ruling `ruling`, or found its own earlier one. `url` is the
    /// comment's link. Written only by ingest. Format 30.
    WritebackPosted {
        item: ItemId,
        ruling: u32,
        url: String,
    },
    /// Ingest gave up posting the comment for `ruling`: the issue is gone or
    /// locked, the credential cannot comment, or tries ran out. `why` is shown
    /// to the owner. Written only by ingest. Format 30.
    WritebackFailed {
        item: ItemId,
        ruling: u32,
        why: String,
    },
    /// A person puts a failed write-back of `ruling` back in the queue.
    /// Format 30.
    WritebackRetried { item: ItemId, ruling: u32 },
    /// A person accepts proposal `p` as ruling number `ruling`. Written in one
    /// append with the `ruling_committed` that carries it. Format 30.
    ProposalAccepted { item: ItemId, p: u32, ruling: u32 },
    /// A person turns proposal `p` down. Format 30.
    ProposalRejected {
        item: ItemId,
        p: u32,
        reason: String,
    },
    /// A person says built items no longer match the feature's rulings. Each
    /// turns stale and gets a `rework` item. Format 30.
    ItemMarkedStale {
        item: ItemId,
        items: Vec<ItemId>,
        why: String,
    },
    /// A person raises a feature's work budget. The generic `budget_set`
    /// does not apply to a feature root, so only this record, which never
    /// lowers a limit or passes the ceiling, changes it. Format 30.
    FeatureBudgetRaised {
        item: ItemId,
        items_left: u32,
        max_depth: u8,
    },
    /// A person closes a feature: nothing more is committed, published,
    /// proposed or written on its thread until it is reopened. Format 30.
    FeatureClosed { item: ItemId, reason: String },
    /// A person reopens a closed feature. Format 30.
    FeatureReopened { item: ItemId, reason: String },
    /// A person starts proving that they own upstream `login` on `source`.
    /// `digest` is the SHA-256 of a code the tracker gave them, which the
    /// login then posts upstream. The person is the record's `by`. Format 30.
    LoginChallenge {
        source: String,
        login: String,
        digest: String,
    },
    /// Upstream account `user_id` on `source` maps to `person`. With a `proof` (the comment that
    /// carried the challenge's code) only the tracker writes it; without one
    /// an org admin vouches for it. Format 30.
    LoginMapped {
        source: String,
        /// The account's numeric id upstream, which the mapping is keyed by.
        /// A login can be renamed and reused; the id cannot.
        user_id: u64,
        /// The login at the time, for display only.
        login: String,
        person: Key,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        proof: Option<String>,
    },
    /// The person an account maps to, or an org admin, removes the mapping.
    /// The next `/decide` from that account is refused. Format 30.
    LoginUnmapped { source: String, user_id: u64 },
    /// The tracker handled the `/decide` command in upstream comment
    /// `comment`: it committed a ruling or refused for a fixed reason. The
    /// comment id is the dedupe key, so a command acts once. Written only by
    /// the tracker's actor. Format 30.
    DecideHandled {
        item: ItemId,
        comment: String,
        /// The comment author's numeric id upstream.
        user_id: u64,
        /// The author's login when the comment was read, for display.
        login: String,
        /// The proposal the command named, 0 when it named none.
        p: u32,
        /// The digest as typed, lower-case hex.
        digest: String,
        /// When the comment was written, in milliseconds since the epoch.
        created_ms: u64,
        /// The comment had been edited when it was first read.
        #[serde(default, skip_serializing_if = "is_false")]
        edited: bool,
        outcome: DecideOutcome,
    },
    /// Ingest finished the feature's upstream comments up to `through`, a
    /// comment id: every comment with an id at or below it has reached a
    /// final outcome (a note, a mapping, or nothing to do). Ids grow with
    /// creation, so editing an old comment moves nothing. The next read
    /// starts after it. Written only by ingest, and it only moves forward.
    /// Format 30.
    CommandsRead { item: ItemId, through: u64 },
    /// The agent holding `item`, which is under a feature, says it read the
    /// ruling set at `version`. The item's built-on version moves up to it.
    /// Format 30.
    RulingsSeen { item: ItemId, version: u64 },
    /// A person links a repo file to a feature as doc `a`, numbered from one
    /// and never reused. `item` is the feature. Format 31.
    DocLinked {
        item: ItemId,
        a: u32,
        doc_kind: DocKind,
        repo: String,
        path: String,
        title: String,
    },
    /// A person unlinks doc `a`. Its rels and item links go with it. Format 31.
    DocUnlinked { item: ItemId, a: u32 },
    /// A person adds rel `l` between two linked docs, numbered from one per
    /// feature. Format 31.
    DocRelAdded {
        item: ItemId,
        l: u32,
        from: u32,
        to: u32,
        rel: RelKind,
    },
    /// A person removes rel `l`. Format 31.
    DocRelRemoved { item: ItemId, l: u32 },
    /// A person says work item `item`, which is under a feature, changes or
    /// reads doc `a`. Format 31.
    ItemDocLinked {
        item: ItemId,
        a: u32,
        role: DocRole,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        section: Option<String>,
    },
    /// A person takes the link from `item` to doc `a` away. Format 31.
    ItemDocUnlinked { item: ItemId, a: u32 },
    /// A person says `item` waits for `on`, as a hard edge beside `depends_on`.
    /// Format 31.
    EdgeAdded {
        item: ItemId,
        on: ItemId,
        #[serde(default)]
        why: String,
    },
    /// A person takes a hard edge away. Format 31.
    EdgeRemoved { item: ItemId, on: ItemId },
    /// A person dismisses the derived edge "`item` waits for `on`". It stays
    /// dismissed until restored. Format 31.
    DependencyDismissed { item: ItemId, on: ItemId },
    /// A person restores a dismissed derived edge. Format 31.
    DependencyRestored { item: ItemId, on: ItemId },
    /// A person asks for an analysis of feature `item`'s docs. It opens an
    /// `analysis` item under the feature when none is open. Format 31.
    AnalysisRequested { item: ItemId },
    /// An agent holding an `analysis` item under feature `item` proposes link
    /// `q`, numbered from one per feature. It binds nothing until a person
    /// accepts it. `reason` says why in plain text, `docs` names the docs it
    /// rests on, and `source` is the agent, the item and the attempt, taken
    /// from the claim. Format 31.
    AnalysisProposed {
        item: ItemId,
        q: u32,
        link: LinkProposal,
        reason: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        docs: Vec<u32>,
        source: Source,
    },
    /// A person accepts link proposal `q`: the fold checks it again and adds
    /// what it proposes, naming the proposal. Format 31.
    AnalysisAccepted { item: ItemId, q: u32 },
    /// A person turns link proposal `q` down. Format 31.
    AnalysisRejected {
        item: ItemId,
        q: u32,
        reason: String,
    },
    /// Ingest read doc `a` of feature `item` at `commit` on the default branch
    /// and found `bytes` bytes with sha-256 `digest` (an artifact id). Either
    /// `summary` says what the file defines and refers to, or `error` says why
    /// it could not. A newer read replaces the older; an error leaves the last
    /// good summary in force. Written only by ingest. Format 31.
    DocRead {
        item: ItemId,
        a: u32,
        commit: String,
        /// The file's artifact id. Absent when the file could not be read.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        digest: Option<String>,
        #[serde(default)]
        bytes: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<crate::doc_read::DocSummary>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<crate::doc_read::ReadCode>,
    },
    /// A person saves doc `a` of feature `item` as save `request`, numbered
    /// from one per feature and never reused: text with sha-256 `digest` (an
    /// artifact id) committed against `base`, a 40-hex commit. The text is
    /// never on the log. Written by the tracker as the person, once they have
    /// authorized the save. Format 31.
    DocSaveRequested {
        item: ItemId,
        request: u32,
        a: u32,
        base: String,
        digest: String,
        mode: SaveMode,
    },
    /// The tracker made save `request`: a commit `head` on pull request `pr`.
    /// Written only by the tracker. Format 31.
    DocSaved {
        item: ItemId,
        request: u32,
        pr: String,
        head: String,
    },
    /// Ingest read pull request `pr`, the one doc `a` of feature `item` was
    /// last saved to, and found it in `phase`. A merged one names its merge
    /// commit when upstream gave it. Written only by ingest, and only when the
    /// phase or the merge commit changed. Format 42.
    DocPrRead {
        item: ItemId,
        a: u32,
        pr: String,
        phase: PrPhase,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        merged: Option<String>,
    },
    /// Save `request` failed with `code`, and `why` says how. Written only by
    /// the tracker. Format 31.
    DocSaveFailed {
        item: ItemId,
        request: u32,
        code: SaveCode,
        #[serde(default)]
        why: String,
    },
    /// A person says work item `item`, which is under a feature, changes code
    /// symbol `symbol` of `repo`. A symbol the call graph does not define is
    /// allowed and gives no derived edge. Format 31.
    ItemCodeLinked {
        item: ItemId,
        repo: String,
        symbol: String,
    },
    /// A person takes the link from `item` to `symbol` away. Format 31.
    ItemCodeUnlinked {
        item: ItemId,
        repo: String,
        symbol: String,
    },
    /// Ingest read the call graph of `repo` at `commit`, a default-branch
    /// commit, from the index branch: `digest` (an artifact id of the file)
    /// with `symbols` nodes and `edges` edges, or `error` says why it could
    /// not. A newer read replaces the older; an error leaves the last good one
    /// in force. Written only by ingest. Format 31.
    CodeIndexRead {
        repo: String,
        commit: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        digest: Option<String>,
        #[serde(default)]
        symbols: u64,
        #[serde(default)]
        edges: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<crate::callgraph::IndexCode>,
    },
    /// Ingest ran the call graph's edge function on feature `item`'s code links
    /// in `repo`, as of `links_version`, against the index of digest `index`:
    /// the derived `edges` and `overlaps` (at most 100 each), and `slice`, the
    /// digest of the stored part of the graph that holds each edge's call
    /// path. The fold ignores one whose index or links have moved on. Written
    /// only by ingest. Format 31.
    CodeAnalysisRead {
        item: ItemId,
        repo: String,
        index: String,
        links_version: u32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        edges: Vec<CodeEdge>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        overlaps: Vec<CodeOverlap>,
        slice: String,
    },
    /// An operation the tracker refused and logged. Only the tracker writes it.
    Refused {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item: Option<ItemId>,
        op: String,
        reason: RefusalReason,
    },
    /// A kind this build does not know, in a format it reads. A fold skips
    /// it. A new kind raises the format, so only a log from before records
    /// had a version can hold one.
    #[serde(other)]
    Unknown,
}

impl WorkRecord {
    /// The `kind` field this record is written with.
    pub fn kind(&self) -> &'static str {
        match self {
            WorkRecord::Imported { .. } => "imported",
            WorkRecord::Proposed { .. } => "proposed",
            WorkRecord::Triaged { .. } => "triaged",
            WorkRecord::Accepted { .. } => "accepted",
            WorkRecord::AdmissionUndone { .. } => "admission_undone",
            WorkRecord::IntakeTier { .. } => "intake_tier",
            WorkRecord::Prerequisite { .. } => "prerequisite",
            WorkRecord::Shipped { .. } => "shipped",
            WorkRecord::Linked { .. } => "linked",
            WorkRecord::Unlinked { .. } => "unlinked",
            WorkRecord::Related { .. } => "related",
            WorkRecord::Unrelated { .. } => "unrelated",
            WorkRecord::Context { .. } => "context",
            WorkRecord::Claimed { .. } => "claimed",
            WorkRecord::Progress { .. } => "progress",
            WorkRecord::Done { .. } => "done",
            WorkRecord::Released { .. } => "released",
            WorkRecord::GaveUp { .. } => "gave_up",
            WorkRecord::Question { .. } => "question",
            WorkRecord::Answer { .. } => "answer",
            WorkRecord::Decision { .. } => "decision",
            WorkRecord::Finding { .. } => "finding",
            WorkRecord::ReviewVerdict { .. } => "review_verdict",
            WorkRecord::ContendersSet { .. } => "contenders_set",
            WorkRecord::Selected { .. } => "selected",
            WorkRecord::Deployed { .. } => "deployed",
            WorkRecord::RolledBack { .. } => "rolled_back",
            WorkRecord::Reverted { .. } => "reverted",
            WorkRecord::Step { .. } => "step",
            WorkRecord::Edit { .. } => "edit",
            WorkRecord::HumanInput { .. } => "human_input",
            WorkRecord::ForkedFrom { .. } => "forked_from",
            WorkRecord::Closed { .. } => "closed",
            WorkRecord::Rejected { .. } => "rejected",
            WorkRecord::Updated { .. } => "updated",
            WorkRecord::LeftScope { .. } => "left_scope",
            WorkRecord::ReturnedToScope { .. } => "returned_to_scope",
            WorkRecord::Flagged { .. } => "flagged",
            WorkRecord::Retried { .. } => "retried",
            WorkRecord::Snoozed { .. } => "snoozed",
            WorkRecord::Parked { .. } => "parked",
            WorkRecord::Unblocked { .. } => "unblocked",
            WorkRecord::BlockSet { .. } => "block_set",
            WorkRecord::BlockCleared { .. } => "block_cleared",
            WorkRecord::ResourceLifted { .. } => "resource_lifted",
            WorkRecord::ReviewRequested { .. } => "review_requested",
            WorkRecord::ChangesRequested { .. } => "changes_requested",
            WorkRecord::MergeMarked { .. } => "merge_marked",
            WorkRecord::SummaryRated { .. } => "summary_rated",
            WorkRecord::Taken { .. } => "taken",
            WorkRecord::Reassigned { .. } => "reassigned",
            WorkRecord::Steered { .. } => "steered",
            WorkRecord::Reopened { .. } => "reopened",
            WorkRecord::AttemptClosed { .. } => "attempt_closed",
            WorkRecord::TierChanged { .. } => "tier_changed",
            WorkRecord::Edited { .. } => "edited",
            WorkRecord::BudgetSet { .. } => "budget_set",
            WorkRecord::PriceSet { .. } => "price_set",
            WorkRecord::PrStatus { .. } => "pr_status",
            WorkRecord::SourceStalled { .. } => "source_stalled",
            WorkRecord::RulesSet { .. } => "rules_set",
            WorkRecord::FormatRaised { .. } => "format_raised",
            WorkRecord::Refused { .. } => "refused",
            WorkRecord::WorkerStarted { .. } => "worker_started",
            WorkRecord::FlakeSet { .. } => "flake_set",
            WorkRecord::FlakeCleared { .. } => "flake_cleared",
            WorkRecord::FlakeRetried { .. } => "flake_retried",
            WorkRecord::RunEnded { .. } => "run_ended",
            WorkRecord::CheckFailed { .. } => "check_failed",
            WorkRecord::FixAsked { .. } => "fix_asked",
            WorkRecord::MainFixAsked { .. } => "main_fix_asked",
            WorkRecord::CheckEvidence { .. } => "check_evidence",
            WorkRecord::ScenariosSet { .. } => "scenarios_set",
            WorkRecord::ScenarioResult { .. } => "scenario_result",
            WorkRecord::LanesSet { .. } => "lanes_set",
            WorkRecord::PrChanges { .. } => "pr_changes",
            WorkRecord::RetroSet { .. } => "retro_set",
            WorkRecord::ReviewComments { .. } => "review_comments",
            WorkRecord::ReviewChecksSet { .. } => "review_checks_set",
            WorkRecord::RetroProposed { .. } => "retro_proposed",
            WorkRecord::RetroAccepted { .. } => "retro_accepted",
            WorkRecord::RetroRejected { .. } => "retro_rejected",
            WorkRecord::ArchitectureRequested { .. } => "architecture_requested",
            WorkRecord::ArchitectureSet { .. } => "architecture_set",
            WorkRecord::ArchitectureChanged { .. } => "architecture_changed",
            WorkRecord::ArchitectureDrift { .. } => "architecture_drift",
            WorkRecord::AutoMergeSet { .. } => "auto_merge_set",
            WorkRecord::VerificationSet { .. } => "verification_set",
            WorkRecord::Incident { .. } => "incident",
            WorkRecord::IncidentAttributed { .. } => "incident_attributed",
            WorkRecord::IncidentSettingsSet { .. } => "incident_settings_set",
            WorkRecord::PrArchitecture { .. } => "pr_architecture",
            WorkRecord::StructureApproved { .. } => "structure_approved",
            WorkRecord::AutoMergeStarted { .. } => "auto_merge_started",
            WorkRecord::LineStopped { .. } => "line_stopped",
            WorkRecord::LineRestarted { .. } => "line_restarted",
            WorkRecord::LineSet { .. } => "line_set",
            WorkRecord::UsageReported { .. } => "usage_reported",
            WorkRecord::MainStatus { .. } => "main_status",
            WorkRecord::WorkerStopped { .. } => "worker_stopped",
            WorkRecord::WorkerFinished => "worker_finished",
            WorkRecord::WorkerAlive { .. } => "worker_alive",
            WorkRecord::PoolRequested { .. } => "pool_requested",
            WorkRecord::PoolAcknowledged { .. } => "pool_acknowledged",
            WorkRecord::FeatureCreated { .. } => "feature_created",
            WorkRecord::FeatureOwnerSet { .. } => "feature_owner_set",
            WorkRecord::SpecLinked { .. } => "spec_linked",
            WorkRecord::SpecPublished { .. } => "spec_published",
            WorkRecord::PlanApproved { .. } => "plan_approved",
            WorkRecord::ThreadEntry { .. } => "thread_entry",
            WorkRecord::ThreadResolved { .. } => "thread_resolved",
            WorkRecord::RulingCommitted { .. } => "ruling_committed",
            WorkRecord::ItemMarkedStale { .. } => "item_marked_stale",
            WorkRecord::FeatureBudgetRaised { .. } => "feature_budget_raised",
            WorkRecord::RulingProposed { .. } => "ruling_proposed",
            WorkRecord::SpecFetched { .. } => "spec_fetched",
            WorkRecord::ProposalSourceChanged { .. } => "proposal_source_changed",
            WorkRecord::WritebackPosted { .. } => "writeback_posted",
            WorkRecord::WritebackFailed { .. } => "writeback_failed",
            WorkRecord::WritebackRetried { .. } => "writeback_retried",
            WorkRecord::ProposalAccepted { .. } => "proposal_accepted",
            WorkRecord::ProposalRejected { .. } => "proposal_rejected",
            WorkRecord::FeatureClosed { .. } => "feature_closed",
            WorkRecord::FeatureReopened { .. } => "feature_reopened",
            WorkRecord::LoginChallenge { .. } => "login_challenge",
            WorkRecord::LoginMapped { .. } => "login_mapped",
            WorkRecord::LoginUnmapped { .. } => "login_unmapped",
            WorkRecord::DecideHandled { .. } => "decide_handled",
            WorkRecord::CommandsRead { .. } => "commands_read",
            WorkRecord::RulingsSeen { .. } => "rulings_seen",
            WorkRecord::DocLinked { .. } => "doc_linked",
            WorkRecord::DocUnlinked { .. } => "doc_unlinked",
            WorkRecord::DocRelAdded { .. } => "doc_rel_added",
            WorkRecord::DocRelRemoved { .. } => "doc_rel_removed",
            WorkRecord::ItemDocLinked { .. } => "item_doc_linked",
            WorkRecord::ItemDocUnlinked { .. } => "item_doc_unlinked",
            WorkRecord::EdgeAdded { .. } => "edge_added",
            WorkRecord::EdgeRemoved { .. } => "edge_removed",
            WorkRecord::DependencyDismissed { .. } => "dependency_dismissed",
            WorkRecord::DependencyRestored { .. } => "dependency_restored",
            WorkRecord::AnalysisRequested { .. } => "analysis_requested",
            WorkRecord::AnalysisProposed { .. } => "analysis_proposed",
            WorkRecord::AnalysisAccepted { .. } => "analysis_accepted",
            WorkRecord::AnalysisRejected { .. } => "analysis_rejected",
            WorkRecord::DocRead { .. } => "doc_read",
            WorkRecord::DocSaveRequested { .. } => "doc_save_requested",
            WorkRecord::DocSaved { .. } => "doc_saved",
            WorkRecord::DocSaveFailed { .. } => "doc_save_failed",
            WorkRecord::DocPrRead { .. } => "doc_pr_read",
            WorkRecord::ItemCodeLinked { .. } => "item_code_linked",
            WorkRecord::ItemCodeUnlinked { .. } => "item_code_unlinked",
            WorkRecord::CodeIndexRead { .. } => "code_index_read",
            WorkRecord::CodeAnalysisRead { .. } => "code_analysis_read",
            WorkRecord::Unknown => "unknown",
        }
    }

    /// The item the record is about, if it names one. A budget or rules record
    /// for a root answers with that root.
    pub fn item(&self) -> Option<&ItemId> {
        // No wildcard: a new kind must say which item it is about.
        match self {
            WorkRecord::Imported { item, .. }
            | WorkRecord::Proposed { item, .. }
            | WorkRecord::Triaged { item, .. }
            | WorkRecord::Accepted { item, .. }
            | WorkRecord::AdmissionUndone { item }
            | WorkRecord::IntakeTier { item, .. }
            | WorkRecord::Prerequisite { item, .. }
            | WorkRecord::Shipped { item, .. }
            | WorkRecord::Linked { item, .. }
            | WorkRecord::Unlinked { item, .. }
            | WorkRecord::Related { item, .. }
            | WorkRecord::Unrelated { item, .. }
            | WorkRecord::Context { item, .. }
            | WorkRecord::Claimed { item, .. }
            | WorkRecord::Progress { item, .. }
            | WorkRecord::Done { item, .. }
            | WorkRecord::Released { item, .. }
            | WorkRecord::GaveUp { item, .. }
            | WorkRecord::Question { item, .. }
            | WorkRecord::Answer { item, .. }
            | WorkRecord::Decision { item, .. }
            | WorkRecord::Finding { item, .. }
            | WorkRecord::ReviewVerdict { item, .. }
            | WorkRecord::ContendersSet { item, .. }
            | WorkRecord::Selected { item, .. }
            | WorkRecord::Deployed { item, .. }
            | WorkRecord::RolledBack { item, .. }
            | WorkRecord::Reverted { item, .. }
            | WorkRecord::Step { item, .. }
            | WorkRecord::Edit { item, .. }
            | WorkRecord::HumanInput { item, .. }
            | WorkRecord::ReviewComments { item, .. }
            | WorkRecord::ForkedFrom { item, .. }
            | WorkRecord::Closed { item, .. }
            | WorkRecord::Rejected { item }
            | WorkRecord::Updated { item, .. }
            | WorkRecord::LeftScope { item }
            | WorkRecord::ReturnedToScope { item }
            | WorkRecord::Flagged { item, .. }
            | WorkRecord::Retried { item }
            | WorkRecord::Snoozed { item, .. }
            | WorkRecord::Parked { item, .. }
            | WorkRecord::Unblocked { item, .. }
            | WorkRecord::BlockSet { item, .. }
            | WorkRecord::BlockCleared { item }
            | WorkRecord::ReviewRequested { item, .. }
            | WorkRecord::ChangesRequested { item }
            | WorkRecord::MergeMarked { item }
            | WorkRecord::SummaryRated { item, .. }
            | WorkRecord::Taken { item }
            | WorkRecord::Reassigned { item, .. }
            | WorkRecord::Steered { item, .. }
            | WorkRecord::Reopened { item }
            | WorkRecord::AttemptClosed { item, .. }
            | WorkRecord::TierChanged { item, .. }
            | WorkRecord::Edited { item, .. }
            | WorkRecord::BudgetSet { root: item, .. }
            | WorkRecord::PrStatus { item, .. }
            | WorkRecord::FlakeRetried { item, .. }
            | WorkRecord::CheckFailed { item, .. }
            | WorkRecord::FixAsked { item, .. }
            | WorkRecord::RunEnded { item, .. }
            | WorkRecord::CheckEvidence { item, .. }
            | WorkRecord::ScenariosSet { item, .. }
            | WorkRecord::ScenarioResult { item, .. }
            | WorkRecord::PrChanges { item, .. }
            | WorkRecord::RetroProposed { item, .. }
            | WorkRecord::RetroAccepted { item }
            | WorkRecord::RetroRejected { item, .. }
            | WorkRecord::UsageReported { item, .. }
            | WorkRecord::FeatureCreated { item, .. }
            | WorkRecord::FeatureOwnerSet { item, .. }
            | WorkRecord::SpecLinked { item, .. }
            | WorkRecord::SpecPublished { item, .. }
            | WorkRecord::PlanApproved { item, .. }
            | WorkRecord::ThreadEntry { item, .. }
            | WorkRecord::ThreadResolved { item, .. }
            | WorkRecord::RulingCommitted { item, .. }
            | WorkRecord::ItemMarkedStale { item, .. }
            | WorkRecord::FeatureBudgetRaised { item, .. }
            | WorkRecord::RulingProposed { item, .. }
            | WorkRecord::SpecFetched { item, .. }
            | WorkRecord::ProposalSourceChanged { item, .. }
            | WorkRecord::WritebackPosted { item, .. }
            | WorkRecord::WritebackFailed { item, .. }
            | WorkRecord::WritebackRetried { item, .. }
            | WorkRecord::ProposalAccepted { item, .. }
            | WorkRecord::ProposalRejected { item, .. }
            | WorkRecord::FeatureClosed { item, .. }
            | WorkRecord::FeatureReopened { item, .. }
            | WorkRecord::DecideHandled { item, .. }
            | WorkRecord::CommandsRead { item, .. }
            | WorkRecord::RulingsSeen { item, .. }
            | WorkRecord::DocLinked { item, .. }
            | WorkRecord::DocUnlinked { item, .. }
            | WorkRecord::DocRelAdded { item, .. }
            | WorkRecord::DocRelRemoved { item, .. }
            | WorkRecord::ItemDocLinked { item, .. }
            | WorkRecord::ItemDocUnlinked { item, .. }
            | WorkRecord::EdgeAdded { item, .. }
            | WorkRecord::EdgeRemoved { item, .. }
            | WorkRecord::DependencyDismissed { item, .. }
            | WorkRecord::DependencyRestored { item, .. }
            | WorkRecord::AnalysisRequested { item }
            | WorkRecord::AnalysisProposed { item, .. }
            | WorkRecord::AnalysisAccepted { item, .. }
            | WorkRecord::AnalysisRejected { item, .. }
            | WorkRecord::DocRead { item, .. }
            | WorkRecord::DocSaveRequested { item, .. }
            | WorkRecord::DocSaved { item, .. }
            | WorkRecord::DocSaveFailed { item, .. }
            | WorkRecord::DocPrRead { item, .. }
            | WorkRecord::ItemCodeLinked { item, .. }
            | WorkRecord::ItemCodeUnlinked { item, .. }
            | WorkRecord::CodeAnalysisRead { item, .. }
            | WorkRecord::AutoMergeStarted { item, .. }
            | WorkRecord::PrArchitecture { item, .. }
            | WorkRecord::StructureApproved { item, .. } => Some(item),
            WorkRecord::RulesSet { root, .. } | WorkRecord::Refused { item: root, .. } => {
                root.as_ref()
            }
            WorkRecord::LoginChallenge { .. }
            | WorkRecord::LoginMapped { .. }
            | WorkRecord::LoginUnmapped { .. }
            | WorkRecord::SourceStalled { .. }
            | WorkRecord::LanesSet { .. }
            | WorkRecord::RetroSet { .. }
            | WorkRecord::ArchitectureRequested { .. }
            | WorkRecord::ArchitectureSet { .. }
            | WorkRecord::LineStopped { .. }
            | WorkRecord::LineRestarted { .. }
            | WorkRecord::LineSet { .. }
            | WorkRecord::AutoMergeSet { .. }
            | WorkRecord::VerificationSet { .. }
            | WorkRecord::Incident { .. }
            | WorkRecord::IncidentAttributed { .. }
            | WorkRecord::IncidentSettingsSet { .. }
            | WorkRecord::ArchitectureChanged { .. }
            | WorkRecord::ArchitectureDrift { .. }
            | WorkRecord::ReviewChecksSet { .. }
            | WorkRecord::ResourceLifted { .. }
            | WorkRecord::PriceSet { .. }
            | WorkRecord::FormatRaised { .. }
            | WorkRecord::WorkerStarted { .. }
            | WorkRecord::WorkerStopped { .. }
            | WorkRecord::WorkerFinished
            | WorkRecord::WorkerAlive { .. }
            | WorkRecord::PoolRequested { .. }
            | WorkRecord::PoolAcknowledged { .. }
            | WorkRecord::FlakeSet { .. }
            | WorkRecord::FlakeCleared { .. }
            | WorkRecord::MainStatus { .. }
            | WorkRecord::MainFixAsked { .. }
            | WorkRecord::CodeIndexRead { .. }
            | WorkRecord::Unknown => None,
        }
    }

    /// The evidence the record cites.
    pub fn evidence(&self) -> &[Evidence] {
        match self {
            WorkRecord::Decision { evidence, .. } | WorkRecord::Answer { evidence, .. } => evidence,
            WorkRecord::Prerequisite { new: Some(n), .. } => &n.evidence,
            _ => &[],
        }
    }

    /// What a record that ends or pauses a claim reports it cost.
    pub fn charge(&self) -> Option<Charge<'_>> {
        match self {
            WorkRecord::Done {
                attempt,
                cost_micros,
                usage,
                floor_micros,
                ..
            }
            | WorkRecord::Released {
                attempt,
                cost_micros,
                usage,
                floor_micros,
                ..
            }
            | WorkRecord::GaveUp {
                attempt,
                cost_micros,
                usage,
                floor_micros,
                ..
            }
            | WorkRecord::Question {
                attempt,
                cost_micros,
                usage,
                floor_micros,
                ..
            }
            | WorkRecord::Prerequisite {
                attempt,
                cost_micros,
                usage,
                floor_micros,
                ..
            } => Some(Charge {
                attempt: *attempt,
                cost_micros: *cost_micros,
                usage,
                floor_micros: *floor_micros,
            }),
            _ => None,
        }
    }

    /// Fits a report's cost fields to a log at `format`. Below format 8 a
    /// reader does not read usage, so the floor is carried as `cost_micros`
    /// and the usage is dropped. Answers whether the usage was kept.
    pub fn fit_charge(&mut self, format: u32) -> bool {
        if format >= FORMAT_V8 {
            return true;
        }
        match self {
            WorkRecord::Done {
                cost_micros,
                usage,
                floor_micros,
                ..
            }
            | WorkRecord::Released {
                cost_micros,
                usage,
                floor_micros,
                ..
            }
            | WorkRecord::GaveUp {
                cost_micros,
                usage,
                floor_micros,
                ..
            }
            | WorkRecord::Question {
                cost_micros,
                usage,
                floor_micros,
                ..
            }
            | WorkRecord::Prerequisite {
                cost_micros,
                usage,
                floor_micros,
                ..
            } => {
                let kept = usage.is_empty();
                *cost_micros = (*cost_micros).max(*floor_micros);
                *floor_micros = 0;
                usage.clear();
                kept
            }
            _ => true,
        }
    }

    /// The lowest format whose readers fold this record as this build does.
    /// A kind, or a use of a field, that an older fold would skip or ignore
    /// answers with the format that introduced it.
    pub fn format(&self) -> u32 {
        // No wildcard: a new kind does not compile until it names its format.
        // A new field the fold reads on a kind below needs a guard here too,
        // which only review catches (docs/upgrades.md).
        match self {
            WorkRecord::FormatRaised { to } => (*to).max(FORMAT_V2),
            WorkRecord::FixAsked { .. } | WorkRecord::MainFixAsked { .. } => FORMAT_V64,
            WorkRecord::CheckFailed { jobs, .. } | WorkRecord::MainStatus { jobs, .. }
                if !jobs.is_empty() =>
            {
                FORMAT_V64
            }
            WorkRecord::RunEnded { .. } => FORMAT_V65,
            WorkRecord::Done { runs, .. } if !runs.is_empty() => FORMAT_V65,
            WorkRecord::VerificationSet { .. } => FORMAT_V66,
            WorkRecord::ReviewComments { .. }
            | WorkRecord::RetroSet {
                comments: Some(_), ..
            }
            | WorkRecord::RetroProposed {
                change: RetroChange::ReviewCheck { .. },
                ..
            }
            | WorkRecord::HumanInput { file: Some(_), .. } => FORMAT_V63,
            WorkRecord::ArchitectureDrift { .. }
            | WorkRecord::ArchitectureRequested {
                reason: ArchitectureReason::Drift,
                ..
            } => FORMAT_V62,
            WorkRecord::PrArchitecture { .. } | WorkRecord::StructureApproved { .. } => FORMAT_V61,
            WorkRecord::RulingCommitted { edges, .. }
            | WorkRecord::RulingProposed { edges, .. }
                if !edges.is_empty() =>
            {
                FORMAT_V61
            }
            WorkRecord::LanesSet { rules, .. } if rules.iter().any(|r| !r.elements.is_empty()) => {
                FORMAT_V61
            }
            WorkRecord::Incident { .. }
            | WorkRecord::IncidentAttributed { .. }
            | WorkRecord::IncidentSettingsSet { .. } => FORMAT_V60,
            WorkRecord::ArchitectureChanged {
                committed_ms,
                backfill,
                ..
            } => {
                if *backfill || committed_ms.is_some() {
                    FORMAT_V59
                } else {
                    FORMAT_V58
                }
            }
            WorkRecord::AutoMergeSet { .. } | WorkRecord::AutoMergeStarted { .. } => FORMAT_V57,
            WorkRecord::LineStopped { .. }
            | WorkRecord::LineRestarted { .. }
            | WorkRecord::LineSet { .. } => FORMAT_V56,
            WorkRecord::ArchitectureRequested { .. }
            | WorkRecord::ArchitectureSet { .. }
            | WorkRecord::Proposed {
                work: WorkKind::Architecture,
                ..
            } => FORMAT_V54,
            WorkRecord::Deployed { .. }
            | WorkRecord::RolledBack { .. }
            | WorkRecord::Reverted { .. } => FORMAT_V53,
            WorkRecord::DocRead {
                summary: Some(s), ..
            } if !s.unshaped.is_empty()
                || s.proofs
                    .iter()
                    .any(|p| p.kind == crate::doc_read::ProofKind::Property) =>
            {
                FORMAT_V52
            }
            WorkRecord::ContendersSet { .. } | WorkRecord::Selected { .. } => FORMAT_V51,
            WorkRecord::PrStatus { status, .. } if status.merged_as.is_some() => FORMAT_V50,
            WorkRecord::Imported { outside: true, .. } => FORMAT_V49,
            WorkRecord::ReviewChecksSet { .. }
            | WorkRecord::Proposed {
                review:
                    Some(ReviewSpec {
                        pass: ReviewPass::Check,
                        ..
                    }),
                ..
            } => FORMAT_V47,
            WorkRecord::BudgetSet { asks: Some(_), .. }
            | WorkRecord::Decision { assumed: true, .. } => FORMAT_V46,
            WorkRecord::UsageReported { .. } => FORMAT_V41,
            WorkRecord::DocPrRead { .. } => FORMAT_V42,
            WorkRecord::PlanApproved { .. } => FORMAT_V44,
            WorkRecord::DocRead {
                summary: Some(s), ..
            } if !s.proofs.is_empty() || !s.unproven.is_empty() => FORMAT_V43,
            WorkRecord::RetroSet { .. }
            | WorkRecord::RetroProposed { .. }
            | WorkRecord::RetroAccepted { .. }
            | WorkRecord::RetroRejected { .. }
            | WorkRecord::Proposed {
                work: WorkKind::Retro,
                ..
            } => FORMAT_V40,
            WorkRecord::WorkerStarted {
                environment: Some(_),
                ..
            } => FORMAT_V39,
            WorkRecord::LanesSet { .. } | WorkRecord::PrChanges { .. } => FORMAT_V38,
            WorkRecord::ScenariosSet { .. }
            | WorkRecord::ScenarioResult { .. }
            | WorkRecord::Proposed {
                review:
                    Some(ReviewSpec {
                        pass: ReviewPass::Verify,
                        ..
                    }),
                ..
            } => FORMAT_V37,
            WorkRecord::RulesSet { ci: Some(_), .. } => FORMAT_V36,
            WorkRecord::CheckEvidence { .. } | WorkRecord::ReviewVerdict { head: Some(_), .. } => {
                FORMAT_V35
            }
            WorkRecord::PoolRequested { .. } | WorkRecord::PoolAcknowledged { .. } => FORMAT_V34,
            WorkRecord::Claimed {
                procedure: Some(_), ..
            } => FORMAT_V33,
            WorkRecord::WorkerStarted {
                project: Some(_), ..
            } => FORMAT_V32,
            WorkRecord::DocLinked { .. }
            | WorkRecord::DocUnlinked { .. }
            | WorkRecord::DocRelAdded { .. }
            | WorkRecord::DocRelRemoved { .. }
            | WorkRecord::ItemDocLinked { .. }
            | WorkRecord::ItemDocUnlinked { .. }
            | WorkRecord::EdgeAdded { .. }
            | WorkRecord::EdgeRemoved { .. }
            | WorkRecord::DependencyDismissed { .. }
            | WorkRecord::DependencyRestored { .. }
            | WorkRecord::AnalysisRequested { .. }
            | WorkRecord::AnalysisProposed { .. }
            | WorkRecord::AnalysisAccepted { .. }
            | WorkRecord::AnalysisRejected { .. }
            | WorkRecord::DocRead { .. }
            | WorkRecord::DocSaveRequested { .. }
            | WorkRecord::DocSaved { .. }
            | WorkRecord::DocSaveFailed { .. }
            | WorkRecord::ItemCodeLinked { .. }
            | WorkRecord::ItemCodeUnlinked { .. }
            | WorkRecord::CodeIndexRead { .. }
            | WorkRecord::CodeAnalysisRead { .. }
            | WorkRecord::Proposed {
                work: WorkKind::Analysis,
                ..
            }
            | WorkRecord::RulingProposed {
                section: Some(_), ..
            } => FORMAT_V31,
            WorkRecord::FeatureCreated { .. }
            | WorkRecord::FeatureOwnerSet { .. }
            | WorkRecord::SpecLinked { .. }
            | WorkRecord::SpecPublished { .. }
            | WorkRecord::ThreadEntry { .. }
            | WorkRecord::ThreadResolved { .. }
            | WorkRecord::RulingCommitted { .. }
            | WorkRecord::ItemMarkedStale { .. }
            | WorkRecord::FeatureBudgetRaised { .. }
            | WorkRecord::RulingProposed { .. }
            | WorkRecord::SpecFetched { .. }
            | WorkRecord::ProposalSourceChanged { .. }
            | WorkRecord::WritebackPosted { .. }
            | WorkRecord::WritebackFailed { .. }
            | WorkRecord::WritebackRetried { .. }
            | WorkRecord::ProposalAccepted { .. }
            | WorkRecord::ProposalRejected { .. }
            | WorkRecord::FeatureClosed { .. }
            | WorkRecord::FeatureReopened { .. }
            | WorkRecord::LoginChallenge { .. }
            | WorkRecord::LoginMapped { .. }
            | WorkRecord::LoginUnmapped { .. }
            | WorkRecord::DecideHandled { .. }
            | WorkRecord::CommandsRead { .. }
            | WorkRecord::RulingsSeen { .. }
            | WorkRecord::Proposed {
                work: WorkKind::Feature | WorkKind::SpecUpdate | WorkKind::Rework,
                ..
            } => FORMAT_V30,
            WorkRecord::ReturnedToScope { .. } => FORMAT_V2,
            WorkRecord::Flagged { .. } => FORMAT_V7,
            WorkRecord::Retried { .. }
            | WorkRecord::Snoozed { .. }
            | WorkRecord::Parked { .. }
            | WorkRecord::Unblocked { .. } => FORMAT_V10,
            WorkRecord::ReviewRequested { .. }
            | WorkRecord::ChangesRequested { .. }
            | WorkRecord::MergeMarked { .. }
            | WorkRecord::SummaryRated { .. } => FORMAT_V11,
            WorkRecord::Taken { .. }
            | WorkRecord::Reassigned { .. }
            | WorkRecord::Steered { .. } => FORMAT_V12,
            WorkRecord::FlakeSet { .. }
            | WorkRecord::FlakeCleared { .. }
            | WorkRecord::FlakeRetried { .. } => FORMAT_V22,
            WorkRecord::WorkerFinished => FORMAT_V24,
            WorkRecord::WorkerAlive { .. } => FORMAT_V26,
            WorkRecord::AdmissionUndone { .. }
            | WorkRecord::IntakeTier { .. }
            | WorkRecord::Accepted {
                admitted_by: Some(_),
                ..
            } => FORMAT_V25,
            WorkRecord::CheckFailed {
                semantic_conflict: true,
                ..
            } => FORMAT_V29,
            WorkRecord::PrStatus { status, .. } if status.mergeable.is_some() => FORMAT_V29,
            WorkRecord::Proposed {
                work: WorkKind::UpdateBranch,
                ..
            } => FORMAT_V29,
            WorkRecord::CheckFailed { .. } => FORMAT_V23,
            WorkRecord::MainStatus { .. } => FORMAT_V28,
            WorkRecord::WorkerStarted { .. } | WorkRecord::WorkerStopped { .. } => FORMAT_V21,
            WorkRecord::Edited { needs: Some(_), .. }
            | WorkRecord::Triaged { needs: Some(_), .. }
            | WorkRecord::ResourceLifted { .. } => FORMAT_V20,
            WorkRecord::RulesSet {
                vocabulary: Some(v),
                ..
            } if !v.needs.is_empty() => FORMAT_V20,
            WorkRecord::Related { .. } | WorkRecord::Unrelated { .. } => FORMAT_V18,
            WorkRecord::Triaged {
                item_type: None,
                area: None,
                size: None,
                related,
                ..
            } if !related.is_empty() => FORMAT_V18,
            WorkRecord::Imported {
                labels, milestone, ..
            } if !labels.is_empty() || milestone.is_some() => FORMAT_V19,
            WorkRecord::Triaged {
                item_type: None,
                area: None,
                size: None,
                ..
            } => FORMAT_V1,
            WorkRecord::Triaged { .. } => FORMAT_V19,
            WorkRecord::Edited {
                labels: Some(_), ..
            }
            | WorkRecord::Edited {
                milestone: Some(_), ..
            }
            | WorkRecord::Edited {
                item_type: Some(_), ..
            }
            | WorkRecord::Edited { area: Some(_), .. }
            | WorkRecord::Edited { size: Some(_), .. } => FORMAT_V19,
            WorkRecord::RulesSet {
                vocabulary: Some(_),
                ..
            } => FORMAT_V19,
            WorkRecord::BlockSet { .. } | WorkRecord::BlockCleared { .. } => FORMAT_V16,
            WorkRecord::Edited {
                depends_on: Some(_),
                ..
            }
            | WorkRecord::Edited { split: Some(_), .. }
            | WorkRecord::Edited {
                proposal: Some(_), ..
            } => FORMAT_V17,
            WorkRecord::Claimed {
                rulings_version: Some(_),
                ..
            } => FORMAT_V30,
            WorkRecord::Claimed { direct: true, .. } => FORMAT_V15,
            WorkRecord::Released { why: Some(w), .. } if w.waits() => FORMAT_V14,
            WorkRecord::PriceSet { as_of: Some(_), .. } => FORMAT_V9,
            WorkRecord::PriceSet { .. } => FORMAT_V8,
            r if r
                .charge()
                .is_some_and(|c| !c.usage.is_empty() || c.floor_micros > 0) =>
            {
                FORMAT_V8
            }
            WorkRecord::Prerequisite {
                triage: Some(_), ..
            } => FORMAT_V3,
            WorkRecord::Imported { .. }
            | WorkRecord::Proposed { .. }
            | WorkRecord::Accepted { .. }
            | WorkRecord::Prerequisite { .. }
            | WorkRecord::Shipped { .. }
            | WorkRecord::Linked { .. }
            | WorkRecord::Unlinked { .. }
            | WorkRecord::Context { .. }
            | WorkRecord::Claimed { .. }
            | WorkRecord::Progress { .. }
            | WorkRecord::Done { .. }
            | WorkRecord::Released { .. }
            | WorkRecord::GaveUp { .. }
            | WorkRecord::Question { .. }
            | WorkRecord::Answer { .. }
            | WorkRecord::Decision { .. }
            | WorkRecord::Finding { .. }
            | WorkRecord::ReviewVerdict { .. }
            | WorkRecord::Step { .. }
            | WorkRecord::Edit { .. }
            | WorkRecord::HumanInput { .. }
            | WorkRecord::ForkedFrom { .. }
            | WorkRecord::Closed { .. }
            | WorkRecord::Rejected { .. }
            | WorkRecord::Updated { .. }
            | WorkRecord::LeftScope { .. }
            | WorkRecord::Reopened { .. }
            | WorkRecord::AttemptClosed { .. }
            | WorkRecord::TierChanged { .. }
            | WorkRecord::Edited { .. }
            | WorkRecord::BudgetSet { .. }
            | WorkRecord::PrStatus { .. }
            | WorkRecord::SourceStalled { .. }
            | WorkRecord::RulesSet { .. }
            | WorkRecord::Refused { .. }
            | WorkRecord::Unknown => FORMAT_V1,
        }
    }
}

/// A record as it sits on `work.events`: its format, when, which principal,
/// and in what role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkLogged {
    /// The record's format. Left out at [`FORMAT_V1`], so a record of the
    /// first format is the bytes it always was. Decoding fails above
    /// [`FORMAT`]: use [`read`] to tell that from a malformed record.
    #[serde(
        default = "format_v1",
        skip_serializing_if = "is_format_v1",
        deserialize_with = "readable_format"
    )]
    pub v: u32,
    pub at_ms: u64,
    pub by: Key,
    pub actor: Actor,
    /// The client's request key, when the call that wrote this record sent one.
    /// Not part of the fold: only the tracker reads it, to answer a retry with
    /// the first result. A reader that predates it ignores the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub req: Option<RequestKey>,
    /// The supervisor `by` acts for, when `by` is a delegated worker. Set by the
    /// tracker from the token, never from the payload. Format 21.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sup: Option<Key>,
    #[serde(flatten)]
    pub record: WorkRecord,
}

/// A client's request key as logged, with a digest of the request it was sent
/// with, so a reuse of the key for another request can be told from a retry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestKey {
    pub key: Key,
    /// Sixteen hex digits of SHA-256 over the route and the request body
    /// without its `request_key`, keys sorted.
    pub sig: String,
}

impl RequestKey {
    pub fn new(key: Key, route: &str, body: &serde_json::Value) -> Self {
        let mut text = String::new();
        canonical(body, &mut text);
        let mut hash = Sha256::new();
        hash.update(route.as_bytes());
        hash.update([0]);
        hash.update(text.as_bytes());
        let sig = hash.finalize()[..8]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Self { key, sig }
    }
}

/// JSON with object keys sorted, so a client's key order does not change the digest.
fn canonical(v: &serde_json::Value, out: &mut String) {
    use serde_json::Value;
    match v {
        Value::Object(m) => {
            let mut keys: Vec<_> = m.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                canonical(&m[k], out);
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(x, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

impl WorkLogged {
    /// A record to append, stamped with the lowest format that reads it.
    pub fn new(at_ms: u64, by: Key, actor: Actor, record: WorkRecord) -> Self {
        Self {
            v: record.format(),
            at_ms,
            by,
            actor,
            req: None,
            sup: None,
            record,
        }
    }

    /// The same record, written by a worker acting for `sup`.
    pub fn with_supervisor(mut self, sup: Option<Key>) -> Self {
        if sup.is_some() {
            self.v = self.v.max(FORMAT_V21);
        }
        self.sup = sup;
        self
    }

    /// The lowest format that carries this record and its envelope.
    pub fn min_format(&self) -> u32 {
        let v = self.record.format();
        if self.sup.is_some() {
            v.max(FORMAT_V21)
        } else {
            v
        }
    }

    /// The same record, written for a call that sent `req`.
    pub fn with_request(mut self, req: Option<RequestKey>) -> Self {
        self.req = req;
        self
    }
}

/// Why a payload on `work.events` was not read.
#[derive(Debug)]
pub enum ReadError {
    /// The record is of a format above [`FORMAT`]. The reader must stop here:
    /// skipping it would fold a state its writer did not mean.
    Newer { v: u32 },
    /// Not a record of any format this build reads.
    Malformed(DecodeError),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Newer { v } => write!(
                f,
                "the record has format {v} and this build reads up to {FORMAT}: upgrade this reader"
            ),
            ReadError::Malformed(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ReadError {}

/// Decodes a payload of `work.events`, and says when it failed because the
/// record is newer than this build.
pub fn read(payload: &[u8]) -> Result<WorkLogged, ReadError> {
    #[derive(Deserialize)]
    struct Envelope {
        v: u32,
    }
    WorkLogged::decode(payload).map_err(|e| match serde_json::from_slice::<Envelope>(payload) {
        Ok(Envelope { v }) if v > FORMAT => ReadError::Newer { v },
        _ => ReadError::Malformed(e),
    })
}

fn format_v1() -> u32 {
    FORMAT_V1
}

fn is_format_v1(v: &u32) -> bool {
    *v == FORMAT_V1
}

fn readable_format<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let v = u32::deserialize(d)?;
    if (FORMAT_V1..=FORMAT).contains(&v) {
        Ok(v)
    } else {
        Err(serde::de::Error::custom(format_args!(
            "record format {v} is not one this build reads ({FORMAT_V1} to {FORMAT})"
        )))
    }
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}
