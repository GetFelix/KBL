// Home: the flow of work through its stages, what waits on the viewer, the agents working
// now, and what holds the most back. Presentation over the fold's rows: every count, age
// and baseline here is one the board or the inbox already shows. Nothing ranks a person or
// an agent, and nothing says how busy an agent is. No DOM here.
import { beat, lead, type Beat } from './card.ts';
import { lightGlyph, lightWord, redReasons, shortCommit, staleText, type FeatureRow, type LightName } from './features.ts';
import { plain } from './plain-text.ts';
import type { ItemRow, MainRow, Sources } from './fold.ts';
import { inboxFor, inboxKind, oldestFirst, type Waiting } from './inbox.ts';
import { nestedIds } from './list.ts';
import { ageTone, duration, slowestStage, stageAge, type AgeTone, type Baseline } from './metrics.ts';
import { stageLabel } from './stages.ts';
import { stateOf, type WorkerRow } from './workers.ts';
import { assigneePerson } from './writes.ts';

/** The stages work moves through, left to right, then the two where it waits on someone. */
export const FLOW = ['triage', 'proposed', 'ready', 'held', 'in_review'] as const;
export const WAITS = ['needs_you', 'blocked'] as const;

/** One stage of the flow strip. */
export interface Segment {
  stage: string;
  label: string;
  /** What All work filtered to the stage shows: its cards, children nested under a root in the same stage not counted. */
  count: number;
  /** How long its oldest item has sat in the stage, or null when it is empty or has no ages. */
  oldest: number | null;
  /** The oldest item against the stage's own p50 and p85. */
  tone: AgeTone;
  base: Baseline | null;
  /** The oldest item's age as a share of the stage's p85, at most 1; null with no history. */
  fill: number | null;
  /** The stage whose oldest item is furthest past its p85, the same one the footer names. */
  binding: boolean;
  /** True for the stages where work waits on a person or on other work. */
  waits: boolean;
}

/** The flow strip, from the same items, baselines and slowest stage as the board and its footer. */
export function flowSegments(items: readonly ItemRow[], now: number, base: ReadonlyMap<string, Baseline>): Segment[] {
  const slow = slowestStage(items, now, base)?.stage ?? null;
  return [...FLOW, ...WAITS].map((stage): Segment => {
    const rows = items.filter((i) => i.stage === stage);
    const ages = rows.map((i) => stageAge(i, now)).filter((x): x is number => x !== null);
    const oldest = ages.length ? Math.max(...ages) : null;
    const b = base.get(stage) ?? null;
    return {
      stage,
      label: stageLabel(stage),
      count: rows.length - nestedIds(rows).size,
      oldest,
      tone: oldest === null ? null : ageTone(oldest, b ?? undefined),
      base: b,
      fill: oldest === null || !b || b.p85 <= 0 ? null : Math.min(1, oldest / b.p85),
      binding: stage === slow,
      waits: (WAITS as readonly string[]).includes(stage),
    };
  });
}

/** How many queue items Home shows before it sends the viewer to Needs you. */
export const QUEUE_TOP = 5;

/** The top of the viewer's queue, oldest first as Needs you orders it, and how many more wait there. */
export function queueTop(items: readonly ItemRow[], viewer: string | null, waiting: ReadonlyMap<string, Waiting>, n = QUEUE_TOP): { top: ItemRow[]; more: number; total: number } {
  const rows = oldestFirst(inboxFor(items, viewer), waiting);
  const top = rows.slice(0, n);
  return { top, more: rows.length - top.length, total: rows.length };
}

const PR_WAITS: Readonly<Record<string, string>> = {
  approved_not_merged: 'approved upstream and not merged',
  ci_green_no_reviewer: 'CI green with no reviewer',
};

/**
 * With nothing waiting on the viewer, what is likely to next: a pull request that waits on a
 * person, then the longest-waiting review, then triage still working out a proposal to accept.
 * Items assigned to another person are theirs. Null when nothing is coming.
 */
export function nextUp(items: readonly ItemRow[], viewer: string | null, now: number): { item: ItemRow; why: string } | null {
  const mine = items.filter((i) => {
    const who = assigneePerson(i);
    return (who === null || who === viewer) && inboxKind(i) === null;
  });
  const age = (i: ItemRow) => stageAge(i, now) ?? 0;
  const oldest = (rows: ItemRow[]) => [...rows].sort((a, b) => age(b) - age(a) || a.id.localeCompare(b.id))[0];
  const review = mine.filter((i) => i.stage === 'in_review');
  for (const waits of Object.keys(PR_WAITS)) {
    const pick = oldest(review.filter((i) => i.pr_waits === waits));
    if (pick) return { item: pick, why: `In review, ${PR_WAITS[waits]}` };
  }
  if (review.length) return { item: oldest(review), why: 'In review, the next to want a reviewer' };
  const triage = mine.filter((i) => i.stage === 'triage');
  if (triage.length) return { item: oldest(triage), why: 'Being triaged, then it asks for a tier' };
  return null;
}

/** What waits on people, for a viewer who is not signed in: no one's queue, the team's. */
export interface WaitSummary {
  /** Items waiting on any person, and the one waiting longest. */
  waiting: number;
  oldest: ItemRow | null;
  inReview: number;
  noReviewer: number;
  unmerged: number;
}

export function waitSummary(items: readonly ItemRow[], waiting: ReadonlyMap<string, Waiting>): WaitSummary {
  const rows = oldestFirst(items.filter((i) => inboxKind(i) !== null), waiting);
  const review = items.filter((i) => i.stage === 'in_review');
  return {
    waiting: rows.length,
    oldest: rows[0] ?? null,
    inReview: review.length,
    noReviewer: review.filter((i) => i.pr_waits === 'ci_green_no_reviewer').length,
    unmerged: review.filter((i) => i.pr_waits === 'approved_not_merged').length,
  };
}

/** One agent on the fleet panel: what it holds and the last sign it is alive. */
export interface FleetLine {
  name: string;
  /** Working holds an item; idle is running with nothing. */
  state: 'working' | 'idle';
  supervisor: string | null;
  hold: { item: string; attempt: number; title: string | null; stage: string | null; active_ms: number | null } | null;
  /** The supervisor's last record that the process runs, or null when none was ever kept. */
  beat: Beat | null;
  /** A supervisor started it, so a person can ask the tracker to stop it. */
  stoppable: boolean;
}

/** How many agents Home lists; the Workers dialog has the rest. */
export const FLEET_TOP = 8;

/**
 * The agents working now: every live worker a supervisor recorded, and every holder of an
 * item no worker accounts for (an agent started by hand). Working first, then by name:
 * the order says nothing about who is better or busier.
 */
export function fleet(rows: readonly WorkerRow[], items: readonly ItemRow[], now: number): FleetLine[] {
  const byId = new Map(items.map((i) => [i.id, i]));
  const live = rows.filter((w) => {
    const st = stateOf(w);
    return st === 'working' || st === 'idle';
  });
  const hold = (item: string, attempt: number) => {
    const i = byId.get(item);
    return { item, attempt, title: i?.title ?? null, stage: i?.stage ?? null, active_ms: i?.active_ms ?? null };
  };
  const lines: FleetLine[] = live.map((w) => ({
    name: w.worker,
    state: w.holds ? 'working' : 'idle',
    supervisor: w.supervisor,
    hold: w.holds ? hold(w.holds.item, w.holds.attempt) : null,
    beat: beat(w.alive_ms, now),
    stoppable: true,
  }));
  // A worker that is over and still giving its hold back is ending, not working.
  const held = new Set(rows.flatMap((w) => (w.holds ? [w.holds.item] : [])));
  for (const i of items) {
    if (!i.holder || !i.held_attempt || held.has(i.id)) continue;
    lines.push({ name: i.holder, state: 'working', supervisor: null, hold: hold(i.id, i.held_attempt), beat: beat(i.holder_alive_ms, now), stoppable: false });
  }
  return lines.sort((a, b) => Number(a.state !== 'working') - Number(b.state !== 'working') || a.name.localeCompare(b.name) || (a.hold?.item ?? '').localeCompare(b.hold?.item ?? ''));
}

/** A hold on this attempt or a later one is listed. */
export const STUCK_ATTEMPT = 3;
/** The stage's own percentile that a held item's time in stage and silence must both pass. */
export const STUCK_QUANTILE = 'p85';
/** How many listed items Home shows before the viewer asks for the rest. */
export const STUCK_TOP = 8;

/** One item on the "Looks stuck" list. It names the item and what was recorded, never an agent. */
export interface StuckLine {
  id: string;
  lead: string;
  title: string;
  stage: string;
  /** Every rule the item meets, in words. */
  why: string[];
}

/**
 * The items worth a look, from recorded fields only: held on attempt `STUCK_ATTEMPT` or later;
 * held with both the time in stage and the time since the last tracker write or heartbeat past
 * the stage's own p85 (a stage with too little history has none); marked stale with the rework
 * not done; or a rework item still open. A quiet holder is not necessarily stuck, so the words
 * say what was recorded. Longest in stage first.
 */
export function stuckItems(items: readonly ItemRow[], now: number, base: ReadonlyMap<string, Baseline>): StuckLine[] {
  const byId = new Map(items.map((i) => [i.id, i]));
  const since = (at: number) => duration(Math.max(0, now - at));
  const out: { age: number; line: StuckLine }[] = [];
  for (const i of items) {
    const age = stageAge(i, now);
    const why: string[] = [];
    const held = i.holder && i.held_attempt ? i.held_attempt : null;
    if (held !== null && held >= STUCK_ATTEMPT) why.push(`attempt ${held}`);
    const limit = base.get(i.stage)?.[STUCK_QUANTILE];
    if (held !== null && i.stage === 'held' && age !== null && limit !== undefined && age > limit) {
      // An older record has no time of a last write, which the fold reads as 0.
      const wrote = i.active_ms || null;
      const beaten = i.holder_alive_ms ?? null;
      const seen = Math.max(wrote ?? 0, beaten ?? 0);
      if (!seen || now - seen > limit) {
        const write = wrote === null ? 'no write recorded' : `no write since ${since(wrote)}`;
        const heartbeat = beaten === null ? '' : `, no heartbeat since ${since(beaten)}`;
        why.push(`held ${duration(age)}, ${write}${heartbeat}; stage ${STUCK_QUANTILE} is ${duration(limit)}`);
      }
    }
    if (i.stale) why.push(staleText({ stale: i.stale }));
    if (i.work === 'rework' && i.stage !== 'done' && i.stage !== 'closed') {
      const of = i.rework_of ? byId.get(i.rework_of) : undefined;
      // A dropped item leaves nothing to redo, as the feature's light counts it.
      if (of?.stage !== 'closed') why.push(`rework of ${of ? lead(of) : (i.rework_of ?? 'a stale item')}, not done`);
    }
    if (why.length) out.push({ age: age ?? -1, line: { id: i.id, lead: lead(i), title: i.title, stage: i.stage, why } });
  }
  return out.sort((a, b) => b.age - a.age || a.line.id.localeCompare(b.line.id)).map((x) => x.line);
}

/** The open items that hold the most back and wait on nothing themselves: the ones to finish first. */
export function rootBlockers(items: readonly ItemRow[], n = 3): ItemRow[] {
  return items
    .filter((i) => i.root_blocker && (i.holds_up ?? 0) > 0 && i.stage !== 'done' && i.stage !== 'closed')
    .sort((a, b) => (b.holds_up ?? 0) - (a.holds_up ?? 0) || a.id.localeCompare(b.id))
    .slice(0, n);
}

/** The default branches that are red: one blocks every merge into its repo. */
export const redMains = (rows: readonly MainRow[] | undefined): MainRow[] => (rows ?? []).filter((m) => m.state === 'red');

/** How often a source is assumed to poll when the gateway does not say: the SLO's "a good poll at least every 5 minutes". */
export const DEFAULT_POLL_MS = 5 * 60_000;
/** A source is stale once its last good poll is older than this many poll intervals. */
export const STALE_POLLS = 3;
/** Ingest lag past which a source is flagged, the same 5 minutes the lag SLO names. */
export const LAG_LIMIT_MS = 5 * 60_000;
/** A token expiring within this long is flagged. */
export const TOKEN_WINDOW_MS = 2 * 60_000;
/** A published spec commit with no copy this long after the publish is flagged: ingest copies it on a poll. */
export const SPEC_WAIT_MS = STALE_POLLS * DEFAULT_POLL_MS;

/** One thing the System strip flags. It names a source, a repository or a token holder's name for the token, never a score. */
export interface SystemFlag {
  kind: 'stale' | 'never' | 'lag' | 'unreadable' | 'token' | 'spec';
  /** The source id, the worker whose token it is, or the feature whose spec it is. */
  subject: string;
  /** Where the flag leads: the Sources or Workers dialog, or the feature's page. */
  to: 'sources' | 'workers' | 'feature';
  /** The whole sentence, so the warning does not rest on colour. */
  text: string;
}

export interface SystemHealth {
  flags: SystemFlag[];
  /** Sources the gateway reported a sync for. Fewer than `total` means freshness is not known for the rest, not that it is fine. */
  reported: number;
  total: number;
  /** The one quiet line when nothing is flagged, or null when there is nothing to say. */
  quiet: string | null;
  /** True only when every source reports a sync and no spec copy is awaited, so the line may carry a check; false is a pending marker. */
  allReported: boolean;
}

/** The spec copies of the open features that have published a commit: the late ones, how many are awaited, and a line saying where the rest stand. */
function specFreshness(features: readonly FeatureRow[], now: number): { flags: SystemFlag[]; waiting: number; line: string | null } {
  const flags: SystemFlag[] = [];
  const fetched: number[] = [];
  let published = 0;
  let waiting = 0;
  for (const f of [...features].sort((a, b) => a.id.localeCompare(b.id))) {
    const spec = f.spec;
    if (f.closed || !spec?.commit) continue;
    published++;
    if (spec.fetched_ms != null) fetched.push(spec.fetched_ms);
    if (spec.copied !== false) continue;
    waiting++;
    const age = spec.published_ms ? Math.max(0, now - spec.published_ms) : null;
    if (age === null || age <= SPEC_WAIT_MS) continue;
    const last = spec.fetched_ms == null ? 'its spec has never been fetched' : `its spec was last fetched ${duration(Math.max(0, now - spec.fetched_ms))} ago`;
    flags.push({ kind: 'spec', subject: f.id, to: 'feature', text: `${plain(f.title ?? f.id)}: commit ${shortCommit(spec.commit)} was published ${duration(age)} ago and is not fetched; ${last}` });
  }
  if (!published) return { flags, waiting, line: null };
  const parts = [`${published - waiting} of ${published} published ${published === 1 ? 'spec' : 'specs'} fetched`];
  if (fetched.length) parts.push(`${fetched.length === 1 ? 'last fetch' : 'oldest last fetch'} ${duration(Math.max(0, now - Math.min(...fetched)))} ago`);
  return { flags, waiting, line: `${parts.join(', ')}.` };
}

/**
 * Where each source and agent token stand, from recorded timestamps only. A source is stale when
 * its last good poll is older than `STALE_POLLS` of its own interval, never-synced when it reports
 * none, lagging past `LAG_LIMIT_MS`; a repository it cannot read is flagged as the fold records it.
 * A source or token with no report from the gateway is left out rather than guessed at. An open feature's
 * spec is flagged when its newest published commit is still not fetched `SPEC_WAIT_MS` after the publish.
 * A fetched commit never goes stale: a commit names one file's bytes.
 */
export function systemHealth(src: Sources, workers: readonly WorkerRow[], now: number, features: readonly FeatureRow[] = []): SystemHealth {
  const flags: SystemFlag[] = [];
  let reported = 0;
  let lagChecked = 0;
  for (const s of src.sources) {
    const sync = s.sync;
    if (!sync) continue;
    reported++;
    if (sync.lag_ms != null) lagChecked++;
    if (sync.last_ms === null) {
      flags.push({ kind: 'never', subject: s.source, to: 'sources', text: `${s.source} has not synced yet` });
      continue;
    }
    const age = Math.max(0, now - sync.last_ms);
    const poll = sync.poll_ms && sync.poll_ms > 0 ? sync.poll_ms : DEFAULT_POLL_MS;
    if (age > STALE_POLLS * poll) flags.push({ kind: 'stale', subject: s.source, to: 'sources', text: `${s.source} last synced ${duration(age)} ago, over ${STALE_POLLS} polls of ${duration(poll)}` });
    if (sync.lag_ms != null && sync.lag_ms > LAG_LIMIT_MS) flags.push({ kind: 'lag', subject: s.source, to: 'sources', text: `${s.source} is ${duration(sync.lag_ms)} behind upstream` });
  }
  for (const x of src.stalled) flags.push({ kind: 'unreadable', subject: x.source, to: 'sources', text: `${x.source} cannot read ${x.repo} (HTTP ${x.status})` });
  for (const w of workers) {
    if (w.stopped_ms !== null || w.finished || w.token_expires_ms == null) continue;
    const left = w.token_expires_ms - now;
    if (left > TOKEN_WINDOW_MS) continue;
    flags.push({ kind: 'token', subject: w.worker, to: 'workers', text: left <= 0 ? `The token of ${w.worker} has expired` : `The token of ${w.worker} expires in ${duration(left)}` });
  }
  const specs = specFreshness(features, now);
  flags.push(...specs.flags);
  const total = src.sources.length;
  let quiet: string | null = null;
  if (!flags.length && total) {
    if (reported === total) quiet = lagChecked === total ? 'All sources synced' : 'All sources report a sync time. Lag is not reported for every source.';
    else if (reported === 0) quiet = `${total} ${total === 1 ? 'source' : 'sources'}, no sync reported yet`;
    else quiet = `${reported} of ${total} sources report sync times.`;
  }
  if (!flags.length && specs.line) quiet = quiet ? `${quiet.replace(/\.$/, '')}. ${specs.line}` : specs.line;
  const allReported = reported === total && specs.waiting === 0 && (total > 0 || specs.line !== null);
  return { flags, reported, total, quiet, allReported };
}

/** One open item on the aging chart: how long it has sat in its stage, from the recorded stage entry. */
export interface AgePoint {
  id: string;
  /** The upstream ref or KBL id the board shows. */
  lead: string;
  title: string;
  stage: string;
  age: number;
  tone: AgeTone;
}

/** One column of the aging chart. `base` is null for a stage with too little history, which then draws no p50 or p85 line. */
export interface AgingStage {
  stage: string;
  label: string;
  base: Baseline | null;
  /** Oldest first. */
  points: AgePoint[];
}

/** The open items by stage with their ages, in the flow strip's stages and counted the way it counts them. */
export function agingPoints(items: readonly ItemRow[], now: number, base: ReadonlyMap<string, Baseline>): AgingStage[] {
  return [...FLOW, ...WAITS].map((stage): AgingStage => {
    const rows = items.filter((i) => i.stage === stage);
    const nested = nestedIds(rows);
    const b = base.get(stage) ?? null;
    const points: AgePoint[] = [];
    for (const i of rows) {
      const age = stageAge(i, now);
      if (age === null || nested.has(i.id)) continue;
      points.push({ id: i.id, lead: lead(i), title: i.title, stage, age, tone: ageTone(age, b ?? undefined) });
    }
    points.sort((x, y) => y.age - x.age || x.id.localeCompare(y.id));
    return { stage, label: stageLabel(stage), base: b, points };
  });
}

/** How many dots the aging chart draws; the rest stay in the stage's own list. */
export const AGING_DOTS = 300;

/** The `n` oldest points over all stages, and how many were left out. Each stage keeps its own order. */
export function capAging(stages: readonly AgingStage[], n = AGING_DOTS): { stages: AgingStage[]; hidden: number } {
  const all = stages.flatMap((g) => g.points).sort((x, y) => y.age - x.age || x.id.localeCompare(y.id));
  if (all.length <= n) return { stages: [...stages], hidden: 0 };
  const keep = new Set(all.slice(0, n).map((p) => p.id));
  return { stages: stages.map((g) => ({ ...g, points: g.points.filter((p) => keep.has(p.id)) })), hidden: all.length - n };
}

/** The aging chart in words: the oldest item, then how many sit past their stage's p85. */
export function agingText(stages: readonly AgingStage[], hidden = 0): string {
  const all = stages.flatMap((g) => g.points);
  if (!all.length) return 'Aging work in progress: no open item has a recorded stage entry.';
  const oldest = all.reduce((a, b) => (b.age > a.age ? b : a));
  const late = all.filter((p) => p.tone === 'p85').length;
  const stale = all.filter((p) => p.tone === 'p50').length;
  const part = hidden ? ` The ${hidden} youngest are not drawn.` : '';
  return `Aging work in progress: ${all.length + hidden} open items. Oldest is ${oldest.lead} in ${stageLabel(oldest.stage)} for ${duration(oldest.age)}. ${late} past their stage's p85, ${stale} more past its p50.${part}`;
}

/** Open items in each stage at the end of one day. */
export interface FlowDay {
  end_ms: number;
  counts: Record<string, number>;
  /** The open items that day: the sum of the counts. */
  total: number;
}

export interface CumulativeFlow {
  days: FlowDay[];
  /** The log kept too few stage times to cover every day, so the earliest may undercount. */
  partial: boolean;
}

/** The stages a cumulative flow stacks, bottom first: furthest along at the bottom. */
export const FLOW_BANDS = ['in_review', 'held', 'ready', 'blocked', 'needs_you', 'triage', 'proposed'] as const;

/**
 * Open items per stage at the end of each of the last `days` days, from the fold's recorded
 * stage stays. Counts are what the log says, with no smoothing; null when the fold cannot say.
 */
export function cumulativeFlow(fold: { flowJson(nowMs: number, days: number): string }, nowMs: number, days = 14): CumulativeFlow | null {
  try {
    const r = JSON.parse(fold.flowJson(nowMs, days)) as { partial?: boolean; per_day?: { end_ms: number; counts: Record<string, number> }[] };
    if (!Array.isArray(r.per_day)) return null;
    return {
      partial: r.partial === true,
      days: r.per_day.map((d) => ({ end_ms: d.end_ms, counts: d.counts, total: FLOW_BANDS.reduce((n, st) => n + (d.counts[st] ?? 0), 0) })),
    };
  } catch {
    return null;
  }
}

/** The cumulative flow in words: the open total then and now, and the stage that moved most. */
export function flowText(f: CumulativeFlow | null): string {
  if (!f || !f.days.length) return 'Cumulative flow: no history yet.';
  const first = f.days[0]!;
  const last = f.days[f.days.length - 1]!;
  const delta = last.total - first.total;
  const trend = delta === 0 ? 'unchanged' : `${delta > 0 ? 'up' : 'down'} ${Math.abs(delta)}`;
  let top: { stage: string; by: number } | null = null;
  for (const st of FLOW_BANDS) {
    const by = (last.counts[st] ?? 0) - (first.counts[st] ?? 0);
    if (by !== 0 && (!top || Math.abs(by) > Math.abs(top.by))) top = { stage: st, by };
  }
  const moved = top ? ` ${stageLabel(top.stage)} moved most, ${top.by > 0 ? 'up' : 'down'} ${Math.abs(top.by)}.` : '';
  return `Open items at 24 h steps over the last ${f.days.length} days: ${first.total} at the start, ${last.total} now, ${trend}.${moved}${f.partial ? ' The earliest days may undercount.' : ''}`;
}

/** The step sizes a duration axis may use, in ms: whole seconds, minutes, hours and days. */
const DURATION_STEPS = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 10_800, 21_600, 43_200, 86_400, 172_800, 604_800, 1_209_600, 2_592_000, 7_776_000, 15_552_000, 31_536_000, 63_072_000, 157_680_000, 315_360_000, 630_720_000, 1_576_800_000].map((s) => s * 1000);

/** Round tick values from 0 up to the first one at or above `max`, at most `limit` steps. */
function niceTicks(max: number, steps: readonly number[], limit: number): number[] {
  const want = Math.max(max, 1);
  const step = steps.find((s) => Math.ceil(want / s) <= limit) ?? steps[steps.length - 1]!;
  const ticks: number[] = [];
  for (let t = 0; t < want + step; t += step) {
    ticks.push(t);
    if (t >= want) break;
  }
  return ticks;
}

/** Ticks for a duration axis (ms): 0, 30s, 1m, 2h and so on, never 36s. The last tick is the axis top. */
export const durationTicks = (maxMs: number, limit = 4): number[] => niceTicks(maxMs, DURATION_STEPS, limit);

/** Ticks for a count axis: 0, 5, 10 and so on. */
export const countTicks = (max: number, limit = 4): number[] => niceTicks(max, [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000], limit);

/** A tick's label in its own whole unit: 30s, 5m, 2h, 7d, 90d, 3y (a year is 365 days). */
export function tickLabel(ms: number): string {
  if (ms === 0) return '0';
  for (const [unit, size] of [['y', 31_536_000_000], ['d', 86_400_000], ['h', 3_600_000], ['m', 60_000]] as const) if (ms % size === 0) return `${ms / size}${unit}`;
  return `${Math.round(ms / 1000)}s`;
}

/**
 * Horizontal offsets that stack dots without overlap: each dot, in order, takes the nearest free
 * slot (0, +1, -1, +2, ...) among those within `slots` of the middle. `ys` are the dots' heights in px.
 */
export function swarm(ys: readonly number[], diameter: number, slots: number): number[] {
  const placed: { x: number; y: number }[] = [];
  return ys.map((y) => {
    let pick = 0;
    for (let k = 0; k <= 2 * slots; k++) {
      const x = k === 0 ? 0 : (k % 2 ? 1 : -1) * Math.ceil(k / 2);
      if (Math.abs(x) > slots) break;
      pick = x;
      if (!placed.some((q) => Math.hypot((q.x - x) * diameter, q.y - y) < diameter)) break;
    }
    placed.push({ x: pick, y });
    return pick;
  });
}

/** Days with data needed before the cumulative flow draws a plot; fewer is a short note instead. */
export const FLOW_MIN_DAYS = 3;

/**
 * The cumulative flow from its first day with open items. `plot` is false while fewer than
 * `FLOW_MIN_DAYS` days have data, so a day or two does not stretch over fourteen empty slots.
 */
export function flowWindow(f: CumulativeFlow | null): { flow: CumulativeFlow | null; plot: boolean } {
  if (!f) return { flow: null, plot: false };
  const first = f.days.findIndex((d) => d.total > 0);
  if (first < 0) return { flow: { ...f, days: [] }, plot: false };
  const days = f.days.slice(first);
  return { flow: { ...f, days }, plot: days.length >= FLOW_MIN_DAYS };
}

/** One feature on Home that needs the viewer and is red, with every recorded reason. */
export interface FeatureLine {
  id: string;
  title: string;
  light: LightName;
  word: string;
  glyph: string;
  /** Counts the fold recorded: open proposals, open questions, decisions not in the spec, unfinished items, spent budget. */
  reasons: string[];
}

/** The viewer's features: the red ones in full, and how many others are open and not red. */
export interface FeatureLights {
  red: FeatureLine[];
  /** The viewer's open features that are not red. */
  calm: number;
}

/** Whether `viewer` is tied to the feature: its owner, assigned unfinished work under it (both in the log), or in `tied`, the ids the tracker says they may decide. */
export const needsPerson = (f: FeatureRow, viewer: string, tied: ReadonlySet<string> = new Set()): boolean => f.owner === viewer || (f.holders ?? []).includes(viewer) || tied.has(f.id);

/**
 * The features that need `viewer`, from the fold's own rows. The light is the fold's; nothing here
 * recomputes it. Red ones are listed by title, the rest collapse into a count. A closed feature is not active.
 */
export function featureLights(rows: readonly FeatureRow[], viewer: string, tied: ReadonlySet<string> = new Set()): FeatureLights {
  const mine = rows.filter((f) => !f.closed && f.light.light !== 'closed' && needsPerson(f, viewer, tied));
  const red = mine
    .filter((f) => f.light.light === 'red')
    .map((f): FeatureLine => {
      const reasons = redReasons(f.light);
      if (f.light.not_done.length) reasons.push(`${f.light.not_done.length} of ${f.light.items} items not done`);
      return { id: f.id, title: plain(f.title ?? f.id), light: f.light.light, word: lightWord('red'), glyph: lightGlyph('red'), reasons };
    })
    .sort((a, b) => a.title.localeCompare(b.title) || a.id.localeCompare(b.id));
  return { red, calm: mine.length - red.length };
}

/**
 * What to say when a light moved since `before` (feature id to light), for the viewer's own features only.
 * A feature seen for the first time is not a change.
 */
export function lightChanges(before: ReadonlyMap<string, LightName>, rows: readonly FeatureRow[], viewer: string, tied: ReadonlySet<string> = new Set()): string[] {
  const out: string[] = [];
  for (const f of rows) {
    if (f.closed || !needsPerson(f, viewer, tied)) continue;
    const was = before.get(f.id);
    if (was !== undefined && was !== f.light.light) out.push(`${plain(f.title ?? f.id)} is now ${lightWord(f.light.light).toLowerCase()}`);
  }
  return out;
}

/** The light of each of the viewer's open features, to compare the next render against. */
export function lightMap(rows: readonly FeatureRow[], viewer: string, tied: ReadonlySet<string> = new Set()): Map<string, LightName> {
  return new Map(rows.filter((f) => !f.closed && needsPerson(f, viewer, tied)).map((f) => [f.id, f.light.light]));
}

/** The ids the tracker named for `viewer`: kept only when they were asked for that same person. */
export const tiedFor = (asked: { viewer: string; ids: ReadonlySet<string> } | null, viewer: string): ReadonlySet<string> => (asked?.viewer === viewer ? asked.ids : new Set());
