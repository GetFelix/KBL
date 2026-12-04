import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { test } from 'node:test';
import {
  acceptRequest,
  commitFrom,
  commitRequest,
  conditions,
  controls,
  featureOutcome,
  lightReason,
  LIMITS,
  movedRulings,
  parsePage,
  parseRows,
  parseTrackerPage,
  proposalRows,
  proposeRequest,
  publishRequest,
  refusalText,
  retryControl,
  rulingProblem,
  rulingRows,
  sortRows,
  staleText,
  supersedeRequest,
  threadRows,
  workSummary,
  writebackText,
  type ControlContext,
  type FeaturePage,
  type Viewer,
} from '../src/features.ts';
import { fromAddress, reduce, toAddress, type ViewState } from '../src/state.ts';
import { decodeView, encodeView } from '../src/views.ts';

// Built by `npm run wasm`.
const { Folder } = createRequire(import.meta.url)('../.wasm-node/kbl_wasm.js');
const golden = new URL('../../wasm/golden/', import.meta.url);
const encoder = new TextEncoder();

const COMMIT = '7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3';
const COMMIT_2 = '8d2fab5c3e4a516273849506b7c8d9e0f1a2b3c4';

function fold(log: object[]) {
  const f = new Folder();
  log.forEach((r, i) => assert.ok(f.apply(i, encoder.encode(JSON.stringify({ v: 30, at_ms: 1000 + i, by: 'ana', actor: 'person', ...r }))), `record ${i}: ${JSON.stringify(r)}`));
  return f;
}

const light = (f: InstanceType<typeof Folder>, id = 'f1') => JSON.parse(f.features_json()).find((r: { id: string }) => r.id === id).light;

/** The first records of a feature: the format, the feature, a spec link. Offsets: 0, 1, 2. */
const base = [
  { kind: 'format_raised', to: 30, by: 'gabriel' },
  { kind: 'feature_created', item: 'f1', title: 'Retention windows', owner: 'ana', source: 'github', repo: 'GetFelix/felix', items: 60, max_depth: 4 },
  { kind: 'spec_linked', item: 'f1', repo: 'GetFelix/felix', path: 'docs/design/retention.md' },
];

test('the wasm light equals the tracker light on the golden log', () => {
  const log = readFileSync(new URL('format_30.jsonl', golden), 'utf8').trimEnd().split('\n');
  const fold = new Folder();
  log.forEach((line, i) => assert.ok(fold.apply(i, encoder.encode(line)), `record ${i}`));
  // The expected file is written by the native fold, which is what the tracker answers its page with (wasm/tests/features.rs).
  const want = JSON.parse(readFileSync(new URL('format_30.lights.json', golden), 'utf8'));
  const rows: { id: string; light: unknown }[] = JSON.parse(fold.features_json());
  assert.deepEqual(Object.fromEntries(rows.map((r) => [r.id, r.light])), want);
  for (const id of Object.keys(want)) assert.deepEqual(JSON.parse(fold.feature_json(id)).light, want[id], id);
  assert.equal(fold.feature_count(), Object.keys(want).length);
});

test('the light moves gray, amber, red, amber and closed with the records, as the design words it', () => {
  const log: object[] = [...base];
  const at = () => light(fold(log));
  // No spec commit: nothing can be built yet.
  assert.equal(at().light, 'gray');
  log.push({ kind: 'spec_published', item: 'f1', commit: COMMIT, covers: [] });
  // Published, and the split is opened but nothing else is built.
  assert.equal(at().light, 'amber');
  log.push({ kind: 'thread_entry', item: 'f1', n: 1, entry_kind: 'question', text: 'Per-key overrides?' });
  assert.deepEqual([at().light, at().open_questions], ['red', [1]]);
  log.push({ kind: 'thread_resolved', item: 'f1', entry: 1 });
  assert.equal(at().light, 'amber');
  log.push({ kind: 'ruling_committed', item: 'f1', n: 1, title: 'Segment windows', text: 'Whole segments.', expected_version: 1 });
  assert.deepEqual([at().light, at().uncovered], ['red', [1]]);
  log.push({ kind: 'spec_published', item: 'f1', commit: COMMIT_2, covers: [1] });
  assert.equal(at().light, 'amber');
  log.push({ kind: 'ruling_proposed', item: 'f1', p: 1, title: 'Per stream', text: 'Windows per stream.' });
  assert.deepEqual([at().light, at().open_proposals], ['red', [1]]);
  log.push({ kind: 'proposal_rejected', item: 'f1', p: 1, reason: 'no' });
  assert.equal(at().light, 'amber');
  log.push({ kind: 'feature_closed', item: 'f1', reason: 'shipped' });
  assert.equal(at().light, 'closed');
});

test('a list row says the first reason in words, and the checklist counts what holds the light', () => {
  const f = fold([...base, { kind: 'thread_entry', item: 'f1', n: 1, entry_kind: 'question', text: 'q' }, { kind: 'spec_published', item: 'f1', commit: COMMIT, covers: [] }]);
  const [row] = parseRows(f.features_json());
  assert.equal(row.light.light, 'red');
  assert.equal(lightReason(row.light), '1 open question');
  const list = conditions(row.light);
  assert.deepEqual(list.map((c) => [c.key, c.ok]), [['open', true], ['spec', true], ['proposals', true], ['questions', false], ['covered', true], ['stale', true], ['needs', true], ['work', false]]);
  assert.deepEqual(list.find((c) => c.key === 'questions')!.refs, [{ kind: 'entry', id: '1' }]);
  assert.equal(list.find((c) => c.key === 'questions')!.text, 'no open questions (1)');
  assert.equal(lightReason({ ...row.light, light: 'gray' }), 'no spec commit published');
});

test('the list puts what needs a person first, then by title, and ranks no one', () => {
  const rows = ['green', 'closed', 'red', 'gray', 'amber', 'red'].map((l, i) => ({ id: `f${i}`, title: `Feature ${String.fromCharCode(70 - i)}`, owner: 'ana', source: null, repo: null, upstream: null, spec: null, version: 0, closed: l === 'closed', rulings: 0, light: { light: l } }));
  const order = sortRows(rows as never).map((r) => r.light.light);
  assert.deepEqual(order, ['red', 'red', 'amber', 'gray', 'green', 'closed']);
  const reds = sortRows(rows as never).filter((r) => r.light.light === 'red').map((r) => r.title);
  assert.deepEqual(reds, [...reds].sort());
});

// A feature with two decisions, a proposal, a failed write-back and a stale item, read as the page reads it.
const FULL = [
  ...base,
  { kind: 'spec_published', item: 'f1', commit: COMMIT, covers: [] },
  { kind: 'ruling_committed', item: 'f1', n: 1, title: 'Retain by byte count', text: 'A window is a byte count.', expected_version: 1 },
  { kind: 'ruling_committed', item: 'f1', n: 2, title: 'Windows apply on rollover', text: 'Checked when a segment rolls over.', supersedes: 1, expected_version: 4, by: 'lee' },
  { kind: 'ruling_proposed', item: 'f1', p: 1, title: 'Per stream', text: 'Windows per stream.', by: 'lee' },
  { kind: 'thread_entry', item: 'f1', n: 1, entry_kind: 'question', text: 'Do we need overrides?' },
  { kind: 'thread_entry', item: 'f1', n: 2, entry_kind: 'comment', text: 'Not for v1.', reply_to: 1, by: 'lee' },
];

function page(log: object[] = FULL): FeaturePage {
  return parsePage(fold(log).feature_json('f1'))!;
}

const viewer = (over: Partial<Viewer> = {}): Viewer => ({ person: 'lee', role: 'viewer', owner: false, decide: false, comment: false, propose: false, close: false, retry: false, ...over });
const ctx = (v: Viewer | null, signedIn = true): ControlContext => ({ signedIn, checking: false, viewer: v });
const enabled = (p: FeaturePage, c: ControlContext) => Object.fromEntries(Object.entries(controls(p, c)).map(([k, v]) => [k, v.enabled]));

test('the page carries the decisions, proposals, thread text and the chain the log recorded', () => {
  const p = page();
  assert.deepEqual(p.current, [2]);
  assert.equal(p.rulings[0].superseded_by, 2);
  assert.equal(p.proposals[0].state, 'open');
  assert.deepEqual(p.thread.map((e) => e.text), ['Do we need overrides?', 'Not for v1.']);
  assert.equal(p.published[0].commit, COMMIT);
  assert.equal(p.version, 5, 'the set’s version is the offset of the last decision');
});

test('buttons mirror the tracker: an owner, a decider or an admin may decide; a reviewer may comment and propose; a viewer none', () => {
  const p = page();
  const decide = viewer({ role: 'viewer', decide: true });
  assert.deepEqual(
    enabled(p, ctx(decide)),
    { commit: true, supersede: true, accept: true, reject: true, publish: true, resolve: true, propose: false, comment: false, close: false, reopen: false, retry: false },
    'a decider with the viewer role decides but cannot propose or close',
  );
  const reviewer = viewer({ role: 'reviewer', comment: true, propose: true });
  assert.deepEqual(enabled(p, ctx(reviewer)), { commit: false, supersede: false, accept: false, reject: false, publish: false, resolve: false, propose: true, comment: true, close: false, reopen: false, retry: false });
  const admin = viewer({ role: 'admin', decide: true, comment: true, propose: true, close: true, retry: true });
  assert.ok(Object.entries(enabled(p, ctx(admin))).every(([k, v]) => (k === 'reopen' ? v : v)), 'an admin may do every one on an open feature');
  assert.deepEqual(enabled(p, ctx(viewer())), { commit: false, supersede: false, accept: false, reject: false, publish: false, resolve: false, propose: false, comment: false, close: false, reopen: false, retry: false });
});

test('a button that is off says why, in the design’s words, and stays in the page', () => {
  const p = page();
  const c = controls(p, ctx(viewer({ role: 'reviewer', comment: true, propose: true })));
  assert.equal(c.commit.reason, 'Only the owner or a decider can commit a decision.');
  assert.equal(c.supersede.reason, 'Only the owner or a decider can commit a decision.');
  assert.equal(c.close.reason, 'Only the owner or an admin can do this.');
  assert.equal(controls(p, ctx(viewer())).propose.reason, 'Only a reviewer or above can do this.');
  assert.equal(controls(p, ctx(null, false)).commit.reason, 'Sign in to act.');
  assert.equal(controls(p, { signedIn: true, checking: true, viewer: null }).commit.reason, 'Checking what you may do.');
  assert.match(controls(p, ctx(null)).commit.reason, /did not say/, 'a read that failed does not turn a button on');
});

test('a closed feature turns every writing button off with "This feature is closed" and leaves Reopen to the owner or admin', () => {
  const p = page([...FULL, { kind: 'feature_closed', item: 'f1', reason: 'shipped' }]);
  const admin = ctx(viewer({ role: 'admin', decide: true, comment: true, propose: true, close: true, retry: true }));
  const c = controls(p, admin);
  for (const k of ['commit', 'supersede', 'accept', 'reject', 'publish', 'resolve', 'propose', 'comment', 'close', 'retry'] as const) {
    assert.deepEqual([k, c[k].enabled, c[k].reason], [k, false, 'This feature is closed.']);
  }
  assert.equal(c.reopen.enabled, true);
  assert.equal(controls(p, ctx(viewer({ role: 'reviewer', propose: true }))).reopen.enabled, false);
});

test('while an accepted proposal waits for its decision, commit finishes it and supersede and accept wait', () => {
  const p = page([...FULL, { kind: 'proposal_accepted', item: 'f1', p: 1, ruling: 3 }]);
  assert.equal(p.reserved, 1, 'the accept reserved the next number');
  const c = controls(p, ctx(viewer({ decide: true })));
  assert.equal(c.commit.enabled, true);
  assert.equal(c.supersede.enabled, false);
  assert.equal(c.accept.enabled, false);
  assert.match(c.accept.reason, /waiting for its decision/);
});

test('a cap the fold enforces turns the button off before the tracker has to refuse', () => {
  const p = page();
  const full = { ...p, current: Array.from({ length: LIMITS.rulings }, (_, i) => i + 1) };
  const d = ctx(viewer({ decide: true, propose: true, comment: true }));
  assert.equal(controls(full, d).commit.enabled, false);
  assert.match(controls(full, d).commit.reason, /40 current decisions/);
  assert.equal(controls(full, d).supersede.enabled, true, 'a supersede keeps the set the same size');
  const talked = { ...p, thread: Array.from({ length: LIMITS.entries }, (_, i) => ({ ...p.thread[0], n: i + 1 })) };
  assert.equal(controls(talked, d).comment.enabled, false);
  const proposed = { ...p, proposals: Array.from({ length: LIMITS.proposals }, () => p.proposals[0]) };
  assert.equal(controls(proposed, d).propose.enabled, false);
});

test('Retry shows only to the owner or an admin, only on a failed write-back, and not after five tries', () => {
  const failed = (retries: number): FeaturePage => ({ ...page(), writebacks: [{ ruling: 2, state: { state: 'failed', why: 'no write access', at: 9 }, retries }] });
  const w = (p: FeaturePage) => p.writebacks[0];
  const owner = ctx(viewer({ role: 'reviewer', owner: true, decide: true, close: true, retry: true }));
  assert.deepEqual(retryControl(failed(0), w(failed(0)), owner), { enabled: true, reason: '' });
  assert.equal(retryControl(failed(0), w(failed(0)), ctx(viewer({ role: 'reviewer', decide: true }))), null, 'a decider who does not own it does not see Retry');
  assert.equal(retryControl(failed(0), w(failed(0)), ctx(viewer())), null);
  assert.equal(retryControl(failed(0), w(failed(0)), ctx(null)), null, 'signed out: nothing to retry with');
  const spent = failed(LIMITS.retries);
  assert.equal(retryControl(spent, w(spent), owner)!.enabled, false);
  assert.match(retryControl(spent, w(spent), owner)!.reason, /5 times/);
  const posted = { ...page(), writebacks: [{ ruling: 2, state: { state: 'posted' as const, url: 'https://github.com/o/r/issues/1#issuecomment-2', at: 9 } }] };
  assert.equal(retryControl(posted, posted.writebacks[0], owner), null);
  const closed = { ...failed(0), closed: { by: 'ana', at: 99 } };
  assert.equal(retryControl(closed, w(closed), owner)!.enabled, false);
  assert.equal(writebackText(w(failed(2))), 'Not posted upstream: no write access (retried 2 of 5)');
  assert.equal(writebackText(posted.writebacks[0]), 'Posted to the upstream issue');
});

test('ruling rows put current decisions first and say which decision replaced each struck one', () => {
  const rows = rulingRows(page(), ctx(viewer({ decide: true })));
  assert.deepEqual(rows.map((r) => [r.ruling.n, r.current]), [[2, true], [1, false]]);
  assert.equal(rows[0].supersede?.enabled, true);
  assert.equal(rows[1].supersede, null, 'a replaced decision has no Supersede');
  assert.equal(rows[1].replacement?.n, 2);
});

test('proposal rows list open proposals first and keep the source and the flag from the record', () => {
  const p = page();
  p.proposals.push({ p: 2, title: 'Upstream', text: 'From GitHub.', by: 'ingest', at: 7, source: { kind: 'upstream', source: 'github', repo: 'o/r', issue: '12', comment: 'c1', author: 'kim', url: 'https://github.com/o/r/issues/12#issuecomment-1', digest: 'x', marked_by: 'ana' }, state: { accepted: { ruling: 2 } }, source_change: { state: 'removed' } });
  const rows = proposalRows(p, ctx(viewer({ decide: true })));
  assert.deepEqual(rows.map((r) => [r.proposal.p, r.open]), [[1, true], [2, false]]);
  assert.equal(rows[0].source, 'proposed by lee');
  assert.equal(rows[1].source, 'from a comment by kim on o/r#12, marked by ana');
  assert.match(rows[1].flag, /Source removed/);
  assert.equal(rows[1].became, 2);
  assert.equal(rows[0].accept.enabled, true);
  assert.equal(proposalRows(p, ctx(viewer()))[0].accept.enabled, false);
});

test('a thread nests replies and a stale item says which decision made it stale and its rework', () => {
  assert.deepEqual(threadRows(page().thread).map((r) => [r.entry.n, r.depth]), [[1, 0], [2, 1]]);
  assert.equal(staleText({ id: 'gh-1204', title: 't', work: 'fix', stage: 'done', holder: null, needs: null, stale: { rework: 'gh-1210', at: 8, ruling: 4 }, rework_of: null, built_on: 1 }), 'STALE (by D4), rework gh-1210');
  assert.equal(staleText({ id: 'x', title: 't', work: 'fix', stage: null, holder: null, needs: null, stale: { rework: 'r', at: 8 }, rework_of: null, built_on: null }), 'STALE (by hand), rework r');
  const p = page();
  assert.equal(workSummary(p.items, p.light), 'No work yet');
});

test('the propose form refuses an empty title or text and counts bytes, not characters', () => {
  assert.equal(rulingProblem('', 'text'), 'Write the title.');
  assert.equal(rulingProblem('t', '   '), 'Write the text.');
  assert.equal(rulingProblem('t'.repeat(LIMITS.title), 'x'), null);
  assert.match(rulingProblem('t'.repeat(LIMITS.title + 1), 'x')!, /121 bytes; at most 120/);
  assert.equal(rulingProblem('t', 'x'.repeat(LIMITS.ruling)), null);
  assert.match(rulingProblem('t', 'x'.repeat(LIMITS.ruling + 1))!, /2049 bytes; at most 2048/);
  // 60 two-byte letters are 120 bytes and fit; 61 do not.
  assert.equal(rulingProblem('é'.repeat(60), 'x'), null);
  assert.match(rulingProblem('é'.repeat(61), 'x')!, /122 bytes/);
});

test('each button sends the route and body the tracker takes', () => {
  assert.deepEqual(proposeRequest('f1', { title: ' T ', text: ' body ' }), { path: '/v1/work/features/rulings/propose', body: { feature: 'f1', title: 'T', text: 'body' } });
  assert.deepEqual(commitRequest('f1', { title: 'T', text: 'b', version: 7, affects: [] }), { path: '/v1/work/features/rulings/commit', body: { feature: 'f1', title: 'T', text: 'b', expected_version: 7 } });
  assert.deepEqual(commitRequest('f1', { title: 'T', text: 'b', version: 7, affects: ['gh-1'], fromProposal: 2 }).body, { feature: 'f1', title: 'T', text: 'b', expected_version: 7, affects: ['gh-1'], from_proposal: 2 });
  assert.deepEqual(supersedeRequest('f1', { supersedes: 3, title: 'T', text: 'b', version: 9, affects: [] }), { path: '/v1/work/features/rulings/supersede', body: { feature: 'f1', supersedes: 3, title: 'T', text: 'b', expected_version: 9 } });
  assert.deepEqual(acceptRequest('f1', { proposal: 2, version: 4 }).body, { feature: 'f1', proposal: 2, expected_version: 4 });
  assert.deepEqual(acceptRequest('f1', { proposal: 2, version: 4, text: ' edited ' }).body, { feature: 'f1', proposal: 2, expected_version: 4, text: 'edited' });
  assert.deepEqual(publishRequest('f1', COMMIT.toUpperCase(), [3, 1]), { path: '/v1/work/features/spec/publish', body: { feature: 'f1', commit: COMMIT, covers: [1, 3] } });
  assert.equal(publishRequest('f1', 'main', []), 'Enter a 40-character commit id, or a link to a commit.');
});

test('a commit may be typed or pasted as a link, and only forty hex digits count', () => {
  assert.equal(commitFrom(` ${COMMIT} `), COMMIT);
  assert.equal(commitFrom(`https://github.com/GetFelix/KBL/commit/${COMMIT}`), COMMIT);
  assert.equal(commitFrom(`https://github.com/GetFelix/KBL/blob/${COMMIT}/docs/x.md#L3`), COMMIT);
  assert.equal(commitFrom('7c1e9a4'), null);
  assert.equal(commitFrom(`${COMMIT}0`), null);
  assert.equal(commitFrom('z'.repeat(40)), null);
});

test('a refusal shows the plain sentence and the tracker’s own words, and a role refusal does not sign out', () => {
  const o = featureOutcome(409, { error: 'refused: not_current', why: 'not_current' });
  assert.equal(o.status, 'refused');
  assert.equal(refusalText(o as never), 'That decision was already replaced. The list shows what is current now. (refused: not_current)');
  const role = featureOutcome(403, { error: 'forbidden: decider_required', why: 'decider_required' });
  assert.equal(role.status, 'refused');
  assert.equal((role as { signedOut?: true }).signedOut, undefined, 'a role refusal keeps the person signed in');
  assert.equal(refusalText(role as never), 'Only the owner or a decider can do this. (forbidden: decider_required)');
  const token = featureOutcome(401, { error: 'unknown or missing token' });
  assert.equal((token as { signedOut?: true }).signedOut, true);
  assert.equal(refusalText({ status: 'refused', why: 'odd', reason: 'The tracker said odd.' }), 'The tracker said odd.');
  assert.equal(refusalText({ status: 'failed', reason: 'Cannot reach the tracker.' }), 'Cannot reach the tracker.');
});

test('rulings_moved carries the new set back so the panel can show it above what was typed', () => {
  const body = { error: 'refused: rulings_moved', why: 'rulings_moved', version: 14, rulings: [{ n: 1, title: 'A' }, { n: 2, title: 'B' }], current: [2] };
  assert.deepEqual(movedRulings(body), { version: 14, rulings: body.rulings, current: [2] });
  assert.equal(movedRulings({ why: 'not_current' }), null);
  assert.equal(movedRulings(null), null);
});

test('the tracker’s page read gives the viewer and the built items, and a page it cannot read gives none', () => {
  const read = parseTrackerPage({ version: 5, built: [{ id: 'gh-1', title: 't', work: 'fix', stage: 'done', built_on: 2 }, { nope: 1 }], viewer: { person: 'lee', role: 'reviewer', owner: false, decide: true, comment: true, propose: true, close: false, retry: false } });
  assert.equal(read?.viewer.decide, true);
  assert.equal(read?.viewer.close, false);
  assert.deepEqual(read?.built.map((b) => b.id), ['gh-1']);
  assert.equal(parseTrackerPage({ version: 5 }), null);
  assert.equal(parseTrackerPage(null), null);
  // A flag the tracker did not send as true is false.
  assert.equal(parseTrackerPage({ version: 1, viewer: { person: 'a', role: 'viewer', decide: 'yes' } })?.viewer.decide, false);
});

test('the address names the Features view and the open feature, and nothing else of the list', () => {
  assert.equal(decodeView('view=features').view, 'features');
  assert.equal(encodeView('', { view: 'features', layout: 'list', query: 'x', filters: { tier: '1' } }), 'view=features');
  const a = fromAddress('?view=features&feature=f1');
  assert.deepEqual([a.view, a.feature, a.open], ['features', 'f1', null]);
  assert.equal(fromAddress('?feature=f1').view, 'features', 'a feature link opens the Features view');
  assert.equal(toAddress('', { view: 'features', feature: 'f1', open: null, query: '', filters: {}, layout: 'list' }), '?view=features&feature=f1');
  assert.equal(toAddress('?feature=f1&gateway=g', { view: 'all', feature: null, open: null, query: '', filters: {}, layout: 'list' }), '?gateway=g&view=all', 'leaving Features drops the feature');
});

const state = (over: Partial<ViewState> = {}): ViewState => ({ view: 'home', feature: null, query: '', filters: {}, layout: 'list', items: [], blocked: [], open: null, selected: null, ...over }) as ViewState;

test('opening a feature switches to the Features view, a search leaves it, and the list read replaces the rows', () => {
  const opened = reduce(state(), { type: 'feature', id: 'f1' });
  assert.deepEqual([opened.view, opened.feature], ['features', 'f1']);
  assert.equal(reduce(opened, { type: 'feature', id: 'f2' }).featurePage, undefined, 'another feature’s page is dropped until it is read');
  assert.equal(reduce(opened, { type: 'view', view: 'features' }).feature, null, 'the sidebar link shows the list');
  assert.equal(reduce(opened, { type: 'query', query: 'x' }).view, 'all');
  const read = reduce(opened, { type: 'features', count: 2, features: [], page: null });
  assert.deepEqual([read.featureCount, read.featurePage], [2, null]);
  assert.equal(reduce(read, { type: 'features', count: 3 }).featurePage, null, 'a read with no page keeps the one it had');
});

test('reading 10000 items and 30 features stays cheap, and a repeat read costs nothing', async () => {
  const { bigLog } = await import('../check/fixture.mjs');
  const log = (bigLog(10_000) as object[]).map((r) => encoder.encode(JSON.stringify(r)));
  const f = new Folder();
  log.forEach((p, i) => f.apply(i, p));
  let at = log.length;
  const send = (r: object) => assert.ok(f.apply(at++, encoder.encode(JSON.stringify({ v: 30, at_ms: 9e12, by: 'ana', actor: 'person', ...r }))), JSON.stringify(r));
  send({ kind: 'format_raised', to: 30, by: 'gabriel' });
  for (let i = 0; i < 30; i++) send({ kind: 'feature_created', item: `feat-${i}`, title: `Feature ${i}`, owner: 'ana', source: 'github', repo: 'GetFelix/felix', items: 60, max_depth: 4 });
  const start = performance.now();
  const first = f.features_json();
  const firstMs = performance.now() - start;
  const again = performance.now();
  assert.equal(f.features_json(), first);
  const againMs = performance.now() - again;
  assert.equal(JSON.parse(first).length, 30);
  console.log(`# features_json over 10000 items and 30 features: ${firstMs.toFixed(1)} ms, repeat ${againMs.toFixed(2)} ms`);
  assert.ok(firstMs < 500, `${firstMs.toFixed(0)} ms for one feature list read`);
  assert.ok(againMs < firstMs / 2 || againMs < 1, 'a read with no new record reuses the last one');
  // A new record makes the next read compute again.
  send({ kind: 'spec_linked', item: 'feat-0', repo: 'GetFelix/felix', path: 'docs/x.md' });
  assert.notEqual(f.feature_json('feat-0'), 'null');
});

test('the palette lists Commit decision, Publish spec commit and Propose a decision only on a feature page, and a Go to feature entry for each feature', async () => {
  const { entries } = await import('../src/ui/palette-view.ts');
  const rows = parseRows(fold([...base, { kind: 'spec_published', item: 'f1', commit: COMMIT, covers: [] }]).features_json());
  const s = state({ view: 'home', items: [], saved: [], filters: {}, tracker: { kind: 'signed-in', person: 'lee', reviewLimit: 0 }, features: rows, featureCount: 1 });
  const labels = (v: ViewState) => entries(v).map((e) => e.label);
  assert.ok(labels(s).includes('Go to feature: Retention windows'));
  assert.ok(labels(s).includes('Show features'));
  assert.ok(labels(s).includes('Go to feature'));
  for (const l of ['Commit decision', 'Publish spec commit', 'Propose a decision']) assert.ok(!labels(s).includes(l), `${l} is not on Home`);
  const onPage = state({ ...s, view: 'features', feature: 'f1' });
  for (const l of ['Commit decision', 'Publish spec commit', 'Propose a decision']) assert.ok(labels(onPage).includes(l), `${l} is on a feature page`);
  assert.ok(!labels({ ...s, features: [], featureCount: 0 }).includes('Go to feature'), 'no feature, nothing to go to');
});
