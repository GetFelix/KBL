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
  /** When it was saved (ms), so an old mark of another room or person can be pruned. */
  saved: number;
  /** The snapshot dropped roots past `MARK_ROOTS`; an item missing from it is then unknown, not new. */
  capped?: boolean;
}

/** The most roots a mark remembers, newest stage change first. */
export const MARK_ROOTS = 2000;
/** A mark nobody saved to for this long is removed when another is saved. */
export const MARK_KEEP_MS = 90 * 86_400_000;

const isRoot = (i: ItemRow) => i.root === true || !i.parent;
const stateOf = (i: ItemRow) => `${i.stage}|${i.pr_phase ?? ''}|${i.needs ?? ''}`;

/** The mark for now: what the viewer has seen once they dismiss. */
export function markOf(items: readonly ItemRow[], offset: number, saved = Date.now()): Mark {
  const roots = items.filter(isRoot);
  const kept = roots.length > MARK_ROOTS ? [...roots].sort((a, b) => (b.stage_since_ms ?? 0) - (a.stage_since_ms ?? 0) || a.id.localeCompare(b.id)).slice(0, MARK_ROOTS) : roots;
  return { offset, saved, items: Object.fromEntries(kept.map((i) => [i.id, stateOf(i)])), ...(kept.length < roots.length ? { capped: true } : {}) };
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
    const was = mark.items[i.id];
    // Past the cap an absent item is unknown, so only its own question offset can say it is new.
    if (was === undefined && mark.capped) continue;
    const [stage = '', phase = '', needs = ''] = (was ?? '||').split('|');
    if (i.needs === 'check_failed' && needs !== 'check_failed') add('red');
    if (i.pr_phase === 'merged' && phase !== 'merged') add('merged');
    if (i.stage === 'done' && stage !== 'done') add('done');
  }
  return out.sort((a, b) => ORDER[a.kind] - ORDER[b.kind] || (a.offset ?? 0) - (b.offset ?? 0) || a.item.localeCompare(b.item));
}

const LINE: Record<SinceKind, string> = { question: 'New question', red: 'Check failed', merged: 'PR merged', done: 'Done' };

/** A line built from the item's fields, never prose: `PR merged: <title>`. */
export const sinceText = (e: SinceEntry): string => `${LINE[e.kind]}: ${e.title}`;

/** The storage key: per gateway host and port, room and person, each part encoded so none can collide with another. */
export const seenKey = (host: string | undefined, room: string | undefined, person: string): string => `${KEY_PREFIX}${[host ?? '', room ?? '', person].map(encodeURIComponent).join(':')}`;

const KEY_PREFIX = 'kbl.dashboard.seen:';

type Area = Pick<Storage, 'getItem' | 'setItem' | 'removeItem' | 'key' | 'length'>;

/** The browser's local storage, or null where touching it throws (blocked site data, a sandboxed frame). */
export function seenStorage(): Area | null {
  try {
    return localStorage;
  } catch {
    return null;
  }
}

/** The saved mark, or null when none was saved, storage is unavailable or the value is damaged. */
export function loadMark(key: string, area: Area | null = seenStorage()): Mark | null {
  try {
    const v = JSON.parse(area?.getItem(key) ?? 'null') as Mark | null;
    const plain = (x: unknown): x is Record<string, string> => typeof x === 'object' && x !== null && !Array.isArray(x) && Object.values(x).every((y) => typeof y === 'string');
    return v && Number.isFinite(v.offset) && Number.isFinite(v.saved) && plain(v.items) ? v : null;
  } catch {
    return null;
  }
}

/** Saves `mark` and removes other viewers' marks last saved more than `MARK_KEEP_MS` ago. False when nothing could be stored. */
export function saveMark(key: string, mark: Mark, area: Area | null = seenStorage()): boolean {
  if (!area) return false;
  try {
    area.setItem(key, JSON.stringify(mark));
    const stale: string[] = [];
    for (let i = 0; i < area.length; i++) {
      const k = area.key(i);
      if (k && k !== key && k.startsWith(KEY_PREFIX) && !((loadMark(k, area)?.saved ?? 0) > mark.saved - MARK_KEEP_MS)) stale.push(k);
    }
    for (const k of stale) area.removeItem(k);
    return true;
  } catch {
    return false;
  }
}

/**
 * The viewer's mark for `key`: the saved one, or, on a first visit, the head now, saved so the
 * next visit has something to compare with. Null when storage is unavailable: no block then.
 */
export function resolveMark(key: string, items: readonly ItemRow[], head: number, area: Area | null = seenStorage(), now = Date.now()): { mark: Mark; first: boolean } | null {
  const saved = loadMark(key, area);
  if (saved) return { mark: saved, first: false };
  const mark = markOf(items, head, now);
  return saveMark(key, mark, area) ? { mark, first: true } : null;
}
