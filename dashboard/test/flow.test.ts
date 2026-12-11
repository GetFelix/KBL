import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { test } from 'node:test';
import {
  bindingText,
  diagramNote,
  flowHref,
  flowsOf,
  itemsText,
  itemStatus,
  labelOf,
  parseFlowPreview,
  parseFlowRead,
  readWhole,
  STEP_WORDS,
  stepStatus,
  unsupportedKinds,
  UNSUPPORTED_LINE,
  UNSUPPORTED_WORDS,
  type FlowOverlay,
  type StepStatus,
} from '../src/flow.ts';
import { parsePage } from '../src/features.ts';
import { hasForm, hasPreview } from '../src/doc-editor.ts';
import { COMMANDS } from '../src/keys.ts';
import type { ViewState } from '../src/state.ts';
import { entries } from '../src/ui/palette-view.ts';

const { Folder, flow_read } = createRequire(import.meta.url)('../.wasm-node/kbl_wasm.js');
const encoder = new TextEncoder();
const golden = new URL('../../wasm/golden/', import.meta.url);

const HOSTILE = `flowchart LR
  %% kbl A -> api/orders.yaml#GET /orders
  %% kbl B -> docs/orders.md
  A["<img src=x onerror=alert(1)>"] -->|<script>alert(1)</script>| B(Keep a‮ week)
  click A "javascript:alert(1)"
`;

/** The format 31 golden log with a flow doc linked and read: A bound to the API (doc 1), B to docs/orders.md (doc 3). */
function flowFolder() {
  const f = new Folder();
  const lines = readFileSync(new URL('format_31.jsonl', golden), 'utf8').trimEnd().split('\n');
  lines.push(
    '{"v":31,"at_ms":9000,"by":"ana","actor":"person","kind":"doc_linked","item":"f1","a":4,"doc_kind":"flow","repo":"GetFelix/felix","path":"docs/order.mmd","title":"Order flow"}',
    '{"v":31,"at_ms":9010,"by":"tracker","actor":"tracker","kind":"doc_read","item":"f1","a":4,"commit":"7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3","digest":"b-ZTG6QmFr2eA5jOJ5Fwp9dyEtYcHYvccC4CL3S_2RYLI","bytes":10,"summary":{"nodes":[{"id":"A","doc":"api/orders.yaml","section":"GET /orders"},{"id":"B","doc":"docs/orders.md"}]}}',
  );
  let at = 0;
  for (const l of lines) f.apply(at++, encoder.encode(l));
  return { f, apply: (rec: object) => assert.ok(f.apply(at++, encoder.encode(JSON.stringify({ v: 31, ...rec }))), JSON.stringify(rec)) };
}

test('a flow text reads as lists with every label kept as text and the unsupported features named', () => {
  const r = parseFlowRead(flow_read(HOSTILE))!;
  assert.equal(r.diagram.kind, 'flowchart');
  // The markup is the label's characters, to be put in a text node; the bidi override is gone.
  assert.equal(r.diagram.nodes.find((n) => n.id === 'A')!.label, '<img src=x onerror=alert(1)>');
  assert.equal(r.diagram.nodes.find((n) => n.id === 'B')!.label, 'Keep a week');
  assert.equal(r.diagram.edges[0]!.label, '<script>alert(1)</script>');
  assert.deepEqual(unsupportedKinds(r.diagram), ['html', 'click']);
  assert.equal(readWhole(r.diagram), false);
  assert.equal(UNSUPPORTED_LINE, 'This diagram uses features KBL does not draw. Open on GitHub.');
  for (const k of unsupportedKinds(r.diagram)) assert.ok(UNSUPPORTED_WORDS[k]);
  assert.deepEqual(r.bindings.map(bindingText), ['api/orders.yaml#GET /orders', 'docs/orders.md']);
  assert.equal(labelOf(r.diagram, 'B'), 'Keep a week (B)');
  assert.equal(labelOf(r.diagram, 'nope'), 'nope');
  assert.equal(diagramNote(r.diagram), 'A flowchart, LR: 2 nodes, 1 edge.');
});

test('a sequence diagram reads as participants and messages, and the binding problems carry their lines', () => {
  const r = parseFlowRead(flow_read('sequenceDiagram\n%% kbl\n%% kbl A -> ../x.md\nparticipant A as Alice\nA->>B: Hi\nNote over A,B: wave\n'))!;
  assert.equal(r.diagram.kind, 'sequence');
  assert.equal(readWhole(r.diagram), true);
  assert.equal(diagramNote(r.diagram), 'A sequence diagram: 2 participants, 1 message.');
  assert.deepEqual(r.problems.map((p) => p.line), [2, 3]);
  assert.deepEqual(r.diagram.notes.map((n) => [n.over, n.text]), [[['A', 'B'], 'wave']]);
  assert.equal(diagramNote(parseFlowRead(flow_read(''))!.diagram), 'The text has no diagram yet.');
  assert.equal(diagramNote(parseFlowRead(flow_read('pie\n "a": 1\n'))!.diagram), 'KBL reads flowcharts and sequence diagrams only.');
  assert.equal(parseFlowRead('not json'), null);
  assert.equal(parseFlowRead('{"x":1}'), null);
});

test('the page shows each bound step at the recorded status of the items that change its file', () => {
  const { f, apply } = flowFolder();
  const flows = flowsOf(parsePage(f.feature_json('f1')));
  assert.equal(flows.length, 1);
  const flow = flows[0]!;
  assert.deepEqual([flow.a, flow.path, flow.commit], [4, 'docs/order.mmd', '7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3']);
  assert.deepEqual(flow.steps.map((s) => [s.id, s.a]), [['A', 1], ['B', 3]]);
  const t2 = () => flowsOf(parsePage(f.feature_json('f1')))[0]!.steps[0]!.items.find((i) => i.item === 't2')!;
  assert.ok(t2(), 't2 changes the API');
  const before = itemStatus(t2());
  apply({ at_ms: 9020, by: 'w1', actor: 'agent', kind: 'claimed', item: 't2', attempt: 1, deadline_ms: 90000 });
  const after = flowsOf(parsePage(f.feature_json('f1')))[0]!;
  assert.deepEqual(itemStatus(after.steps[0]!.items.find((i) => i.item === 't2')!), { status: 'held', label: 'Held', glyph: '‖' });
  assert.notDeepEqual(before, itemStatus(t2()));
  // The step reads in progress once an item is held, with the word and the mark.
  assert.deepEqual(stepStatus(after.steps[0]!), { status: 'in_progress', ...STEP_WORDS.in_progress });
  assert.match(itemsText(after.steps[0]!.items), /held/);
  // The page's link to the file is GitHub's, at the commit ingest read, only for a GitHub feature.
  assert.equal(flowHref('github', flow), 'https://github.com/GetFelix/felix/blob/7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3/docs/order.mmd');
  assert.equal(flowHref(null, flow), null);
});

test('the editor preview reads an unsaved text against the page fold, and nothing for a file that is not linked', () => {
  const { f } = flowFolder();
  const p = parseFlowPreview(f.flow_preview('f1', 4, 'graph TD\n%% kbl X -> docs/orders.md#retention\n%% kbl Y -> docs/nowhere.md\nX --> Y\n'))!;
  assert.deepEqual(p.steps!.map((s) => [s.id, s.a, s.section ?? null]), [['X', 3, 'retention'], ['Y', null, null]]);
  assert.equal(stepStatus(p.steps![1]!).label, 'No items');
  assert.equal(itemsText(p.steps![1]!.items), 'No item changes this file.');
  assert.deepEqual(p.read, parseFlowRead(flow_read('graph TD\n%% kbl X -> docs/orders.md#retention\n%% kbl Y -> docs/nowhere.md\nX --> Y\n')));
  assert.equal(parseFlowPreview(f.flow_preview('f1', 99, 'graph TD')), null);
  assert.equal(parseFlowPreview(null), null);
});

test('every step status has its own word and mark, and an unknown one reads as no items', () => {
  const all = Object.keys(STEP_WORDS) as StepStatus[];
  assert.deepEqual(all, ['no_items', 'not_started', 'in_progress', 'blocked', 'done']);
  assert.equal(new Set(all.map((s) => STEP_WORDS[s].glyph)).size, all.length);
  assert.equal(new Set(all.map((s) => STEP_WORDS[s].label)).size, all.length);
  assert.equal(stepStatus({ status: 'later' as StepStatus }).status, 'no_items');
  assert.deepEqual(flowsOf(null), []);
  assert.deepEqual(flowsOf({}), []);
  const hostile = flowsOf({ flows: [{ a: 1, repo: 'o/r', path: 'a.mmd', title: 'x‮y', commit: null, steps: [] } as FlowOverlay] });
  assert.equal(hostile[0]!.title, 'xy');
});

test('a flow has a preview and no form, and the palette offers its flowcharts on a feature page only', () => {
  assert.equal(hasPreview('flow'), true);
  assert.equal(hasForm('flow'), false);
  const base = { items: [], saved: [], filters: {}, view: 'features', feature: 'f1', features: [], tracker: { kind: 'signed-out' } } as unknown as ViewState;
  assert.ok(entries(base).some((e) => e.key === 'cmd:flowcharts'));
  assert.ok(!entries({ ...base, view: 'all', feature: null }).some((e) => e.key === 'cmd:flowcharts'));
  assert.deepEqual(COMMANDS.find((c) => c.id === 'flowcharts')!.keys, []);
});
