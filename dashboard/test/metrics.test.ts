import assert from 'node:assert/strict';
import test from 'node:test';
import { ageText, baselines, bindingStage, columnStats, duration, metrics, metricsText, money, perItem, type MetricsReport } from '../src/metrics.ts';
import type { ItemRow } from '../src/fold.ts';

const report = (o: Partial<MetricsReport> = {}): MetricsReport => ({
  days: 30,
  partial: false,
  clock_behind: false,
  stages: [
    { stage: 'triage', n: 4, p50_ms: 3_600_000, p85_ms: 90_000_000 },
    { stage: 'in_review', n: 0, p50_ms: null, p85_ms: null },
  ],
  throughput: { done: 9, per_day: [0, 3, 6], per_week: [2, 7] },
  rework: { done: 9, redos: 3, reopened: 1, failed_attempts: 4, redos_per_done: 1 / 3, reopened_per_done: 1 / 9, failed_attempts_per_done: 4 / 9 },
  cost: { done: 9, total_micros: 4_500_000, per_done_micros: 500_000, unattributed_micros: 250_000, by_model: [{ model: 'm1', cost_micros: 4_250_000, per_done_micros: 472_222, unpriced: true }] },
  supervision: { done: 9, touched: 6, touches: 15, touches_per_done: 15 / 9, touched_share_permille: 666, wait_on_person: { n: 9, p50_ms: 120_000, p85_ms: 7_200_000 } },
  ...o,
});

test('spans read in their two largest units, and no figure is a dash', () => {
  assert.deepEqual([0, 45_000, 720_000, 12_000_000, 7_200_000, 90_000_000, 86_400_000].map(duration), ['0s', '45s', '12m', '3h 20m', '2h', '1d 1h', '1d']);
  assert.equal(duration(null), '—');
});

test('averages carry one decimal and money comes from the spend formatter', () => {
  assert.equal(perItem(1 / 3), '0.3');
  assert.equal(perItem(null), '—');
  assert.equal(money(500_000), '$0.50');
  assert.equal(money(null), '—');
});

test('the dialog words every section from the report', () => {
  const x = metricsText(report());
  assert.deepEqual(x.stages[0], { label: 'Triage', cells: ['4', '1h', '1d 1h'] });
  assert.deepEqual(x.stages[1].cells, ['0', '—', '—'], 'a stage nobody stayed in shows dashes, not zero time');
  assert.equal(x.throughput.summary, '9 items done in the last 30 days');
  assert.deepEqual(x.throughput.weeks.map((r) => r.label), ['1 week earlier', 'Latest 7 days']);
  assert.deepEqual(x.rework[0].cells, ['3', '0.3']);
  assert.equal(x.cost.summary, '$0.50 per done item ($4.50 over 9 items)');
  assert.match(x.cost.note ?? '', /no model/);
  assert.match(x.cost.note ?? '', /no price yet/);
  assert.deepEqual(x.supervision[0].cells, ['6 of 9', '66%']);
  assert.deepEqual(x.supervision[2].cells, ['2m p50', '2h p85']);
  assert.equal(x.empty, null);
});

test('nothing done says so and shows no invented averages', () => {
  const x = metricsText(report({ throughput: { done: 0, per_day: [0], per_week: [0] }, rework: { done: 0, redos: 0, reopened: 0, failed_attempts: 0, redos_per_done: null, reopened_per_done: null, failed_attempts_per_done: null }, cost: { done: 0, total_micros: 0, per_done_micros: null, unattributed_micros: 0, by_model: [] }, days: 1 }));
  assert.match(x.empty ?? '', /No items finished in the last day/);
  assert.equal(x.rework[0].cells[1], '—');
  assert.equal(x.cost.summary, 'Nothing done to spread a cost over');
  assert.equal(x.cost.note, null);
});

test('a partial window is flagged', () => {
  assert.match(metricsText(report({ partial: true })).partial ?? '', /too few stage times/);
});

test('a clock behind the records is flagged', () => {
  assert.equal(metricsText(report()).clockBehind, null);
  assert.match(metricsText(report({ clock_behind: true })).clockBehind ?? '', /clock is behind/);
});

test('an answer that is not a report is refused', () => {
  assert.equal(metrics({ metricsJson: () => '{}' }, 0, 7), null);
  assert.equal(metrics({ metricsJson: () => 'nope' }, 0, 7), null);
  assert.equal(metrics({ metricsJson: () => JSON.stringify(report()) }, 0, 30)?.days, 30);
});

const H = 3_600_000;
const times = [
  { stage: 'in_review', n: 6, p50_ms: 2 * H, p85_ms: 10 * H },
  { stage: 'ready', n: 5, p50_ms: H, p85_ms: 4 * H },
  { stage: 'triage', n: 4, p50_ms: H, p85_ms: 2 * H },
];

test('an age is coloured against its stage only once the stage has five finished stays', () => {
  const base = baselines(times);
  assert.deepEqual([...base.keys()], ['in_review', 'ready']);
  const now = 100 * H;
  const at = (h: number, stage = 'in_review'): ItemRow => ({ id: 'x', title: 't', stage, stage_since_ms: now - h * H });
  assert.deepEqual(ageText(at(1), now, base.get('in_review')), { text: '1h in stage', tone: null });
  assert.deepEqual(ageText(at(3), now, base.get('in_review')), { text: '3h in stage, past p50', tone: 'p50' });
  assert.deepEqual(ageText(at(11), now, base.get('in_review')), { text: '11h in stage, past p85', tone: 'p85' });
  assert.deepEqual(ageText(at(30, 'triage'), now, base.get('triage')), { text: '1d 6h in stage', tone: null }, 'no history, no colour');
  assert.equal(ageText({ ...at(1), stage: 'done' }, now, undefined), null, 'Done has no age');
  assert.equal(ageText({ ...at(1), stage_since_ms: null }, now, undefined), null);
  assert.equal(columnStats('in_review', [at(3), at(11)], now, base.get('in_review')), 'oldest 11h · p50 2h · p85 10h');
  assert.equal(columnStats('triage', [], now, undefined), 'no history yet');
  assert.equal(columnStats('done', [], now, undefined), null);
});

test('the footer names the stage furthest past its own p85, and why', () => {
  const base = baselines(times);
  const now = 100 * H;
  const item = (id: string, stage: string, h: number, o: Partial<ItemRow> = {}): ItemRow => ({ id, title: id, stage, stage_since_ms: now - h * H, ...o });
  const items = [
    item('r1', 'in_review', 31, { pr_waits: 'ci_green_no_reviewer' }),
    item('r2', 'in_review', 1, { pr_waits: 'approved_not_merged' }),
    item('q1', 'ready', 5),
  ];
  // In review is 3.1 times its p85, Ready 1.25 times.
  assert.equal(bindingStage(items, now, base), "Slowest to move: In review, 2 PRs waiting, 1 with no reviewer, 1 approved and not merged. Oldest 1d 7h, past the team's p85 of 10h.");
  assert.equal(bindingStage([items[2]], now, base, true), "Slowest to move: Ready, 1 item waits for an agent, and review is full so agents are paused. Oldest 5h, past the team's p85 of 4h.");
  assert.equal(bindingStage([item('q1', 'ready', 1)], now, base), 'No stage is past its usual time.');
  assert.equal(bindingStage(items, now, new Map()), 'Too little history yet to name the slowest stage.');
});
