import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { ItemRow, MainRow, Sources } from '../src/fold.ts';
import { systemHealth, fleet, flowSegments, nextUp, queueTop, redMains, rootBlockers, waitSummary } from '../src/home.ts';
import type { Waiting } from '../src/inbox.ts';
import type { Baseline } from '../src/metrics.ts';
import type { WorkerRow } from '../src/workers.ts';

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
  assert.equal(mute.quiet, '0 of 1 sources report sync times.');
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
