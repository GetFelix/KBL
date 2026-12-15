// Starting a project's agents from the page (docs/design/kbl-builds-kbl.md, step 10). The tracker
// lists each supervisor that polled it or was asked, with its project binding, its pool and its
// latest request (`GET /v1/work/pools`). The page records a request naming a supervisor and a
// count; the supervisor applies it with its own pool and answers. No command leaves the browser.
// Pure: tested in test/pools.test.ts.

export interface PoolAck {
  applied: boolean;
  reason: string | null;
  live: number;
  at_ms: number;
}

export interface PoolRequest {
  request: string;
  count: number;
  by: string;
  at_ms: number;
  ack: PoolAck | null;
}

export interface PoolRow {
  supervisor: string;
  /** `github:getfelix/kbl`, lowercased like the page's project keys; null for an unbound supervisor. */
  project: string | null;
  /** The repo as the binding spells it, for display. */
  repo: string | null;
  online: boolean;
  seen_ms: number | null;
  live: number;
  target: number | null;
  paused: string | null;
  busy: number;
  request: PoolRequest | null;
}

const num = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null);
const str = (v: unknown): string | null => (typeof v === 'string' ? v : null);

function parseRequest(v: unknown): PoolRequest | null {
  if (!v || typeof v !== 'object') return null;
  const r = v as Record<string, unknown>;
  const request = str(r.request);
  const count = num(r.count);
  if (request === null || count === null) return null;
  const a = r.ack && typeof r.ack === 'object' ? (r.ack as Record<string, unknown>) : null;
  return {
    request,
    count,
    by: str(r.by) ?? '',
    at_ms: num(r.at_ms) ?? 0,
    ack: a && typeof a.applied === 'boolean' ? { applied: a.applied, reason: str(a.reason), live: num(a.live) ?? 0, at_ms: num(a.at_ms) ?? 0 } : null,
  };
}

/** The tracker's `GET /v1/work/pools` answer, or null for a shape this page does not read. */
export function parsePools(body: unknown): PoolRow[] | null {
  const list = (body as { supervisors?: unknown } | null)?.supervisors;
  if (!Array.isArray(list)) return null;
  const rows: PoolRow[] = [];
  for (const v of list) {
    if (!v || typeof v !== 'object') continue;
    const r = v as Record<string, unknown>;
    const supervisor = str(r.supervisor);
    if (supervisor === null) continue;
    const p = r.project && typeof r.project === 'object' ? (r.project as Record<string, unknown>) : null;
    const source = str(p?.source);
    const repo = str(p?.repo);
    rows.push({
      supervisor,
      project: source && repo ? `${source}:${repo}`.toLowerCase() : null,
      repo,
      online: r.online === true,
      seen_ms: num(r.seen_ms),
      live: num(r.live) ?? 0,
      target: num(r.target),
      paused: str(r.paused),
      busy: num(r.busy) ?? 0,
      request: parseRequest(r.request),
    });
  }
  return rows;
}

/** The supervisors serving `project`, or every one with no project. A pool is never picked for another project. */
export function poolsFor(rows: readonly PoolRow[], project: string | null | undefined): PoolRow[] {
  return project ? rows.filter((r) => r.project === project) : [...rows];
}

export type PoolTone = 'ok' | 'wait' | 'warn' | 'off';

export interface PoolStatus {
  /** Requested, Acknowledged, Running, Waiting for work, Supervisor offline, Refused, Paused, Stopped. */
  label: string;
  tone: PoolTone;
  /** What the label rests on, in a sentence. */
  detail: string;
}

/** How long after its answer a request still reads Acknowledged, before the counts take over. */
export const ACK_SHOWN_MS = 15_000;

const workers = (n: number) => `${n} ${n === 1 ? 'worker' : 'workers'}`;

/**
 * Where a supervisor's pool stands, most pressing first: offline, a request not yet answered or
 * refused, a pause, then the counts. A target with fewer live workers is Waiting for work, not
 * running: the pool starts a worker only for ready work its filter matches.
 */
export function poolStatus(r: PoolRow, now: number): PoolStatus {
  const req = r.request;
  if (!r.online) {
    const asked = req && !req.ack ? ` Your request for ${workers(req.count)} waits for it.` : '';
    return {
      label: 'Supervisor offline',
      tone: 'off',
      detail: r.seen_ms === null
        ? `${r.supervisor} has not checked in since the tracker started.${asked} Start it with kbl-mcp and its supervise config.`
        : `${r.supervisor} has not checked in for over a minute.${asked} Check that its kbl-mcp is running.`,
    };
  }
  if (req && !req.ack) {
    return { label: 'Requested', tone: 'wait', detail: req.count === 0 ? 'Asked to stop its pool; waiting for the supervisor to answer.' : `Asked for ${workers(req.count)}; waiting for the supervisor to answer.` };
  }
  if (req?.ack && !req.ack.applied) {
    return { label: 'Refused', tone: 'warn', detail: `The supervisor refused the request: ${req.ack.reason ?? 'no reason given'}.` };
  }
  if (r.paused) return { label: 'Paused', tone: 'warn', detail: `The pool is paused: ${r.paused}. A new request starts it again.` };
  const target = r.target ?? 0;
  const counts = `${r.live}/${target} live, ${r.busy} busy`;
  if (req?.ack && now - req.ack.at_ms < ACK_SHOWN_MS) {
    return { label: 'Acknowledged', tone: 'ok', detail: req.count === 0 ? 'The supervisor stopped its pool.' : `The supervisor applied the request for ${workers(req.count)} (${counts}).` };
  }
  if (target === 0 && r.live === 0) return { label: 'Stopped', tone: 'off', detail: 'No pool is running for this supervisor.' };
  if (r.live < target && r.busy === 0) {
    return { label: `Waiting for work (${r.live}/${target} live)`, tone: 'wait', detail: 'The pool starts a worker when ready work matches its project. See Why nothing is moving on Home.' };
  }
  return { label: `Running (${counts})`, tone: 'ok', detail: r.live < target ? `${target - r.live} more start as ready work matches.` : 'The pool keeps itself full while ready work matches.' };
}

/** A request id the tracker accepts as a key: letters, digits and `-`, under 64 characters, new each time. */
export function newRequestId(now: number, random: () => number = Math.random): string {
  const tail = Math.floor(random() * 36 ** 8).toString(36).padStart(8, '0');
  return `pool-${now.toString(36)}-${tail}`;
}

/** The count to ask for, from what the person typed: 0 to 64 workers, or null. */
export function requestCount(text: string): number | null {
  if (!/^\s*\d{1,2}\s*$/.test(text)) return null;
  const n = Number(text.trim());
  return n <= 64 ? n : null;
}

/** Why the tracker refused a request, in words a person can act on. */
export const REFUSED_TEXT: Record<string, string> = {
  unknown_supervisor: 'The tracker has not heard from that supervisor since it started.',
  supervisor_not_bound: 'That supervisor has no project in its config, so the page cannot start it for one.',
  wrong_project: 'That supervisor serves another project.',
  duplicate: 'This request was already recorded; nothing more was started.',
};

/**
 * The project a request names, from the page's project key (`github:getfelix/kbl`): the tracker
 * refuses it unless it is the supervisor's own binding, so a pool is never pointed elsewhere. The
 * key is lowercased; the tracker compares repos without case. Null for no project or `unassigned`.
 */
export function poolProject(key: string | null | undefined): { source: string; repo: string } | null {
  const at = key ? key.indexOf(':') : -1;
  if (!key || at <= 0 || at === key.length - 1) return null;
  return { source: key.slice(0, at), repo: key.slice(at + 1) };
}
