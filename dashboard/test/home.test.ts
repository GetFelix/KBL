import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { ItemRow, MainRow, Sources } from '../src/fold.ts';
import { tiedFor, featureLights, lightChanges, lightMap, agingPoints, agingText, capAging, cumulativeFlow, flowText, systemHealth, fleet, flowSegments, nextUp, queueTop, redMains, rootBlockers, stuckItems, waitSummary } from '../src/home.ts';
import type { FeatureRow } from '../src/features.ts';
import type { Waiting } from '../src/inbox.ts';
import type { Baseline } from '../src/metrics.ts';
import type { WorkerRow } from '../src/workers.ts';
import { createRequire } from 'node:module';

// Built by `npm run wasm`.
const { Folder } = createRequire(import.meta.url)('../.wasm-node/kbl_wasm.js');

const H = 3_600_000;
const now = 100 * H;
const item = (id: string, stage: string, hoursIn: number | null, extra: Partial<ItemRow> = {}): ItemRow => ({ id, title: `title ${id}`, stage, stage_since_ms: hoursIn === null ? null : now - hoursIn * H, ...extra });
const none: ReadonlyMap<string, Waiting> = new Map();

test('the flow strip counts each stage as All work filtered to it shows, with its oldest age and the slowest stage marked', () => {
  const base = new Map<string, Baseline>([['ready', { p50: 1 * H, p85: 4 * H }], ['in_review', { p50: 2 * H, p85: 10 * H }]]);
  const items = [
    item('r1', 'ready', 5),
    item('r2', 'ready', 1),
    item('p1', 'in_review', 20),
    item('p1-fix', 'in_review', 2, { parent: 'p1' }),
    item('t1', 'triage', 1),
    item('d1', 'done', null),
    item('b1', 'blocked', 3),
  ];
  const segs = flowSegments(items, now, base);
  assert.deepEqual(segs.map((s) => s.stage), ['triage', 'proposed', 'ready', 'held', 'in_review', 'needs_you', 'blocked'], 'done and closed are not part of the flow');
  const by = new Map(segs.map((s) => [s.stage, s]));
  assert.equal(by.get('in_review')!.count, 1, 'a child under its root in the same stage is not a card of its own');
  assert.equal(by.get('ready')!.count, 2);
  assert.equal(by.get('proposed')!.count, 0);
  assert.equal(by.get('ready')!.oldest, 5 * H);
  assert.equal(by.get('ready')!.tone, 'p85');
  assert.equal(by.get('ready')!.fill, 1, 'the bar stops at the p85');
  assert.equal(by.get('in_review')!.binding, true, 'the slowest stage is the one furthest past its own p85');
  assert.equal(segs.filter((s) => s.binding).length, 1);
  assert.equal(by.get('triage')!.base, null);
  assert.equal(by.get('triage')!.fill, null, 'no history, no bar');
  assert.equal(by.get('triage')!.tone, null);
  assert.deepEqual(segs.filter((s) => s.waits).map((s) => s.stage), ['needs_you', 'blocked']);
  assert.equal(flowSegments(items, now, new Map()).some((s) => s.binding), false, 'too little history names no stage');
});

test('the queue shows the oldest few waiting on the viewer and says how many more', () => {
  const items = [
    item('q1', 'needs_you', 1, { needs: 'question', question: 9 }),
    item('q2', 'needs_you', 1, { needs: 'question', question: 3 }),
    item('p1', 'proposed', 1),
    item('mine', 'needs_you', 1, { needs: 'check_failed', assignee: { person: 'ana' } }),
    item('theirs', 'needs_you', 1, { needs: 'check_failed', assignee: { person: 'bo' } }),
    item('r1', 'ready', 1),
  ];
  const waiting = new Map<string, Waiting>([['p1', { key: 'p', at: 1 }], ['mine', { key: 'm', at: 5 }]]);
  const q = queueTop(items, 'ana', waiting, 3);
  assert.deepEqual(q.top.map((i) => i.id), ['p1', 'q2', 'mine'], 'oldest first, as Needs you orders it');
  assert.deepEqual([q.more, q.total], [1, 4], 'what another person was assigned is theirs');
  assert.deepEqual(queueTop([], 'ana', none), { top: [], more: 0, total: 0 });
});

test('with nothing waiting on the viewer, the next thing likely to is a pull request waiting on a person, then a review, then triage', () => {
  const review = [
    item('pr-new', 'in_review', 1, { pr_waits: 'ci_green_no_reviewer' }),
    item('pr-old', 'in_review', 9, { pr_waits: 'ci_green_no_reviewer' }),
    item('pr-ok', 'in_review', 2, { pr_waits: 'approved_not_merged' }),
    item('pr-plain', 'in_review', 30),
  ];
  assert.deepEqual(nextUp(review, 'ana', now), { item: review[2], why: 'In review, approved upstream and not merged' });
  assert.equal(nextUp(review.slice(0, 2), 'ana', now)?.item.id, 'pr-old', 'the longest waiting first');
  assert.equal(nextUp([review[3]], 'ana', now)?.why, 'In review, the next to want a reviewer');
  assert.equal(nextUp([item('t', 'triage', 1)], 'ana', now)?.why, 'Being triaged, then it asks for a tier');
  assert.equal(nextUp([item('pr', 'in_review', 1, { pr_waits: 'ci_green_no_reviewer', assignee: { person: 'bo' } })], 'ana', now), null, 'another person’s item is theirs');
  assert.equal(nextUp([item('r', 'ready', 1), item('h', 'held', 1)], 'ana', now), null, 'nothing coming is nothing');
});

test('signed out, the summary is the team’s: what waits on anyone and what review waits on', () => {
  const items = [
    item('a', 'needs_you', 1, { needs: 'question', question: 4, assignee: { person: 'bo' } }),
    item('b', 'proposed', 1),
    item('c', 'in_review', 1, { pr_waits: 'ci_green_no_reviewer' }),
    item('d', 'in_review', 1, { pr_waits: 'approved_not_merged' }),
    item('e', 'in_review', 1),
  ];
  const s = waitSummary(items, new Map([['b', { key: 'b', at: 9 }]]));
  assert.deepEqual([s.waiting, s.oldest?.id, s.inReview, s.noReviewer, s.unmerged], [2, 'a', 3, 1, 1]);
  assert.equal(waitSummary([], none).oldest, null);
});

test('the fleet is every live worker and every hand-started holder, working first then by name, with no ranking', () => {
  const w = (worker: string, extra: Partial<WorkerRow> = {}): WorkerRow => ({ worker, supervisor: 'sup', vendor: null, profile: null, model: null, started_ms: 0, stopped_ms: null, finished: false, alive_ms: null, holds: null, ...extra });
  const rows = [
    w('zed', { holds: { item: 'r1', attempt: 2 }, alive_ms: now - 60_000 }),
    w('amy'),
    w('done', { stopped_ms: 1, finished: true }),
    w('going', { stopped_ms: 1, holds: { item: 'r3', attempt: 1 } }),
  ];
  const items = [
    item('r1', 'held', 1, { holder: 'zed', held_attempt: 2, active_ms: now - 5_000 }),
    item('r2', 'held', 1, { holder: 'hand', held_attempt: 1, holder_alive_ms: now - 10 * 60_000 }),
    item('r3', 'held', 1, { holder: 'going', held_attempt: 1 }),
  ];
  const f = fleet(rows, items, now);
  assert.deepEqual(f.map((l) => [l.name, l.state]), [['hand', 'working'], ['zed', 'working'], ['amy', 'idle']], 'a worker giving its hold back is ending, not working');
  const zed = f.find((l) => l.name === 'zed')!;
  assert.deepEqual([zed.hold?.item, zed.hold?.attempt, zed.hold?.title, zed.hold?.active_ms, zed.beat?.silent, zed.stoppable], ['r1', 2, 'title r1', now - 5_000, false, true]);
  const hand = f.find((l) => l.name === 'hand')!;
  assert.deepEqual([hand.supervisor, hand.stoppable, hand.beat?.silent], [null, false, true], 'no supervisor started it, so there is nothing to stop');
  assert.equal(f.find((l) => l.name === 'amy')!.beat, null, 'no heartbeat recorded says nothing');
  assert.ok(f.every((l) => !('busy' in l)));
});

test('root blockers are the open items holding the most back, and red mains are the red ones', () => {
  const items = [
    item('a', 'ready', 1, { root_blocker: true, holds_up: 2 }),
    item('b', 'held', 1, { root_blocker: true, holds_up: 5 }),
    item('c', 'blocked', 1, { holds_up: 9 }),
    item('d', 'done', null, { root_blocker: true, holds_up: 7 }),
    item('e', 'ready', 1, { root_blocker: true, holds_up: 2 }),
  ];
  assert.deepEqual(rootBlockers(items).map((i) => i.id), ['b', 'a', 'e'], 'one that waits itself is not a root, and done holds nothing');
  assert.deepEqual(rootBlockers(items, 1).map((i) => i.id), ['b']);
  const mains: MainRow[] = [{ source: 'github', repo: 'x/one', state: 'green', head: 'a' }, { source: 'github', repo: 'x/two', state: 'red', head: 'b', check: 'ci' }];
  assert.deepEqual(redMains(mains).map((m) => m.repo), ['x/two']);
  assert.deepEqual(redMains(undefined), []);
});

test('system health flags a stale, a never-synced and a lagging source, a source that cannot read, and a token about to expire', () => {
  const M = 60_000;
  const src = (source: string, sync?: { last_ms: number | null; poll_ms?: number; lag_ms?: number }) => ({ source, open: 1, arrived: 0, ...(sync ? { sync } : {}) });
  const sources: Sources = {
    sources: [
      src('github:fresh', { last_ms: now - 2 * M, poll_ms: 5 * M }),
      src('github:stale', { last_ms: now - 20 * M, poll_ms: 5 * M }),
      src('gitlab:new', { last_ms: null }),
      src('jira:slow', { last_ms: now - M, lag_ms: 9 * M }),
      src('ado:unreported'),
    ],
    stalled: [{ source: 'github:fresh', repo: 'o/gone', status: 404 }],
  };
  const w = (worker: string, token_expires_ms?: number | null, extra: Partial<WorkerRow> = {}): WorkerRow => ({ worker, supervisor: 's', vendor: null, profile: null, model: null, started_ms: 0, stopped_ms: null, finished: false, alive_ms: null, holds: null, token_expires_ms, ...extra });
  const workers = [w('soon', now + M), w('later', now + 10 * M), w('gone', now - M), w('unknown'), w('stopped', now + M, { stopped_ms: 1 })];
  const h = systemHealth(sources, workers, now);
  assert.deepEqual(h.flags.map((f) => [f.kind, f.subject, f.to]), [
    ['stale', 'github:stale', 'sources'],
    ['never', 'gitlab:new', 'sources'],
    ['lag', 'jira:slow', 'sources'],
    ['unreadable', 'github:fresh', 'sources'],
    ['token', 'soon', 'workers'],
    ['token', 'gone', 'workers'],
  ], 'a source or token the gateway reports nothing for is not guessed at, and a stopped worker has no token to expire');
  assert.equal(h.reported, 4);
  assert.equal(h.quiet, null);
  assert.equal(h.flags[0]!.text, 'github:stale last synced 20m ago, over 3 polls of 5m');
  assert.equal(h.flags[4]!.text, 'The token of soon expires in 1m');
  assert.equal(h.flags[5]!.text, 'The token of gone has expired');
  assert.ok(h.flags.every((f) => f.text.length > 0 && !/busy|score|rank/i.test(f.text)));
});

test('a healthy system is one quiet line, and one that only partly reports sync does not claim to be synced', () => {
  const full = (source: string) => ({ source, open: 1, arrived: 0, sync: { last_ms: now - 60_000, lag_ms: 1000 } });
  const healthy = systemHealth({ sources: [full('github:a')], stalled: [] }, [], now);
  assert.deepEqual([healthy.flags, healthy.quiet], [[], 'All sources synced']);
  const partial = systemHealth({ sources: [full('github:a'), { source: 'github:b', open: 1, arrived: 0 }], stalled: [] }, [], now);
  assert.equal(partial.quiet, '1 of 2 sources report sync times.');
  const mute = systemHealth({ sources: [{ source: 'github:a', open: 1, arrived: 0 }], stalled: [] }, [], now);
  assert.equal(mute.quiet, '1 source, no sync reported yet');
  const nolag = systemHealth({ sources: [{ source: 'github:a', open: 1, arrived: 0, sync: { last_ms: now - 60_000 } }], stalled: [] }, [], now);
  assert.equal(nolag.quiet, 'All sources report a sync time. Lag is not reported for every source.', 'lag was not checked, so the line does not say synced');
  assert.equal(systemHealth({ sources: [], stalled: [] }, [], now).quiet, null, 'no source at all, nothing to say');
  assert.equal(systemHealth({ sources: [], stalled: [{ source: 'github:a', repo: 'o/r', status: 404 }] }, [], now).quiet, null);
  // The default interval stands in when a source does not report its own.
  const edge = systemHealth({ sources: [{ source: 'github:a', open: 0, arrived: 0, sync: { last_ms: now - 15 * 60_000 } }, { source: 'github:b', open: 0, arrived: 0, sync: { last_ms: now - 16 * 60_000 } }], stalled: [] }, [], now);
  assert.deepEqual(edge.flags.map((f) => f.subject), ['github:b'], 'exactly three polls is not yet stale');
});

test('a finished or stopped worker has no token to flag', () => {
  const w = (worker: string, extra: Partial<WorkerRow>): WorkerRow => ({ worker, supervisor: 's', vendor: null, profile: null, model: null, started_ms: 0, stopped_ms: null, finished: false, alive_ms: null, holds: null, token_expires_ms: now - 1, ...extra });
  const h = systemHealth({ sources: [], stalled: [] }, [w('live', {}), w('done', { stopped_ms: 5, finished: true }), w('finishing', { finished: true })], now);
  assert.deepEqual(h.flags.map((f) => f.subject), ['live']);
});

test('an open feature’s spec is flagged once its newest published commit has waited past the window unfetched', () => {
  const M = 60_000;
  const none = { sources: [], stalled: [] };
  const feature = (id: string, spec: FeatureRow['spec'], closed = false) => ({ id, title: `title ${id}`, closed, spec }) as FeatureRow;
  const spec = (published_ms: number, copied: boolean, fetched_ms: number | null) => ({ repo: 'o/r', path: 'spec.md', commit: 'abcdef0123456789abcdef0123456789abcdef01', published_ms, copied, fetched_ms });
  const fresh = feature('fresh', spec(now - 60 * M, true, now - 50 * M));
  const healthy = systemHealth(none, [], now, [fresh, feature('draft', { repo: 'o/r', path: 'spec.md', commit: null }), feature('bare', null)]);
  assert.deepEqual([healthy.flags, healthy.quiet, healthy.allReported], [[], '1 of 1 published spec fetched, last fetch 50m ago.', true]);
  const recent = systemHealth(none, [], now, [fresh, feature('new', spec(now - 15 * M, false, null))]);
  assert.deepEqual([recent.flags, recent.quiet, recent.allReported], [[], '1 of 2 published specs fetched, last fetch 50m ago.', false], 'exactly the window is not yet late, and not a check mark');
  const late = systemHealth(none, [], now, [fresh, feature('never', spec(now - 20 * M, false, null)), feature('old', spec(now - 30 * M, false, now - 120 * M)), feature('shut', spec(now - 30 * M, false, null), true)]);
  assert.deepEqual(late.flags.map((f) => [f.kind, f.subject, f.to]), [['spec', 'never', 'feature'], ['spec', 'old', 'feature']], 'a closed feature is left alone');
  assert.equal(late.flags[0]!.text, 'title never: commit abcdef0 was published 20m ago and is not fetched; its spec has never been fetched');
  assert.match(late.flags[1]!.text, /its spec was last fetched 2h ago$/);
  assert.equal(late.quiet, null);
  const both = systemHealth({ sources: [{ source: 'github:a', open: 0, arrived: 0, sync: { last_ms: now - M, lag_ms: 0 } }], stalled: [] }, [], now, [fresh]);
  assert.equal(both.quiet, 'All sources synced. 1 of 1 published spec fetched, last fetch 50m ago.');
});

test('aging points list each open item by stage, oldest first, with lines only for stages that have history', () => {
  const base = new Map<string, Baseline>([['ready', { p50: 1 * H, p85: 4 * H }]]);
  const items = [
    item('r1', 'ready', 5),
    item('r2', 'ready', 2),
    item('r3', 'ready', 0.5),
    item('t1', 'triage', 9),
    item('t1-child', 'triage', 1, { parent: 't1' }),
    item('d1', 'done', null),
    item('n1', 'ready', null),
  ];
  const by = new Map(agingPoints(items, now, base).map((g) => [g.stage, g]));
  assert.deepEqual([...by.keys()], ['triage', 'proposed', 'ready', 'held', 'in_review', 'needs_you', 'blocked']);
  const ready = by.get('ready')!;
  assert.deepEqual(ready.points.map((p) => [p.id, p.age / H, p.tone]), [['r1', 5, 'p85'], ['r2', 2, 'p50'], ['r3', 0.5, null]], 'an item with no recorded stage entry has no age to plot');
  assert.deepEqual(ready.base, { p50: H, p85: 4 * H });
  assert.equal(by.get('triage')!.base, null, 'no history, no lines');
  assert.deepEqual(by.get('triage')!.points.map((p) => [p.id, p.tone]), [['t1', null]], 'a child in its root’s stage is not a dot of its own');
  assert.equal(by.get('proposed')!.points.length, 0);
});

test('the aging chart keeps the oldest dots when it is capped and says how many it left out', () => {
  const items = [item('a', 'ready', 9), item('b', 'held', 7), item('c', 'ready', 1), item('d', 'triage', 3)];
  const stages = agingPoints(items, now, new Map());
  const cap = capAging(stages, 2);
  assert.equal(cap.hidden, 2);
  assert.deepEqual(cap.stages.flatMap((g) => g.points.map((p) => p.id)).sort(), ['a', 'b']);
  assert.equal(capAging(stages, 10).hidden, 0);
  const text = agingText(cap.stages, cap.hidden);
  assert.match(text, /4 open items\. Oldest is a in Ready for 9h\./);
  assert.match(text, /2 youngest are not drawn/);
  assert.match(agingText([], 0), /no open item has a recorded stage entry/);
  assert.ok(!/busy|slow agent|rank/i.test(text));
});

test('the cumulative flow counts open items per stage per day from the wasm fold, and each day sums to its open total', () => {
  const D = 24 * H;
  const fold = new Folder();
  const rec = (at_ms: number, r: Record<string, unknown>, by = 'gabriel', actor = 'person') => new TextEncoder().encode(JSON.stringify({ at_ms, by, actor, v: 8, ...r }));
  let at = 0;
  const put = (t: number, r: Record<string, unknown>, by?: string, actor?: string) => assert.ok(fold.apply(at++, rec(t, r, by, actor)));
  put(0, { kind: 'format_raised', to: 8 });
  // a: imported on day 0, closed on day 1. b: imported on day 1 and still open.
  put(2 * H, { kind: 'imported', item: 'a', source: 'github', upstream_id: 'o/r#1', title: 'a' }, 'ingest', 'tracker');
  put(D + 2 * H, { kind: 'closed', item: 'a', why: 'wontfix' });
  put(D + 3 * H, { kind: 'imported', item: 'b', source: 'github', upstream_id: 'o/r#2', title: 'b' }, 'ingest', 'tracker');
  const f = cumulativeFlow({ flowJson: (n: number, d: number) => fold.flow_json(n, d) }, 3 * D, 3)!;
  assert.equal(f.days.length, 3);
  assert.deepEqual(f.days.map((d) => d.total), [1, 1, 1], 'a closed item leaves every band; the open one stays in its stage');
  assert.equal(f.days[0]!.end_ms, D);
  assert.equal(f.partial, false);
  const text = flowText(f);
  assert.match(text, /Open items at 24 h steps over the last 3 days: 1 at the start, 1 now, unchanged\./);
});

test('the cumulative flow reads a plain answer, and says so when the fold cannot give one', () => {
  const f = cumulativeFlow({ flowJson: () => JSON.stringify({ partial: true, per_day: [{ end_ms: 1, counts: { ready: 2, triage: 1 } }, { end_ms: 2, counts: { ready: 5, triage: 1, held: 1 } }] }) }, 2, 2)!;
  assert.deepEqual(f.days.map((d) => d.total), [3, 7]);
  assert.equal(flowText(f), 'Open items at 24 h steps over the last 2 days: 3 at the start, 7 now, up 4. Ready moved most, up 3. The earliest days may undercount.');
  assert.equal(cumulativeFlow({ flowJson: () => 'nope' }, 0), null);
  assert.equal(cumulativeFlow({ flowJson: () => '{}' }, 0), null);
  assert.equal(flowText(null), 'Cumulative flow: no history yet.');
});

const lightOf = (light: string, extra: Record<string, unknown> = {}) => ({ light, open: true, spec_published: true, open_proposals: [], open_questions: [], uncovered: [], needs_you: [], budget_spent: false, not_done: [], items: 0, work_items: 0, ...extra });
const feature = (id: string, light: string, extra: Partial<FeatureRow> = {}, lx: Record<string, unknown> = {}): FeatureRow =>
  ({ id, title: `Feature ${id}`, owner: 'ana', source: 'github', repo: 'r', upstream: null, spec: null, version: 1, closed: false, rulings: 0, light: lightOf(light, lx), holders: [], ...extra }) as FeatureRow;

test('Home lists the viewer\'s red features with every recorded reason and counts the rest', () => {
  const rows = [
    feature('b', 'red', {}, { open_proposals: [1, 2], open_questions: [3], uncovered: [4], budget_spent: true, not_done: ['x', 'y'], items: 5 }),
    feature('a', 'red', { owner: 'lee', holders: ['ana'] }, { open_questions: [1] }),
    feature('c', 'green'),
    feature('d', 'amber', {}, { not_done: ['z'], items: 2 }),
    feature('e', 'red', { owner: 'lee' }, { open_questions: [1] }),
    feature('f', 'red', { closed: true, light: lightOf('closed') as never }),
  ];
  const got = featureLights(rows, 'ana');
  assert.deepEqual(got.red.map((l) => l.id), ['a', 'b'], 'a holder counts, a stranger and a closed feature do not, and red ones sort by title');
  assert.equal(got.calm, 2, 'green and amber collapse into a count');
  assert.deepEqual(got.red[1]!.reasons, ['2 open proposals', '1 open question', '1 decision not in the spec', 'budget spent', '2 of 5 items not done']);
  assert.equal(got.red[1]!.word, 'Red');
  assert.notEqual(got.red[1]!.glyph, '');
  assert.deepEqual(featureLights(rows, 'nobody'), { red: [], calm: 0 });
});

test('Home strips bidi and control characters from a feature title', () => {
  const [line] = featureLights([feature('t', 'red', { title: 'gnp\u202E.exe\u0007' }, { open_questions: [1] })], 'ana').red;
  assert.equal(line!.title, 'gnp.exe');
});

test('a light that moved is said once, a first sighting is not a change, and other people\'s features are not mentioned', () => {
  const before = lightMap([feature('a', 'red'), feature('b', 'green'), feature('c', 'red', { owner: 'lee' })], 'ana');
  assert.deepEqual([...before.keys()], ['a', 'b']);
  const next = [feature('a', 'green'), feature('b', 'green'), feature('n', 'red'), feature('c', 'green', { owner: 'lee' })];
  assert.deepEqual(lightChanges(before, next, 'ana'), ['Feature a is now green']);
});

test('a record touching one feature rebuilds at most that feature\'s light, and Home reads rows only for a signed-in person', async () => {
  const { featureReader } = await import('../src/feature-read.ts');
  const encoder = new TextEncoder();
  const f = new Folder();
  let at = 0;
  const send = (r: object) => assert.ok(f.apply(at++, encoder.encode(JSON.stringify({ v: 30, at_ms: 9e12, by: 'ana', actor: 'person', ...r }))), JSON.stringify(r));
  send({ kind: 'format_raised', to: 30 });
  for (let i = 0; i < 12; i++) send({ kind: 'feature_created', item: `feat-${i}`, title: `Feature ${i}`, owner: 'ana', source: 'github', repo: 'GetFelix/felix', items: 60, max_depth: 4 });
  let tracker: { kind: 'signed-out' } | { kind: 'signed-in'; person: string; reviewLimit: number } = { kind: 'signed-out' };
  const got: { features?: FeatureRow[] }[] = [];
  const source = { featureCount: () => f.feature_count(), featuresJson: () => f.features_json(), featureJson: (id: string) => f.feature_json(id), featureGraphJson: (id: string) => f.feature_graph_json(id) };
  const read = featureReader(source, () => ({ view: 'home' as const, feature: null, tracker }), () => false, (r) => got.push(r));
  read();
  assert.equal(f.feature_builds(), 0, 'signed out, Home builds no light');
  tracker = { kind: 'signed-in', person: 'ana', reviewLimit: 0 };
  read();
  assert.equal(f.feature_builds(), 12, 'signed in, Home reads each light once');
  send({ kind: 'spec_linked', item: 'feat-3', repo: 'GetFelix/felix', path: 'docs/x.md' });
  read();
  assert.equal(f.feature_builds(), 13, 'one record, one light');
  assert.equal(got.at(-1)?.features?.length, 12);
  read();
  assert.equal(f.feature_builds(), 13, 'a read with no new record builds nothing');
});

test('Home lists a feature the tracker says the viewer may decide, though the log ties them to nothing', () => {
  const rows = [feature('d', 'red', { owner: 'lee' }, { open_proposals: [1] }), feature('o', 'red', { owner: 'lee' }, { open_proposals: [1] })];
  assert.deepEqual(featureLights(rows, 'ana').red, [], 'the fold alone knows no grant');
  const got = featureLights(rows, 'ana', new Set(['d']));
  assert.deepEqual(got.red.map((l) => [l.id, l.reasons]), [['d', ['1 open proposal']]]);
  assert.deepEqual([...lightMap(rows, 'ana', new Set(['d'])).keys()], ['d']);
  assert.deepEqual(lightChanges(new Map([['d', 'green' as const]]), rows, 'ana', new Set(['d'])), ['Feature d is now red']);
});

test('the tracker\'s answer is read as ids and a cut-off flag, and anything else is refused', async () => {
  const { parseMine } = await import('../src/features.ts');
  assert.deepEqual(parseMine({ features: ['a', 'b'], truncated: true }), { ids: ['a', 'b'], truncated: true });
  assert.deepEqual(parseMine({ features: [] }), { ids: [], truncated: false });
  assert.equal(parseMine({ features: [1] }), null);
  assert.equal(parseMine(null), null);
});

test('a new person never sees the previous person\'s set from the tracker', () => {
  const asked = { viewer: 'ana', ids: new Set(['d']) };
  assert.deepEqual([...tiedFor(asked, 'ana')], ['d']);
  assert.deepEqual([...tiedFor(asked, 'lee')], []);
  assert.deepEqual([...tiedFor(null, 'ana')], []);
});

const slow: Baseline = { p50: 0.5 * H, p85: 1.5 * H };
const heldBase: ReadonlyMap<string, Baseline> = new Map([['held', slow]]);
const held = (id: string, hoursIn: number, attempt: number, wroteHoursAgo: number, extra: Partial<ItemRow> = {}) => item(id, 'held', hoursIn, { holder: 'w1', held_attempt: attempt, active_ms: now - wroteHoursAgo * H, ...extra });

test('an item looks stuck from attempt 3, or held and silent past the stage p85', () => {
  const items = [
    held('second', 1, 2, 0),
    held('third', 1, 3, 0),
    held('wrote', 5, 1, 0.5),
    held('beating', 5, 1, 4, { holder_alive_ms: now - 60_000 }),
    held('quiet', 3, 1, 2),
    held('silent', 4, 4, 3, { holder_alive_ms: now - 2 * H }),
    held('unwritten', 2, 1, 0, { active_ms: 0 }),
  ];
  const got = stuckItems(items, now, heldBase);
  assert.deepEqual(got.map((l) => [l.id, l.why]), [
    ['silent', ['attempt 4', 'held 4h, no write since 3h, no heartbeat since 2h; stage p85 is 1h 30m']],
    ['quiet', ['held 3h, no write since 2h; stage p85 is 1h 30m']],
    ['unwritten', ['held 2h, no write recorded; stage p85 is 1h 30m']],
    ['third', ['attempt 3']],
  ]);
  assert.ok(!JSON.stringify(got).includes('w1'), 'the flag names no agent');
});

test('a stage with too little history flags no silence, and the attempt rule still applies', () => {
  const got = stuckItems([held('quiet', 30, 1, 20), held('third', 30, 3, 20)], now, new Map());
  assert.deepEqual(got.map((l) => [l.id, l.why]), [['third', ['attempt 3']]]);
});

test('the flags of a hold clear when the item moves stage or the hold ends', () => {
  const base = new Map([['held', slow], ['in_review', slow], ['ready', slow]]);
  const entered = held('entered', 0.1, 1, 2);
  const left = item('left', 'in_review', 3, { holder: 'w1', held_attempt: 1, active_ms: now - 3 * H });
  const ended = item('ended', 'ready', 3, { holder: null, held_attempt: null });
  assert.deepEqual(stuckItems([entered, left, ended], now, base), []);
});

test('a stale item and its open rework are flagged on the items until the rework is done', () => {
  const built = item('built', 'done', null, { stale: { rework: 'rw', at: 7, ruling: 3 } });
  const rework = item('rw', 'ready', 1, { work: 'rework', rework_of: 'built' });
  assert.deepEqual(stuckItems([built, rework], now, new Map()).map((l) => [l.id, l.why]), [
    ['rw', ['rework of built, not done']],
    ['built', ['STALE (by D3), rework rw']],
  ]);
  const redone = [item('built', 'done', null, { stale: null }), item('rw', 'done', null, { work: 'rework', rework_of: 'built' })];
  assert.deepEqual(stuckItems(redone, now, new Map()), []);
  assert.deepEqual(stuckItems([item('built', 'closed', null), rework], now, new Map()), [], 'a dropped item leaves nothing to redo');
});
