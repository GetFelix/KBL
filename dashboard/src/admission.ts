// Queue triage for existing issues (docs/design/kbl-builds-kbl.md, "First-run experience"; #596).
// Under `propose` an imported issue waits in Triage for a person and no agent work is queued, and
// changing the rule later re-reads nothing. The tracker previews a project's waiting roots and gives
// each the triage and augment items `admit` would have, with the same ids, rechecking each on write.
// Pure: tested in test/admission.test.ts.

export interface Waiting {
  /** `github:getfelix/kbl`. */
  project: string;
  waiting: number;
  items: { item: string; title: string }[];
  /** More wait than one call lists or queues. */
  more: boolean;
}

export interface Backfill {
  created: string[];
  skipped: { item: string; why: string }[];
  failed: { item: string; why: string }[];
}

const str = (v: unknown): string | null => (typeof v === 'string' ? v : null);
const rows = (v: unknown, keys: string[]): Record<string, string>[] =>
  (Array.isArray(v) ? v : [])
    .map((r) => (r && typeof r === 'object' ? (r as Record<string, unknown>) : {}))
    .filter((r) => keys.every((k) => typeof r[k] === 'string'))
    .map((r) => Object.fromEntries(keys.map((k) => [k, r[k] as string])));

/** The tracker's `POST /v1/work/admission/preview` answer, or null for a shape this page does not read. */
export function parseWaiting(body: unknown): Waiting | null {
  const b = body && typeof body === 'object' ? (body as Record<string, unknown>) : null;
  const project = str(b?.project);
  if (!b || project === null || typeof b.waiting !== 'number' || !Array.isArray(b.items)) return null;
  return { project, waiting: b.waiting, items: rows(b.items, ['item', 'title']) as Waiting['items'], more: b.more === true };
}

/** The tracker's `POST /v1/work/admission/backfill` answer, or null. */
export function parseBackfill(body: unknown): Backfill | null {
  const b = body && typeof body === 'object' ? (body as Record<string, unknown>) : null;
  if (!b || !Array.isArray(b.created) || !Array.isArray(b.skipped) || !Array.isArray(b.failed)) return null;
  return {
    created: rows(b.created, ['item']).map((r) => r.item!),
    skipped: rows(b.skipped, ['item', 'why']) as Backfill['skipped'],
    failed: rows(b.failed, ['item', 'why']) as Backfill['failed'],
  };
}

/** Why a root was not queued, in words. */
export const SKIP_TEXT: Record<string, string> = {
  already_queued: 'already has its triage',
  decided: 'decided since the preview',
  closed: 'closed since the preview',
  other_project: 'in another project',
  not_imported: 'not an imported issue',
  unknown: 'not in the log',
};

const n = (k: number, word: string) => `${k} ${word}${k === 1 ? '' : 's'}`;

/** One line for the preview: how many wait, and what confirming does. */
export function waitingLine(w: Waiting): string {
  if (w.waiting === 0) return 'No imported issue of this project waits for a person without agent work.';
  const listed = w.more ? ` The first ${w.items.length} are queued now; run it again for the rest.` : '';
  return `${n(w.waiting, 'issue')} ${w.waiting === 1 ? 'waits' : 'wait'} for your review with no agent work queued. Queuing triage gives each a triage and an augment item, which agents take; your decision still accepts the issue.${listed}`;
}

/** One line for the result: created, skipped and failed. */
export function backfillLine(r: Backfill): string {
  const parts = [`Queued triage for ${n(r.created.length, 'issue')}`];
  if (r.skipped.length) parts.push(`skipped ${r.skipped.length}`);
  if (r.failed.length) parts.push(`${r.failed.length} failed`);
  return `${parts.join('; ')}.`;
}

/** The project a backfill names, from the page's project key (`github:getfelix/kbl`); null for none or `unassigned`. */
export function projectTarget(key: string | null | undefined): { source: string; repo: string } | null {
  const at = key ? key.indexOf(':') : -1;
  if (!key || at <= 0 || at === key.length - 1) return null;
  return { source: key.slice(0, at), repo: key.slice(at + 1) };
}
