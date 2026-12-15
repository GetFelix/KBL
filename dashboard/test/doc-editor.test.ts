import assert from 'node:assert/strict';
import { test } from 'node:test';
import { authorizeUrl, clearDrafts, compareUrl, otherDrafts, saveLabel, decodeFile, draftKey, EDIT_MAX_BYTES, editorControls, findProblems, holdDraft, keepDraft, lineOf, loadDraft, nextProblem, offsetOfLine, saveControl, saveRefusal, type DraftStore } from '../src/doc-editor.ts';
import type { DocRow } from '../src/feature-docs.ts';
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

test('a triager edits, and save follows what the tracker says of saving', () => {
  const off = editorControls({ signedIn: true, checking: false, page: page({ role: 'triager', link: false, wire: true }) });
  assert.equal(off.edit.enabled, true);
  assert.equal(off.save.enabled, false);
  assert.match(off.save.reason, /not set up on this tracker/);
  const github = editorControls({ signedIn: true, checking: false, page: page({ role: 'triager', link: false, wire: true, save: false, save_off: 'not_github' }) });
  assert.match(github.save.reason, /GitHub repo/);
  const on = editorControls({ signedIn: true, checking: false, page: page({ role: 'triager', link: false, wire: true, save: true }) });
  assert.equal(on.save.enabled, true);
});

const READ = '7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3';
const HEAD = '9d8c7b6a5f4e3d2c1b0a99887766554433221100';
const docRow = (extra: Partial<DocRow> = {}): DocRow => ({
  a: 1, kind: 'spec', repo: 'o/r', path: 'docs/spec.md', title: 'Spec', by: 'ann', error: null, failing: false, save: null, pr: null,
  read: { commit: READ, digest: 'b-x', bytes: 3, found: { ops: 0, defs: 0, refs: 0, sections: 0, covers: [] } },
  ...extra,
});

test('save acts on a text with a base, one save at a time, never an empty text', () => {
  const ctx = { signedIn: true, checking: false, page: page({ role: 'triager', link: false, wire: true, save: true }) };
  assert.equal(saveControl(ctx, docRow(), 'tri', '# Spec\n').enabled, true);
  assert.match(saveControl(ctx, docRow(), 'tri', '  \n').reason, /empty/);
  assert.match(saveControl(ctx, docRow({ read: null }), 'tri', 'x').reason, /no commit to base/);
  const pending = docRow({ save: { request: 1, by: 'tri', mode: 'new_pr', base: READ, state: 'pending' } });
  assert.match(saveControl(ctx, pending, 'tri', 'x').reason, /under way/);
  assert.match(saveControl(ctx, docRow(), 'tri', 'x'.repeat(EDIT_MAX_BYTES + 1)).reason, /256 KiB/);
  // A doc never read can still be saved to the person's own pull request.
  const own = docRow({ read: null, pr: { request: 1, by: 'tri', pr: 'https://github.com/o/r/pull/7', head: HEAD } });
  assert.equal(saveControl(ctx, own, 'tri', 'x').enabled, true);
  const viewer = { signedIn: true, checking: false, page: page({ role: 'viewer', link: false, wire: false, save: false, save_off: 'triager_required' }) };
  assert.match(saveControl(viewer, docRow(), 'viw', 'x').reason, /triager/);
});

test('the draft is held before GitHub, and only an http or https approval address is opened', () => {
  const store = mem();
  assert.equal(holdDraft(store, 'k', 'same as the file'), true);
  assert.equal(store.m.get('k'), 'same as the file');
  assert.equal(holdDraft(store, 'k', 'x'.repeat(EDIT_MAX_BYTES + 1)), false);
  assert.equal(store.m.get('k'), 'same as the file');
  assert.equal(authorizeUrl({ authorize_url: 'https://github.com/login/oauth/authorize?state=s' }), 'https://github.com/login/oauth/authorize?state=s');
  for (const bad of [null, {}, { authorize_url: 'javascript:alert(1)' }, { authorize_url: 'not a url' }, { authorize_url: 7 }]) assert.equal(authorizeUrl(bad), null);
  assert.match(saveRefusal('rate_limited'), /Wait a little/);
  assert.equal(saveRefusal('something_new'), '');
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

test('four save labels a person can tell apart: draft, pending, pull request, published', () => {
  assert.equal(saveLabel(docRow(), true).text, 'Draft in this browser');
  assert.equal(saveLabel(docRow({ save: { request: 1, by: 'tri', mode: 'new_pr', base: READ, state: 'pending' } }), true).text, 'Save pending');
  const head = 'c'.repeat(40);
  const pr = saveLabel(docRow({ pr: { request: 1, by: 'tri', pr: 'https://github.com/o/r/pull/9', head } }), false);
  assert.equal(pr.text, 'PR open');
  assert.match(pr.detail, /default branch keeps the published text until it merges/);
  assert.equal(saveLabel(docRow(), false).text, `Published at ${READ.slice(0, 7)}`);
  assert.equal(saveLabel(docRow({ read: null }), false).kind, 'none');
});

test('a draft kept under another base is found, not restored on its own, and compared on GitHub', () => {
  const m = new Map<string, string>();
  const s = { get length() { return m.size; }, key: (i: number) => [...m.keys()][i] ?? null, getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v), removeItem: (k: string) => void m.delete(k) };
  const old = 'a'.repeat(40);
  const now = 'b'.repeat(40);
  keepDraft(s, draftKey('https://kbl', 'ft-1', 'tri', 1, old), 'old text', '');
  keepDraft(s, draftKey('https://kbl', 'ft-1', 'ann', 1, old), 'ann text', '');
  keepDraft(s, draftKey('https://kbl', 'ft-1', 'tri', 2, old), 'other doc', '');
  keepDraft(s, draftKey('https://kbl', 'ft-1', 'tri', 1, now), 'current', '');
  const found = otherDrafts(s, 'https://kbl', 'ft-1', 'tri', 1, now);
  assert.deepEqual(found.map((d) => [d.base, d.text]), [[old, 'old text']]);
  assert.equal(compareUrl('o/r', old, now), `https://github.com/o/r/compare/${old}...${now}`);
  assert.equal(compareUrl('o/r', 'none', now), null);
  assert.equal(compareUrl('o/r', now, now), null);
});
