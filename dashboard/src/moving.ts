// Why nothing is moving (docs/design/kbl-builds-kbl.md, step 9): the chain from source to
// worker, diagnosed in order, so a person fixes an admission problem before starting more
// agents. Pure. Who could take what is the tracker's answer (`/v1/work/eligibility`), never
// worked out here: the page runs no scheduler of its own. A missing signal is named as missing.
import type { ItemRow, Sources } from './fold.ts';
import { encodeView } from './views.ts';
import type { WorkerRow } from './workers.ts';

/** One agent's explanation, as the tracker gives it. */
export interface AgentEligibility {
  agent: string;
  asked_ms: number;
  /** It last asked more than ten minutes ago, so the explanation may be old. */
  stale: boolean;
  project: string | null;
  steps: { constraint: string; left: number }[];
  eligible: number;
  /** The first constraint that leaves it nothing, or null when it could take work. */
  first_unmet: string | null;
}

export interface Eligibility {
  ready: number;
  /** Why claims are paused, while they are. */
  paused: string | null;
  agents: AgentEligibility[];
}

/** Reads the tracker's answer, or null when it is not one. */
export function parseEligibility(body: unknown): Eligibility | null {
  const b = body as { ready?: unknown; paused?: unknown; agents?: unknown } | null;
  if (typeof b?.ready !== 'number' || !Array.isArray(b.agents)) return null;
  const agents = b.agents.filter((a): a is AgentEligibility => typeof a?.agent === 'string' && typeof a.eligible === 'number' && Array.isArray(a.steps));
  return { ready: b.ready, paused: typeof b.paused === 'string' ? b.paused : null, agents };
}

/** The rows of the design's table, in the order they are diagnosed. */
export const CHAIN = ['sync', 'admission', 'ready', 'match', 'start', 'progress'] as const;
export type ChainRow = (typeof CHAIN)[number];

/** Each row's name on Home. */
export const MOVING_NAMES: Readonly<Record<ChainRow, string>> = {
  sync: 'Sync',
  admission: 'Admission',
  ready: 'Ready',
  match: 'Match',
  start: 'Start',
  progress: 'Progress',
};

/** How a row stands: fine, the first problem, after the first problem (not looked at), or not knowable from what the page has. */
export type RowState = 'ok' | 'fail' | 'skipped' | 'unknown';

/** A count that opens its items. */
export interface Count {
  label: string;
  n: number;
  /** The view that lists them, as an address search. */
  search: string;
}

export interface Diagnosis {
  row: ChainRow;
  state: RowState;
  /** What the row says: the explanation and next action when it fails, what is missing when unknown. */
  text: string;
  counts: Count[];
}

/** A hold with no progress for this long, while its worker is alive, is stale. */
export const STALE_PROGRESS_MS = 30 * 60_000;
/** A supervisor that has not vouched for its workers for this long counts as offline. */
export const SUPERVISOR_SILENT_MS = 3 * 60_000;

const CLOSED = new Set(['done', 'closed']);
const stageSearch = (stage: string): string => encodeView('', { view: 'all', layout: 'list', query: '', filters: { stage } });
// The inbox's kind is not part of the address, so admission opens Needs you, where Triage is one click.
const NEEDS_YOU = encodeView('', { view: 'inbox', layout: 'list', query: '', filters: {} });
const BLOCKED = encodeView('', { view: 'blocked', layout: 'list', query: '', filters: {} });
const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** What a constraint name means to a person. */
export const CONSTRAINT_TEXT: Readonly<Record<string, string>> = {
  none_ready: 'nothing is ready',
  blocked: 'every ready item is blocked',
  refused: 'the tracker refused the ready items at this point of the log',
  assigned_elsewhere: 'the ready items are assigned to other agents',
  review_lane: 'the ready items are reviews in lanes it does not take, or of work it did',
  review_full: 'the review limit is reached, so no new fix starts',
  project: 'none of the ready items is in its project',
  repo: 'none of the ready items is in the repository it names',
  kinds: 'none of the ready items is a kind it takes',
  tiers: 'none of the ready items is at a tier it takes',
  capabilities: 'the ready items need capabilities it lacks',
  fit: 'the ready items do not fit the hold it asked for',
  facets: 'none of the ready items matches its type, area or size',
  excluded: 'it excluded the roots of the ready items',
  claims_paused: 'a person paused new claims',
  revoked: 'its token is revoked',
};

export interface Inputs {
  items: readonly ItemRow[];
  sources: Sources;
  workers: readonly WorkerRow[];
  /** The tracker's answer, or null when the page has none (signed out, an older tracker, a failed call). */
  eligibility: Eligibility | null;
  now: number;
}

/**
 * The chain, row by row. The first row that fails is the explanation; the rows after it are
 * `skipped`, because they depend on it. A row the page cannot judge says which signal is missing.
 */
export function diagnose(x: Inputs): Diagnosis[] {
  const rows: Diagnosis[] = [];
  let failed = false;
  const push = (row: ChainRow, state: RowState, text: string, counts: Count[] = []) => {
    rows.push({ row, state: failed && state !== 'unknown' ? 'skipped' : state, text, counts });
    if (state === 'fail' && !failed) failed = true;
  };
  const open = x.items.filter((i) => !CLOSED.has(i.stage));
  const of = (stage: string) => open.filter((i) => i.stage === stage);

  // 1. Sync: an error or a source that never polled, before any claim about the issues.
  const synced = x.sources.sources.filter((s) => s.sync);
  const never = synced.filter((s) => s.sync!.last_ms === null);
  if (x.sources.stalled.length) {
    const s = x.sources.stalled[0];
    push('sync', 'fail', `Sync failed: ${s.source} cannot read ${s.repo} (HTTP ${s.status}). Fix the source's access; until then its issue count is not known, not zero.`);
  } else if (never.length) {
    push('sync', 'fail', `${never.map((s) => s.source).join(', ')} has not completed a sync yet, so its issues are not in yet.`);
  } else if (!x.sources.sources.length) {
    push('sync', 'fail', 'No source has imported anything. Add a source, or check that ingest is running.');
  } else if (!synced.length) {
    push('sync', 'unknown', 'The gateway reports no sync times, so a failed sync cannot be ruled out.');
  } else {
    const ago = (ms: number) => (ms < 2 * 60_000 ? 'just now' : ms < 2 * 3_600_000 ? `${Math.round(ms / 60_000)} min ago` : `${Math.round(ms / 3_600_000)} h ago`);
    push('sync', 'ok', `Last sync: ${synced.map((s) => `${s.source} ${ago(x.now - s.sync!.last_ms!)}`).join(', ')}.`);
  }

  // 2. Admission: imported work that is not queued.
  const waiting = [...of('triage'), ...of('proposed')];
  const queued = open.filter((i) => i.stage !== 'triage' && i.stage !== 'proposed');
  const admission: Count[] = [{ label: 'waiting for admission', n: waiting.length, search: NEEDS_YOU }];
  // The #596 case: imported issues that wait for a person, with nothing for an agent to take.
  if (waiting.length && !queued.length) push('admission', 'fail', `${plural(waiting.length, 'issue')} waiting for your review; ${plural(of('ready').length, 'task')} ready. Accept or reject them in Needs you, or queue triage for them so agents triage them.`, admission);
  else push('admission', 'ok', `${plural(queued.length, 'item')} queued.`, admission);

  // 3. Ready: queued work that nothing can start, by what holds it.
  const ready = of('ready');
  const held = of('held');
  const decision = of('needs_you');
  const blocked = of('blocked');
  const timed = blocked.filter((i) => i.block);
  const readyCounts: Count[] = [
    { label: 'ready', n: ready.length, search: stageSearch('ready') },
    { label: 'waiting on a person', n: decision.length, search: stageSearch('needs_you') },
    { label: 'waiting on a dependency', n: blocked.length - timed.length, search: BLOCKED },
    { label: 'blocked on a time or resource', n: timed.length, search: stageSearch('blocked') },
  ];
  if (queued.length && !ready.length && !held.length && !of('in_review').length) {
    const parts = [decision.length && `${decision.length === 1 ? '1 item waits' : `${decision.length} items wait`} on a person's decision`, blocked.length - timed.length && `${blocked.length - timed.length} on a dependency`, timed.length && `${timed.length} on a time or resource block`].filter(Boolean);
    push('ready', 'fail', `Nothing is ready: ${parts.join(', ') || 'no queued item can start'}. Clear the blocker first; more agents would find nothing.`, readyCounts);
  } else {
    push('ready', 'ok', `${plural(ready.length, 'item')} ready.`, readyCounts);
  }

  // 4. Match: ready work no asking agent may take, by the tracker's own tests.
  const e = x.eligibility;
  const asking = e?.agents.filter((a) => !a.stale) ?? [];
  if (!e) {
    push('match', 'unknown', 'The tracker did not say which agents may take the ready work (sign in, or the tracker is older than this page).');
  } else if (ready.length && asking.length && asking.every((a) => a.eligible === 0)) {
    const why = asking.map((a) => `${a.agent}: ${CONSTRAINT_TEXT[a.first_unmet ?? ''] ?? a.first_unmet ?? 'no reason given'}`);
    push('match', 'fail', `${plural(ready.length, 'item')} ready, but no agent asking for work may take one. ${why.join('; ')}.`);
  } else {
    push('match', 'ok', asking.length ? `${plural(asking.filter((a) => a.eligible > 0).length, 'agent')} may take ready work.` : 'No agent has asked for work recently.');
  }

  // 5. Start: work an agent may take, and no worker holding any.
  const running = x.workers.filter((w) => w.stopped_ms === null && !w.finished);
  const vouched = running.filter((w) => w.alive_ms !== null && x.now - w.alive_ms <= SUPERVISOR_SILENT_MS);
  if (ready.length && !held.length) {
    if (e?.paused) push('start', 'fail', `Claims are paused: ${e.paused}. Take them again when the upgrade is done.`);
    else if (!running.length) push('start', 'fail', 'No worker is running. Start agents for the project, or check its supervisor; its cap and launch failures are not in the log, so `kbl-mcp supervise status` says which.');
    else if (!vouched.length) {
      const last = Math.max(...running.map((w) => w.alive_ms ?? w.started_ms));
      push('start', 'fail', `The supervisor is offline: it last vouched for a worker ${Math.round((x.now - last) / 60_000)} min ago.`);
    } else push('start', 'unknown', `${plural(vouched.length, 'worker')} running and none holds work. Its pool may be at its cap or failing to launch; that is not in the log, so check \`kbl-mcp supervise status\`.`);
  } else {
    push('start', 'ok', `${plural(held.length, 'item')} held by a worker.`, [{ label: 'held', n: held.length, search: stageSearch('held') }]);
  }

  // 6. Progress: a live worker whose hold has gone quiet. A heartbeat alone is not progress.
  const quiet = held.filter((i) => i.active_ms != null && x.now - i.active_ms > STALE_PROGRESS_MS && i.holder_alive_ms != null && x.now - i.holder_alive_ms <= SUPERVISOR_SILENT_MS);
  if (quiet.length) {
    const i = quiet[0];
    push('progress', 'fail', `${i.holder} holds ${i.id}: process alive ${Math.round((x.now - i.holder_alive_ms!) / 60_000)} min ago, last progress ${Math.round((x.now - i.active_ms!) / 60_000)} min ago. Open it to steer or release it.`, [{ label: 'quiet holds', n: quiet.length, search: stageSearch('held') }]);
  } else {
    push('progress', 'ok', held.length ? 'Every held item has recent progress.' : 'Nothing is held.');
  }
  return rows;
}

/** The explanation: the first row that fails, or null when the chain is moving. */
export const firstProblem = (rows: readonly Diagnosis[]): Diagnosis | null => rows.find((r) => r.state === 'fail') ?? null;
