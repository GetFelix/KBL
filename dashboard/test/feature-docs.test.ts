import assert from 'node:assert/strict';
import { test } from 'node:test';
import { decodeGraph, encodeGraph } from '../src/feature-graph.ts';
import {
  analysisControl,
  analysisRequest,
  docControls,
  docState,
  edgeRequest,
  groupDocs,
  itemDocRequest,
  kindFor,
  linkAcceptRequest,
  linkControls,
  linkQueue,
  linkRefusedText,
  linkRejectProblem,
  linkRejectRequest,
  linkRequest,
  linksStamp,
  linkStateText,
  linkText,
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

const proposal = (q: number, link: Record<string, unknown>, state: Record<string, unknown> = { state: 'open' }, extra: Record<string, unknown> = {}) => ({ q, link, reason: `because ${q}`, by: 'w1', item: 'fx-a', attempt: 1, at: 10 + q, at_ms: 1000, state, ...extra });
const queued = (viewer: Record<string, unknown> = { role: 'triager', link: false, wire: true, decide_links: true, analysis: true }) => ({
  ...body([doc(1, 'api', 'api/o.yaml'), doc(2, 'model', 'models/o.json')], viewer),
  analysis: 'fx-a',
  proposals: [
    proposal(1, { what: 'edge', item: 't1', on: 't2' }, { state: 'accepted', by: 'ana', at: 20 }),
    proposal(2, { what: 'doc_rel', from: 1, to: 2, rel: 'returns' }),
    proposal(3, { what: 'item_code', item: 't1', repo: 'GetFelix/felix', symbol: 'felix::orders' }, { state: 'open' }, { refused: 'not_yet' }),
    proposal(4, { what: 'item_doc', item: 't1', a: 2, role: 'reads', section: 'Order' }, { state: 'rejected', by: 'ana', at: 21 }),
    proposal(5, { what: 'doc', doc_kind: 'model', repo: 'GetFelix/felix', path: 'models/line.json', title: 'Line' }, { state: 'confirmed', at: 22 }),
    proposal(6, { what: 'bogus' }),
    { q: 7, link: { what: 'edge', item: 'a', on: 'b' }, reason: 'x', by: 'w1', state: { state: 'weird' } },
  ],
});

test('the queue reads the proposals this build knows, open ones first and oldest first, then the decided ones newest first', () => {
  const p = parseDocs(queued())!;
  assert.equal(p.analysis, 'fx-a');
  assert.equal(p.viewer.decideLinks, true);
  assert.deepEqual(p.proposals.map((l) => l.q), [1, 2, 3, 4, 5]);
  assert.deepEqual(linkQueue(p).map((l) => l.q), [2, 3, 5, 4, 1]);
  assert.equal(parseDocs(body())!.proposals.length, 0, 'an older tracker sends no queue');
  assert.equal(parseDocs(body())!.viewer.decideLinks, false);
});

test('each kind of proposal reads as one sentence naming the artifacts by path', () => {
  const p = parseDocs(queued())!;
  assert.deepEqual(p.proposals.map((l) => linkText(p, l.link)), [
    't1 waits for t2',
    'api/o.yaml returns models/o.json',
    't1 changes felix::orders in GetFelix/felix',
    't1 reads models/o.json in Order',
    'link models/line.json in GetFelix/felix as Data model (JSON Schema), titled Line',
  ]);
  assert.deepEqual(p.proposals.map((l) => linkStateText(l.state)), ['Accepted by ana.', '', '', 'Rejected by ana.', 'Confirmed: the artifacts already make this dependency.']);
});

test('Accept is off with the fold own reason when it would be refused, and both follow the viewer', () => {
  const p = parseDocs(queued())!;
  const [accepted, rel, code] = p.proposals;
  const ctx = { signedIn: true, checking: false, page: p };
  assert.deepEqual(linkControls(ctx, rel!), { accept: { enabled: true, reason: '' }, reject: { enabled: true, reason: '' } });
  const c = linkControls(ctx, code!);
  assert.equal(c.accept.enabled, false);
  assert.equal(c.accept.reason, linkRefusedText('not_yet'));
  assert.match(c.accept.reason, /code index/);
  assert.equal(c.reject.enabled, true, 'a proposal that cannot be accepted can still be turned down');
  assert.match(linkControls(ctx, accepted!).accept.reason, /already decided/);
  const viewer = parseDocs(queued({ role: 'reviewer', link: false, wire: false, decide_links: false }))!;
  assert.match(linkControls({ ...ctx, page: viewer }, rel!).reject.reason, /triager or above/);
  assert.equal(linkControls({ ...ctx, page: { ...p, closed: true } }, rel!).accept.reason, 'This feature is closed.');
  assert.equal(linkControls({ signedIn: false, checking: false, page: null }, rel!).accept.reason, 'Sign in to act.');
  assert.match(linkRefusedText('something_new'), /something_new/);
});

test('accept, reject and the ask for an agent send the tracker routes, and a reject needs a reason', () => {
  assert.deepEqual(linkAcceptRequest('ft-1', 2), { path: '/v1/work/features/analysis/accept', body: { feature: 'ft-1', proposal: 2 } });
  assert.deepEqual(linkRejectRequest('ft-1', 2, '  not this  '), { path: '/v1/work/features/analysis/reject', body: { feature: 'ft-1', proposal: 2, reason: 'not this' } });
  assert.deepEqual(analysisRequest('ft-1'), { path: '/v1/work/features/analysis/request', body: { feature: 'ft-1' } });
  assert.notEqual(linkRejectProblem('  '), '');
  assert.notEqual(linkRejectProblem('é'.repeat(513)), '', 'the cap is in bytes, as the fold counts');
  assert.equal(linkRejectProblem('x'.repeat(1024)), '');
});

test('one analysis at a time: the ask is off while an agent maps the artifacts, and follows the viewer', () => {
  const p = parseDocs(queued())!;
  const ctx = { signedIn: true, checking: false, page: p };
  assert.match(analysisControl(ctx).reason, /already asked.*fx-a/);
  assert.equal(analysisControl({ ...ctx, page: { ...p, analysis: null } }).enabled, true);
  const viewer = parseDocs({ ...queued({ role: 'reviewer', link: false, wire: false }), analysis: null })!;
  assert.match(analysisControl({ ...ctx, page: viewer }).reason, /triager, the owner or a decider/);
});

test('the queue stamp changes when an agent proposes or someone decides, and only then', () => {
  const open = [{ q: 1, state: { state: 'open' } }];
  assert.equal(linksStamp(undefined), '');
  assert.equal(linksStamp(open), linksStamp([{ q: 1, state: { state: 'open' } }]));
  assert.notEqual(linksStamp(open), linksStamp([...open, { q: 2, state: { state: 'open' } }]));
  assert.notEqual(linksStamp(open), linksStamp([{ q: 1, state: { state: 'accepted' } }]));
});

test('an agent reason and a proposed title lose bidi controls', () => {
  const b = queued();
  (b.proposals[1] as { reason: string }).reason = 'x\u202egnp.exe';
  const p = parseDocs(b)!;
  assert.equal(p.proposals[1]!.reason, 'xgnp.exe');
});
