import assert from 'node:assert/strict';
import { test } from 'node:test';
import { clearDrafts, decodeFile, draftKey, EDIT_MAX_BYTES, editorControls, findProblems, keepDraft, lineOf, loadDraft, nextProblem, offsetOfLine, type DraftStore } from '../src/doc-editor.ts';
import { parseDocs } from '../src/feature-docs.ts';

const mem = (): DraftStore & { m: Map<string, string> } => {
  const m = new Map<string, string>();
  return { m, getItem: (k) => m.get(k) ?? null, setItem: (k, v) => void m.set(k, v), removeItem: (k) => void m.delete(k) };
};
const page = (viewer: Record<string, unknown>, closed = false) => parseDocs({ feature: 'ft-1', closed, docs: [], viewer })!;

test('only a triager or above edits, and a refusal says why', () => {
  assert.equal(editorControls({ signedIn: false, checking: false, page: null }).edit.reason, 'Sign in to act.');
  const reviewer = editorControls({ signedIn: true, checking: false, page: page({ role: 'reviewer', link: false, wire: false }) });
  assert.equal(reviewer.edit.enabled, false);
  assert.match(reviewer.edit.reason, /triager/);
  assert.match(reviewer.save.reason, /triager/);
  const closed = editorControls({ signedIn: true, checking: false, page: page({ role: 'triager', link: false, wire: true }, true) });
  assert.equal(closed.edit.enabled, false);
});

test('a triager edits, and save stays off with its reason until the save step exists', () => {
  const c = editorControls({ signedIn: true, checking: false, page: page({ role: 'triager', link: false, wire: true }) });
  assert.equal(c.edit.enabled, true);
  assert.equal(c.save.enabled, false);
  assert.match(c.save.reason, /not available yet/);
});

test('problems: hidden characters, size and bad JSON, each with a line', () => {
  const p = findProblems('a\nb‮c\n', 'spec', 'x.md');
  assert.deepEqual(p.map((x) => x.line), [2]);
  assert.match(p[0]!.message, /U\+202E/);
  assert.equal(findProblems('x'.repeat(EDIT_MAX_BYTES + 1), 'spec', 'x.md')[0]!.line, 0);
  const j = findProblems('{\n "a": 1,\n}', 'model', 'm.json');
  assert.equal(j.length, 1);
  assert.equal(findProblems('a: 1', 'model', 'm.yaml').length, 0);
  assert.equal(findProblems('{"a":1}', 'model', 'm.json').length, 0);
});

test('lines and the next problem wrap', () => {
  assert.equal(lineOf('a\nb\nc', 4), 3);
  assert.equal(offsetOfLine('a\nb\nc', 3), 4);
  assert.equal(offsetOfLine('a', 9), 1);
  const ps = [{ line: 2, message: '' }, { line: 5, message: '' }];
  assert.equal(nextProblem(ps, 2)?.line, 5);
  assert.equal(nextProblem(ps, 5)?.line, 2);
  assert.equal(nextProblem([], 1), undefined);
});

test('a draft belongs to a person, an artifact and a base', () => {
  const s = mem();
  const k = draftKey('o', 'ft-1', 'lee', 1, 'abc');
  assert.equal(keepDraft(s, k, 'new', 'old'), true);
  assert.equal(loadDraft(s, k), 'new');
  assert.equal(loadDraft(s, draftKey('o', 'ft-1', 'kim', 1, 'abc')), null);
  assert.equal(loadDraft(s, draftKey('o', 'ft-1', 'lee', 1, 'def')), null);
  assert.equal(loadDraft(s, draftKey('o', 'ft-1', 'lee', 2, 'abc')), null);
  keepDraft(s, k, 'old', 'old');
  assert.equal(loadDraft(s, k), null);
});

test('a draft over the bound is refused, and a full tab is reported', () => {
  const s = mem();
  assert.equal(keepDraft(s, 'k', 'x'.repeat(EDIT_MAX_BYTES + 1), ''), false);
  assert.equal(s.m.size, 0);
  const full: DraftStore = { getItem: () => null, setItem: () => { throw new Error('quota'); }, removeItem: () => {} };
  assert.equal(keepDraft(full, 'k', 'x', ''), false);
});

test('a file is read as UTF-8 text within the bound', () => {
  assert.deepEqual(decodeFile(new TextEncoder().encode('﻿hi')), { text: 'hi' });
  assert.ok('error' in decodeFile(new Uint8Array([0xff, 0xfe, 0x41])));
  assert.ok('error' in decodeFile(new Uint8Array([65, 0, 66])));
  assert.ok('error' in decodeFile(new Uint8Array(EDIT_MAX_BYTES + 1)));
});

test('two features that both have artifact 1 never share a draft, and another tracker origin does not either', () => {
  const s = mem();
  keepDraft(s, draftKey('https://a', 'ft-1', 'lee', 1, 'abc'), 'one', '');
  assert.equal(loadDraft(s, draftKey('https://a', 'ft-2', 'lee', 1, 'abc')), null);
  assert.equal(loadDraft(s, draftKey('https://b', 'ft-1', 'lee', 1, 'abc')), null);
  assert.equal(loadDraft(s, draftKey('https://a', 'ft-1', 'lee', 1, 'abc')), 'one');
});

test('a text over the bound is not kept and the last good draft stays', () => {
  const s = mem();
  const k = draftKey('o', 'ft-1', 'lee', 1, 'abc');
  keepDraft(s, k, 'good', '');
  assert.equal(keepDraft(s, k, 'x'.repeat(EDIT_MAX_BYTES + 1), ''), false);
  assert.equal(loadDraft(s, k), 'good');
});

test('sign-out clears every kept draft and nothing else', () => {
  const m = new Map<string, string>([['kbl-draft:1', 'a'], ['kbl-draft:2', 'b'], ['other', 'c']]);
  const s = { get length() { return m.size; }, key: (i: number) => [...m.keys()][i] ?? null, getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v), removeItem: (k: string) => void m.delete(k) };
  clearDrafts(s);
  assert.deepEqual([...m.keys()], ['other']);
});
