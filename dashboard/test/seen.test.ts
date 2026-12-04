import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { ItemRow } from '../src/fold.ts';
import { loadMark, MARK_KEEP_MS, MARK_ROOTS, markOf, resolveMark, saveMark, seenKey, sinceLast, sinceText } from '../src/seen.ts';

const item = (id: string, stage: string, extra: Partial<ItemRow> = {}): ItemRow => ({ id, title: `title ${id}`, stage, root: true, ...extra });
const area = () => {
  const m = new Map<string, string>();
  return { m, getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v), removeItem: (k: string) => void m.delete(k), key: (i: number) => [...m.keys()][i] ?? null, get length() { return m.size; } };
};

// The log at offset 40, then the same log at its head, offset 90.
const before = [item('a', 'in_review', { pr_phase: 'open' }), item('b', 'held'), item('c', 'ready'), item('d', 'needs_you', { needs: 'question', question: 30 })];
const after = [
  item('a', 'done', { pr_phase: 'merged' }),
  item('b', 'needs_you', { needs: 'check_failed' }),
  item('c', 'ready'),
  item('d', 'needs_you', { needs: 'question', question: 30 }),
  item('e', 'needs_you', { needs: 'question', question: 70 }),
  item('f', 'proposed', { parent: 'a', root: false }),
];

test('only what moved after the mark appears, as typed entries with their item ids', () => {
  const e = sinceLast(after, markOf(before, 40));
  assert.deepEqual(e.map((x) => [x.kind, x.item, x.offset]), [['question', 'e', 70], ['red', 'b', null], ['merged', 'a', null], ['done', 'a', null]]);
  assert.deepEqual(sinceLast(after, markOf(before, 40)), e, 'the same items and mark give the same entries');
});

test('a question the viewer saw before the mark is not new, and a mark at the head shows nothing', () => {
  assert.equal(sinceLast(after, markOf(before, 40)).some((x) => x.item === 'd'), false);
  assert.deepEqual(sinceLast(after, markOf(after, 90)), []);
});

test('the first visit has no mark and shows nothing instead of the history', () => {
  assert.deepEqual(sinceLast(after, null), []);
});

test('child items never add lines, only roots', () => {
  assert.equal(sinceLast([item('k', 'done', { parent: 'a', root: false })], markOf([], 0)).length, 0);
});

test('lines are templated from fields', () => {
  assert.deepEqual(sinceLast(after, markOf(before, 40)).map(sinceText), ['New question: title e', 'Check failed: title b', 'PR merged: title a', 'Done: title a']);
});

test('the mark is kept per gateway host, room and person, with each part encoded', () => {
  const k = seenKey('g.example:443', 'room-a', 'ana');
  assert.notEqual(k, seenKey('g.example:443', 'room-b', 'ana'), 'two rooms on one gateway do not share a mark');
  assert.notEqual(k, seenKey('g.example:443', 'room-a', 'bo'));
  assert.notEqual(k, seenKey('g.example:8443', 'room-a', 'ana'));
  assert.notEqual(seenKey('h', 'a:b', 'c'), seenKey('h', 'a', 'b:c'), 'a colon in a part cannot move it into the next');
});

test('a mark survives a reload, and a damaged or oddly shaped value reads as none', () => {
  const a = area();
  const k = seenKey('g', 'r', 'ana');
  assert.equal(loadMark(k, a), null);
  assert.equal(saveMark(k, markOf(before, 40, 5), a), true);
  assert.deepEqual(loadMark(k, a), markOf(before, 40, 5));
  for (const bad of ['{"offset":"x","items":{},"saved":1}', '{"offset":1,"items":[],"saved":1}', '{"offset":1,"items":{"a":2},"saved":1}', '{"offset":1,"items":{}}', 'nope']) {
    a.m.set(k, bad);
    assert.equal(loadMark(k, a), null, bad);
  }
});

test('storage that throws, in its getter or its methods, gives no mark and no block instead of an error', () => {
  const boom = { getItem: () => { throw new Error('blocked'); }, setItem: () => { throw new Error('blocked'); }, removeItem: () => {}, key: () => null, length: 0 };
  assert.equal(loadMark('k', boom), null);
  assert.equal(saveMark('k', markOf(before, 1), boom), false);
  assert.equal(resolveMark('k', before, 1, boom), null);
  Object.defineProperty(globalThis, 'localStorage', { configurable: true, get() { throw new DOMException('denied', 'SecurityError'); } });
  try {
    assert.equal(loadMark('k'), null);
    assert.equal(saveMark('k', markOf(before, 1)), false);
    assert.equal(resolveMark('k', before, 1), null);
  } finally {
    Reflect.deleteProperty(globalThis, 'localStorage');
  }
});

test('the first visit saves the head as the mark and shows nothing; the next visit keeps it', () => {
  const a = area();
  const k = seenKey('g', 'r', 'ana');
  const first = resolveMark(k, before, 40, a, 10)!;
  assert.equal(first.first, true);
  assert.deepEqual(sinceLast(before, first.mark), []);
  assert.deepEqual(loadMark(k, a), first.mark, 'written on the first visit');
  const again = resolveMark(k, after, 90, a, 20)!;
  assert.equal(again.first, false);
  assert.equal(again.mark.offset, 40, 'a later visit does not move the mark');
});

test('the snapshot is capped at the newest roots and an item it dropped is unknown, not new', () => {
  const many = Array.from({ length: MARK_ROOTS + 5 }, (_, n) => item(`i${String(n).padStart(5, '0')}`, 'ready', { stage_since_ms: n }));
  const m = markOf(many, 1, 0);
  assert.equal(Object.keys(m.items).length, MARK_ROOTS);
  assert.equal(m.capped, true);
  assert.equal('i00000' in m.items, false, 'the oldest is dropped');
  assert.equal(sinceLast([item('i00000', 'done')], m).length, 0);
  assert.equal(sinceLast([item('new', 'done')], markOf(before, 1)).length, 1, 'with no cap an absent item is new');
});

test('saving removes other marks last saved over 90 days ago and keeps recent ones and other keys', () => {
  const a = area();
  const day = 86_400_000;
  saveMark(seenKey('g', 'r', 'old'), markOf(before, 1, 1000), a);
  saveMark(seenKey('g', 'r', 'recent'), markOf(before, 1, 1000 + MARK_KEEP_MS), a);
  a.m.set('kbl.dashboard.views', '[]');
  saveMark(seenKey('g', 'r', 'ana'), markOf(before, 1, 1000 + MARK_KEEP_MS + day), a);
  assert.deepEqual([...a.m.keys()].sort(), ['kbl.dashboard.seen:g:r:ana', 'kbl.dashboard.seen:g:r:recent', 'kbl.dashboard.views']);
});
