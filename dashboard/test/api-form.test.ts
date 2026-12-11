import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { test } from 'node:test';
import {
  apiEditText,
  apiProblems,
  linkKind,
  mediaProblem,
  paramProblem,
  pathProblem,
  readApiForm,
  readApiPreview,
  relLines,
  requiredEdit,
  schemaChoices,
  schemaEdit,
  schemaValue,
  schemaWords,
  splitKey,
  statusProblem,
  textEdit,
  type ApiCore,
  type ApiEdit,
  type ApiForm,
} from '../src/api-form.ts';
import { hasForm, hasPreview } from '../src/doc-editor.ts';
import { kindFor, type DocRow, type DocsPage } from '../src/feature-docs.ts';

const core = createRequire(import.meta.url)('../.wasm-node/kbl_wasm.js') as ApiCore;

const doc = (a: number, path: string, kind: DocRow['kind'] = 'model', repo = 'acme/shop'): DocRow => ({ a, kind, repo, path, title: path, by: 'ana', read: null, error: null, failing: false, save: null, pr: null });

const PATH = 'api/orders.yaml';
const YAML = `# Orders.
openapi: 3.1.0
info:
  title: Orders
  version: '1'
servers:
  - url: https://api.example.com
paths:
  /orders:
    get:
      summary: List orders
      parameters:
        - name: limit
          in: query
          schema:
            type: integer
            format: int32
      responses:
        '200':
          description: The orders
          content:
            application/json:
              schema:
                $ref: ../models/order.json
`;

/** Applies a change the way the textarea does: offsets in UTF-16 units. */
function apply(text: string, e: ApiEdit, path = PATH): string {
  const r = apiEditText(core, path, text, e);
  assert.ok(!('error' in r), JSON.stringify(r));
  return text.slice(0, r.start) + r.text + text.slice(r.end);
}

const formOf = (text: string): ApiForm => (readApiForm(core, PATH, text) as { form: ApiForm }).form;

test('an API has a form and a preview', () => {
  assert.equal(hasForm('api'), true);
  assert.equal(hasPreview('api'), true);
});

test('the form reads paths, operations, parameters and responses from the text', () => {
  const f = formOf(YAML);
  assert.equal(f.version, '3.1.0');
  assert.deepEqual(f.paths.map((p) => p.path), ['/orders']);
  const op = f.paths[0].ops[0];
  assert.equal(op.key, 'GET /orders');
  assert.equal(op.params[0].name, 'limit');
  assert.equal(op.responses[0].content[0].schema?.ref, '../models/order.json');
  assert.deepEqual(f.shown, [{ key: 'servers', lines: ['https://api.example.com'], more: 0 }]);
  assert.match((readApiForm(core, PATH, ' ') as { error: string }).error, /empty/);
  assert.match((readApiForm(core, 'api/o.json', '{"a":') as { error: string }).error, /does not parse/);
});

test('a change in the form replaces only what it changes, in UTF-16 units', () => {
  const text = YAML.replace('title: Orders', 'title: Ünïcode 🎉 orders');
  const op = formOf(text).paths[0].ops[0];
  const next = apply(text, textEdit(`${op.pointer}/summary`, op.summary, 'All orders')!);
  assert.equal(next, text.replace('summary: List orders', 'summary: All orders'));
  assert.equal(textEdit(`${op.pointer}/summary`, op.summary, ' List orders '), undefined);
  assert.deepEqual(textEdit(`${op.pointer}/summary`, op.summary, ''), { op: 'remove', pointer: '/paths/~1orders/get/summary' });
});

test('a schema becomes a reference or a type, and a new type keeps the rest of a schema written here', () => {
  const f = formOf(YAML);
  const limit = f.paths[0].ops[0].params[0];
  assert.equal(schemaValue(limit.schema), 'type:integer');
  const e = schemaEdit(limit.schema, `${limit.pointer}/schema`, 'type:number');
  assert.deepEqual(e, { op: 'set', pointer: '/paths/~1orders/get/parameters/0/schema/type', value: 'number' });
  assert.match(apply(YAML, e!), /type: number\n {12}format: int32/);
  const media = f.paths[0].ops[0].responses[0].content[0];
  assert.equal(schemaValue(media.schema), 'ref:../models/order.json');
  assert.equal(schemaEdit(media.schema, `${media.pointer}/schema`, 'ref:../models/order.json'), undefined);
  const toType = schemaEdit(media.schema, `${media.pointer}/schema`, 'type:object')!;
  assert.deepEqual(toType, { op: 'schema', pointer: '/paths/~1orders/get/responses/200/content/application~1json/schema', type: 'object' });
  assert.match(apply(YAML, toType), /schema:\n {16}type: object\n$/);
  assert.deepEqual(schemaEdit(media.schema, `${media.pointer}/schema`, ''), { op: 'schema', pointer: `${media.pointer}/schema` });
  assert.equal(schemaWords(media.schema), '../models/order.json');
  assert.equal(schemaWords(undefined), 'no schema');
});

test('the schema choices are types, schemas of this file and the linked models of the same repo', () => {
  const own = doc(1, PATH, 'api');
  const text = `${YAML}components:\n  schemas:\n    Error:\n      type: object\n`;
  const docs = [own, doc(2, 'models/order.json'), doc(3, 'models/x.json', 'model', 'acme/other'), doc(4, 'docs/spec.md', 'spec')];
  const values = schemaChoices(own, formOf(text), docs).map((c) => c.value);
  assert.ok(values.includes('type:string'));
  assert.ok(values.includes('ref:#/components/schemas/Error'));
  assert.ok(values.includes('ref:../models/order.json'));
  assert.ok(!values.some((v) => v.includes('x.json') || v.includes('spec.md')));
});

test('operations, parameters, bodies and responses are added and read back', () => {
  let t = YAML;
  t = apply(t, { op: 'add_operation', path: '/orders/{id}', method: 'get' });
  t = apply(t, { op: 'add_parameter', at: '/paths/~1orders~1{id}/get', name: 'id', in: 'path' });
  t = apply(t, { op: 'add_response', at: '/paths/~1orders~1{id}/get', status: '404' });
  t = apply(t, { op: 'add_body', at: '/paths/~1orders/get', media: 'application/json' });
  t = apply(t, requiredEdit('/paths/~1orders/get/requestBody', true));
  const f = formOf(t);
  const one = f.paths[1].ops[0];
  assert.equal(one.key, 'GET /orders/{id}');
  assert.deepEqual([one.params[0].name, one.params[0].in, one.params[0].required], ['id', 'path', true]);
  assert.deepEqual(one.responses.map((r) => [r.status, r.description]), [['200', 'OK'], ['404', 'Not found']]);
  assert.equal(f.paths[0].ops[0].body?.required, true);
  assert.ok(t.startsWith('# Orders.\n'), 'the comment stays');
  assert.deepEqual(apiProblems(core, PATH, t, ['models/order.json']), []);
  const refused = apiEditText(core, PATH, t, { op: 'add_operation', path: '/orders', method: 'get' });
  assert.ok('error' in refused && /already a GET \/orders/.test(refused.error));
});

test('the problems name lines, and an unlinked reference carries the path to link', () => {
  const ps = apiProblems(core, PATH, YAML, []);
  assert.equal(ps.length, 1);
  assert.equal(ps[0].line, 24);
  assert.equal(ps[0].link, 'models/order.json');
  assert.deepEqual(apiProblems(core, PATH, YAML, ['models/order.json']), []);
  const bad = apiProblems(core, PATH, YAML.replace("'200':", "'600':"), ['models/order.json']);
  assert.match(bad[0].message, /600 is not a status/);
  assert.equal(bad[0].link, undefined);
});

test('the preview shows the endpoints and the rels the fold will derive, as the page words them', () => {
  const own = doc(1, PATH, 'api');
  const docs = [own, doc(2, 'models/order.json')];
  const p = readApiPreview(core, own, YAML, docs);
  assert.ok(!('error' in p));
  assert.deepEqual(p.ops.map((o) => [o.key, o.summary, o.returns.map((r) => r.doc)]), [['GET /orders', 'List orders', [2]]]);
  assert.deepEqual(p.rels, [{ from: 1, to: 2, rel: 'returns' }]);
  const page = { docs } as unknown as DocsPage;
  assert.deepEqual(relLines(page, p), ['api/orders.yaml returns models/order.json']);
  const unlinked = readApiPreview(core, own, YAML, [own]);
  assert.ok(!('error' in unlinked));
  assert.deepEqual([unlinked.rels, unlinked.unlinked], [[], ['models/order.json']]);
  assert.match((readApiPreview(core, own, 'openapi: 2.0\n', docs) as { error: string }).error, /OpenAPI 3/);
  assert.deepEqual(splitKey('GET /orders/{id}'), { method: 'GET', path: '/orders/{id}' });
});

test('names the form refuses before asking the core', () => {
  assert.match(pathProblem('orders', []), /starts with \//);
  assert.match(pathProblem('/a b', []), /spaces/);
  assert.match(pathProblem('/orders', ['/orders']), /already/);
  assert.equal(pathProblem('/orders/{id}', ['/orders']), '');
  assert.equal(statusProblem('2XX', []), '');
  assert.equal(statusProblem('default', []), '');
  assert.match(statusProblem('600', []), /status/);
  assert.match(statusProblem('200', ['200']), /already/);
  assert.equal(mediaProblem('application/json', []), '');
  assert.match(mediaProblem('json', []), /media type/);
  const params = formOf(YAML).paths[0].ops[0].params;
  assert.match(paramProblem('limit', 'query', params), /already/);
  assert.equal(paramProblem('limit', 'header', params), '');
  assert.match(paramProblem(' x', 'query', params), /space/);
});

test('an unlinked file is linked as a model unless its path says it is an API', () => {
  assert.equal(linkKind('models/order.json', kindFor), 'model');
  assert.equal(linkKind('order.json', kindFor), 'model');
  assert.equal(linkKind('api/common.yaml', kindFor), 'api');
});
