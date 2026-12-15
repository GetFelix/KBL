// The decision inbox's facts about a waiting item, and the answers on their way to a worker
// (docs/design/kbl-builds-kbl.md, "Decision lifecycle and failure handling"). Pure: main.ts
// feeds it the log's records, the inbox draws what it returns. Nothing here picks an answer.
import type { ItemRow } from './fold.ts';
import { inboxFor } from './inbox.ts';
import { assigneePerson } from './writes.ts';

/** A wait with no owner turns overdue after a day. It is only marked: nothing is chosen for it. */
export const OVERDUE_MS = 24 * 60 * 60 * 1000;

/** What the inbox says about one waiting item, beside its question or proposal. */
export interface DecisionFacts {
  /** The person it is assigned to, or null when the whole team owns it. */
  owner: string | null;
  /** How long it has waited on a person, or null when the log does not say. */
  ageMs: number | null;
  /** No owner, and it has waited longer than `OVERDUE_MS`. */
  overdue: boolean;
  /** How many open items it holds back, directly or through others. */
  blocks: number;
  /** The option the asking agent recommends: its question's default, shown and never chosen. */
  recommended: string | null;
}

export function decisionFacts(i: ItemRow, nowMs: number): DecisionFacts {
  const owner = assigneePerson(i);
  const ageMs = i.waiting_ms != null ? Math.max(0, nowMs - i.waiting_ms) : null;
  return {
    owner,
    ageMs,
    overdue: owner === null && ageMs !== null && ageMs > OVERDUE_MS,
    blocks: i.holds_up ?? 0,
    recommended: i.question != null ? (i.default ?? null) : null,
  };
}

/** `3 min`, `5 h`, `2 d`: an age as the inbox shows it. */
export function ageText(ms: number): string {
  const min = Math.floor(ms / 60_000);
  if (min < 1) return 'under a minute';
  if (min < 60) return `${min} min`;
  const hours = Math.floor(min / 60);
  if (hours < 48) return `${hours} h`;
  return `${Math.floor(hours / 24)} d`;
}

/** The line of facts under a waiting item's title, such as `Owner: gabriel · waiting 5 h · blocks 2 items`. */
export function factsLine(f: DecisionFacts): string {
  const parts = [f.owner ? `Owner: ${f.owner}` : 'No owner: anyone in the team may answer'];
  if (f.ageMs !== null) parts.push(`waiting ${ageText(f.ageMs)}`);
  if (f.blocks > 0) parts.push(`blocks ${f.blocks} item${f.blocks === 1 ? '' : 's'}`);
  if (f.overdue) parts.push('overdue');
  return parts.join(' · ');
}

/** An answer a person recorded, and the worker that picked the item up after it, if one has. */
export interface Answered {
  item: string;
  /** The offset of the question it answered, and the answer's own offset. */
  question: number;
  at: number;
  by: string;
  text: string;
  chosen: string | null;
  pickedUp: { agent: string; attempt: number } | null;
}

interface Payload {
  kind?: unknown;
  item?: unknown;
  question?: unknown;
  by?: unknown;
  text?: { text?: unknown };
  chosen?: unknown;
  attempt?: unknown;
}

/**
 * Follows one accepted record, parsed: an answer is kept per item, the first claim after it names the
 * worker that took the answer up, and a new question on the item starts over. Returns the same
 * map when the record changes nothing, so the page redraws only for these.
 */
export function noteRecord(answered: ReadonlyMap<string, Answered>, offset: number, record: unknown): ReadonlyMap<string, Answered> {
  if (typeof record !== 'object' || record === null) return answered;
  const r = record as Payload;
  if (typeof r.item !== 'string') return answered;
  const item = r.item;
  if (r.kind === 'answer' && typeof r.question === 'number') {
    const next = new Map(answered);
    next.set(item, {
      item,
      question: r.question,
      at: offset,
      by: typeof r.by === 'string' ? r.by : '',
      text: typeof r.text?.text === 'string' ? r.text.text : '',
      chosen: typeof r.chosen === 'string' ? r.chosen : null,
      pickedUp: null,
    });
    return next;
  }
  const had = answered.get(item);
  if (!had) return answered;
  if (r.kind === 'claimed' && had.pickedUp === null && typeof r.by === 'string') {
    const next = new Map(answered);
    next.set(item, { ...had, pickedUp: { agent: r.by, attempt: typeof r.attempt === 'number' ? r.attempt : 0 } });
    return next;
  }
  if (r.kind === 'question') {
    const next = new Map(answered);
    next.delete(item);
    return next;
  }
  return answered;
}

/** What an answer says: the option chosen, the words, or both. */
export const answerText = (a: Pick<Answered, 'text' | 'chosen'>): string =>
  a.chosen && a.text ? `${a.chosen}: ${a.text}` : (a.chosen ?? a.text) || '(no text)';

/** An answered item while its answer is on its way: waiting for a worker, or picked up by one. */
export interface AnsweredRow {
  item: string;
  title: string;
  by: string;
  answer: string;
  /** Null while no worker has picked the item up since the answer. */
  holder: { agent: string; attempt: number } | null;
}

const FINISHED = new Set(['done', 'in_review', 'closed', 'rejected']);

/**
 * The answered items to show, oldest answer first: each until it finishes, asks again, or the
 * worker that picked it up lets it go. `items` is the view's scope, so a project shows its own.
 */
export function answeredRows(items: readonly ItemRow[], answered: ReadonlyMap<string, Answered>): AnsweredRow[] {
  const rows: (AnsweredRow & { at: number })[] = [];
  for (const i of items) {
    const a = answered.get(i.id);
    if (!a || FINISHED.has(i.stage) || i.question != null) continue;
    if (a.pickedUp && i.holder !== a.pickedUp.agent) continue;
    rows.push({ item: i.id, title: i.title, by: a.by, answer: answerText(a), holder: a.pickedUp, at: a.at });
  }
  return rows.sort((x, y) => x.at - y.at).map(({ at: _, ...r }) => r);
}

/** What an answered row says of where its answer is. */
export const answeredStatus = (r: AnsweredRow): string =>
  r.holder ? `Picked up by ${r.holder.agent}, attempt ${r.holder.attempt}` : 'Answered, waiting for a worker';

/**
 * Why a sent answer did not land, when the reason is that the question was answered already:
 * the recorded answer, so a second tab shows it rather than writing over it. Null otherwise.
 */
export function alreadyAnswered(answered: ReadonlyMap<string, Answered>, item: string, question: number | null | undefined): string | null {
  const a = answered.get(item);
  if (!a || question == null || a.question !== question) return null;
  return `Already answered by ${a.by || 'someone'}: ${answerText(a)}`;
}

/**
 * Under a project, how many of `viewer`'s Needs you wait in other projects, so the global inbox
 * stays one click away. Zero with no project chosen. `everything` is the unscoped rows.
 */
export function waitingElsewhere(scoped: readonly ItemRow[], everything: readonly ItemRow[] | undefined, viewer: string | null, project: string | null | undefined): number {
  if (!project || !everything) return 0;
  return Math.max(0, inboxFor(everything, viewer).length - inboxFor(scoped, viewer).length);
}
