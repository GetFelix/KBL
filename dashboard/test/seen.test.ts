import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { ItemRow } from '../src/fold.ts';
import { loadMark, markOf, saveMark, seenKey, sinceLast, sinceText } from '../src/seen.ts';

const item = (id: string, stage: string, extra: Partial<ItemRow> = {}): ItemRow => ({ id, title: `title ${id}`, stage, root: true, ...extra });
const area = () => {
  const m = new Map<string, string>();
  return { m, getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v) };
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

test('the mark is kept per gateway and person, survives a reload, and a damaged value reads as none', () => {
  const a = area();
  const k = seenKey('g.example', 'ana');
  assert.notEqual(k, seenKey('g.example', 'bo'));
  assert.equal(loadMark(k, a), null);
  saveMark(k, markOf(before, 40), a);
  assert.deepEqual(loadMark(k, a), markOf(before, 40));
  a.m.set(k, '{"offset":"x","items":1}');
  assert.equal(loadMark(k, a), null);
  a.m.set(k, 'nope');
  assert.equal(loadMark(k, a), null);
  assert.equal(loadMark(k, { getItem: () => { throw new Error('blocked'); }, setItem: () => {} }), null);
});
