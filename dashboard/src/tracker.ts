// The tracker's REST routes, called with the viewer's own person token or session token. The page only
// talks to the tracker at its own origin (`/v1/...`): it never sends the token to an
// address taken from the link, and needs no CORS on the tracker.
import { parseEligibility, type Eligibility } from './moving.ts';
import { parseBackfill, parseWaiting, type Backfill, type Waiting } from './admission.ts';
import { parsePools, type PoolRow } from './pools.ts';
import { parseTrust, type Trust } from './trust.ts';
import { featureGet, featureOutcome, parseTrackerPage, type TrackerPage } from './features.ts';
import { outcome, route, type Outcome, type Request } from './writes.ts';

export type Fetch = (url: string, init: { method: string; headers: Record<string, string>; body?: string; signal?: AbortSignal }) => Promise<{ status: number; json(): Promise<unknown> }>;

/** How long a request may take before the page gives up on it. */
export const REQUEST_TIMEOUT_MS = 30_000;

const TIMED_OUT = 'timed out';

export interface Me {
  person: string;
  teams: string[];
  /** The review limit each team reported; a team that sent none, or none that applies, is left out. */
  limits: Record<string, number>;
  /** An org admin may connect sources; the tracker refuses anyone else. */
  orgAdmin: boolean;
}

export class Tracker {
  private readonly fetch: Fetch;
  private readonly token: () => string | null;
  private readonly team: string | null;

  private readonly timeoutMs: number;

  /** `token` is a person token, or reads the current session token when the page signed in through the tracker. */
  constructor(fetch: Fetch, token: string | (() => string | null), team: string | null, timeoutMs = REQUEST_TIMEOUT_MS) {
    this.timeoutMs = timeoutMs;
    this.fetch = fetch;
    this.token = typeof token === 'string' ? () => token : token;
    this.team = team;
  }

  private async send(method: string, path: string, body?: unknown): Promise<{ status: number | null; body: unknown; network: string }> {
    // A hung request would hold every later write in the batch, and `pending` would block the item until reload.
    const token = this.token();
    if (token === null) return { status: null, body: null, network: 'Not signed in to the tracker.' };
    const abort = new AbortController();
    const timer = setTimeout(() => abort.abort(), this.timeoutMs);
    try {
      const res = await this.fetch(path, {
        method,
        headers: { authorization: `Bearer ${token}`, ...(body === undefined ? {} : { 'content-type': 'application/json' }) },
        body: body === undefined ? undefined : JSON.stringify(body),
        signal: abort.signal,
      });
      let parsed: unknown = null;
      try {
        parsed = await res.json();
      } catch {
        // A proxy's HTML error page, say; the status still says what happened.
      }
      return { status: res.status, body: parsed, network: '' };
    } catch (e) {
      if (abort.signal.aborted) return { status: null, body: null, network: TIMED_OUT };
      return { status: null, body: null, network: (e as Error).message };
    } finally {
      clearTimeout(timer);
    }
  }

  /** Who the token is, or why the tracker would not say. */
  async me(): Promise<Me | Outcome> {
    const r = await this.send('GET', '/v1/me');
    const o = outcome(r.status, r.body, r.network);
    if (o.status !== 'ok') return o;
    const b = r.body as { person?: unknown; org_admin?: unknown; teams?: { team?: unknown; review_limit?: unknown }[] } | null;
    if (typeof b?.person !== 'string') return { status: 'failed', reason: 'The tracker answered /v1/me without a person.' };
    const teams = Array.isArray(b.teams) ? b.teams.map((t) => t.team).filter((t): t is string => typeof t === 'string') : [];
    const limits: Record<string, number> = {};
    for (const t of Array.isArray(b.teams) ? b.teams : []) {
      if (typeof t.team === 'string' && typeof t.review_limit === 'number' && t.review_limit > 0) limits[t.team] = t.review_limit;
    }
    return { person: b.person, teams, limits, orgAdmin: b.org_admin === true };
  }

  /** Summary marks over the last `days` days, or why the tracker would not say. */
  async summaryTrust(days: number): Promise<Trust | Outcome> {
    const r = await this.send('GET', route(`/v1/work/metrics/summary-trust?days=${days}`, this.team));
    if (r.network === TIMED_OUT) return { status: 'failed', reason: 'No answer from the tracker.' };
    const o = outcome(r.status, r.body, r.network);
    if (o.status !== 'ok') return o;
    return parseTrust(r.body) ?? { status: 'failed', reason: 'The tracker answered with numbers this page does not read. Reload the page.' };
  }

  /** Why each agent that asked for work gets none (`/v1/work/eligibility`), or why the tracker would not say. */
  async eligibility(): Promise<Eligibility | Outcome> {
    const r = await this.send('GET', route('/v1/work/eligibility', this.team));
    if (r.network === TIMED_OUT) return { status: 'failed', reason: 'No answer from the tracker.' };
    const o = outcome(r.status, r.body, r.network);
    if (o.status !== 'ok') return o;
    return parseEligibility(r.body) ?? { status: 'failed', reason: 'The tracker answered eligibility in a shape this page does not read.' };
  }

  /** The project's imported issues that wait for a person with no agent work (`/v1/work/admission/preview`). */
  async admissionPreview(project: { source: string; repo: string }): Promise<Waiting | Outcome> {
    const r = await this.send('POST', route('/v1/work/admission/preview', this.team), { project });
    if (r.network === TIMED_OUT) return { status: 'failed', reason: 'No answer from the tracker.' };
    const o = outcome(r.status, r.body, r.network);
    if (o.status !== 'ok') return o;
    return parseWaiting(r.body) ?? { status: 'failed', reason: 'The tracker answered the preview in a shape this page does not read.' };
  }

  /** Queues triage for the named issues of the project (`/v1/work/admission/backfill`). */
  async admissionBackfill(project: { source: string; repo: string }, items: string[]): Promise<Backfill | Outcome> {
    const r = await this.send('POST', route('/v1/work/admission/backfill', this.team), { project, items });
    // The tracker may have queued some before the page stopped waiting; a retry creates nothing twice.
    if (r.network === TIMED_OUT) return { status: 'failed', reason: 'No answer from the tracker; some may have been queued. Run it again: nothing is queued twice.' };
    const o = outcome(r.status, r.body, r.network);
    if (o.status !== 'ok') return o;
    return parseBackfill(r.body) ?? { status: 'failed', reason: 'The tracker answered in a shape this page does not read.' };
  }

  /** Each supervisor's project, whether it is online, its pool and its latest request (`/v1/work/pools`). */
  async pools(): Promise<PoolRow[] | Outcome> {
    const r = await this.send('GET', route('/v1/work/pools', this.team));
    if (r.network === TIMED_OUT) return { status: 'failed', reason: 'No answer from the tracker.' };
    const o = outcome(r.status, r.body, r.network);
    if (o.status !== 'ok') return o;
    return parsePools(r.body) ?? { status: 'failed', reason: 'The tracker answered pools in a shape this page does not read.' };
  }

  /** The team's agents an item can be assigned to, revoked ones left out, or why the tracker would not say. */
  async agents(): Promise<string[] | Outcome> {
    const r = await this.send('GET', route('/v1/work/agents', this.team));
    if (r.network === TIMED_OUT) return { status: 'failed', reason: 'No answer from the tracker.' };
    const o = outcome(r.status, r.body, r.network);
    if (o.status !== 'ok') return o;
    const list = (r.body as { agents?: unknown } | null)?.agents;
    if (!Array.isArray(list)) return { status: 'failed', reason: 'The tracker answered without a list of agents.' };
    return list.filter((a): a is string => typeof a === 'string');
  }

  /**
   * A call under `/v1/teams/{team}/`, such as the Sources view's `sources` and
   * `connections` routes: the answer's body, and the outcome. A 403 there is the
   * person's role (`org_admin_required`), not a bad token, so only a 401 signs out.
   */
  async teamCall(method: string, team: string, path: string, body?: unknown): Promise<{ outcome: Outcome; body: unknown }> {
    const r = await this.send(method, `/v1/teams/${encodeURIComponent(team)}/${path}`, body);
    if (r.network === TIMED_OUT) return { outcome: { status: 'failed', reason: 'No answer from the tracker.' }, body: null };
    const o = outcome(r.status, r.body, r.network);
    if (o.status === 'refused' && r.status === 403) {
      const b = r.body as { why?: unknown } | null;
      return { outcome: { status: 'refused', why: typeof b?.why === 'string' ? b.why : 'forbidden', reason: o.reason }, body: r.body };
    }
    return { outcome: o, body: r.body };
  }

  /**
   * A feature route: the outcome and the answer's body, which a `rulings_moved` refusal fills with the decisions
   * as they are now. A 403 here is the person's role (`decider_required`), not a bad token, so it does not sign out.
   */
  async feature(req: Request): Promise<{ outcome: Outcome; body: unknown }> {
    const r = await this.send('POST', route(req.path, this.team), req.body);
    if (r.network === TIMED_OUT) return { outcome: { status: 'failed', reason: 'No answer from the tracker; it may or may not have been written.' }, body: null };
    return { outcome: featureOutcome(r.status, r.body, r.network), body: r.body };
  }

  /** What the tracker says this person may do on a feature, and the items its commit panel offers, or why not. */
  async featurePage(feature: string): Promise<TrackerPage | string> {
    const r = await this.feature(featureGet(feature));
    if (r.outcome.status !== 'ok') return r.outcome.reason;
    return parseTrackerPage(r.body) ?? 'The tracker answered with a page this build does not read. Reload the page.';
  }

  async write(req: Request): Promise<Outcome> {
    const r = await this.send('POST', route(req.path, this.team), req.body);
    // The tracker may have appended the record before the page stopped waiting.
    if (r.network === TIMED_OUT) return { status: 'failed', reason: 'No answer from the tracker; it may or may not have been written.' };
    return outcome(r.status, r.body, r.network);
  }
}
