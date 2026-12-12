import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { test } from 'node:test';
import {
  analysisText,
  callLines,
  codeControls,
  codeLinkRequest,
  codeSliceRequest,
  codeSymbolsRequest,
  codeUnlinkRequest,
  CODE_LIMITS,
  indexText,
  INDEX_ERROR,
  leftOutText,
  parseCode,
  parseSliceView,
  parseSymbols,
  pathLines,
  queryProblem,
  symbolLabel,
  symbolProblem,
  type CodeRepo,
} from '../src/code.ts';
import { parseDocs } from '../src/feature-docs.ts';

const { slice_view } = createRequire(import.meta.url)('../.wasm-node/kbl_wasm.js');
const fixtures = new URL('../../core/tests/callgraph/', import.meta.url);
/** The slice `kbl-tool code-edges` writes for the shared fixture, which ingest stores for the same files. */
const SLICE = readFileSync(new URL('slice.json', fixtures), 'utf8');
const C1 = '5d2c0a7e9f1b3c4d5e6f708192a3b4c5d6e7f809';
const C2 = '8d2f0b5c3e4a516273849506b7c8d9e0f1a2b3c4';
const RETAIN = 'rust-analyzer cargo felix 0.4.0 orders/retain().';

test('the code part of the docs answer is read, hostile text as text, and a malformed entry dropped', () => {
  const p = parseDocs({
    feature: 'f1',
    docs: [],
    viewer: { role: 'triager', code_link: true, code_search: true },
    code: {
      repos: [
        { repo: 'GetFelix/felix', index: { commit: C1, digest: 'b-x', symbols: 4, edges: 3, at: 7 }, error: null, analysis: { at: 9, edges: 3, overlaps: 1, slice: 'b-s' }, analysed: true },
        { repo: 'GetFelix/web', index: { commit: 'main', digest: 'b-x', symbols: 1, edges: 0 }, error: { code: 'not_found', commit: C2, at: 3 }, analysis: null, analysed: false },
        { index: null },
      ],
      links: [
        { item: 't1', title: 'Keep a‮ week', repo: 'GetFelix/felix', symbol: '<img src=x onerror=alert(1)>', by: 'ana', proposal: 2 },
        { item: 't2', repo: 'GetFelix/felix' },
      ],
      overlaps: [{ a: 't1', b: 't4', symbol: RETAIN }, { a: 't1' }],
      version: 5,
    },
  })!;
  assert.equal(p.viewer.codeLink, true);
  assert.equal(p.viewer.codeSearch, true);
  assert.equal(p.code.version, 5);
  assert.equal(p.code.repos.length, 2);
  // A commit that is not a commit id is not shown as one.
  assert.equal(p.code.repos[1]!.index, null);
  assert.equal(p.code.repos[1]!.error!.code, 'not_found');
  assert.equal(p.code.links.length, 1);
  assert.equal(p.code.links[0]!.symbol, '<img src=x onerror=alert(1)>');
  assert.equal(p.code.links[0]!.title, 'Keep a week');
  assert.equal(p.code.links[0]!.proposal, 2);
  assert.deepEqual(p.code.overlaps, [{ a: 't1', b: 't4', symbol: RETAIN }]);
  // A tracker older than the call graph sends no code: an empty part, and nothing may be linked.
  const old = parseDocs({ feature: 'f1', docs: [], viewer: { role: 'admin' } })!;
  assert.deepEqual(old.code, { repos: [], links: [], overlaps: [], version: 0 });
  assert.equal(old.viewer.codeLink, false);
});

test('a repo says which call graph is in force, how old the read is and why the last one failed', () => {
  const repo = (x: Partial<CodeRepo>): CodeRepo => ({ repo: 'GetFelix/felix', index: null, error: null, analysis: null, analysed: false, ...x });
  assert.match(indexText(repo({})), /No call graph read yet/);
  const index = { commit: C1, digest: 'b-x', symbols: 500000, edges: 1200, at: 1 };
  assert.equal(indexText(repo({ index })), 'Call graph of 5d2c0a7: 500,000 symbols, 1,200 calls.');
  const error = { code: 'wrong_commit', commit: C2, at: 2 };
  assert.equal(indexText(repo({ error })), `The last read at 8d2f0b5 failed: ${INDEX_ERROR.wrong_commit}.`);
  assert.match(indexText(repo({ index, error })), /The older graph stays in force\.$/);
  assert.match(indexText(repo({ error: { code: 'something_new', commit: C2, at: 2 } })), /something_new/);
  assert.equal(analysisText(repo({ index }), 0), 'No item links code in this repo.');
  assert.equal(analysisText(repo({}), 2), 'Code edges wait for a call graph.');
  assert.match(analysisText(repo({ index }), 2), /not yet worked out/);
  assert.equal(analysisText(repo({ index, analysed: true, analysis: { at: 3, edges: 1, overlaps: 2, slice: 'b-s' } }), 2), '1 code edge and 2 overlaps from the latest links.');
  // Every code the core writes has words.
  for (const c of ['not_found', 'too_large', 'not_text', 'bad_syntax', 'bad_format', 'wrong_commit', 'too_many_nodes', 'too_many_edges', 'symbol_too_long', 'bad_node', 'duplicate_node', 'duplicate_edge', 'dangling_edge']) assert.ok(INDEX_ERROR[c], c);
});

test('a symbol and a search are checked as the routes check them, and each request names only what it needs', () => {
  assert.equal(symbolProblem(''), 'Enter a symbol, or search for one.');
  assert.equal(symbolProblem('  '), 'Enter a symbol, or search for one.');
  assert.equal(symbolProblem('x'.repeat(CODE_LIMITS.symbol)), '');
  assert.match(symbolProblem('x'.repeat(CODE_LIMITS.symbol + 1)), /at most 256 bytes/);
  assert.match(symbolProblem('é'.repeat(129)), /at most 256 bytes/, 'counted in bytes, as the fold counts');
  assert.match(symbolProblem('a\nb'), /control/);
  assert.equal(queryProblem(''), '');
  assert.match(queryProblem('a\u0000'), /control/);
  assert.match(queryProblem('q'.repeat(257)), /at most 256 bytes/);
  assert.deepEqual(codeLinkRequest('f1', { item: 't1', repo: 'GetFelix/felix', symbol: ` ${RETAIN} ` }), { path: '/v1/work/features/code/link', body: { feature: 'f1', item: 't1', repo: 'GetFelix/felix', symbol: RETAIN } });
  assert.deepEqual(codeUnlinkRequest('f1', { item: 't1', repo: 'GetFelix/felix', symbol: RETAIN }), { path: '/v1/work/features/code/unlink', body: { feature: 'f1', item: 't1', repo: 'GetFelix/felix', symbol: RETAIN } });
  assert.deepEqual(codeSymbolsRequest('f1', 'GetFelix/felix', 'orders/'), { path: '/v1/work/features/code/symbols', body: { feature: 'f1', repo: 'GetFelix/felix', query: 'orders/' } });
  assert.deepEqual(codeSliceRequest('f1', 'GetFelix/felix'), { path: '/v1/work/features/code/slice', body: { feature: 'f1', repo: 'GetFelix/felix' } });
});

test('a search answer keeps at most 50 well-formed symbols and says when the repo has no graph', () => {
  const many = Array.from({ length: 70 }, (_, i) => ({ symbol: `s${i}`, file: 'src/a.rs', line: i + 1 }));
  const r = parseSymbols({ index: { commit: C1 }, symbols: [{ symbol: 1 }, ...many] });
  assert.equal(r.symbols.length, 50);
  assert.equal(r.symbols[0]!.symbol, 's0');
  assert.deepEqual(parseSymbols({ index: null, symbols: [] }), { index: null, symbols: [] });
  assert.deepEqual(parseSymbols(null), { index: null, symbols: [] });
});

test('the fixture slice is placed by the core, a callee left of its callers, and listed in words', () => {
  const v = parseSliceView(slice_view(SLICE))!;
  assert.ok(v, 'the core read the slice');
  assert.equal(v.commit, C1);
  const col = (label: string) => v.nodes.find((n) => n.label === label)!.col;
  assert.ok(col('orders/retain()') < col('orders/sweep()') && col('orders/sweep()') < col('orders/purge()') && col('orders/purge()') < col('users/get()'));
  // The page's short name is the core's.
  for (const n of v.nodes) assert.equal(symbolLabel(n.symbol), n.label);
  assert.deepEqual(pathLines(v), [
    't2 waits for t1: orders/purge() calls orders/sweep() calls orders/retain().',
    't2 waits for t4: orders/purge() calls orders/sweep() calls orders/retain().',
    't3 waits for t2: users/get() calls orders/purge().',
  ]);
  assert.equal(callLines(v).length, v.edges.length);
  assert.ok(callLines(v).includes('orders/sweep() calls orders/retain().'));
  assert.deepEqual(v.not_in_index.map((n) => n.item), ['t5']);
  assert.equal(leftOutText(v), '');
  assert.match(leftOutText({ ...v, left_out: { nodes: 3, edges: 0, pairs: 1, overlaps: 0, not_in_index: 0 } }), /3 more symbols, 1 more code edge\. If the feature links too many symbols, narrow them/);
});

test('a forged slice is refused by the core and nothing of it is drawn', () => {
  const forged = JSON.parse(SLICE) as Record<string, unknown>;
  forged.edges = [[0, 99]];
  assert.equal(parseSliceView(slice_view(JSON.stringify(forged))), null);
  const extra = { ...JSON.parse(SLICE), onclick: 'alert(1)' };
  assert.equal(parseSliceView(slice_view(JSON.stringify(extra))), null);
  assert.equal(parseSliceView(slice_view('{')), null);
  assert.equal(parseSliceView('not json'), null);
  // A shape this build does not read, even past the core, is not drawn.
  assert.equal(parseSliceView(JSON.stringify({ nodes: [{ symbol: 'a', label: 'a', col: 0, row: 0, items: [] }], edges: [[0, 1]] })), null);
});

test('linking code is for a triager and searching for a viewer, and a closed feature links nothing', () => {
  const base = { signedIn: true, checking: false, closed: false, codeLink: true, codeSearch: true, known: true };
  assert.equal(codeControls(base).link.enabled, true);
  assert.equal(codeControls(base).search.enabled, true);
  assert.equal(codeControls({ ...base, signedIn: false }).link.reason, 'Sign in to act.');
  assert.match(codeControls({ ...base, codeLink: false }).link.reason, /triager/);
  assert.match(codeControls({ ...base, codeSearch: false }).search.reason, /viewer/);
  const closed = codeControls({ ...base, closed: true });
  assert.equal(closed.link.reason, 'This feature is closed.');
  assert.equal(closed.search.enabled, true, 'a closed feature can still be read');
  assert.match(codeControls({ ...base, known: false, checking: true }).link.reason, /Checking/);
});
