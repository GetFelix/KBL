// "Since you were last here": what moved between a viewer's last-seen mark and now. The mark is
// the log offset plus a one-line state per root item, kept in this browser only, so the diff is
// a fold over recorded fields and never leaves the viewer's machine. No DOM here.
import type { ItemRow } from './fold.ts';

export type SinceKind = 'question' | 'red' | 'merged' | 'done';

/** One line of the block. `offset` is the log offset when the fold records one, else null. */
export interface SinceEntry {
  kind: SinceKind;
  item: string;
  title: string;
  offset: number | null;
}

/** Where the viewer last looked: the log head then, and each root item's stage, pull request phase and need. */
export interface Mark {
  offset: number;
  items: Record<string, string>;
}

const isRoot = (i: ItemRow) => i.root === true || !i.parent;
const stateOf = (i: ItemRow) => `${i.stage}|${i.pr_phase ?? ''}|${i.needs ?? ''}`;

/** The mark for now: what the viewer has seen once they dismiss. */
export function markOf(items: readonly ItemRow[], offset: number): Mark {
  return { offset, items: Object.fromEntries(items.filter(isRoot).map((i) => [i.id, stateOf(i)])) };
}

const ORDER: Record<SinceKind, number> = { question: 0, red: 1, merged: 2, done: 3 };

/**
 * What changed on root items since `mark`. A question is new when its own offset is past the
 * mark's; the rest are a stage, phase or need that differs from the one marked. No mark, the
 * first visit, shows nothing instead of the whole history. The same items and mark give the same entries.
 */
export function sinceLast(items: readonly ItemRow[], mark: Mark | null): SinceEntry[] {
  if (!mark) return [];
  const out: SinceEntry[] = [];
  for (const i of items.filter(isRoot)) {
    const add = (kind: SinceKind, offset: number | null = null) => out.push({ kind, item: i.id, title: i.title, offset });
    if ((i.needs === 'question' || i.needs === 'unclear') && i.question != null && i.question > mark.offset) add('question', i.question);
    const [stage = '', phase = '', needs = ''] = (mark.items[i.id] ?? '||').split('|');
    if (i.needs === 'check_failed' && needs !== 'check_failed') add('red');
    if (i.pr_phase === 'merged' && phase !== 'merged') add('merged');
    if (i.stage === 'done' && stage !== 'done') add('done');
  }
  return out.sort((a, b) => ORDER[a.kind] - ORDER[b.kind] || (a.offset ?? 0) - (b.offset ?? 0) || a.item.localeCompare(b.item));
}

const LINE: Record<SinceKind, string> = { question: 'New question', red: 'Check failed', merged: 'PR merged', done: 'Done' };

/** A line built from the item's fields, never prose: `PR merged: <title>`. */
export const sinceText = (e: SinceEntry): string => `${LINE[e.kind]}: ${e.title}`;

/** The storage key: per gateway and per person, so a shared browser keeps each viewer's own mark. */
export const seenKey = (gateway: string | undefined, person: string): string => `kbl.dashboard.seen:${gateway ?? ''}:${person}`;

type Area = Pick<Storage, 'getItem' | 'setItem'>;

/** The saved mark, or null when none was saved, storage is unavailable or the value is damaged. */
export function loadMark(key: string, area: Area = localStorage): Mark | null {
  try {
    const v = JSON.parse(area.getItem(key) ?? 'null') as Mark | null;
    const ok = v && Number.isFinite(v.offset) && v.items && typeof v.items === 'object' && Object.values(v.items).every((x) => typeof x === 'string');
    return ok ? v : null;
  } catch {
    return null;
  }
}

export function saveMark(key: string, mark: Mark, area: Area = localStorage): void {
  try {
    area.setItem(key, JSON.stringify(mark));
  } catch {
    // Not remembered past this page.
  }
}
