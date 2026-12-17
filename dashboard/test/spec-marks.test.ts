import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { test } from 'node:test';
import { parsePage, proposeRequest, publishRequest, type ControlContext, type FeaturePage, type Viewer } from '../src/features.ts';
import {
  chainText,
  comparable,
  coverEdit,
  coversChange,
  diffSummary,
  isSpecFile,
  margin,
  markerCovers,
  parseCopy,
  parsePreview,
  previewLines,
  readDiff,
  readOutline,
  sectionAt,
  specCopyRequest,
  type SpecCore,
} from '../src/spec-marks.ts';

// Built by `npm run wasm`.
const wasm = createRequire(import.meta.url)('../.wasm-node/kbl_wasm.js');
const core = wasm as SpecCore;
const { Folder } = wasm;
const encoder = new TextEncoder();

const COMMIT = '7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3';
const COMMIT_2 = '8d2fab5c3e4a516273849506b7c8d9e0f1a2b3c4';
const DIGEST = 'b-ZTG6QmFr2eA5jOJ5Fwp9dyEtYcHYvccC4CL3S_2RYLI';

function fold(log: object[]) {
  const f = new Folder();
  log.forEach((r, i) => assert.ok(f.apply(i, encoder.encode(JSON.stringify({ v: 31, at_ms: 1000 + i, by: 'ana', actor: 'person', ...r }))), `record ${i}: ${JSON.stringify(r)}`));
  return f;
}

/** A feature with D1 replaced by D2, D3 current, and three open proposals: one at a section, one at none, one at a heading the text lacks. */
const LOG = [
  { kind: 'format_raised', to: 30, by: 'gabriel', v: 30 },
  { kind: 'format_raised', to: 31, by: 'gabriel' },
  { kind: 'feature_created', item: 'f1', title: 'Retention windows', owner: 'ana', source: 'github', repo: 'GetFelix/felix', items: 60, max_depth: 4 },
  { kind: 'spec_linked', item: 'f1', repo: 'GetFelix/felix', path: 'docs/retention.md' },
  { kind: 'ruling_committed', item: 'f1', n: 1, title: 'Retain by byte count', text: 'Bytes.', expected_version: 2 },
  { kind: 'ruling_committed', item: 'f1', n: 2, title: 'Retain by age', text: 'Age.', supersedes: 1, expected_version: 4 },
  { kind: 'ruling_committed', item: 'f1', n: 3, title: 'Roll over hourly', text: 'Hourly.', expected_version: 5 },
  { kind: 'ruling_proposed', item: 'f1', p: 1, title: 'Per stream', text: 'Windows per stream.', section: 'retention', by: 'lee' },
  { kind: 'ruling_proposed', item: 'f1', p: 2, title: 'Per key', text: 'Keys.', by: 'lee' },
  { kind: 'ruling_proposed', item: 'f1', p: 3, title: 'Gone', text: 'A heading that left.', section: 'old-heading', by: 'lee' },
];

const page = (log: object[] = LOG): FeaturePage => parsePage(fold(log).feature_json('f1'))!;
const viewer = (over: Partial<Viewer> = {}): Viewer => ({ person: 'lee', role: 'viewer', owner: false, decide: false, comment: false, propose: false, close: false, retry: false, ...over });
const ctx = (v: Viewer | null): ControlContext => ({ signedIn: true, checking: false, viewer: v });

const TEXT = `# Retention spec

## Retention
<!-- kbl: D2 -->
Keep by age.

## Rollover
Hourly.
`;

test('the margin lists what each section names, flags what none names, and places proposals at their section', () => {
  const p = page();
  assert.deepEqual(p.current, [2, 3]);
  const o = readOutline(core, TEXT);
  assert.deepEqual(o.sections.map((s) => [s.slug, s.line, s.covers]), [['retention-spec', 1, []], ['retention', 3, [2]], ['rollover', 7, []]]);
  const m = margin(o, p, ctx(viewer({ decide: true })), true);
  assert.deepEqual(m.sections[1].rulings.map((r) => [r.n, r.current, r.chain]), [[2, true, 'replaces D1']]);
  assert.deepEqual(m.flagged.map((r) => r.n), [3], 'D3 is current and named nowhere; D1 is replaced so it is not flagged');
  assert.deepEqual(m.sections[1].proposals.map((r) => r.proposal.p), [1]);
  assert.deepEqual(m.unplaced.map((u) => [u.row.proposal.p, u.named]), [[2, null], [3, 'old-heading']]);
  assert.equal(m.sections[1].proposals[0].accept.enabled, true, 'a decider gets the page’s own Accept');
  // A reviewer sees the same proposals with the page's own disabled buttons and reason.
  const r = margin(o, p, ctx(viewer({ role: 'reviewer', propose: true, comment: true })), true);
  assert.equal(r.sections[1].proposals[0].accept.enabled, false);
  assert.match(r.sections[1].proposals[0].accept.reason, /owner or a decider/i);
  // Proposals sit in the spec file's margin only; another Markdown artifact lists its markers alone.
  assert.equal(margin(o, p, ctx(null), false).proposals, false);
  assert.deepEqual(margin(o, p, ctx(null), false).unplaced, []);
  assert.equal(isSpecFile(p, { repo: 'GetFelix/felix', path: 'docs/retention.md' }), true);
  assert.equal(isSpecFile(p, { repo: 'GetFelix/felix', path: 'docs/other.md' }), false);
});

test('a replaced decision a marker still names says what replaced it, and an unknown number says publish refuses it', () => {
  const p = page();
  assert.equal(chainText(p.rulings, 1), 'replaced by D2, which is current');
  assert.equal(chainText(p.rulings, 2), 'replaces D1');
  assert.match(chainText(p.rulings, 9), /refuses/);
  const o = readOutline(core, '# A\n<!-- kbl: D1 D9 -->\n');
  const m = margin(o, p, ctx(null), true);
  assert.deepEqual(m.sections[0].rulings.map((r) => [r.n, r.current, r.title]), [[1, false, 'Retain by byte count'], [9, false, null]]);
});

test('Cover adds the marker as a UTF-16 edit, and the coverage the margin reads is the summary ingest writes', () => {
  const text = `# Ünïcode 🎉\n\n## Rollover\nHourly.\n${TEXT}`;
  const o = readOutline(core, text);
  const e = coverEdit(core, text, 'rollover', 3);
  assert.ok(!('error' in e));
  const next = text.slice(0, e.start) + e.text + text.slice(e.end);
  assert.ok(next.startsWith('# Ünïcode 🎉\n\n## Rollover\n<!-- kbl: D3 -->\nHourly.\n'));
  const after = readOutline(core, next);
  assert.deepEqual(after.covers, [2, 3]);
  // The fold's `covers` for this text is the summary's, from the same walk.
  const summary = JSON.parse(wasm.summarize_doc('spec', 'docs/retention.md', next)).summary;
  assert.deepEqual(summary.covers, after.covers);
  assert.deepEqual(o.covers, JSON.parse(wasm.summarize_doc('spec', 'docs/retention.md', text)).summary.covers);
  // Extending a marker that is there, and refusing one already named.
  const more = coverEdit(core, TEXT, 'retention', 3);
  assert.ok(!('error' in more));
  assert.equal(TEXT.slice(0, more.start) + more.text + TEXT.slice(more.end), TEXT.replace('<!-- kbl: D2 -->', '<!-- kbl: D2 D3 -->'));
  assert.deepEqual(coverEdit(core, TEXT, 'retention', 2), { error: 'D2 is already named in this section.' });
  assert.deepEqual(coverEdit(core, TEXT, 'gone', 2), { error: 'That section is no longer in the text.' });
});

test('the section at the caret is the last heading at or above its line', () => {
  const o = readOutline(core, TEXT);
  assert.equal(sectionAt(o, 1)?.slug, 'retention-spec');
  assert.equal(sectionAt(o, 5)?.slug, 'retention');
  assert.equal(sectionAt(o, 99)?.slug, 'rollover');
  assert.equal(sectionAt(readOutline(core, 'no heading\n'), 1), null);
});

test('the publish dialog ticks the markers of the commit ingest read, and only for that commit', () => {
  const log = [
    ...LOG,
    { kind: 'doc_linked', item: 'f1', a: 1, doc_kind: 'spec', repo: 'GetFelix/felix', path: 'docs/retention.md', title: 'Spec' },
    { kind: 'doc_read', item: 'f1', a: 1, by: 'tracker', actor: 'tracker', commit: COMMIT, digest: DIGEST, bytes: 10, summary: { sections: ['retention'], covers: [2, 3, 7] } },
  ];
  const p = page(log);
  assert.deepEqual(p.spec_read, { commit: COMMIT, covers: [2, 3, 7], proofs: [], unproven: [], gated: false });
  assert.deepEqual(markerCovers(p, COMMIT), [2, 3], 'a number with no decision is not ticked: publish would refuse it');
  assert.equal(markerCovers(p, COMMIT_2), null);
  assert.equal(markerCovers(page(), COMMIT), null);
});

test('the split preview on the page names the split, and says over_budget as the fold does', () => {
  const f = fold(LOG);
  const first = parsePreview(f.publish_preview('f1', 'ana', COMMIT, '[2]', false))!;
  assert.equal(first.split_due, true);
  assert.equal(first.depth, 1);
  assert.match(first.split ?? '', /./);
  // From format 31 the first publish also opens an analysis item, so it costs two.
  assert.match(first.analysis ?? '', /^fx-/);
  assert.notEqual(first.analysis, first.split);
  assert.equal(first.budget!.items_left - first.after!.items_left, 2);
  const lines = previewLines(first, (w) => w);
  assert.match(lines[0], /opens the split item/);
  assert.match(lines[1], /analysis item/);
  assert.equal(previewLines({ ...first, analysis: undefined }, (w) => w).some((l) => /analysis/.test(l)), false);
  const bad = parsePreview(f.publish_preview('f1', 'ana', 'main', '[]', false))!;
  assert.equal(bad.refused, 'bad_spec');
  assert.match(previewLines(bad, (w) => `why ${w}`)[0], /refused: why bad_spec/);
  // A feature whose budget is spent: the publish lands, the split is refused.
  const tiny = fold(LOG.map((r) => ((r as { kind: string }).kind === 'feature_created' ? { ...r, items: 1, max_depth: 1 } : r)));
  const over = parsePreview(tiny.publish_preview('f1', 'ana', COMMIT, '[]', false))!;
  assert.equal(over.refused, undefined, 'the publish itself lands');
  assert.equal(over.split_refused, 'over_budget');
  assert.match(previewLines(over, (w) => w)[0], /over_budget/);
  const notDue = previewLines({ split_due: false }, (w) => w);
  assert.match(notDue[0], /Split the work again/);
});

test('the diff of two copies says what each change brings in or drops, and what each publish said it covered', () => {
  const old = TEXT;
  const next = TEXT.replace('<!-- kbl: D2 -->', '<!-- kbl: D2 D3 -->').replace('Hourly.', 'Every hour.');
  const d = readDiff(core, old, next)!;
  assert.deepEqual([d.brought, d.dropped, d.added, d.removed, d.too_large], [[3], [], 2, 2, false]);
  assert.deepEqual(d.hunks.map((h) => h.section ?? null), ['retention']);
  assert.equal(diffSummary(d), '2 lines added, 2 lines removed; markers bring in D3.');
  assert.equal(diffSummary(readDiff(core, old, old)!), 'The two copies have the same text.');
  assert.deepEqual(coversChange([1, 2], [2, 3]), { brought: [3], dropped: [1] });
  const p = { published: [
    { commit: COMMIT, covers: [2], by: 'ana', at: 1, digest: DIGEST },
    { commit: COMMIT_2, covers: [2, 3], by: 'ana', at: 2 },
    { commit: COMMIT, covers: [2, 3], by: 'ana', at: 3, digest: DIGEST },
  ] };
  assert.deepEqual(comparable(p), [{ commit: COMMIT, covers: [2, 3] }], 'only commits with a stored copy, newest first, once each');
  assert.deepEqual(specCopyRequest('f1', COMMIT), { path: '/v1/work/features/spec/copy', body: { feature: 'f1', commit: COMMIT } });
  assert.equal(parseCopy({ commit: COMMIT, digest: DIGEST, text: 'x' }, COMMIT), 'x');
  assert.equal(parseCopy({ commit: COMMIT_2, text: 'x' }, COMMIT), null, 'a copy of another commit is not shown');
});

test('a proposal may name its section and a publish may ask to split again', () => {
  assert.deepEqual(proposeRequest('f1', { title: ' T ', text: ' x ', section: ' retention ' }).body, { feature: 'f1', title: 'T', text: 'x', section: 'retention' });
  assert.deepEqual(proposeRequest('f1', { title: 'T', text: 'x' }).body, { feature: 'f1', title: 'T', text: 'x' });
  const r = publishRequest('f1', COMMIT, [3, 2], true);
  assert.ok(typeof r !== 'string');
  assert.deepEqual(r.body, { feature: 'f1', commit: COMMIT, covers: [2, 3], resplit: true });
  const plain = publishRequest('f1', COMMIT, []);
  assert.ok(typeof plain !== 'string');
  assert.equal('resplit' in plain.body, false);
});
