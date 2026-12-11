import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { test } from 'node:test';
import { nextMode } from '../src/doc-editor.ts';
import type { DocRow } from '../src/feature-docs.ts';
import { COMMANDS } from '../src/keys.ts';
import {
  editText,
  enumEdit,
  enumValues,
  graphLines,
  itemsEdit,
  keywordEdit,
  linkedPaths,
  mergeProblems,
  modelProblems,
  nameProblem,
  readForm,
  readGraph,
  refChoices,
  relativePath,
  typeWords,
  type Edit,
  type Form,
  type ModelCore,
} from '../src/model-form.ts';

const core = createRequire(import.meta.url)('../.wasm-node/kbl_wasm.js') as ModelCore;

const doc = (a: number, path: string, kind: DocRow['kind'] = 'model', repo = 'acme/shop'): DocRow => ({ a, kind, repo, path, title: path, by: 'ana', read: null, error: null, failing: false });

const YAML = `type: object
required: [id]
properties:
  id:
    type: string
    description: Order number
  total:
    type: number
  lines:
    type: array
    items:
      $ref: '#/$defs/Line'
$defs:
  Line:
    type: object
    properties:
      sku:
        type: string
`;

/** Applies a change the way the textarea does: offsets in UTF-16 units. */
function apply(text: string, path: string, e: Edit): string {
  const r = editText(core, path, text, e);
  assert.ok(!('error' in r), JSON.stringify(r));
  return text.slice(0, r.start) + r.text + text.slice(r.end);
}

test('the form reads each schema and its fields from the text', () => {
  const r = readForm(core, 'models/order.yaml', YAML);
  assert.ok('form' in r);
  const f: Form = r.form;
  assert.equal(f.syntax, 'yaml');
  assert.deepEqual(f.schemas.map((s) => [s.name, s.pointer]), [['Root', ''], ['Line', '/$defs/Line']]);
  const id = f.schemas[0].fields.find((x) => x.name === 'id')!;
  assert.equal(id.required, true);
  assert.equal(id.description, 'Order number');
  assert.equal(typeWords(f.schemas[0].fields.find((x) => x.name === 'lines')!), 'list of #/$defs/Line');
});

test('an empty or broken text says why there is no form', () => {
  assert.match((readForm(core, 'm.yaml', '  \n') as { error: string }).error, /empty/);
  assert.match((readForm(core, 'm.json', '{"a":') as { error: string }).error, /does not parse/);
});

test('a form change replaces only what it changes, in UTF-16 units', () => {
  const text = `description: Ünïcode 🎉 order\n${YAML}`;
  const f = (readForm(core, 'm.yaml', text) as { form: Form }).form;
  const total = f.schemas[0].fields.find((x) => x.name === 'total')!;
  const next = apply(text, 'm.yaml', keywordEdit(total, 'type', 'integer')!);
  assert.equal(next, text.replace('    type: number', '    type: integer'));
  const named = apply(next, 'm.yaml', { op: 'rename_field', schema: '', from: 'id', to: 'number' });
  assert.match(named, /required: \[number\]/);
  assert.match(named, /\n  number:\n    type: string/);
});

test('emptying a box takes the keyword out, and a box left as it was changes nothing', () => {
  const f = (readForm(core, 'm.yaml', YAML) as { form: Form }).form;
  const id = f.schemas[0].fields[0];
  assert.deepEqual(keywordEdit(id, 'description', ''), { op: 'remove', pointer: '/properties/id/description' });
  assert.equal(keywordEdit(id, 'description', 'Order number'), undefined);
  assert.deepEqual(keywordEdit(id, '$ref', '#/$defs/Line'), { op: 'set', pointer: '/properties/id/$ref', value: '#/$defs/Line' });
  assert.deepEqual(enumEdit(id, ' new, paid,new ,'), { op: 'set', pointer: '/properties/id/enum', value: ['new', 'paid'] });
  assert.equal(enumEdit(id, ' , '), undefined);
  assert.deepEqual(enumValues('a, b, a'), ['a', 'b']);
  const lines = f.schemas[0].fields.find((x) => x.name === 'lines')!;
  assert.equal(itemsEdit(lines, 'string'), undefined, 'items that refer to a schema are left to the text');
});

test('a whole sequence of form changes leaves a file that reads back the same way', () => {
  let t = YAML;
  t = apply(t, 'm.yaml', { op: 'add_field', schema: '', name: 'status', type: 'string' });
  t = apply(t, 'm.yaml', { op: 'set', pointer: '/properties/status/enum', value: ['new', 'paid'] });
  t = apply(t, 'm.yaml', { op: 'required', schema: '', name: 'status', on: true });
  t = apply(t, 'm.yaml', { op: 'add_def', name: 'Money', type: 'object' });
  t = apply(t, 'm.yaml', { op: 'set', pointer: '/properties/total/$ref', value: '#/$defs/Money' });
  t = apply(t, 'm.yaml', { op: 'remove_field', schema: '/$defs/Line', name: 'sku' });
  const f = (readForm(core, 'm.yaml', t) as { form: Form }).form;
  const status = f.schemas[0].fields.find((x) => x.name === 'status')!;
  assert.deepEqual([status.required, status.enum], [true, ['new', 'paid']]);
  assert.equal(f.schemas[0].fields.find((x) => x.name === 'total')!.ref, '#/$defs/Money');
  assert.deepEqual(f.schemas.map((s) => s.name), ['Root', 'Line', 'Money']);
  assert.deepEqual(modelProblems(core, 'm.yaml', t, []), []);
});

test('a refused change says why and changes nothing', () => {
  const r = editText(core, 'm.yaml', YAML, { op: 'add_field', schema: '', name: 'id', type: 'string' });
  assert.ok('error' in r);
  assert.match(r.error, /already a field named id/);
});

test('references to another file are written relative to this one, and only linked files pass', () => {
  assert.equal(relativePath('models/order.yaml', 'models/money.json'), 'money.json');
  assert.equal(relativePath('models/order.yaml', 'shared/money.json'), '../shared/money.json');
  assert.equal(relativePath('order.yaml', 'models/money.json'), 'models/money.json');
  const own = doc(1, 'models/order.yaml');
  const docs = [own, doc(2, 'shared/money.json'), doc(3, 'specs/order.md', 'spec'), doc(4, 'models/x.json', 'model', 'acme/other')];
  assert.deepEqual(linkedPaths(own, docs), ['shared/money.json', 'specs/order.md']);
  const f = (readForm(core, own.path, YAML) as { form: Form }).form;
  assert.deepEqual(refChoices(own, f, docs).map((c) => c.value), ['#/$defs/Line', '../shared/money.json']);
  const text = YAML.replace("$ref: '#/$defs/Line'", '$ref: ../shared/money.json');
  assert.deepEqual(modelProblems(core, own.path, text, linkedPaths(own, docs)), []);
  const unlinked = modelProblems(core, own.path, text, []);
  assert.equal(unlinked.length, 1);
  assert.equal(unlinked[0].line, 12);
  assert.match(unlinked[0].message, /not a linked artifact/);
  assert.equal(unlinked[0].link, 'shared/money.json', 'the problem names the repo path the page offers to link');
});

test('a broken JSON file is reported once, not by both checks', () => {
  const base = [{ line: 1, message: 'This is not valid JSON: x' }];
  assert.deepEqual(mergeProblems(base, modelProblems(core, 'm.json', '{"a":', []), 50), base);
  const model = [{ line: 2, message: 'm' }];
  assert.deepEqual(mergeProblems([], model, 50), model);
  assert.equal(mergeProblems([], Array.from({ length: 60 }, () => ({ line: 1, message: 'm' })), 50).length, 50);
});

test('the reference graph has the same facts as its list', () => {
  const g = readGraph(core, 'm.yaml', YAML)!;
  assert.deepEqual(graphLines(g), ['Root refers to Line']);
  const [from, to] = g.edges[0];
  assert.ok(g.nodes[to].col < g.nodes[from].col, 'what is referred to sits to the left');
  assert.equal(readGraph(core, 'm.yaml', ''), null);
});

test('names the form refuses before asking the core', () => {
  assert.match(nameProblem('', []), /name/);
  assert.match(nameProblem(' id', []), /space/);
  assert.match(nameProblem('id', ['id']), /already/);
  assert.equal(nameProblem('id2', ['id']), '');
});

test('the mode key goes through text, form and preview for a model or an API, and text and preview for a spec', () => {
  assert.deepEqual([nextMode('text', 'model'), nextMode('form', 'model'), nextMode('preview', 'model')], ['form', 'preview', 'text']);
  assert.deepEqual([nextMode('text', 'spec'), nextMode('preview', 'spec')], ['preview', 'text']);
  assert.deepEqual([nextMode('text', 'api'), nextMode('form', 'api'), nextMode('preview', 'api')], ['form', 'preview', 'text']);
  // A flow has a preview (its list form) and no form.
  assert.deepEqual([nextMode('text', 'flow'), nextMode('preview', 'flow')], ['preview', 'text']);
  assert.match(COMMANDS.find((c) => c.id === 'docMode')!.label, /form/);
});
