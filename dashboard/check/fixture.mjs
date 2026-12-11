// A small work.events log with items in most stages, for the browser check and
// the design screenshots. Record shapes follow wasm/golden/every_record.jsonl.
// GitHub ids name their repo (`owner/repo#n`), which is how the fold records one; the
// others record a source only. The tier is what triage and acceptance recorded.
const ISSUES = [
  ['gh-2204', 'Reads miss a fresh write after a restart', 'needs_you', 'GetFelix/felix', 1],
  ['gh-2210', 'Consumer group rebalance drops the last ack', 'in_review', 'GetFelix/felix', 2],
  ['gh-2215', 'Publish stalls when a follower lags by one segment', 'held', 'GetFelix/felix', 1],
  ['gh-2219', 'Retention deletes a segment a reader still holds', 'ready', 'GetFelix/felix', 1],
  ['gh-2221', 'Gateway sends a stale offset after reconnect', 'ready', 'GetFelix/felix-gateway', 2],
  ['ado-4377', 'Snapshot install races with a leader change', 'triage'],
  ['ado-4380', 'Metrics endpoint reports negative lag', 'triage'],
  ['jira-214', 'Document the fsync modes for operators', 'done', null, 2],
  ['gh-2190', 'Flaky cluster test: lease expiry under load', 'done', 'GetFelix/felix', 1],
];

export function fixtureLog() {
  const log = [];
  let at = 1_700_000_000_000;
  const rec = (r) => log.push({ actor: 'person', by: 'maintainer', at_ms: at++, ...r });
  // Claims, questions and finished work come from an agent; the fold refuses them from a person.
  const agent = (r) => rec({ actor: 'agent', by: 'agent-1', ...r });
  for (const [item, title, stage, repo, tier] of ISSUES) {
    const [source, number] = item.split('-');
    const upstream_id = repo ? `${repo}#${number}` : item;
    rec({ kind: 'imported', item, source: { gh: 'github', ado: 'ado', jira: 'jira' }[source], title, upstream_id });
    if (stage === 'triage') continue;
    rec({ kind: 'triaged', item, tier, why: 'seen in the field' });
    rec({ kind: 'accepted', item, tier });
    if (stage === 'ready') continue;
    agent({ kind: 'claimed', item, attempt: 1, deadline_ms: at + 3_600_000 });
    if (stage === 'held') continue;
    if (stage === 'needs_you') {
      agent({ kind: 'question', item, attempt: 1, text: { text: 'Which client saw it?' }, options: ['Rust client', 'Python client'], default: 'Rust client' });
      continue;
    }
    agent({ kind: 'done', item, attempt: 1, cost_micros: 1_250_000 });
    if (stage === 'done') rec({ kind: 'closed', item, why: 'merged' });
  }
  // Blocked work: one item waits on a gateway issue in another repo and on a Jira issue,
  // another on the release of a merged fix.
  const imp = (item, source, upstream_id, title) => rec({ kind: 'imported', item, source, upstream_id, title });
  imp('blk-40', 'github', 'GetFelix/felix-blocks#40', 'Blocks need compare-and-set writes');
  imp('gw-31', 'github', 'GetFelix/felix-gateway#31', 'Compare-and-set on the gateway');
  imp('jira-300', 'jira', 'site/FEL-300', 'Agree the write semantics');
  imp('blk-41', 'github', 'GetFelix/felix-blocks#41', 'Ship the undo button');
  imp('blk-42', 'github', 'GetFelix/felix-blocks#42', 'Undo needs the history fix');
  rec({ kind: 'accepted', item: 'blk-40', tier: 1 });
  rec({ kind: 'linked', item: 'blk-40', to: 'gw-31' });
  rec({ kind: 'linked', item: 'blk-40', to: 'jira-300' });
  rec({ kind: 'accepted', item: 'blk-41', tier: 1 });
  agent({ kind: 'claimed', item: 'blk-41', attempt: 1, deadline_ms: at + 3_600_000 });
  agent({ kind: 'prerequisite', item: 'blk-41', attempt: 1, prerequisite: 'blk-42', key: 'history', done_when: 'released', cost_micros: 0 });
  rec({ kind: 'closed', item: 'blk-42', why: 'merged' });
  // Two items in one repo that name the same files, so the overlap note and flags show.
  rec({ kind: 'context', item: 'gh-2219', entry: 'files', text: { text: 'core/src/retention.rs\ncore/src/segment/' } });
  rec({ kind: 'context', item: 'gh-2215', entry: 'files', text: { text: 'core/src/segment/reader.rs\ncore/src/publish.rs' } });
  // A fixed issue with a first-pass review by another agent (an author never reviews their own work),
  // so Spend has a reviewer tier. It has tier 3, which no other fixture item uses.
  const pr = 'GetFelix/felix#2300';
  rec({ kind: 'imported', item: 'gh-2300', source: 'github', title: 'Reads after a restart skip the cache', upstream_id: pr, actor: 'tracker', by: 'ingest' });
  rec({ kind: 'accepted', item: 'gh-2300', tier: 3 });
  agent({ kind: 'claimed', item: 'gh-2300', attempt: 1, deadline_ms: at + 3_600_000 });
  agent({ kind: 'progress', item: 'gh-2300', attempt: 1, note: { text: 'fixed' }, pr });
  agent({ kind: 'done', item: 'gh-2300', attempt: 1, cost_micros: 600_000 });
  rec({ kind: 'proposed', item: 'rev-2300', parent: 'gh-2300', key: 'review-2300', work: 'review', title: 'Review the cache fix', review: { pass: 'first', tier: 'fast', pr }, actor: 'tracker', by: 'ingest' });
  rec({ kind: 'claimed', item: 'rev-2300', attempt: 1, deadline_ms: at + 3_600_000, actor: 'agent', by: 'agent-2' });
  rec({ kind: 'done', item: 'rev-2300', attempt: 1, cost_micros: 150_000, actor: 'agent', by: 'agent-2' });
  // From here the log is format 8: usage per model, priced from the table. One model is priced and one is not.
  rec({ v: 8, kind: 'format_raised', to: 8 });
  rec({ v: 8, kind: 'price_set', model: 'claude-opus-5-5', unit: 'input', price_micros: 15_000_000 });
  rec({ v: 8, kind: 'price_set', model: 'claude-opus-5-5', unit: 'output', price_micros: 75_000_000 });
  const usage = (item, title, usage) => {
    rec({ v: 8, kind: 'imported', item, source: 'ado', title, upstream_id: item });
    rec({ v: 8, kind: 'accepted', item, tier: 3 });
    agent({ v: 8, kind: 'claimed', item, attempt: 1, deadline_ms: at + 3_600_000 });
    agent({ v: 8, kind: 'done', item, attempt: 1, cost_micros: 0, usage, floor_micros: 100_000 });
  };
  usage('ado-4400', 'Trim the retry log', [{ unit: 'tokens', model: 'claude-opus-5-5', input: 20_000, output: 4_000 }]);
  usage('ado-4401', 'Pin the lint config', [{ unit: 'aic', model: 'gpt-6', milli: 1_500 }]);
  return log;
}

// The work log plus one feature at format 30: a published spec, an open question, a decision whose write-back
// failed, a proposal, and a reply. Keeps its own function so the other checks' counts stay as they were.
export function featureLog() {
  const log = fixtureLog();
  let at = 1_700_002_000_000;
  const rec = (r) => log.push({ v: 30, actor: 'person', by: 'maintainer', at_ms: at++, ...r });
  rec({ kind: 'format_raised', to: 30 });
  const created = log.length;
  rec({ kind: 'feature_created', item: 'ft-1', title: 'Retention windows', owner: 'maintainer', source: 'github', repo: 'GetFelix/felix', upstream: 'GetFelix/felix#1200', items: 60, max_depth: 4 });
  rec({ kind: 'spec_linked', item: 'ft-1', repo: 'GetFelix/felix', path: 'docs/design/retention.md' });
  rec({ kind: 'spec_published', item: 'ft-1', commit: '7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3', covers: [] });
  rec({ kind: 'thread_entry', item: 'ft-1', n: 1, entry_kind: 'question', text: 'Do we need per-key overrides?' });
  rec({ kind: 'thread_entry', item: 'ft-1', n: 2, entry_kind: 'comment', text: 'Not for v1.', reply_to: 1, by: 'lee' });
  rec({ kind: 'ruling_committed', item: 'ft-1', n: 1, title: 'Segment-level windows', text: 'Retention windows apply to whole segments.', expected_version: created });
  rec({ kind: 'writeback_failed', item: 'ft-1', ruling: 1, why: 'no write access', actor: 'tracker', by: 'ingest' });
  rec({ kind: 'ruling_proposed', item: 'ft-1', p: 1, title: 'Windows per stream', text: 'Keep windows per stream, not per segment.', by: 'lee' });
  return log;
}

// featureLog at format 31 with a flow doc ingest read: step A bound to the API (fl1 changes it and is held), step B to the
// retention spec (fl2 changes it, with a title that is markup), and step C to a file the feature does not link, under a
// section that is markup too. Keeps its own function so the other checks' counts stay as they were.
export const FLOW_HOSTILE = '<img src=x onerror=alert(1)>';
export function flowLog() {
  const log = featureLog();
  let at = 1_700_004_000_000;
  const rec = (r) => log.push({ v: 31, actor: 'person', by: 'maintainer', at_ms: at++, ...r });
  rec({ kind: 'format_raised', to: 31 });
  rec({ kind: 'proposed', item: 'fl1', parent: 'ft-1', key: 'fl1', work: 'test', title: 'Serve the orders list' });
  rec({ kind: 'proposed', item: 'fl2', parent: 'ft-1', key: 'fl2', work: 'test', title: FLOW_HOSTILE });
  rec({ kind: 'doc_linked', item: 'ft-1', a: 1, doc_kind: 'api', repo: 'GetFelix/felix', path: 'api/orders.yaml', title: 'Orders API' });
  rec({ kind: 'doc_linked', item: 'ft-1', a: 2, doc_kind: 'model', repo: 'GetFelix/felix', path: 'models/order.json', title: 'Order model' });
  rec({ kind: 'doc_linked', item: 'ft-1', a: 3, doc_kind: 'spec', repo: 'GetFelix/felix', path: 'docs/retention.md', title: 'Retention spec' });
  rec({ kind: 'doc_linked', item: 'ft-1', a: 4, doc_kind: 'flow', repo: 'GetFelix/felix', path: 'docs/order.mmd', title: 'Order flow' });
  rec({ kind: 'item_doc_linked', item: 'fl1', a: 1, role: 'changes', section: 'GET /orders' });
  rec({ kind: 'item_doc_linked', item: 'fl2', a: 3, role: 'changes' });
  rec({ actor: 'tracker', by: 'tracker', kind: 'doc_read', item: 'ft-1', a: 4, commit: '7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3', digest: 'b-ZTG6QmFr2eA5jOJ5Fwp9dyEtYcHYvccC4CL3S_2RYLI', bytes: 120,
    summary: { nodes: [{ id: 'A', doc: 'api/orders.yaml', section: 'GET /orders' }, { id: 'B', doc: 'docs/retention.md' }, { id: 'C', doc: 'docs/nowhere.md', section: FLOW_HOSTILE }] } });
  rec({ actor: 'agent', by: 'w1', kind: 'claimed', item: 'fl1', attempt: 1, deadline_ms: at + 3_600_000 });
  return log;
}

// featureLog plus six items under ft-1: gt2 and gt5 wait on gt1, gt3 and gt4 on gt2, gt6 waits on nothing. The critical
// path is gt1, gt2, gt3. Keeps its own function so the other checks' counts stay as they were.
export function graphLog() {
  const log = featureLog();
  let at = 1_700_003_000_000;
  const rec = (r) => log.push({ v: 30, actor: 'person', by: 'maintainer', at_ms: at++, ...r });
  for (const n of [1, 2, 3, 4, 5, 6]) rec({ kind: 'proposed', item: `gt${n}`, parent: 'ft-1', key: `gt${n}`, work: 'test', title: `Graph item ${n}` });
  for (const [item, to] of [['gt2', 'gt1'], ['gt3', 'gt2'], ['gt4', 'gt2'], ['gt5', 'gt1']]) rec({ kind: 'linked', item, to });
  return log;
}

// A log of `n` items spread over every stage, for the performance budget. Each item has an
// import, and most have triage, acceptance and a claim, so the fold sees about 3.5 records an item.
export function bigLog(n) {
  const log = [];
  let at = 1_700_000_000_000;
  const rec = (r) => log.push({ actor: 'person', by: 'maintainer', at_ms: at++, ...r });
  const repos = ['GetFelix/felix', 'GetFelix/felix-gateway', 'GetFelix/KBL', 'GetFelix/felix-blocks'];
  for (let i = 0; i < n; i++) {
    const item = `gh-${100000 + i}`;
    const repo = repos[i % repos.length];
    rec({ kind: 'imported', item, source: 'github', title: `Item ${i}: a recorded title of ordinary length`, upstream_id: `${repo}#${100000 + i}` });
    const stage = i % 7;
    if (stage === 0) continue;
    rec({ kind: 'triaged', item, tier: 1 + (i % 3), why: 'seen in the field' });
    rec({ kind: 'accepted', item, tier: 1 + (i % 3) });
    if (stage < 3) continue;
    rec({ actor: 'agent', by: 'agent-1', kind: 'claimed', item, attempt: 1, deadline_ms: at + 3_600_000 });
    if (stage === 3) continue;
    rec({ actor: 'agent', by: 'agent-1', kind: 'done', item, attempt: 1, cost_micros: 1_000_000 });
    if (stage === 5) rec({ kind: 'closed', item, why: 'merged' });
  }
  return log;
}

// Home with long Needs you cards and five agents at work: a 300+ character question, a 17 character unbroken
// id as an item id, and options, so the answer strip is as wide as it gets.
export const LONG_ID = 'g0ec1784936f2fa32';
export function homeOverflowLog() {
  const log = fixtureLog();
  let at = 1_700_003_000_000;
  const rec = (r) => log.push({ actor: 'person', by: 'maintainer', at_ms: at++, ...r });
  const agent = (by, r) => rec({ actor: 'agent', by, ...r });
  const question = 'Two clients saw the stale read after the restart, and the logs disagree about which one came first. '.repeat(3) + 'Should the fix wait for the follower to catch up, or return the last committed offset and let the reader retry?';
  for (const [item, text, options] of [[LONG_ID, question, ['Wait for the follower', 'Return the last committed offset']], ['gh-3001', question, []]]) {
    rec({ kind: 'imported', item, source: 'github', title: `Stale read after restart, ${item}`, upstream_id: `GetFelix/felix#${item.replace(/\D/g, '') || 1}` });
    rec({ kind: 'triaged', item, tier: 1, why: 'seen in the field' });
    rec({ kind: 'accepted', item, tier: 1 });
    agent('agent-1', { kind: 'claimed', item, attempt: 1, deadline_ms: at + 3_600_000 });
    agent('agent-1', { kind: 'question', item, attempt: 1, text: { text }, options, default: options[0] });
  }
  for (let n = 2; n <= 6; n++) {
    const item = `gh-31${n}`;
    rec({ kind: 'imported', item, source: 'github', title: `Agent ${n} works on a long enough title to need a clip`, upstream_id: `GetFelix/felix#31${n}` });
    rec({ kind: 'accepted', item, tier: 1 });
    agent(`agent-${n}`, { kind: 'claimed', item, attempt: 1, deadline_ms: at + 3_600_000 });
  }
  return log;
}
