import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { test } from 'node:test';
import {
  bulkConfirm,
  checkDelayMs,
  choiceBody,
  filterSources,
  formOf,
  issueLink,
  blankRule,
  parseCheck,
  previewVerdict,
  parseDetail,
  parsePlaces,
  parseRulesText,
  parseSources,
  readRulesCheck,
  reportSummary,
  ruleOf,
  secretProblem,
  statusOf,
  typedSources,
  type SourceRow,
} from '../src/sources.ts';

// Built by `npm run wasm`.
const wasm = createRequire(import.meta.url)('../.wasm-node/kbl_wasm.js');

const row = (source: string, extra: Partial<SourceRow> = {}): SourceRow => ({
  source,
  connection: 'gh',
  vendor: source.split(':')[0] as SourceRow['vendor'],
  level: 'read',
  paused: false,
  template: null,
  rules: 1,
  changedMs: 0,
  ...extra,
});

test('the tracker’s source pages and detail are read, and a row without a vendor is dropped', () => {
  const page = parseSources({
    sources: [
      { source: 'github:GetFelix/felix', connection: 'gh', vendor: 'github', level: 'write', paused: true, template: 'bugs', rules: 0, changed_ms: 5 },
      { source: 'nope', connection: 'x', vendor: 'svn' },
    ],
    next: 'github:GetFelix/felix',
  });
  assert.equal(page.rows.length, 1);
  assert.deepEqual(page.rows[0], { source: 'github:GetFelix/felix', connection: 'gh', vendor: 'github', level: 'write', paused: true, template: 'bugs', rules: 0, changedMs: 5 });
  assert.equal(page.next, 'github:GetFelix/felix');
  const d = parseDetail({ source: 'jira:example.atlassian.net/OPS', connection: 'j', vendor: 'jira', paused: false, rules: { template: 'bugs', overrides: { cap: 3 } }, effective: null });
  assert.deepEqual(d?.choice, { template: 'bugs', overrides: { cap: 3 }, rules: [] });
  assert.equal(d?.effective, null);
});

test('status counts a source’s roots by repository, or by Jira project, and a stalled repository fails it', () => {
  const places = parsePlaces(
    JSON.stringify([
      { vendor: 'github', place: 'getfelix/felix', open: 3, arrived: 2, last_ms: 90 },
      { vendor: 'jira', place: 'OPS', open: 4, arrived: 1, last_ms: 70 },
      { vendor: 'github', place: 'other/repo', open: 9, arrived: 9, last_ms: 99 },
    ]),
  );
  assert.deepEqual(statusOf(row('github:GetFelix/felix'), places, []), { state: 'running', failing: null, open: 3, arrived: 2, lastMs: 90 });
  assert.equal(statusOf(row('jira:example.atlassian.net/OPS'), places, []).open, 4);
  const stalled = [{ source: 'github', repo: 'GetFelix/felix', status: 403 }];
  assert.deepEqual(statusOf(row('github:GetFelix/felix'), places, stalled).state, 'failing');
  // Paused wins: a paused source is not read, so it is not failing.
  assert.equal(statusOf(row('github:GetFelix/felix', { paused: true }), places, stalled).state, 'paused');
  assert.deepEqual(parsePlaces('not json'), []);
});

test('search matches the id, connection or template, and narrows by status', () => {
  const rows = [row('github:a/one'), row('github:b/two', { paused: true, template: 'triage' }), row('gitlab:g/three', { connection: 'lab' })];
  const status = (r: SourceRow) => statusOf(r, [], []);
  assert.deepEqual(filterSources(rows, 'TWO').map((r) => r.source), ['github:b/two']);
  assert.deepEqual(filterSources(rows, 'lab').map((r) => r.source), ['gitlab:g/three']);
  assert.deepEqual(filterSources(rows, 'triage').map((r) => r.source), ['github:b/two']);
  assert.deepEqual(filterSources(rows, '', 'paused', status).map((r) => r.source), ['github:b/two']);
});

test('typed sources read ids and links per vendor, drop repeats, and keep core’s words for a bad one', () => {
  const t = typedSources('github', 'GetFelix/felix\nhttps://github.com/GetFelix/kbl/issues/3, getfelix/felix\nnot-a-repo', wasm.source_id_problem);
  assert.deepEqual(t.ids, ['github:GetFelix/felix', 'github:GetFelix/kbl']);
  assert.equal(t.problems.length, 1);
  assert.match(t.problems[0], /^not-a-repo: .*owner\/name/);
  assert.deepEqual(typedSources('jira', 'https://example.atlassian.net/browse/OPS-12', wasm.source_id_problem).ids, ['jira:example.atlassian.net/OPS']);
  assert.deepEqual(typedSources('ado', 'https://dev.azure.com/contoso/Web/_workitems', wasm.source_id_problem).ids, ['ado:contoso/Web']);
  assert.deepEqual(typedSources('gitlab', 'https://gitlab.com/g/sub/p/-/issues/1', wasm.source_id_problem).ids, ['gitlab:g/sub/p']);
  const many = Array.from({ length: 101 }, (_, i) => `o/r${i}`).join('\n');
  assert.match(typedSources('github', many, wasm.source_id_problem).problems.at(-1)!, /at most 100/);
});

test('a secret reference is none or file: and a name, never a token', () => {
  assert.equal(secretProblem('none'), '');
  assert.equal(secretProblem('file:github-token'), '');
  assert.notEqual(secretProblem('ghp_abcdef'), '');
  assert.notEqual(secretProblem('file:../etc/passwd'), '');
});

test('the rules form edits its fields and keeps the rest of the rule', () => {
  const base = { name: 'bugs', mode: 'admit', labels_any: ['bug'], comment: true, label_types: { bug: 'fix' }, jql: 'type = Bug', components: { API: 'o/api' }, priority_labels: { p0: 0 } };
  const form = formOf(base);
  assert.equal(form.labelsAny, 'bug');
  assert.equal(form.components, 'API = o/api');
  assert.equal(form.priorityLabels, 'p0 = 0');
  const { rule, errors } = ruleOf({ ...form, labelsAny: 'bug, crash', labelsExcluded: '', priorityLabels: 'p0 = 0\np1 = 1', cap: '5', areaPaths: 'Web\\UI = o/ui' }, base);
  assert.deepEqual(errors, []);
  assert.deepEqual(rule.labels_any, ['bug', 'crash']);
  assert.deepEqual(rule.priority_labels, { p0: 0, p1: 1 });
  assert.deepEqual(rule.area_paths, { 'Web\\UI': 'o/ui' });
  assert.equal(rule.cap, 5);
  assert.equal(rule.comment, true, 'a field the form does not show is kept');
  assert.deepEqual(rule.label_types, { bug: 'fix' });
  assert.equal('labels_excluded' in rule, false, 'an empty field leaves core’s default');
  const bad = ruleOf({ ...form, priorityLabels: 'p0 = high', cap: 'lots' }, base);
  assert.equal(bad.errors.length, 2);
});

test('the JSON tab and the form check through core, with the tracker’s words', () => {
  const check = (vendor: string, source: string, rules: unknown) => readRulesCheck(wasm.check_source_rules(vendor, source, 'read', '', '', JSON.stringify(rules)));
  assert.equal(check('github', 'github:o/r', [{ name: 'all', mode: 'propose' }]).ok, true);
  const jql = check('github', 'github:o/r', [{ name: 'all', mode: 'propose', jql: 'project = X' }]);
  assert.equal(jql.ok, false);
  assert.match(jql.error, /jira/i);
  const order = check('jira', 'jira:example.atlassian.net/OPS', [{ name: 'all', mode: 'propose', jql: 'type = Bug ORDER BY created' }]);
  assert.match(order.error, /ORDER BY/);
  assert.match(readRulesCheck(wasm.check_source_rules('github', 'github:o/r', 'read', '', '', '[{')).error, /not valid JSON/);
  assert.deepEqual(parseRulesText('{"name":"x"}'), { error: 'rules are a JSON list of rule objects' });
  assert.match(readRulesCheck(wasm.check_template_rules(JSON.stringify([{ name: 'a', mode: 'propose', repo: 'o/r' }]))).error, /repo/);
});

test('a saved choice is a template with overrides or a list, never both', () => {
  assert.deepEqual(choiceBody({ template: 'bugs', overrides: {}, rules: [{ name: 'x' }] }), { template: 'bugs' });
  assert.deepEqual(choiceBody({ template: 'bugs', overrides: { cap: 2 }, rules: [] }), { template: 'bugs', overrides: { cap: 2 } });
  assert.deepEqual(choiceBody({ template: null, overrides: { cap: 2 }, rules: [{ name: 'x' }] }), { rules: [{ name: 'x' }] });
});

test('a dry run’s report is read, summed and linked to each upstream issue', () => {
  const c = parseCheck({
    id: 'c1',
    state: 'done',
    draft: true,
    asked_ms: 1,
    expires_ms: 2,
    report: {
      ok: false,
      findings: [{ level: 'error', scope: 'rule all', message: 'no' }, { level: 'warn', scope: 'repo', message: 'hm' }],
      rules: [{ rule: 'all', repo: 'o/r', mode: 'propose', skips_triage: false, cap: 3, open_now: 1, would_import: [{ issue: 'o/r#4', title: 'T', tier: 2, target: 'o/r' }], would_import_total: 12, over_cap: [], over_cap_total: 2, already_imported: 4 }],
      unmatched: 1,
      trimmed: true,
    },
  });
  assert.equal(c?.state, 'done');
  assert.equal(reportSummary(c!.report!), '12 would come in, 2 held by a cap, 4 already in, 1 no rule takes, 1 error, 1 warning');
  assert.equal(parseCheck({ id: 'c2', state: 'pending', report: null })?.report, null);
  assert.equal(issueLink('github:o/r', 'o/r#4'), 'https://github.com/o/r/issues/4');
  assert.equal(issueLink('gitlab:g/s/p', 'g/s/p#4'), 'https://gitlab.com/g/s/p/-/issues/4');
  assert.equal(issueLink('jira:example.atlassian.net/OPS', 'example.atlassian.net/OPS#7'), 'https://example.atlassian.net/browse/OPS-7');
  assert.equal(issueLink('ado:contoso/My Web', 'contoso/My Web#9'), 'https://dev.azure.com/contoso/My%20Web/_workitems/edit/9');
  assert.equal(issueLink('github:o/r', 'javascript:alert(1)'), null);
  assert.equal(issueLink('jira:evil/x', 'ev il/x#1'), null);
  assert.deepEqual([0, 1, 2, 3, 9].map(checkDelayMs), [1000, 2000, 4000, 8000, 8000]);
});

test('a bulk confirm names each source with the open items it holds', () => {
  const c = bulkConfirm('remove', [{ source: 'github:o/a', open: 3 }, { source: 'github:o/b', open: 1 }]);
  assert.equal(c.title, 'Remove 2 sources?');
  assert.deepEqual(c.lines, ['github:o/a: 3 open items', 'github:o/b: 1 open item']);
  assert.match(c.note, /4 open items stay in the tracker/);
  assert.equal(bulkConfirm('pause', [{ source: 'github:o/a', open: 0 }]).action, 'Pause 1 source');
});

test('the fold counts open and new roots by repository and Jira project', () => {
  const fold = new wasm.Folder();
  let at = 0;
  const put = (o: object) => assert.ok(fold.apply(at++, new TextEncoder().encode(JSON.stringify({ actor: 'tracker', by: 'ingest', at_ms: 1000, ...o }))));
  put({ kind: 'imported', item: 'r1', source: 'github', upstream_id: 'GetFelix/felix#1', title: 'a' });
  put({ kind: 'imported', item: 'r2', source: 'jira', upstream_id: 'OPS-12', title: 'b' });
  const places = parsePlaces(fold.places_json(2000));
  assert.deepEqual(places.map((p) => [p.vendor, p.place, p.open, p.arrived]), [['github', 'GetFelix/felix', 1, 1], ['jira', 'OPS', 1, 1]]);
  assert.equal(statusOf(row('github:getfelix/FELIX'), places, []).open, 1);
});

test('a new rule makes the person choose who reviews imports, and an existing one keeps its mode', () => {
  const f = formOf(blankRule(0));
  assert.equal(f.mode, '');
  assert.match(ruleOf(f).errors[0] ?? '', /Choose who reviews what this rule imports/);
  assert.deepEqual(ruleOf({ ...f, mode: 'admit' }).errors, []);
  assert.equal(formOf({ name: 'old' }).mode, 'propose', "a rule with no mode is core's propose");
});

test('a dry run tells a failed listing from an empty one', () => {
  const base = { ok: true, findings: [], unmatched: 0, trimmed: false };
  const none = { rule: 'all', repo: 'o/r', mode: 'propose', skipsTriage: false, cap: null, openNow: 0, wouldImport: [], wouldImportTotal: 0, overCap: [], overCapTotal: 0, alreadyImported: 0 };
  const failed = previewVerdict({ ...base, ok: false, findings: [{ level: 'error', scope: 'source', message: 'listing the issues failed: 502' }], rules: [none] } as never);
  assert.equal(failed.kind, 'failed');
  assert.match(failed.text, /not known, not zero/);
  assert.equal(previewVerdict({ ...base, rules: [none] } as never).kind, 'empty');
  assert.equal(previewVerdict({ ...base, rules: [{ ...none, wouldImportTotal: 3 }] } as never).kind, 'found');
});
