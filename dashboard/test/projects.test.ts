import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { BlockedRow, ItemRow } from '../src/fold.ts';
import type { FeatureRow } from '../src/features.ts';
import { scopeCounts } from '../src/list.ts';
import { projectKnown, projectList, scopeLabel, UNASSIGNED } from '../src/projects.ts';
import { fromAddress, reduce, toAddress, type ViewState } from '../src/state.ts';
import { facets } from '../src/views.ts';
import { NO_WRITES } from '../src/writes.ts';
import { draftKey } from '../src/doc-editor.ts';

const KBL = 'github:getfelix/kbl';
const FELIX = 'github:getfelix/felix';

const base: ViewState = { connection: { kind: 'setup' }, synced: true, items: [], blocked: [], overlaps: new Map(), stories: new Map(), reviewLoad: { load: 0, inReview: 0 }, view: 'all', query: '', selected: null, open: null, theme: 'dark', layout: 'list', filters: {}, density: 'comfortable', saved: [], marked: [], writes: NO_WRITES, tracker: { kind: 'signed-out' }, questions: new Map(), kind: null, waiting: new Map() };

const row = (id: string, project: string | null, stage = 'ready', tier = 1): ItemRow => ({
  id,
  title: `item ${id}`,
  stage,
  tier,
  source: project ? 'github' : null,
  repo: project === KBL ? 'GetFelix/KBL' : project === FELIX ? 'GetFelix/felix' : null,
  project,
});

// Two repositories, a closed KBL item and one with no target, the fixture the design's evidence names.
const items = [row('k1', KBL), row('k2', KBL, 'needs_you', 2), row('k3', KBL, 'done'), row('f1', FELIX, 'ready', 0), row('f2', FELIX), row('u1', null)];
// k2 waits on f1, in the other project.
const blocked: BlockedRow[] = [
  { id: 'k2', title: 'item k2', repo: { source: 'github', repo: 'GetFelix/KBL' }, source: 'github', waits_on: [{ id: 'f1', title: 'item f1', repo: { source: 'github', repo: 'GetFelix/felix' }, stage: 'ready', source: 'github', awaiting_release: false }] },
  { id: 'f2', title: 'item f2', repo: { source: 'github', repo: 'GetFelix/felix' }, source: 'github', waits_on: [] },
];
const load = (s: ViewState) => reduce(s, { type: 'items', items, blocked, overlaps: new Map() });

test('the projects list names each project once, counts its open items and puts Unassigned last', () => {
  assert.deepEqual(
    projectList(items).map((p) => [p.key, p.label, p.open]),
    [[FELIX, 'GetFelix/felix', 2], [KBL, 'GetFelix/KBL', 2], [UNASSIGNED, 'Unassigned', 1]],
  );
  assert.equal(scopeLabel(projectList(items), KBL), 'GetFelix/KBL');
  assert.equal(scopeLabel(projectList(items), null), 'All projects');
});

test('the scope is applied before counts, facets and the list, and a blocker elsewhere still explains a row', () => {
  const s = load({ ...base, project: KBL });
  assert.deepEqual(s.items.map((i) => i.id), ['k1', 'k2', 'k3']);
  assert.equal(scopeCounts({ ...s, view: 'all' }).shown, 3, 'All work counts KBL items only, not all six');
  const repo = facets(s.items).find((f) => f.facet === 'repo');
  assert.deepEqual(repo?.values.map(([v]) => v), ['GetFelix/KBL'], 'no Felix value is offered as a facet');
  assert.deepEqual(s.blocked.map((b) => b.id), ['k2']);
  assert.equal(s.blocked[0].waits_on[0].id, 'f1', 'the Felix blocker is still named on the KBL row');
  // The rows outside the scope are kept, so a switch needs no new read of the log.
  assert.equal(s.everything?.items.length, items.length);
});

test('switching projects clears the marks and the open item, and rescopes at once', () => {
  let s = load({ ...base, project: KBL });
  s = reduce(s, { type: 'marks', ids: ['k1', 'k2'] });
  s = reduce(s, { type: 'open', id: 'k1' });
  s = reduce(s, { type: 'query', query: 'item' });
  s = reduce(s, { type: 'project', project: FELIX });
  assert.deepEqual(s.items.map((i) => i.id), ['f1', 'f2']);
  assert.deepEqual([s.marked, s.open, s.selected], [[], null, null], 'no bulk action or panel acts on the other project');
  assert.equal(s.query, 'item', 'the search and the view stay');
  assert.deepEqual(s.blocked.map((b) => b.id), ['f2']);
  const all = reduce(s, { type: 'project', project: null });
  assert.equal(all.items.length, items.length);
});

test('a new read keeps the scope and drops a mark that left it', () => {
  let s = load({ ...base, project: KBL });
  s = reduce(s, { type: 'marks', ids: ['k1'] });
  const moved = items.map((i) => (i.id === 'k1' ? { ...i, project: FELIX } : i));
  s = reduce(s, { type: 'items', items: moved, blocked, overlaps: new Map() });
  assert.deepEqual(s.items.map((i) => i.id), ['k2', 'k3']);
  assert.deepEqual(s.marked, []);
});

test('Unassigned is a scope of its own', () => {
  const s = load({ ...base, project: UNASSIGNED });
  assert.deepEqual(s.items.map((i) => i.id), ['u1']);
});

test('a project the log does not have is unavailable and shows nothing, never every project', () => {
  const s = load({ ...base, project: 'github:someone/gone' });
  assert.equal(s.items.length, 0);
  assert.equal(projectKnown(s.everything?.items ?? [], s.project, true), false);
  assert.equal(projectKnown(s.everything?.items ?? [], s.project, false), true, 'nothing is unavailable before the log is read');
  assert.equal(projectKnown(items, KBL, true), true);
  assert.equal(projectKnown(items, null, true), true);
});

test('the scope survives Home, refresh and a copied link, and a saved view never changes it', () => {
  const home = toAddress('?room=kbl', { view: 'home', query: '', open: null, feature: null, layout: 'list', filters: {}, project: KBL });
  assert.equal(fromAddress(home).project, KBL, 'Home keeps the scope');
  assert.ok(home.includes('room=kbl'));
  const list = toAddress('', { view: 'blocked', query: 'x', open: 'k2', feature: null, layout: 'board', filters: { tier: '1' }, project: KBL });
  const back = fromAddress(list);
  assert.deepEqual([back.project, back.view, back.open, back.query], [KBL, 'blocked', 'k2', 'x']);
  assert.equal(fromAddress(toAddress(list, { ...back, project: null })).project, undefined, 'All projects has no parameter');
  // A saved view from before projects, or one saved under another project, opens in the current scope.
  const s = reduce(load({ ...base, project: KBL }), { type: 'openView', search: 'view=blocked&project=github%3Agetfelix%2Ffelix' });
  assert.equal(s.project, KBL);
  assert.deepEqual(s.items.map((i) => i.id), ['k1', 'k2', 'k3']);
});

test('features are scoped by their own repo, and the count follows', () => {
  const feature = (id: string, repo: string | null) => ({ id, title: id, source: repo ? 'github' : null, repo }) as unknown as FeatureRow;
  const features = [feature('fa', 'GetFelix/KBL'), feature('fb', 'GetFelix/felix'), feature('fc', null)];
  let s = reduce({ ...base, project: KBL }, { type: 'features', count: 3, features });
  assert.deepEqual([s.features?.map((f) => f.id), s.featureCount], [['fa'], 1]);
  s = reduce(s, { type: 'project', project: null });
  assert.deepEqual([s.features?.map((f) => f.id), s.featureCount], [['fa', 'fb', 'fc'], 3]);
  s = reduce(s, { type: 'project', project: UNASSIGNED });
  assert.deepEqual(s.features?.map((f) => f.id), ['fc']);
  // An open feature closes when the scope moves away from it, and stays open when it does not.
  const open = reduce(reduce(s, { type: 'project', project: null }), { type: 'feature', id: 'fa' });
  assert.equal(reduce(open, { type: 'project', project: KBL }).feature, 'fa');
  const away = reduce(open, { type: 'project', project: FELIX });
  assert.deepEqual([away.view, away.feature], ['features', null]);
});

test('an unsaved draft is kept under its document key, whatever project is shown', () => {
  const key = draftKey('https://kbl.test', 'fa', 'gab', 3, 'abc');
  assert.ok(!key.includes('github:'), 'no project in the key, so a switch neither hides nor moves the draft');
});
