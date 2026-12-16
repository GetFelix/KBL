// A work.events log for Home's screenshots and the app's own checks: two weeks of work on a
// few repos, so every stage has enough finished stays for its p50 and p85, with agents at work,
// a red default branch, a root blocker, items that look stuck and some that wait on people.
// Record shapes follow wasm/golden/every_record.jsonl and dashboard/check/fixture.mjs.
// The clock is pinned: `now_ms` is what the app's fixture source reads as now.
//
//   node app/fixtures/make-home.mjs > app/fixtures/home.json
import { readFileSync } from 'node:fs';

const NOW = 1_765_900_000_000; // 2025-12-16, a fixed day so screenshots repeat
const H = 3_600_000;
const D = 24 * H;
const records = [];
const at = (t) => Math.round(NOW - t);
const rec = (ago, r) => records.push({ v: 28, actor: 'person', by: 'maintainer', at_ms: at(ago), ...r });
const ingest = (ago, r) => rec(ago, { actor: 'tracker', by: 'ingest', ...r });
const agent = (ago, by, r) => rec(ago, { actor: 'agent', by, ...r });
const hash = (c) => c.repeat(64);

// From format 8 an agent reports what it used, and the cost comes from the price table.
const usage = (input, model = 'claude-sonnet-5-5') => [{ unit: 'tokens', model, input: Math.round(input), output: Math.round(input / 6) }];
// Workers on Opus report Opus usage; Haiku has no price yet, so Spend shows a unit waiting for one.
const modelOf = (by) => ({ 'sup-b': 'claude-opus-5-5', 'sup-f': 'claude-haiku-5-5' })[by];

// A small pseudo-random source, so the log is the same on every run.
let seed = 7;
const rand = () => ((seed = (seed * 16807) % 2147483647) - 1) / 2147483646;
const spread = (lo, hi) => lo + (hi - lo) * rand();

const REPOS = ['GetFelix/felix', 'GetFelix/felix-gateway', 'GetFelix/KBL', 'GetFelix/felix-blocks'];
const TITLES = [
  'Reads miss a fresh write after a restart',
  'Consumer group rebalance drops the last ack',
  'Publish stalls when a follower lags by one segment',
  'Retention deletes a segment a reader still holds',
  'Gateway sends a stale offset after reconnect',
  'Snapshot install races with a leader change',
  'Metrics endpoint reports negative lag',
  'Compaction holds a lock across an fsync',
  'Lease renewal skips a beat under load',
  'Batch writer splits a record at the page edge',
  'Follower fetch ignores the max bytes hint',
  'Leader election retries without backoff',
  'Index rebuild reads the whole segment twice',
  'Producer id expires while a batch is in flight',
  'Offsets topic grows without a cleaner',
  'Tiered storage uploads the same segment twice',
  'Client times out before the broker answers',
  'TLS reload drops open connections',
  'Quota throttle counts a retry twice',
  'Schema check accepts an unknown field',
  'Admin API lists a deleted topic',
  'Disk full leaves a half-written index',
  'Partition move loses its throttle',
  'Startup scans every segment header',
];

// The log starts at format 28, which reads workers, heartbeats and default-branch status.
rec(15 * D, { kind: 'format_raised', to: 28 });
rec(15 * D, { kind: 'price_set', model: 'claude-sonnet-5-5', unit: 'input', price_micros: 3_000_000 });
rec(15 * D, { kind: 'price_set', model: 'claude-sonnet-5-5', unit: 'output', price_micros: 15_000_000 });
// Opus was priced from an import long ago, so Spend says to check it; Sonnet's input price falls next week.
rec(15 * D, { kind: 'price_set', model: 'claude-opus-5-5', unit: 'input', price_micros: 15_000_000, as_of: '2025-07-01' });
rec(15 * D, { kind: 'price_set', model: 'claude-opus-5-5', unit: 'output', price_micros: 75_000_000, as_of: '2025-07-01' });
rec(1 * D, { kind: 'price_set', model: 'claude-sonnet-5-5', unit: 'input', price_micros: 2_500_000, effective_from_ms: NOW + 7 * D });

// Finished work: imported, triaged, accepted, claimed, done with a pull request, merged. Each
// stay is drawn around a typical time, so each stage's p50 and p85 come from real spread.
let n = 1000;
const finished = (start, repo, title) => {
  const item = `gh-${n++}`;
  const upstream_id = `${repo}#${n}`;
  let t = start;
  ingest(t, { kind: 'imported', item, source: 'github', title, upstream_id });
  t -= spread(1 * H, 6 * H);
  rec(t, { kind: 'triaged', item, tier: 1 + Math.floor(rand() * 3), why: 'seen in the field' });
  rec(t - 60_000, { kind: 'accepted', item, tier: 1 + Math.floor(rand() * 3) });
  t -= spread(2 * H, 14 * H);
  const by = `sup-${'abcdef'[Math.floor(rand() * 6)]}`;
  agent(t, by, { sup: 'sup', kind: 'claimed', item, attempt: 1, deadline_ms: at(t) + 4 * H });
  t -= spread(1 * H, 8 * H);
  const pr = `${repo}#${n + 500}`;
  agent(t, by, { sup: 'sup', kind: 'progress', item, attempt: 1, note: { text: 'opened the fix' }, pr });
  agent(t - 60_000, by, { sup: 'sup', kind: 'done', item, attempt: 1, usage: usage(spread(20_000, 400_000), modelOf(by)) });
  t -= spread(3 * H, 20 * H);
  rec(t, { kind: 'closed', item, why: 'merged' });
};
for (let k = 0; k < 28; k++) finished(14 * D - k * 11 * H, REPOS[k % REPOS.length], TITLES[k % TITLES.length]);

// Open work, by stage.
const open = (ago, item, repo, title, stage, extra = {}) => {
  const upstream_id = repo ? `${repo}#${item.replace(/\D/g, '')}` : item;
  ingest(ago, { kind: 'imported', item, source: repo ? 'github' : 'ado', title, upstream_id });
  if (stage === 'triage') return;
  rec(ago - 30 * 60_000, { kind: 'triaged', item, tier: extra.tier ?? 2, why: 'seen in the field' });
  rec(ago - 31 * 60_000, { kind: 'accepted', item, tier: extra.tier ?? 2 });
};
// Triage: three waiting, one for a long time.
open(2 * H, 'ado-4377', null, 'Snapshot install races with a leader change', 'triage');
open(9 * H, 'ado-4380', null, 'Metrics endpoint reports negative lag', 'triage');
open(31 * H, 'ado-4391', null, 'Disk full leaves a half-written index', 'triage');
// Ready: four, one past its stage's p85.
open(3 * H, 'gh-2221', REPOS[1], 'Gateway sends a stale offset after reconnect', 'ready');
open(7 * H, 'gh-2219', REPOS[0], 'Retention deletes a segment a reader still holds', 'ready', { tier: 1 });
open(20 * H, 'gh-2230', REPOS[2], 'Saved views lose their grouping on reload', 'ready');
open(46 * H, 'gh-2232', REPOS[3], 'Undo keeps a block it already wrote', 'ready');
// Held by workers the supervisor started; one held a long time by a worker gone quiet.
const workers = [['sup-a', 'anthropic', 'sonnet'], ['sup-b', 'anthropic', 'opus'], ['sup-c', 'example', 'large'], ['sup-d', 'anthropic', 'sonnet'], ['sup-e', 'example', 'small'], ['sup-f', 'anthropic', 'haiku']];
workers.forEach(([w, vendor, model], k) => agent(15 * D - k * 60_000, 'sup', { kind: 'worker_started', worker: w, token_sha256: hash('abcdef'[k]), supervisor_token_sha256: hash('9'), vendor, model }));
const held = (ago, item, repo, title, by) => {
  open(ago + 40 * 60_000, item, repo, title, 'ready', { tier: 1 });
  agent(ago, by, { sup: 'sup', kind: 'claimed', item, attempt: 1, deadline_ms: at(ago) + 36 * H });
};
held(40 * 60_000, 'gh-2215', REPOS[0], 'Publish stalls when a follower lags by one segment', 'sup-a');
held(2.5 * H, 'gh-2240', REPOS[1], 'Reconnect storms after a gateway deploy', 'sup-b');
held(5 * H, 'gh-2244', REPOS[2], 'Home counts a nested child twice', 'sup-c');
held(30 * H, 'gh-2248', REPOS[0], 'Leader election retries without backoff', 'sup-d');
// In review: one green with no reviewer, one approved and not merged, one red.
const review = (ago, item, repo, title, by, status) => {
  held(ago + 3 * H, item, repo, title, by);
  const pr = `${repo}#${item.replace(/\D/g, '')}1`;
  agent(ago + 60_000, by, { sup: 'sup', kind: 'progress', item, attempt: 1, note: { text: 'opened the fix' }, pr });
  agent(ago, by, { sup: 'sup', kind: 'done', item, attempt: 1, usage: usage(180_000, modelOf(by)) });
  ingest(ago - 30 * 60_000, { kind: 'pr_status', item, status: { pr, phase: 'open', ...status } });
};
review(6 * H, 'gh-2210', REPOS[0], 'Consumer group rebalance drops the last ack', 'sup-e', { review: 'unreviewed', checks: 'green' });
review(12 * H, 'gh-2226', REPOS[3], 'Block history skips a merged edit', 'sup-f', { review: 'approved', checks: 'green' });
// One review with a recorded story: a failing test, the cause, the edit and a revert check.
// `_id` names a record so a later one can cite it; the offsets are filled in after sorting.
{
  const s = (ago, r) => agent(ago, 'sup-f', { sup: 'sup', item: 'gh-2226', attempt: 1, ...r });
  s(14.5 * H, { kind: 'step', command: 'cargo test -p blocks history', exit_code: 101, output: { text: 'test history::skips_merged_edit ... FAILED\nassertion failed: left == right' }, _id: 'red' });
  s(14 * H, { kind: 'decision', phase: 'cause', question: 'Where does the merged edit go missing?', options: ['history walk', 'merge record'], chosen: 'history walk', why: 'The walk stops at the first merge parent and never visits the second.', so_far: 'The test fails on a two-parent merge.', commit: '3f9a1c2', evidence: [{ stream: 'work.events', _cite: 'red' }], _id: 'cause' });
  s(13.5 * H, { kind: 'edit', file: 'blocks/src/history.rs', hunk: { text: '@@ -88,7 +88,9 @@\n-    let parent = commit.parents().next();\n+    for parent in commit.parents() {\n+        queue.push(parent);\n+    }' }, _decision: 'cause' });
  s(13 * H, { kind: 'step', command: 'cargo test -p blocks history', exit_code: 0, output: { text: 'test result: ok. 14 passed' }, _id: 'green' });
  s(12.8 * H, { kind: 'decision', phase: 'verify', question: 'Does the test prove the fix?', options: [], chosen: 'revert check passed', why: 'The new test fails without the fix and passes with it.', so_far: 'Fix in, test added.', commit: '3f9a1c2', evidence: [{ stream: 'work.events', _cite: 'green' }], revert_check: { test: 'history::skips_merged_edit', failed_without_fix: true, passed_with_fix: true } });
}
review(4 * H, 'gh-2235', REPOS[1], 'Gateway closes idle sockets too early', 'sup-a', { review: 'unreviewed', checks: 'red', failing: { name: 'lint', url: `https://github.com/${REPOS[1]}/actions/runs/7/job/71` } });
// Needs you: a question from an agent and a decision.
held(11 * H, 'gh-2204', REPOS[0], 'Reads miss a fresh write after a restart', 'sup-b');
agent(10 * H, 'sup-b', { sup: 'sup', kind: 'question', item: 'gh-2204', attempt: 1, text: { text: 'Which client saw it?' }, options: ['Rust client', 'Python client'], default: 'Rust client' });
held(26 * H, 'gh-2207', REPOS[2], 'Spend view double-counts a retried review', 'sup-c');
agent(25 * H, 'sup-c', { sup: 'sup', kind: 'question', item: 'gh-2207', attempt: 1, text: { text: 'Should a retry count once or per attempt?' }, options: ['Once', 'Per attempt'], default: 'Once' });
// Blocked: two items wait on a gateway issue, which waits on nothing: the root blocker.
open(50 * H, 'gh-2250', REPOS[1], 'Compare-and-set on the gateway', 'ready', { tier: 1 });
open(44 * H, 'gh-2251', REPOS[3], 'Blocks need compare-and-set writes', 'ready', { tier: 1 });
open(40 * H, 'gh-2252', REPOS[3], 'Ship the undo button', 'ready', { tier: 2 });
rec(39 * H, { kind: 'linked', item: 'gh-2251', to: 'gh-2250' });
rec(38 * H, { kind: 'linked', item: 'gh-2252', to: 'gh-2251' });

// Heartbeats: the supervisor vouches for its workers now; sup-d went quiet a day ago.
agent(23 * H, 'sup', { kind: 'worker_alive', workers: ['sup-d'] });
agent(60_000, 'sup', { kind: 'worker_alive', workers: ['sup-a', 'sup-b', 'sup-c', 'sup-e', 'sup-f'] });

// Default branches: the gateway's main went red on a lint check.
ingest(5 * H, { kind: 'main_status', source: 'github', repo: REPOS[0], head: 'a1b2c3d', state: 'green' });
ingest(3 * H, { kind: 'main_status', source: 'github', repo: REPOS[1], head: '4e5f6a7', state: 'red', check: 'lint', url: `https://github.com/${REPOS[1]}/actions/runs/912/job/9120`, log: 'error: unused import `Frame`' });

records.sort((a, b) => a.at_ms - b.at_ms);
// Records written by hand for later pages (triage, features and their dependency graph) follow
// the story in the order they were written, after every generated record.
const tail = readFileSync(new URL('./home-tail.jsonl', import.meta.url), 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l));
// Each record's offset is its place in the sorted log; resolve the story's citations.
const ids = new Map(records.flatMap((r, i) => (r._id ? [[r._id, i]] : [])));
for (const r of records) {
  for (const e of r.evidence ?? []) if (e._cite) { e.offset = ids.get(e._cite); delete e._cite; }
  if (r._decision) { r.decision = ids.get(r._decision); delete r._decision; }
  delete r._id;
}
records.push(...tail);
process.stdout.write(`${JSON.stringify({ now_ms: NOW, records }, null, 0).replace(/},{"v"/g, '},\n{"v"')}\n`);
