import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { test } from 'node:test';
import { GRAPH_BUDGET_MS, GRAPH_ITEMS, GRAPH_LINKS } from '../check/budget.mjs';
import {
  chainOf,
  decodeGraph,
  drawn,
  edgePath,
  encodeGraph,
  extent,
  filterText,
  listGroups,
  MAX_DRAWN,
  neighbour,
  NO_GRAPH,
  nodeLabel,
  parseGraph,
  shown,
  statusesIn,
  statusOf,
  tabOrder,
  waitText,
  type FeatureGraph,
  type GraphNode,
} from '../src/feature-graph.ts';
import { featureReader } from '../src/feature-read.ts';
import { COMMANDS, commandFor } from '../src/keys.ts';
import { fromAddress, reduce, toAddress, type ViewState } from '../src/state.ts';
import { entries } from '../src/ui/palette-view.ts';

const { Folder } = createRequire(import.meta.url)('../.wasm-node/kbl_wasm.js');
const encoder = new TextEncoder();

function log() {
  const f = new Folder();
  let at = 0;
  const send = (r: object) => assert.ok(f.apply(at++, encoder.encode(JSON.stringify({ v: 30, at_ms: 1000 + at, by: 'ana', actor: 'person', ...r }))), JSON.stringify(r));
  return { f, send };
}

/** A feature f1 with t1 to t6: t2 and t5 wait on t1, t3 and t4 on t2, and t6 waits on nothing. */
function chain() {
  const { f, send } = log();
  send({ kind: 'format_raised', to: 30 });
  send({ kind: 'feature_created', item: 'f1', title: 'Retention', owner: 'ana', source: 'github', repo: 'GetFelix/felix', items: 60, max_depth: 4 });
  for (const t of ['t1', 't2', 't3', 't4', 't5', 't6']) send({ kind: 'proposed', item: t, parent: 'f1', key: t, work: 'test', title: `Item ${t}` });
  for (const [a, b] of [['t2', 't1'], ['t3', 't2'], ['t4', 't2'], ['t5', 't1']] as const) send({ kind: 'linked', item: a, to: b });
  const read = () => parseGraph(f.feature_graph_json('f1'))!;
  return { f, send, read };
}

const node = (id: string, over: Partial<GraphNode> = {}): GraphNode => ({ id, title: id, stage: 'ready', stale: false, holder: null, needs: null, cycle: false, behind_cycle: false, col: 0, row: 0, holds: 0, critical: false, chain: null, waits: [], outside: null, ...over });
const graph = (nodes: GraphNode[], edges: [string, string, boolean?][] = [], ready: string[] = []): FeatureGraph => ({
  id: 'f1',
  columns: 1,
  rows: 1,
  cyclic: [],
  behind_cycle: [],
  critical: [],
  ready,
  nodes,
  edges: edges.map(([from, to, held = true]) => ({ from, to, kind: 'hard' as const, held, release: false })),
  edges_omitted: 0,
});

test('the wasm graph lays out columns, names the critical path and orders what is ready', () => {
  const { f, read } = chain();
  const g = read();
  assert.equal(f.feature_graph_json('t1'), 'null', 'only a feature has a graph');
  assert.equal(f.feature_graph_json('nope'), 'null');
  assert.deepEqual(g.nodes.map((n) => [n.id, n.col]), [['t1', 0], ['t2', 1], ['t3', 2], ['t4', 2], ['t5', 1], ['t6', 0]]);
  assert.deepEqual(g.critical, ['t1', 't2', 't3']);
  // t1 is on the critical path and holds four; t6 holds nothing.
  assert.deepEqual(g.ready, ['t1', 't6']);
  const by = Object.fromEntries(g.nodes.map((n) => [n.id, n]));
  assert.equal(by.t1!.holds, 4);
  assert.deepEqual(by.t4!.chain, ['t1', 't2']);
  assert.deepEqual(by.t3!.waits, ['t2']);
  assert.deepEqual(g.nodes.map((n) => statusOf(n)), ['ready', 'blocked', 'blocked', 'blocked', 'blocked', 'ready']);
  assert.equal(new Set(g.nodes.filter((n) => n.col === 2).map((n) => n.row)).size, 2, 'rows in a column differ');
});

test('finishing the first item frees its dependents and moves the critical path, with no new layout', () => {
  const { f, send, read } = chain();
  read();
  assert.equal(f.graph_layout_builds(), 1);
  send({ kind: 'closed', item: 't1', why: 'merged' });
  const g = read();
  const by = Object.fromEntries(g.nodes.map((n) => [n.id, n]));
  assert.equal(statusOf(by.t1!), 'done');
  assert.equal(statusOf(by.t2!), 'ready');
  assert.deepEqual(g.critical, ['t2', 't3']);
  assert.deepEqual(g.edges.filter((e) => !e.held).map((e) => `${e.from}>${e.to}`), ['t1>t2', 't1>t5']);
  assert.equal(by.t1!.holds, 0);
  assert.equal(f.graph_layout_builds(), 1, 'a status change restyles nodes and lays out nothing');
});

test('a new link lays the graph out again, and the picture equals a fresh load of the same log', () => {
  const live = chain();
  live.read();
  live.send({ kind: 'linked', item: 't6', to: 't5' });
  const g = live.read();
  assert.equal(live.f.graph_layout_builds(), 2);
  assert.equal(g.nodes.find((n) => n.id === 't6')!.col, 2);
  const fresh = chain();
  fresh.send({ kind: 'linked', item: 't6', to: 't5' });
  const place = (x: FeatureGraph) => x.nodes.map((n) => [n.id, n.col, n.row]);
  assert.deepEqual(place(g), place(fresh.read()));
});

test('a link to an item under another feature is named, and the other feature has a graph of its own', () => {
  const { send, read } = chain();
  send({ kind: 'feature_created', item: 'f2', title: 'Other', owner: 'ana', source: 'github', repo: 'GetFelix/felix', items: 60, max_depth: 4 });
  send({ kind: 'proposed', item: 'u1', parent: 'f2', key: 'u1', work: 'test', title: 'Elsewhere' });
  send({ kind: 'linked', item: 't6', to: 'u1' });
  const t6 = read().nodes.find((n) => n.id === 't6')!;
  assert.deepEqual(t6.outside, ['u1']);
  assert.match(waitText(t6), /u1, under another feature/);
});

test('a title the log carries is plain text in the graph', () => {
  const { send, f } = chain();
  send({ kind: 'proposed', item: 't7', parent: 'f1', key: 't7', work: 'test', title: 'evil‮title' });
  const g = parseGraph(f.feature_graph_json('f1'))!;
  assert.ok(!g.nodes.find((n) => n.id === 't7')!.title.includes('‮'));
});

test('two hundred items and a thousand links lay out inside the budget', () => {
  const times: number[] = [];
  for (let run = 0; run < 3; run++) {
    const { f, send } = log();
    send({ kind: 'format_raised', to: 30 });
    send({ kind: 'feature_created', item: 'big', title: 'Big', owner: 'ana', source: 'github', repo: 'GetFelix/felix', items: 200, max_depth: 6 });
    const ids = Array.from({ length: GRAPH_ITEMS }, (_, i) => `n${String(i).padStart(3, '0')}`);
    for (const id of ids) send({ kind: 'proposed', item: id, parent: 'big', key: id, work: 'test', title: id });
    const wanted: [string, string][] = [];
    for (let i = 1; i < ids.length; i++) for (const back of [1, 2, 3, 5, 8, 13, 21, 34]) if (i - back >= 0) wanted.push([ids[i]!, ids[i - back]!]);
    assert.ok(wanted.length >= GRAPH_LINKS, `${wanted.length} possible links`);
    for (const [item, to] of wanted.slice(0, GRAPH_LINKS)) send({ kind: 'linked', item, to });
    const start = performance.now();
    const g = parseGraph(f.feature_graph_json('big'))!;
    times.push(performance.now() - start);
    assert.equal(g.nodes.length, GRAPH_ITEMS);
    assert.equal(g.edges.length, GRAPH_LINKS);
  }
  const best = Math.min(...times);
  const limit = process.env.CI ? GRAPH_BUDGET_MS.ci : GRAPH_BUDGET_MS.developer;
  console.log(`# graph of ${GRAPH_ITEMS} items: ${best.toFixed(1)} ms, budget ${limit} ms`);
  assert.ok(best < limit, `${best.toFixed(1)} ms over the ${limit} ms budget`);
});

test('a cycle is marked on its items and in words, and what only waits on it is told apart', () => {
  const x = node('x', { cycle: true, stage: 'blocked', waits: ['y'] });
  const w = node('w', { behind_cycle: true, stage: 'blocked', waits: ['y'] });
  assert.match(waitText(x), /is on a dependency cycle/);
  assert.match(nodeLabel(x), /on a dependency cycle/);
  assert.match(waitText(w), /waits on a dependency cycle/);
  assert.ok(!waitText(w).includes('is on a'));
});

test('a cycle in the log reads as a cycle in the wasm graph, and downstream items are not on it', () => {
  // The fold refuses a link that would close a cycle, so an old or crafted log is the only way to one.
  const g = parseGraph(JSON.stringify({ id: 'f1', columns: 1, rows: 1, cyclic: ['x'], behind_cycle: ['w'], critical: [], ready: [], nodes: [node('x', { cycle: true }), node('w', { behind_cycle: true })], edges: [], edges_omitted: 0 }))!;
  assert.deepEqual([g.nodes[0]!.cycle, g.nodes[1]!.cycle, g.nodes[1]!.behind_cycle], [true, false, true]);
});

test('a status, a failed check and a stale item are told apart, and finished work beats both', () => {
  assert.equal(statusOf(node('a', { stage: 'needs_you', needs: 'check_failed' })), 'failed');
  assert.equal(statusOf(node('a', { stage: 'ready', stale: true })), 'stale');
  assert.equal(statusOf(node('a', { stage: 'done', stale: true })), 'done');
  assert.equal(statusOf(node('a', { stage: 'needs_you', needs: 'question' })), 'needs_you');
  assert.equal(statusOf(node('a', { stage: 'from_a_newer_build' })), 'triage');
});

test('the filters keep what matches all of them, and say so in words', () => {
  const g = graph([node('a', { stage: 'blocked', critical: true }), node('b', { stage: 'blocked' }), node('c', { stage: 'done' })]);
  assert.deepEqual(shown(g, { ...NO_GRAPH, status: 'blocked' }).map((n) => n.id), ['a', 'b']);
  assert.deepEqual(shown(g, { ...NO_GRAPH, blocked: true, critical: true }).map((n) => n.id), ['a']);
  assert.deepEqual(statusesIn(g), ['blocked', 'done']);
  assert.equal(filterText({ ...NO_GRAPH, status: 'blocked', critical: true }), 'status blocked, critical path only');
  assert.equal(filterText(NO_GRAPH), '');
});

test('the list groups Ready in start order, then Blocked, Held and Done, and drops no item', () => {
  const g = graph(
    [node('a'), node('b', { holds: 2 }), node('c', { stage: 'blocked', waits: ['b'] }), node('d', { stage: 'held', holder: 'w1' }), node('e', { stage: 'done' }), node('f', { stage: 'in_review' }), node('g', { stage: 'closed' })],
    [['b', 'c']],
    ['b', 'a'],
  );
  const groups = listGroups(g, g.nodes);
  assert.deepEqual(groups.map((x) => [x.key, x.rows.map((r) => r.id)]), [['ready', ['b', 'a']], ['blocked', ['c']], ['held', ['d']], ['done', ['e', 'g']], ['other', ['f']]]);
  assert.equal(groups.flatMap((x) => x.rows).length, g.nodes.length);
  assert.deepEqual(listGroups(g, shown(g, { ...NO_GRAPH, blocked: true })).map((x) => x.key), ['blocked']);
});

test('a blocked row names what it waits for, and a node reads as one sentence', () => {
  const n = node('t3', { stage: 'blocked', waits: ['t2'], holds: 1, critical: true, title: 'Write tests' });
  assert.equal(waitText(n), 'waits for t2 (depends on)');
  assert.equal(nodeLabel(n), 't3: Write tests, Blocked, waits for t2 (depends on), holds back 1, on the critical path');
  assert.equal(waitText(node('x')), '');
});

test('the chain behind an item is the open work that must finish first', () => {
  const g = graph([node('a'), node('b', { chain: ['a'] }), node('c', { chain: ['a', 'b'] })]);
  assert.deepEqual([...chainOf(g, 'c')].sort(), ['a', 'b', 'c']);
  assert.deepEqual([...chainOf(g, 'a')], ['a']);
  assert.equal(chainOf(g, 'zzz').size, 0);
});

test(`past ${MAX_DRAWN} items finished work folds into one cell per run and a click shows it again`, () => {
  const nodes = Array.from({ length: MAX_DRAWN + 10 }, (_, i) => node(`n${i}`, { stage: i < 12 ? 'done' : 'ready', col: i % 7, row: Math.floor(i / 7) }));
  // n0 to n5 are one run of finished work; n6 and n7 are another; the rest of the finished items stand alone.
  const edges: [string, string][] = [['n0', 'n1'], ['n1', 'n2'], ['n2', 'n3'], ['n3', 'n4'], ['n4', 'n5'], ['n6', 'n7'], ['n5', 'n20']];
  const g = graph(nodes, edges);
  const d = drawn(g, g.nodes);
  const folded = d.nodes.filter((c) => !c.node);
  assert.deepEqual(folded.map((c) => c.folded.length).sort((a, b) => a - b), [1, 1, 1, 1, 2, 6]);
  assert.ok(d.nodes.length < nodes.length - 5);
  assert.ok(d.edges.some((e) => e.from.startsWith('folded:') && e.to === 'n20'), 'a link out of a run leaves its folded cell');
  assert.ok(d.edges.every((e) => e.from !== e.to));
  const open = drawn(g, g.nodes, new Set(['n3']));
  assert.ok(open.nodes.some((c) => c.id === 'n0') && !open.nodes.some((c) => c.folded.includes('n0')));
  // Under the limit nothing folds.
  const few = graph(nodes.slice(0, 10));
  assert.ok(drawn(few, few.nodes).nodes.every((c) => c.node));
});

test('arrow keys follow a link back or on, and step within a column', () => {
  const g = graph([node('a', { col: 0, row: 0 }), node('b', { col: 1, row: 0 }), node('c', { col: 1, row: 1 })], [['a', 'b'], ['a', 'c']]);
  const d = drawn(g, g.nodes);
  assert.equal(neighbour(d.nodes, d.edges, 'a', 'ArrowRight'), 'b');
  assert.equal(neighbour(d.nodes, d.edges, 'c', 'ArrowLeft'), 'a');
  assert.equal(neighbour(d.nodes, d.edges, 'b', 'ArrowDown'), 'c');
  assert.equal(neighbour(d.nodes, d.edges, 'b', 'ArrowUp'), null);
  assert.equal(neighbour(d.nodes, d.edges, 'a', 'ArrowLeft'), null);
  assert.deepEqual(tabOrder(d.nodes).map((c) => c.id), ['a', 'b', 'c']);
});

test('the drawing is sized to its columns and rows, and a link runs from the right edge to the left', () => {
  assert.deepEqual(extent([]), { w: 32, h: 32 });
  const e = extent([{ col: 2, row: 1 }]);
  assert.ok(e.w > extent([{ col: 1, row: 1 }]).w && e.h > extent([{ col: 2, row: 0 }]).h);
  assert.match(edgePath({ col: 0, row: 0 }, { col: 1, row: 0 }), /^M\d+ \d+C/);
});

test('the graph tab is in the address and nowhere else', () => {
  const view = { view: 'features' as const, feature: 'f1', open: null, query: '', filters: {}, layout: 'list' as const };
  assert.equal(toAddress('', { ...view, graph: NO_GRAPH }), '?view=features&feature=f1');
  const v = { tab: 'graph' as const, mode: 'list' as const, status: 'blocked' as const, blocked: true, critical: true, node: 't3' };
  const search = toAddress('?room=r', { ...view, graph: v });
  assert.equal(search, '?room=r&view=features&feature=f1&tab=graph&gview=list&status=blocked&blocked=1&critical=1&node=t3');
  assert.deepEqual(fromAddress(search).graph, v);
  assert.deepEqual(fromAddress('?view=features&feature=f1&tab=graph').graph, { tab: 'graph', mode: 'graph' });
  assert.equal(toAddress(search, { ...view, feature: null, view: 'all', graph: v }), '?room=r&view=all', 'leaving the feature drops the graph');
  assert.equal(fromAddress('?tab=graph&status=blocked').graph, undefined, 'no feature, no graph tab');
  assert.deepEqual(decodeGraph('?tab=graph&status=nonsense&node='), { tab: 'graph', mode: 'graph' }, 'an unknown status is dropped');
  assert.equal(encodeGraph('?a=1', v, null), 'a=1');
});

test('opening another feature starts on its overview, and a read of the same one keeps the tab', () => {
  const s = { feature: 'f1', graph: { tab: 'graph', mode: 'list' }, featureGraph: { id: 'f1' } } as unknown as ViewState;
  assert.deepEqual(reduce(s, { type: 'feature', id: 'f1' }).graph, s.graph);
  const other = reduce(s, { type: 'feature', id: 'f2' });
  assert.deepEqual(other.graph, NO_GRAPH);
  assert.equal(other.featureGraph, undefined);
  assert.deepEqual(reduce(s, { type: 'graph', graph: { status: 'ready', node: undefined } }).graph, { tab: 'graph', mode: 'list', status: 'ready', node: undefined });
});

test('the graph is read only while its tab is open, and only again when it changed', () => {
  const { f, send } = chain();
  let calls = 0;
  const source = { featureCount: () => f.feature_count(), featuresJson: () => f.features_json(), featureJson: (id: string) => f.feature_json(id), featureGraphJson: (id: string) => (calls++, f.feature_graph_json(id)) };
  let view: Parameters<typeof featureReader>[1] extends () => infer R ? R : never = { view: 'features', feature: 'f1', tracker: { kind: 'signed-out' }, graph: NO_GRAPH };
  const got: { graph?: FeatureGraph | null }[] = [];
  const read = featureReader(source, () => view, () => false, (r) => got.push(r));
  read();
  assert.equal(calls, 0, 'the overview reads no graph');
  view = { ...view, graph: { tab: 'graph', mode: 'graph' } };
  read();
  assert.equal(calls, 1);
  assert.equal(got.at(-1)?.graph?.nodes.length, 6);
  const first = got.at(-1)!.graph;
  read();
  assert.equal(got.at(-1)!.graph, first, 'the same text hands the store the same graph');
  send({ kind: 'closed', item: 't1', why: 'merged' });
  read();
  assert.notEqual(got.at(-1)!.graph, first);
});

test('the palette offers the graph on a feature page only, and no key is taken for it', () => {
  const base = { items: [], saved: [], filters: {}, view: 'features', feature: 'f1', features: [], tracker: { kind: 'signed-out' } } as unknown as ViewState;
  assert.ok(entries(base).some((e) => e.key === 'cmd:featureGraph'));
  assert.ok(!entries({ ...base, view: 'all', feature: null }).some((e) => e.key === 'cmd:featureGraph'));
  assert.deepEqual(COMMANDS.find((c) => c.id === 'featureGraph')!.keys, []);
  // V, which switches list and board elsewhere, is the one key that switches the graph and its list.
  assert.equal(commandFor({ key: 'v', metaKey: false, ctrlKey: false, altKey: false, inText: false }, true), 'layout');
});

test('a derived edge reaches the page with its reason, and the words name it apart from depends on', () => {
  const { f, send } = log();
  send({ kind: 'format_raised', to: 31, v: 31 });
  send({ kind: 'feature_created', item: 'f1', title: 'Retention', owner: 'ana', source: 'github', repo: 'GetFelix/felix', items: 60, max_depth: 4 });
  for (const t of ['t1', 't2', 't3']) send({ kind: 'proposed', item: t, parent: 'f1', key: t, work: 'test', title: `Item ${t}` });
  send({ kind: 'doc_linked', item: 'f1', a: 1, doc_kind: 'api', repo: 'GetFelix/felix', path: 'api/a.yaml', title: 'A', v: 31 });
  send({ kind: 'item_doc_linked', item: 't1', a: 1, role: 'changes', v: 31 });
  send({ kind: 'item_doc_linked', item: 't2', a: 1, role: 'reads', v: 31 });
  send({ kind: 'linked', item: 't3', to: 't1' });
  const g = parseGraph(f.feature_graph_json('f1'))!;
  const derived = g.edges.filter((e) => e.kind === 'derived');
  assert.equal(derived.length, 1);
  assert.deepEqual([derived[0].from, derived[0].to], ['t1', 't2']);
  assert.match(derived[0].reason ?? '', /t1 changes api\/a.yaml, which t2 reads/);
  assert.equal(g.edges.filter((e) => e.kind === 'hard').length, 1);
  const t2 = g.nodes.find((n) => n.id === 't2')!;
  assert.match(waitText(t2), /waits for t1 \(derived: t1 changes api\/a.yaml, which t2 reads\)/);
  assert.ok(!waitText(t2).includes('(depends on)'));
  const t3 = g.nodes.find((n) => n.id === 't3')!;
  assert.equal(waitText(t3), 'waits for t1 (depends on)');
});
