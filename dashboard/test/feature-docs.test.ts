import assert from 'node:assert/strict';
import { test } from 'node:test';
import { decodeGraph, encodeGraph } from '../src/feature-graph.ts';
import {
  docControls,
  docState,
  edgeRequest,
  groupDocs,
  itemDocRequest,
  kindFor,
  linkRequest,
  parseDocs,
  pathProblem,
  repoProblem,
  savePlan,
  saveRequest,
  saveState,
  takeSaveResult,
  titleProblem,
  type DocRow,
} from '../src/feature-docs.ts';

const doc = (a: number, kind: string, path: string, extra: Record<string, unknown> = {}) => ({ a, kind, repo: 'GetFelix/felix', path, title: path, by: 'maintainer', read: null, error: null, failing: false, ...extra });
const body = (docs: unknown[] = [], viewer: Record<string, unknown> = { role: 'triager', link: false, wire: true }) => ({ feature: 'ft-1', docs, viewer });

test('the docs answer is read, and a page this build cannot read is null', () => {
  assert.equal(parseDocs(null), null);
  assert.equal(parseDocs({ feature: 'ft-1', docs: [] }), null);
  const p = parseDocs(body([doc(1, 'api', 'api/o.yaml'), doc(2, 'bogus', 'x'), { a: 3 }]))!;
  assert.deepEqual(p.docs.map((d) => d.a), [1]);
  assert.equal(p.viewer.wire, true);
});

test('text from the tracker loses bidi controls', () => {
  const p = parseDocs(body([doc(1, 'spec', 'a.md', { title: 'x‮gnp.exe' })]))!;
  assert.equal(p.docs[0]!.title, 'xgnp.exe');
});

test('controls follow the viewer, and say why when they cannot act', () => {
  const page = parseDocs(body())!;
  assert.equal(docControls({ signedIn: false, checking: false, page: null }).link.reason, 'Sign in to act.');
  assert.equal(docControls({ signedIn: true, checking: true, page: null }).wire.reason, 'Checking what you may do.');
  const c = docControls({ signedIn: true, checking: false, page });
  assert.equal(c.link.enabled, false);
  assert.match(c.link.reason, /owner or a decider/);
  assert.equal(c.wire.enabled, true);
  assert.equal(docControls({ signedIn: true, checking: false, page: { ...page, closed: true } }).wire.reason, 'This feature is closed.');
});

test('paths and repos are refused the way the fold refuses them', () => {
  assert.equal(pathProblem('docs/a.md'), '');
  for (const bad of ['', '/etc/x', 'a/../b', 'a//b', 'a\\b', './a', 'x'.repeat(257)]) assert.notEqual(pathProblem(bad), '', bad);
  assert.equal(repoProblem('GetFelix/felix'), '');
  assert.notEqual(repoProblem('a b'), '');
  assert.notEqual(titleProblem(''), '');
  assert.notEqual(titleProblem('x'.repeat(121)), '');
});

test('a path suggests a kind', () => {
  assert.equal(kindFor('docs/flow.mmd'), 'flow');
  assert.equal(kindFor('api/openapi.yaml'), 'api');
  assert.equal(kindFor('models/order.json'), 'model');
  assert.equal(kindFor('docs/design/x.md'), 'spec');
});

test('requests carry trimmed fields to the tracker routes', () => {
  assert.deepEqual(linkRequest('ft-1', { kind: 'api', repo: ' a/b ', path: ' x.yaml ', title: ' T ' }), { path: '/v1/work/features/docs/link', body: { feature: 'ft-1', doc_kind: 'api', repo: 'a/b', path: 'x.yaml', title: 'T' } });
  assert.deepEqual(itemDocRequest('ft-1', { item: 'i', doc: 2, role: 'reads', section: ' ' }).body, { feature: 'ft-1', item: 'i', doc: 2, role: 'reads' });
  assert.equal(edgeRequest('ft-1', 'dismiss', 'a', 'b').path, '/v1/work/features/edges/dismiss');
  assert.deepEqual(edgeRequest('ft-1', 'add', 'a', 'b', ' because ').body, { feature: 'ft-1', item: 'a', on: 'b', why: 'because' });
});

test('docs group by kind in reading order and the read state is in words', () => {
  const rows = parseDocs(body([doc(1, 'model', 'm.json'), doc(2, 'spec', 'b.md'), doc(3, 'spec', 'a.md')]))!.docs;
  assert.deepEqual(groupDocs(rows).map((g) => g.kind), ['spec', 'model']);
  assert.deepEqual(groupDocs(rows)[0]!.docs.map((d) => d.path), ['a.md', 'b.md']);
  const d = (extra: Partial<DocRow>): DocRow => ({ ...rows[0]!, ...extra });
  assert.match(docState(d({})), /Not read yet/);
  const read = { commit: 'a'.repeat(40), digest: 'x', bytes: 5, found: { ops: 2, defs: 0, refs: 0, sections: 0, covers: [3] } };
  assert.match(docState(d({ read })), /Read at aaaaaaa.*2 operations.*covers D3/);
  assert.match(docState(d({ read, failing: true, error: { code: 'bad_syntax', at: 1 } })), /does not parse/);
});

test('the artifacts tab is in the address and nothing else is', () => {
  assert.equal(decodeGraph('?tab=artifacts').tab, 'artifacts');
  assert.equal(encodeGraph('?feature=ft-1', { tab: 'artifacts', mode: 'graph' }, 'ft-1'), 'feature=ft-1&tab=artifacts');
  assert.equal(encodeGraph('?tab=artifacts', { tab: 'artifacts', mode: 'graph' }, null), '');
});

const READ = '7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3';
const HEAD = '9d8c7b6a5f4e3d2c1b0a99887766554433221100';
const PR = 'https://github.com/o/r/pull/7';
const read = { commit: READ, digest: 'b-x', bytes: 3, found: { ops: 0, defs: 0, refs: 0, sections: 0, covers: [] } };

test('a doc carries its last save and pull request, and only an https link is kept', () => {
  const p = parseDocs(body([
    doc(1, 'spec', 'a.md', { read, save: { request: 2, by: 'tri', mode: 'update_pr', base: HEAD, state: 'saved', pr: PR, head: HEAD }, pr: { request: 2, by: 'tri', pr: PR, head: HEAD } }),
    doc(2, 'spec', 'b.md', { save: { request: 1, by: 'tri', mode: 'new_pr', base: READ, state: 'failed', code: 'conflict', why: 'moved' }, pr: { request: 1, by: 'tri', pr: 'javascript:alert(1)', head: HEAD } }),
  ], { role: 'triager', link: false, wire: true, save: true, save_off: null }))!;
  assert.equal(p.viewer.save, true);
  assert.equal(p.viewer.saveOff, '');
  assert.equal(p.docs[0]!.pr?.pr, PR);
  assert.equal(p.docs[0]!.save?.state, 'saved');
  assert.equal(p.docs[1]!.pr, null);
  assert.match(saveState(p.docs[1]!), /failed: The file or its pull request moved/);
  assert.match(saveState(p.docs[0]!), /Saved by tri/);
  assert.equal(saveState(doc(3, 'spec', 'c.md') as unknown as DocRow), '');
});

test('a save updates the person own pull request at its head, and otherwise opens a new one on the read commit', () => {
  const row = (extra: Record<string, unknown>) => parseDocs(body([doc(1, 'api', 'api/o.yaml', extra)]))!.docs[0]!;
  assert.deepEqual(savePlan(row({ read }), 'tri'), { mode: 'new_pr', base: READ });
  assert.equal(savePlan(row({}), 'tri'), null);
  const mine = { request: 1, by: 'tri', pr: PR, head: HEAD };
  assert.deepEqual(savePlan(row({ read, pr: mine }), 'tri'), { mode: 'update_pr', base: HEAD });
  // Someone else's pull request is theirs: a new one from the read commit.
  assert.deepEqual(savePlan(row({ read, pr: mine }), 'ann'), { mode: 'new_pr', base: READ });
  // After a conflict on the update, the next save starts a new pull request.
  const conflicted = { request: 2, by: 'tri', mode: 'update_pr', base: HEAD, state: 'failed', code: 'conflict' };
  assert.deepEqual(savePlan(row({ read, pr: mine, save: conflicted }), 'tri'), { mode: 'new_pr', base: READ });
  const req = saveRequest('ft-1', row({ read }), 'tri', '# x', '/?feature=ft-1&tab=artifacts');
  assert.deepEqual(req, { path: '/v1/work/features/docs/save', body: { feature: 'ft-1', doc: 1, base: READ, text: '# x', mode: 'new_pr', return: '/?feature=ft-1&tab=artifacts' } });
  assert.equal(saveRequest('ft-1', row({}), 'tri', '# x', '/'), null);
});

test('the result GitHub sends back is read once and dropped from the address', () => {
  assert.deepEqual(takeSaveResult('?feature=f'), { message: null, failed: false, search: '?feature=f' });
  const ok = takeSaveResult('?feature=f&saved=3');
  assert.equal(ok.search, '?feature=f');
  assert.equal(ok.failed, false);
  assert.match(ok.message!, /Saved as a pull request/);
  const bad = takeSaveResult('?save_error=conflict');
  assert.equal(bad.search, '');
  assert.equal(bad.failed, true);
  assert.match(bad.message!, /draft stays/);
  assert.match(takeSaveResult('?save_error=made_up').message!, /did not take the save/);
});
