import type { FeatureItem } from './features.ts';

/** What the page needs from the WebAssembly fold. `Folder` from the wasm build satisfies it. */
export interface Fold {
  /** False when the payload or offset was refused; the state is then unchanged. */
  apply(offset: number, payload: Uint8Array): boolean;
  /** The format of the record that stopped the fold because it is newer than this build reads, else 0. */
  newer(): number;
  /** The log's format so far. */
  format(): number;
  at(): number;
  stateJson(): string;
  itemsJson(): string;
  blockedJson(): string;
  /** Each project's open items by stage, from the rule each item row's `project` comes from. */
  projectsJson(): string;
  overlapsJson(): string;
  /** What happened on one item, oldest first: the events its timeline and history are built from. */
  activityJson(item: string): string;
  /** What each item's latest finished attempt handed off, keyed by item id. */
  handoffsJson(): string;
  /** The story of every item with a recorded decision, keyed by item id. */
  storiesJson(): string;
  /** `{load, in_review}`: the review load the tracker's pause counts, and the In review part of it. */
  reviewLoadJson(): string;
  /** The fold's spend: what claims cost per root, reviewer tier and repo. */
  spendJson(): string;
  /** Flow, rework, cost and supervision over the `days` before `nowMs`. */
  metricsJson(nowMs: number, days: number): string;
  /** Open items per stage at the end of each of the `days` days up to `nowMs`. */
  flowJson(nowMs: number, days: number): string;
  /** Every delegated worker, stopped ones included, with the item each holds. */
  workersJson(): string;
  /** Each followed repo's default branch, red or green, with the merges since it was last green. */
  mainsJson(): string;
  /** Each source's open roots and arrivals in the day before `nowMs`, and the repositories a source cannot read. */
  sourcesJson(nowMs: number): string;
  /** How many features the log holds. Cheap enough to ask on every record. */
  featureCount(): number;
  /** One row per feature with its light, from the same function the tracker answers with. */
  featuresJson(): string;
  /** One feature as the log holds it, or the text `null`. */
  featureJson(id: string): string;
  featureGraphJson(id: string): string;
}

export interface CheckTry {
  offset: number;
  check: string;
  head: string;
  url: string;
  fix?: string | null;
  /** The head was green before the default branch moved. */
  semantic_conflict?: boolean;
  log?: string | null;
}

/** A class value and who chose it. */
export type Tag = { value: string; by: 'rule' | 'triage' | 'person' };

export interface ItemRow {
  id: string;
  title: string;
  stage: string;
  /** Null or absent unless the log recorded it: the tier from acceptance or a tier change. */
  tier?: number | null;
  /** The tier triage proposed, which an accept without a tier takes. */
  proposed_tier?: number | null;
  /** The upstream source, such as `github`, from the item's target or its root's import. */
  source?: string | null;
  /** The repository the work lands in, such as `GetFelix/KBL`. */
  repo?: string | null;
  /** The project the item's work belongs to, as `source:repo` in lower case, such as
   * `github:getfelix/kbl`; null when nothing in its ancestry names a target (Unassigned). */
  project?: string | null;
  /** Why the item waits on a person (`question`, `check_failed`, ...), or null. */
  needs?: string | null;
  /** The offset of its open question, with the options and default that question offers. */
  question?: number | null;
  options?: string[] | null;
  default?: string | null;
  /** What triage could not settle (`scope`, `repo`, `acceptance`) when the open question is triage's. */
  unclear?: string | null;
  /** The stage of a root's triage child, or null when it has none. */
  triage?: string | null;
  /** The ingest rule that admitted a root with no triage item, or null. */
  triage_skipped?: string | null;
  /** The triage policy rule that accepted a root after its triage, or null. */
  admitted_by?: string | null;
  /** True for an item with no parent. */
  root?: boolean;
  /** The root's open PR has green checks, a final merge recommendation, and no open review fixes. */
  merge_ready?: boolean;
  /** A person accepted it. Only an accepted item can be flagged. */
  accepted?: boolean;
  /** A person flagged it for a person, whatever else it waits on. */
  flagged?: boolean;
  /** Upstream's labels and milestone, set at import and kept in step by reconcile. */
  labels?: string[] | null;
  milestone?: string | null;
  /** Type, area and size, with who chose each: a rule, triage or a person. */
  class?: { item_type?: Tag; area?: Tag; size?: Tag; needs?: { values: string[]; by: Tag['by'] } } | null;
  /** What a person blocked it on, or null. A block with `until_ms` in the past no longer holds. */
  block?: { at_ms: number; by: string; until_ms?: number | null; resource?: string | null; reason: string } | null;
  /** The release that parked the item as a wait, while it is still flagged for it, or null. */
  wait?: { why: 'waits_on_person' | 'waits_on_outside'; reason?: string | null } | null;
  /** Who the item is assigned to, or absent. An agent assignee is not accepted yet. */
  assignee?: { person: string } | { agent: string } | null;
  /** How many redos the item's budget still allows. Absent from an older build's rows. */
  redos_left?: number;
  /** A redo was asked for and no agent has started it yet. */
  redo_pending?: boolean;
  /** The attempt an agent holds, when the item is held. */
  held_attempt?: number | null;
  /** The offset of the review finding this item came from, when a review made it. */
  finding?: number | null;
  /** What triage proposed besides the tier, for a person to accept or adjust. */
  /** `at` is the offset of triage's answer, which an edit of its advice must name. */
  proposal?: {
    at?: number;
    why: string;
    depends_on: string[];
    related?: string[];
    split: string[];
  } | null;
  /** Items related to this one, both ways. A relation holds nothing back: it is shown, never a block. */
  related?: string[];
  /** The log offset where the item began waiting on a person for its present reason, or null. */
  waiting_at?: number | null;
  /** When it began waiting on a person, in the records' clock (ms); null when it waits on nobody,
   * or when the wait began before a restored snapshot. Absent from an older build's rows. */
  waiting_ms?: number | null;
  /** The agent that holds it and when it last wrote, in the tracker's clock (ms). */
  holder?: string | null;
  active_ms?: number | null;
  /** When the holder's supervisor last recorded its process as running (`worker_alive`), or null. */
  holder_alive_ms?: number | null;
  /** When the agent's claim runs out, in the tracker's clock (ms). */
  hold_deadline_ms?: number | null;
  /** The item this one is a child of, and what kind of work it is (`fix`, `triage`, `augment`, `review`, ...). */
  parent?: string | null;
  work?: string | null;
  /** The upstream id of the item's root, such as `GetFelix/felix#1694`. */
  upstream?: string | null;
  /** The pull request it reports, and what upstream shows of it. */
  pr?: string | null;
  pr_phase?: string | null;
  pr_checks?: string | null;
  /** `clean`, `conflicting`, or null while upstream has not computed it. */
  pr_mergeable?: string | null;
  failing_check?: string | null;
  /** Upstream's review state of the open request: `unreviewed`, `requested`, `approved` or `changes_requested`. */
  pr_review?: string | null;
  /** Where the board words the open request specially: `ci_green_no_reviewer` or `approved_not_merged`. From core's `State::pr_waits`. */
  pr_waits?: string | null;
  /** How many open items it holds back through links, directly or through other held items. */
  holds_up?: number;
  /** It holds some back and waits on nothing itself: the item to finish first. */
  root_blocker?: boolean;
  /** When it entered its present stage, in the tracker's clock (ms), or null. */
  stage_since_ms?: number | null;
  /** The mark on an item a ruling or a person made stale, until its rework is done; null otherwise. */
  stale?: FeatureItem['stale'];
  /** On a `rework` item, the stale item it redoes. */
  rework_of?: string | null;
  /** A `fix_check` whose head was green before the default branch moved: what main changed is the first suspect. */
  semantic_conflict?: boolean;
  /** A root's failed checks, oldest first, with the log excerpt each try saw and the fix it opened. */
  check_tries?: CheckTry[];
  /** The log's format when the page read it, the same for every row. A log below 7 refuses flags. */
  format?: number;
}

/** The inline text of a `question` record, so the panel can show what was asked. An artifact's text is not in the record. */
export function questionText(payload: Uint8Array): string | null {
  return questionTextOf(parseRecord(payload));
}

/** A record's payload as JSON, or null when it is not. Parsed once per record by the page. */
export function parseRecord(payload: Uint8Array): unknown {
  try {
    return JSON.parse(new TextDecoder().decode(payload));
  } catch {
    return null;
  }
}

/** A parsed record's question text, when it is a question. */
export function questionTextOf(record: unknown): string | null {
  const r = record as { kind?: unknown; text?: { text?: unknown } } | null;
  return r?.kind === 'question' && typeof r.text?.text === 'string' ? r.text.text : null;
}

export function items(fold: Fold): ItemRow[] {
  const format = fold.format();
  return (JSON.parse(fold.itemsJson()) as ItemRow[]).map((i) => ({ ...i, format }));
}

/** Where an item's work lands, such as `github` and `GetFelix/felix-gateway`. */
export interface Repo {
  source: string;
  repo: string;
}

export interface Blocker {
  id: string;
  title: string | null;
  repo: Repo | null;
  stage: string | null;
  /** The upstream tracker the blocker's tree came from, such as `jira`. */
  source: string | null;
  /** Merged or completed, and the link waits for the release that carries it. */
  awaiting_release: boolean;
}

export interface BlockedRow {
  id: string;
  title: string;
  repo: Repo | null;
  source: string | null;
  waits_on: Blocker[];
}

/** The open items a link holds back, each with what holds it and where that lives. */
export function blocked(fold: Fold): BlockedRow[] {
  return JSON.parse(fold.blockedJson()) as BlockedRow[];
}

/** A project: a source and its repository (or an ADO `org/project`), and the key it compares by. */
export interface Project extends Repo {
  key: string;
}

export interface ProjectCount {
  /** Null for the open items with no target, which only the global view lists, as Unassigned. */
  project: Project | null;
  open: number;
  /** Open items per stage, as `[stage, count]`. */
  stages: [string, number][];
}

/** Each project with its open items, in key order, Unassigned last when it has any. */
export function projects(fold: Fold): ProjectCount[] {
  return JSON.parse(fold.projectsJson()) as ProjectCount[];
}

/** One blocker as the row it holds shows it. `where` and `release` are empty when there is nothing to say. */
export interface BlockerLine {
  id: string;
  title: string | null;
  /** Where the blocker lives, when that differs from the row: `github:GetFelix/felix-gateway`, or a source such as `jira`. */
  where: string;
  /** True when the blocker is merged and only its release is awaited. */
  release: boolean;
}

/**
 * Each blocker of a row: its repo when that differs from the row's repo, else its
 * source when the blocker has no repo and the row's source is another.
 */
export function blockerLines(row: BlockedRow): BlockerLine[] {
  const own = row.repo;
  return row.waits_on.map((b) => {
    const where = b.repo
      ? own && b.repo.source === own.source && b.repo.repo === own.repo
        ? ''
        : `${b.repo.source}:${b.repo.repo}`
      : b.source && b.source !== row.source
        ? b.source
        : '';
    return { id: b.id, title: b.title, where, release: b.awaiting_release };
  });
}

/** What follows a blocker's id: `(github:GetFelix/felix-gateway)`, `(jira) release`, or nothing. */
export function blockerNote(b: BlockerLine): string {
  return [b.where && `(${b.where})`, b.release && 'release'].filter(Boolean).join(' ');
}

/** A blocker on one line: `gw (github:GetFelix/felix-gateway)`, `j1 (jira)`, `p1 release`. */
export function blockerText(b: BlockerLine): string {
  const note = blockerNote(b);
  return note ? `${b.id} ${note}` : b.id;
}

/** What a row waits on, as the list shows it after "waits on". */
export function waitsOn(row: BlockedRow): string {
  return blockerLines(row).map(blockerText).join(', ');
}

/** What the review limit counts: In review plus the fixes agents hold, from the same fold as `items`. */
export interface ReviewLoad {
  load: number;
  inReview: number;
}

/** A followed repo's default branch, from the fold's `mains_json()`. */
export interface MainRow {
  source: string;
  repo: string;
  state: 'green' | 'red';
  head: string;
  check?: string;
  url?: string;
  /** Roots merged since the branch was last green; `while_red` marks one merged while it was red. */
  merged?: { item: string; pr: string; at: number; while_red?: boolean }[];
  /** The `fix_main` item the red opened. */
  fix?: string;
}

export function mains(fold: Pick<Fold, 'mainsJson'>): MainRow[] {
  return JSON.parse(fold.mainsJson()) as MainRow[];
}

/** The header line for red default branches, or null while every one is green. */
export function mainLine(rows: readonly MainRow[]): string | null {
  const red = rows.filter((m) => m.state === 'red');
  if (red.length === 0) return null;
  return red
    .map((m) => {
      const late = (m.merged ?? []).filter((x) => x.while_red).length;
      const merged = late === 0 ? '' : `, ${late} merged since`;
      return `main red on ${m.repo}${m.check ? ` (${m.check})` : ''}${merged}`;
    })
    .join('; ');
}

export function reviewLoad(fold: Pick<Fold, 'reviewLoadJson'>): ReviewLoad {
  const r = JSON.parse(fold.reviewLoadJson()) as { load: number; in_review: number };
  return { load: r.load, inReview: r.in_review };
}

/** One upstream source in the header chip: its open roots and the roots it brought in the last day. */
export interface SourceCount {
  source: string;
  open: number;
  arrived: number;
  /**
   * What the gateway reports of the source's polling. Absent while it reports none: the log
   * records when a root arrived, not when a poll last succeeded, so nothing is inferred.
   */
  sync?: SourceSync;
}

/** A source's last good poll and how far behind upstream its records ran, in the tracker's clock. */
export interface SourceSync {
  /** When the last poll succeeded, or null when none has. */
  last_ms: number | null;
  /** How often it polls, when known. */
  poll_ms?: number | null;
  /** How long ago upstream stamped the change it recorded last. */
  lag_ms?: number | null;
}

export interface Sources {
  sources: SourceCount[];
  /** Repositories a source cannot read, with the HTTP status it got. */
  stalled: { source: string; repo: string; status: number }[];
}

export function sources(fold: Pick<Fold, 'sourcesJson'>, nowMs: number): Sources {
  const r = JSON.parse(fold.sourcesJson(nowMs)) as Sources;
  return { sources: r.sources ?? [], stalled: r.stalled ?? [] };
}

/** The header chip: `Sources: 3 new today`, with the stalled repositories counted when there are any. Null with no source yet. */
export function sourcesChip(s: Sources): string | null {
  if (!s.sources.length && !s.stalled.length) return null;
  const arrived = s.sources.reduce((n, x) => n + x.arrived, 0);
  const stalled = s.stalled.length ? `, ${s.stalled.length} cannot be read` : '';
  return `Sources: ${arrived} new today${stalled}`;
}

/** One line per source for the chip's list: `github: 12 open, 3 new in the last day`, then each stalled repository. */
export function sourceLines(s: Sources): string[] {
  return [
    ...s.sources.map((x) => `${x.source}: ${x.open} open, ${x.arrived} new in the last day`),
    ...s.stalled.map((x) => `${x.source} cannot read ${x.repo} (HTTP ${x.status})`),
  ];
}
