// Flow, rework, cost and supervision numbers for the Metrics dialog. The fold computes them
// from accepted records (see docs/metrics.md); this file only checks the shape and words the
// figures. A team figure: nothing here names an agent, a model's user or a person. No DOM here.
import { lead } from './card.ts';
import type { Fold, ItemRow } from './fold.ts';
import { dollars } from './spend.ts';

export interface StageTime {
  stage: string;
  n: number;
  p50_ms: number | null;
  p85_ms: number | null;
}

export interface MetricsReport {
  days: number;
  /** The log kept too few stage times to cover the whole window. */
  partial: boolean;
  /** The browser clock was behind the newest record, so the window ends at that record. */
  clock_behind: boolean;
  stages: StageTime[];
  throughput: { done: number; per_day: number[]; per_week: number[] };
  rework: { done: number; redos: number; reopened: number; failed_attempts: number; redos_per_done: number | null; reopened_per_done: number | null; failed_attempts_per_done: number | null };
  cost: { done: number; total_micros: number; per_done_micros: number | null; unattributed_micros: number; by_model: { model: string; cost_micros: number; per_done_micros: number | null; unpriced: boolean }[] };
  supervision: { done: number; touched: number; touches: number; touches_per_done: number | null; touched_share_permille: number | null; wait_on_person: { n: number; p50_ms: number | null; p85_ms: number | null } };
}

export function metrics(fold: Pick<Fold, 'metricsJson'>, nowMs: number, days: number): MetricsReport | null {
  try {
    const r = JSON.parse(fold.metricsJson(nowMs, days)) as MetricsReport;
    return Array.isArray(r.stages) && Array.isArray(r.throughput?.per_day) ? r : null;
  } catch {
    return null;
  }
}

const STAGE_NAMES: Record<string, string> = {
  proposed: 'Proposed',
  triage: 'Triage',
  needs_you: 'Needs you',
  blocked: 'Blocked',
  ready: 'Ready',
  held: 'Held by an agent',
  in_review: 'In review',
};

/** A span as its two largest units: `45s`, `12m`, `3h 20m`, `2d 4h`. Null is no figure. */
export function duration(ms: number | null): string {
  if (ms === null) return '—';
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s}s`;
  const m = Math.round(s / 60);
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  if (h < 24) return m % 60 ? `${h}h ${m % 60}m` : `${h}h`;
  const d = Math.floor(h / 24);
  return h % 24 ? `${d}d ${h % 24}h` : `${d}d`;
}

/** A per-item average with one decimal, or a dash with nothing done. */
export function perItem(x: number | null): string {
  return x === null ? '—' : (Math.round(x * 10) / 10).toLocaleString('en-US', { minimumFractionDigits: 1, maximumFractionDigits: 1 });
}

export function money(micros: number | null): string {
  return micros === null ? '—' : dollars(micros);
}

export interface Row {
  label: string;
  cells: string[];
}

export interface MetricsText {
  window: string;
  /** Said when nothing finished in the window, so every table is empty. */
  empty: string | null;
  partial: string | null;
  clockBehind: string | null;
  stages: Row[];
  throughput: { summary: string; weeks: Row[]; perDay: number[]; dayLabel: string };
  rework: Row[];
  cost: { summary: string; rows: Row[]; note: string | null };
  supervision: Row[];
}

const plural = (n: number, one: string, many: string) => `${n.toLocaleString('en-US')} ${n === 1 ? one : many}`;

export function metricsText(r: MetricsReport): MetricsText {
  const window = r.days === 1 ? 'the last day' : `the last ${r.days} days`;
  const done = r.throughput.done;
  const weeks = r.throughput.per_week;
  const peak = Math.max(0, ...r.throughput.per_day);
  const unpriced = r.cost.by_model.some((m) => m.unpriced);
  return {
    window,
    empty: done === 0 ? `No items finished in ${window}, so the per-item figures below are empty.` : null,
    partial: r.partial ? 'The log kept too few stage times to reach the start of this window, so the oldest are missing.' : null,
    clockBehind: r.clock_behind ? 'This device\'s clock is behind the newest records, so the window ends at the latest of them. Check the date and time on this device.' : null,
    stages: r.stages.map((s) => ({ label: STAGE_NAMES[s.stage] ?? s.stage, cells: [s.n.toLocaleString('en-US'), duration(s.p50_ms), duration(s.p85_ms)] })),
    throughput: {
      summary: `${plural(done, 'item', 'items')} done in ${window}`,
      weeks: weeks.map((n, i) => ({ label: weeks.length - 1 - i === 0 ? 'Latest 7 days' : `${weeks.length - 1 - i} ${weeks.length - 1 - i === 1 ? 'week' : 'weeks'} earlier`, cells: [n.toLocaleString('en-US')] })),
      perDay: r.throughput.per_day,
      dayLabel: `Items done per day over ${window}, oldest first; the busiest day had ${peak.toLocaleString('en-US')}.`,
    },
    rework: [
      { label: 'Redos', cells: [r.rework.redos.toLocaleString('en-US'), perItem(r.rework.redos_per_done)] },
      { label: 'Reopened', cells: [r.rework.reopened.toLocaleString('en-US'), perItem(r.rework.reopened_per_done)] },
      { label: 'Failed attempts', cells: [r.rework.failed_attempts.toLocaleString('en-US'), perItem(r.rework.failed_attempts_per_done)] },
    ],
    cost: {
      summary: done === 0 ? 'Nothing done to spread a cost over' : `${money(r.cost.per_done_micros)} per done item (${money(r.cost.total_micros)} over ${plural(done, 'item', 'items')})`,
      rows: r.cost.by_model.map((m) => ({ label: m.model, cells: [money(m.cost_micros), money(m.per_done_micros)] })),
      note: [
        r.cost.unattributed_micros > 0 ? `${money(r.cost.unattributed_micros)} was reported with no model, so it is in the total only.` : null,
        unpriced ? 'Some usage has no price yet, so the cost of those models is a floor.' : null,
      ]
        .filter((x) => x !== null)
        .join(' ') || null,
    },
    supervision: [
      { label: 'Items a person touched', cells: [`${r.supervision.touched.toLocaleString('en-US')} of ${r.supervision.done.toLocaleString('en-US')}`, r.supervision.touched_share_permille === null ? '—' : `${Math.floor(r.supervision.touched_share_permille / 10)}%`] },
      { label: 'Records a person wrote', cells: [r.supervision.touches.toLocaleString('en-US'), `${perItem(r.supervision.touches_per_done)} per done item`] },
      { label: 'Waiting on a person, per done item', cells: [`${duration(r.supervision.wait_on_person.p50_ms)} p50`, `${duration(r.supervision.wait_on_person.p85_ms)} p85`] },
    ],
  };
}

/** Finished stays a stage needs before its own p50 and p85 colour an age. */
export const MIN_HISTORY = 5;

/** How many days of finished stays the board's ages are measured against. */
export const BASELINE_DAYS = 30;

/** A stage's own p50 and p85, from enough finished stays to mean something. */
export interface Baseline {
  p50: number;
  p85: number;
}

/** Each stage's p50 and p85, for the stages with at least `MIN_HISTORY` finished stays. */
export function baselines(stages: readonly StageTime[]): Map<string, Baseline> {
  const out = new Map<string, Baseline>();
  for (const s of stages) if (s.n >= MIN_HISTORY && s.p50_ms !== null && s.p85_ms !== null) out.set(s.stage, { p50: s.p50_ms, p85: s.p85_ms });
  return out;
}

/** How an age compares to its stage: past the p85, past the p50, or neither (or no history to say). */
export type AgeTone = 'p85' | 'p50' | null;

export function ageTone(ageMs: number, b: Baseline | undefined): AgeTone {
  if (!b) return null;
  if (ageMs > b.p85) return 'p85';
  return ageMs > b.p50 ? 'p50' : null;
}

/** How long an item has sat in its stage. Done and Closed have no age. */
export function stageAge(i: Pick<ItemRow, 'stage' | 'stage_since_ms'>, now: number): number | null {
  if (i.stage_since_ms == null || !(i.stage in STAGE_NAMES)) return null;
  // The tracker's clock can be ahead of this one.
  return Math.max(0, now - i.stage_since_ms);
}

/** A card's age in its stage, such as `3h in stage, past p85`. The words carry the tone, so it does not rest on colour. */
export function ageText(i: Pick<ItemRow, 'stage' | 'stage_since_ms'>, now: number, b: Baseline | undefined): { text: string; tone: AgeTone } | null {
  const age = stageAge(i, now);
  if (age === null) return null;
  const tone = ageTone(age, b);
  return { text: `${duration(age)} in stage${tone ? `, past p${tone.slice(1)}` : ''}`, tone };
}

/** What a column says under its title: its oldest item and the team's own p50 and p85, or that it has no history yet. */
export function columnStats(stage: string, items: readonly ItemRow[], now: number, b: Baseline | undefined): string | null {
  if (!(stage in STAGE_NAMES)) return null;
  const ages = items.map((i) => stageAge(i, now)).filter((x): x is number => x !== null);
  const oldest = ages.length ? `oldest ${duration(Math.max(...ages))}` : '';
  const team = b ? `p50 ${duration(b.p50)} · p85 ${duration(b.p85)}` : 'no history yet';
  return [oldest, team].filter(Boolean).join(' · ');
}

const plural2 = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** What holds one stage up, in its own terms. */
function cause(stage: string, rows: readonly ItemRow[], all: readonly ItemRow[], paused: boolean): string {
  const n = rows.length;
  switch (stage) {
    case 'in_review': {
      const idle = rows.filter((i) => i.pr_waits === 'ci_green_no_reviewer').length;
      const unmerged = rows.filter((i) => i.pr_waits === 'approved_not_merged').length;
      const parts = [idle ? `${idle} with no reviewer` : '', unmerged ? `${unmerged} approved and not merged` : ''].filter(Boolean);
      return `${plural2(n, 'PR', 'PRs')} waiting${parts.length ? `, ${parts.join(', ')}` : ''}`;
    }
    case 'needs_you':
      return `${plural2(n, 'item waits', 'items wait')} on a person`;
    case 'blocked': {
      const top = all.filter((i) => i.root_blocker).sort((a, b) => (b.holds_up ?? 0) - (a.holds_up ?? 0) || a.id.localeCompare(b.id))[0];
      return `${plural2(n, 'item', 'items')} held back${top ? `, ${lead(top)} holds up ${top.holds_up}` : ''}`;
    }
    case 'ready':
      return `${plural2(n, 'item waits', 'items wait')} for an agent${paused ? ', and review is full so agents are paused' : ''}`;
    case 'held':
      return `${plural2(n, 'item', 'items')} with agents`;
    default:
      return `${plural2(n, 'item', 'items')} not accepted yet`;
  }
}

/** The stage whose oldest item is furthest past that stage's own p85, or null when none is past it. */
export function slowestStage(items: readonly ItemRow[], now: number, base: ReadonlyMap<string, Baseline>): { stage: string; over: number; oldest: number; p85: number } | null {
  let worst: { stage: string; over: number; oldest: number; p85: number } | null = null;
  for (const [stage, b] of base) {
    const ages = items.filter((i) => i.stage === stage).map((i) => stageAge(i, now)).filter((x): x is number => x !== null);
    if (!ages.length || b.p85 <= 0) continue;
    const oldest = Math.max(...ages);
    const over = oldest / b.p85;
    if (over > 1 && (!worst || over > worst.over)) worst = { stage, over, oldest, p85: b.p85 };
  }
  return worst;
}

/**
 * The footer's sentence: the slowest stage (see `slowestStage`) and why it is slow.
 * It names stages and items, never an agent or a person.
 */
export function bindingStage(items: readonly ItemRow[], now: number, base: ReadonlyMap<string, Baseline>, paused = false): string {
  if (!base.size) return 'Too little history yet to name the slowest stage.';
  const worst = slowestStage(items, now, base);
  if (!worst) return 'No stage is past its usual time.';
  const rows = items.filter((i) => i.stage === worst.stage);
  return `Slowest to move: ${STAGE_NAMES[worst.stage]}, ${cause(worst.stage, rows, items, paused)}. Oldest ${duration(worst.oldest)}, past the team's p85 of ${duration(worst.p85)}.`;
}
