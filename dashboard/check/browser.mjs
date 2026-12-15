// Drives the built dashboard (dist/) in headless Chrome against a fake gateway, then
// checks keyboard flows and runs axe-core in both themes. Exits non-zero on a failed
// flow or any serious or critical axe violation.
// Usage: node check/browser.mjs [screenshot-dir]   (after `npm run build`)
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { launch, serve } from '../../scripts/lib/browser.mjs';
import { FOLD_BUDGET_MS, ITEMS, PAINT_BUDGET_MS } from './budget.mjs';
import { bigLog, featureLog, fixtureLog, FLOW_HOSTILE, flowLog, graphLog, homeOverflowLog } from './fixture.mjs';

const shots = process.argv[2];
if (shots) mkdirSync(shots, { recursive: true });
const axeSource = readFileSync(createRequire(import.meta.url).resolve('axe-core/axe.min.js'), 'utf8');
// The call-graph slice of the shared fixture, as the tracker answers it, for the Code section's checks.
const SLICE_FIXTURE = readFileSync(new URL('../../core/tests/callgraph/slice.json', import.meta.url), 'utf8');
const CODE_HOSTILE = '<img src=x onerror=alert(1)>';

// Replaces WebSocket before the page's code runs: answers `join`, pages `read`s of the
// fixture log, and `subscribe`s from the cursor. `mode` picks the gateway's behaviour.
// `window.__push(record)` delivers one more record as a live event. A throw in the page's
// handler is left to surface as a page exception, which fails the check.
const encode = (r) => btoa(unescape(encodeURIComponent(JSON.stringify(r))));
const fakeGateway = (log, mode, pageSize = 20) => `(() => {
  // Chrome does not report every CSP refusal (an inline style attribute, say) as a console error.
  document.addEventListener('securitypolicyviolation', (e) => console.error(\`Content Security Policy: \${e.violatedDirective} blocked \${e.blockedURI || 'inline'}\`));
  const encode = ${encode};
  const log = ${JSON.stringify(log.map(encode))};
  const mode = ${JSON.stringify(mode)};
  window.WebSocket = class {
    constructor(url) {
      (window.__urls ||= []).push(url);
      window.__ws = this;
      setTimeout(() => (mode === 'down' ? this.onclose && this.onclose() : this.onopen && this.onopen()), 0);
    }
    reply(m, ms = 0) { setTimeout(() => this.onmessage && this.onmessage({ data: JSON.stringify(m) }), ms); }
    send(text) {
      const m = JSON.parse(text);
      if (m.type === 'join') return mode === 'forbidden'
        ? this.reply({ type: 'error', code: 'signed_out', message: 'the ID token expired' })
        : this.reply({ type: 'hello', features: ['read'] });
      if (m.type === 'read') {
        if (mode === 'loading') return;
        if (mode === 'trimmed') return this.reply({ type: 'error', code: 'trimmed', message: 'the log no longer holds offset 0' });
        const records = log.slice(m.from, m.from + ${pageSize}).map((payload, i) => ({ offset: m.from + i, payload }));
        return this.reply({ type: 'records', id: m.id, records, next_offset: m.from + records.length });
      }
      if (m.type === 'subscribe') {
        this.liveAt = m.from;
        this.reply({ type: 'subscribed', start_offset: m.from, live_offset: m.from });
      }
    }
    close() {}
  };
  // A fake tracker at the page's own origin: person routes append the record they name
  // to the fake log, the way the real tracker does, so the result comes back live.
  const ROUTES = {
    '/v1/work/proposals/accept': (b) => ({ kind: 'accepted', item: b.item, tier: b.tier }),
    '/v1/work/proposals/reject': (b) => ({ kind: 'rejected', item: b.item }),
    '/v1/work/prices': (b) => ({ v: 8, kind: 'price_set', model: b.model, unit: b.unit, price_micros: b.price_micros, effective_from_ms: b.effective_from_ms }),
    '/v1/work/proposals/edit': (b) => ({ v: 17, kind: 'edited', item: b.item, depends_on: b.depends_on, split: b.split, proposal: b.proposal }),
    '/v1/work/tier': (b) => ({ kind: 'tier_changed', item: b.item, tier: b.tier }),
    '/v1/work/note': (b) => ({ kind: 'human_input', item: b.item, input: b.input ?? 'note', text: b.text }),
    '/v1/work/redo': (b) => ({ kind: 'forked_from', item: b.item, from_attempt: b.from_attempt, at: b.at, note: b.note }),
    '/v1/work/workers/stop': (b) => ({ v: 24, kind: 'worker_stopped', worker: b.worker }),
    '/v1/work/close': (b) => ({ kind: 'closed', item: b.item, why: b.why }),
    '/v1/work/questions/answer': (b) => ({ kind: 'answer', item: b.item, question: b.question, text: b.text ?? { text: '' }, chosen: b.chosen, then: { then: 'resume' }, evidence: [] }),
  };
  window.__tracker = { calls: [], refuse: {}, delay: 0, token: 'person-token' };
  // The slice kbl-tool code-edges writes for the shared call-graph fixture (core/tests/callgraph).
  const SLICE = ${SLICE_FIXTURE};
  window.__slice = SLICE;
  // The next number each feature record takes, a refusal to send back, and who the tracker says the viewer is.
  window.__ft = { docs: [
      { a: 1, kind: 'api', repo: 'GetFelix/felix', path: 'api/orders.yaml', title: 'Orders API', by: 'maintainer', read: { commit: 'a'.repeat(40), digest: 'sha256:x', bytes: 900, found: { ops: 3, defs: 2, refs: 1, sections: 0, covers: [] } }, error: null, failing: false,
        save: { request: 1, by: 'maintainer', mode: 'new_pr', base: 'a'.repeat(40), state: 'saved', pr: 'https://github.com/GetFelix/felix/pull/12', head: 'b'.repeat(40), code: null, why: null },
        pr: { request: 1, by: 'maintainer', pr: 'https://github.com/GetFelix/felix/pull/12', head: 'b'.repeat(40) } },
      { a: 3, kind: 'spec', repo: 'GetFelix/felix', path: 'docs/retention.md', title: 'Retention spec', by: 'maintainer', read: null, error: null, failing: false },
      { a: 2, kind: 'model', repo: 'GetFelix/felix', path: 'models/order.json', title: 'Order model', by: 'maintainer', read: null, error: { code: 'bad_syntax', at: 2 }, failing: true },
    ],
    docsPage(link) {
      return { feature: 'ft-1', closed: false, docs: this.docs, rels: [{ l: 1, from: 1, to: 2, rel: 'uses', by: 'maintainer' }], derived_rels: [{ from: 1, to: 2, rel: 'returns' }], unlinked_refs: [{ doc: 1, path: 'models/customer.json' }],
        item_links: [], items: [{ id: 'gh-2219', title: 'Retention deletes a segment a reader still holds' }, { id: 'gh-2220', title: 'Second item' }], edges: [{ kind: 'derived', item: 'gh-2220', on: 'gh-2219', reason: 'both change api/orders.yaml' }],
        not_applied: [], dismissed: [], overlaps: [], proposals: this.links, analysis: this.analysis, code: this.code,
        viewer: { role: link ? 'org_admin' : 'reviewer', link, wire: link, decide_links: link, analysis: link, code_link: link, code_search: true } };
    }, links: [], analysis: null, code: { repos: [], links: [], overlaps: [], version: 0 }, symbols: [], slice: null, p: 1, n: 1, t: 2, made: 1, refuse: null, viewer: { person: 'maintainer', role: 'org_admin', owner: true, decide: true, comment: true, propose: true, close: true, retry: true } };
  // The Sources routes (docs/work-tracker.md): connections, sources, rule templates and
  // dry runs, kept in the page. A check is done on its first read, as a worker would answer it.
  const rule = (name, extra = {}) => ({ name, mode: 'propose', ...extra });
  const S = window.__sources = {
    connections: [
      { name: 'github-main', vendor: 'github', group: 'default', pool: 'default', secret: 'file:github-token', secret_version: 1 },
      { name: 'jira-cloud', vendor: 'jira', group: 'default', pool: 'default', secret: 'none', secret_version: 0 },
    ],
    sources: [
      { source: 'github:GetFelix/felix', connection: 'github-main', level: 'read', paused: false, rules: { rules: [rule('bugs', { labels_any: ['bug', 'crash'], labels_excluded: ['wontfix'], priority_labels: { p0: 0, p1: 1 }, cap: 20 })] } },
      { source: 'github:GetFelix/felix-blocks', connection: 'github-main', level: 'read', paused: true, rules: { template: 'triage-all', overrides: { cap: 5 } } },
      { source: 'github:GetFelix/felix-gateway', connection: 'github-main', level: 'write', paused: false, rules: { rules: [rule('all')] } },
      { source: 'jira:example.atlassian.net/OPS', connection: 'jira-cloud', level: 'read', paused: true, rules: { rules: [rule('ops', { jql: 'type = Bug', components: { API: 'GetFelix/felix' } })] } },
    ],
    templates: [{ name: 'triage-all', rules: [rule('all', { labels_excluded: ['wontfix'] })] }],
    checks: {},
    ids: 0,
  };
  const vendorOf = (source) => source.split(':')[0];
  const row = (s) => ({ source: s.source, connection: s.connection, vendor: vendorOf(s.source), level: s.level, paused: s.paused, template: s.rules.template ?? null, rules: (s.rules.rules ?? []).length, changed_ms: Date.now() - 3_600_000 });
  const effective = (s) => {
    const repo = s.source.slice(s.source.indexOf(':') + 1);
    const base = s.rules.template ? (S.templates.find((t) => t.name === s.rules.template)?.rules ?? []) : (s.rules.rules ?? []);
    return base.map((r) => ({ ...r, ...(s.rules.overrides ?? {}), name: r.name + '@' + repo, repo }));
  };
  const page = (list, key, q) => {
    const limit = Number(q.get('limit') ?? 50);
    const after = q.get('after');
    const from = after ? list.findIndex((x) => x[key] === after) + 1 : 0;
    const rows = list.slice(from, from + limit);
    return { rows, next: from + limit < list.length ? rows.at(-1)[key] : null };
  };
  const sources = (path, method, body, res) => {
    const [route, query = ''] = path.split('?');
    const q = new URLSearchParams(query);
    const parts = route.split('/');
    const find = (enc) => S.sources.find((s) => s.source === decodeURIComponent(enc));
    if (route === 'connections' && method === 'GET') {
      const p = page(S.connections, 'name', q);
      return res(200, { connections: p.rows.map((c) => ({ ...c, sources: S.sources.filter((s) => s.connection === c.name).length, active_sources: S.sources.filter((s) => s.connection === c.name && !s.paused).length })), next: p.next, org_format: 2 });
    }
    if (route === 'connections' && method === 'POST') {
      if (S.connections.some((c) => c.name === body.name)) return res(409, { error: 'that connection exists', why: 'exists' });
      S.connections.push({ ...body, secret_version: 1 });
      return res(200, { changed: true, offset: 1 });
    }
    if (parts[0] === 'connections' && method === 'DELETE') {
      S.connections = S.connections.filter((c) => c.name !== decodeURIComponent(parts[1]));
      return res(200, { changed: true, offset: 1 });
    }
    if (route === 'rule-templates' && method === 'GET') {
      const p = page(S.templates, 'name', q);
      return res(200, { templates: p.rows, next: p.next });
    }
    if (parts[0] === 'rule-templates' && method === 'PUT') {
      const name = decodeURIComponent(parts[1]);
      S.templates = [...S.templates.filter((t) => t.name !== name), { name, rules: body.rules }].sort((a, b) => a.name.localeCompare(b.name));
      return res(200, { changed: true, offset: 1 });
    }
    if (route === 'sources' && method === 'GET') {
      const p = page(S.sources, 'source', q);
      return res(200, { sources: p.rows.map(row), next: p.next });
    }
    if (route === 'sources' && method === 'POST') {
      for (const x of body.sources) {
        const { source, level, ...rules } = x;
        S.sources = S.sources.filter((s) => s.source !== source);
        S.sources.push({ source, connection: body.connection, level: level ?? 'read', paused: true, rules });
      }
      S.sources.sort((a, b) => a.source.localeCompare(b.source));
      return res(200, { changed: true, offset: 1 });
    }
    if (['sources/pause', 'sources/resume', 'sources/remove'].includes(route)) {
      const verb = parts[1];
      if (verb === 'remove') S.sources = S.sources.filter((s) => !body.sources.includes(s.source));
      else for (const s of S.sources) if (body.sources.includes(s.source)) s.paused = verb === 'pause';
      return res(200, { changed: true, offset: 1 });
    }
    if (parts[0] === 'sources' && parts[2] === 'rules' && method === 'PUT') {
      const s = find(parts[1]);
      if (!s) return res(404, { error: 'no such source', why: 'unknown_source' });
      s.rules = body;
      return res(200, { changed: true, offset: 1 });
    }
    if (parts[0] === 'sources' && parts[2] === 'check' && method === 'POST') {
      const s = find(parts[1]);
      if (!s) return res(404, { error: 'no such source', why: 'unknown_source' });
      const id = 'chk-' + ++S.ids;
      S.checks[id] = { id, source: s.source, state: 'pending', draft: !!body?.draft, by: 'maintainer', asked_ms: Date.now(), done_ms: null, expires_ms: Date.now() + 600_000, report: null };
      return res(202, S.checks[id]);
    }
    if (parts[0] === 'sources' && parts[2] === 'check' && parts[3] && method === 'GET') {
      const c = S.checks[decodeURIComponent(parts[3])];
      if (!c) return res(404, { error: 'no such check', why: 'unknown_check' });
      const repo = c.source.slice(c.source.indexOf(':') + 1);
      Object.assign(c, { state: 'done', done_ms: Date.now(), report: {
        ok: true,
        findings: [{ level: 'warn', scope: 'rule bugs', message: 'labels_any lists crash, which no open issue has' }],
        rules: [{ rule: 'bugs@' + repo, repo, mode: 'propose', skips_triage: false, cap: 20, open_now: 3, would_import: [
          { issue: repo + '#2301', title: 'Retention drops a segment still being read', tier: 0, target: repo },
          { issue: repo + '#2307', title: 'Lease renewal races a slow publish', tier: 1, target: repo },
          { issue: repo + '#2311', title: 'Crash on an empty namespace list', tier: 2, target: repo },
        ], would_import_total: 14, over_cap: [], over_cap_total: 0, already_imported: 6 }],
        unmatched: 9,
      } });
      return res(200, c);
    }
    if (parts[0] === 'sources' && parts.length === 2 && method === 'GET') {
      const s = find(parts[1]);
      if (!s) return res(404, { error: 'no such source', why: 'unknown_source' });
      return res(200, { ...row(s), rules: s.rules, effective: effective(s) });
    }
    return res(404, { error: 'no such route' });
  };
  const realFetch = window.fetch.bind(window);
  window.fetch = async (url, init) => {
    // Only the tracker's routes are faked; the page's own assets (the WebAssembly) load as usual.
    if (typeof url !== 'string' || !url.startsWith('/v1/')) return realFetch(url, init);
    const t = window.__tracker;
    const body = init.body ? JSON.parse(init.body) : null;
    t.calls.push({ url, auth: init.headers.authorization, body });
    await new Promise((ok) => setTimeout(ok, t.delay));
    const res = (status, json) => ({ status, json: async () => json });
    if (init.headers.authorization !== 'Bearer ' + t.token) return res(401, { error: 'the tracker does not know this token' });
    if (url === '/v1/me') return res(200, { person: 'maintainer', org_admin: true, teams: [{ team: 'default', role: 'admin' }] });
    // Supervisors and their pools: a request is recorded on the first row it names and waits there for an answer.
    if (url === '/v1/work/pools') return res(200, window.__pools ?? { supervisors: [] });
    if (url === '/v1/work/pools/request') {
      const row = (window.__pools?.supervisors ?? []).find((r) => r.supervisor === body.supervisor);
      if (!row) return res(409, { error: 'refused: unknown_supervisor', why: 'unknown_supervisor' });
      row.request = { request: body.request, count: body.count, by: 'maintainer', at_ms: Date.now(), ack: null };
      return res(200, { kind: 'pool_requested', request: body.request, offset: 1 });
    }
    if (url.startsWith('/v1/teams/default/')) return sources(url.slice('/v1/teams/default/'.length), init.method, body, res);
    // Feature spaces: the tracker's page read says what this person may do; writes append the record they name.
    if (url === '/v1/work/features/mine') return res(200, { features: window.__ft.mine ?? [], truncated: false, role: window.__ft.viewer.role, create: window.__ft.create !== false });
    // Creating a feature: the record the tracker would write, and the id it answers with.
    if (url === '/v1/work/features') {
      if (window.__ft.refuse) return res(409, window.__ft.refuse);
      const item = 'ft-' + ++window.__ft.made;
      window.__push({ v: 30, actor: 'person', by: 'maintainer', at_ms: Date.now(), kind: 'feature_created', item, title: body.title, owner: body.owner ?? 'maintainer', source: body.source, repo: body.repo, upstream: body.upstream ?? null, items: body.items ?? 60, max_depth: body.max_depth ?? 4 });
      return res(200, { kind: 'feature_created', offset: window.__ws.liveAt - 1, item });
    }
    if (url === '/v1/work/features/get') return res(200, { version: 0, built: [{ id: 'gh-2219', title: 'Retention deletes a segment a reader still holds', work: 'fix', stage: 'ready', built_on: 1 }], viewer: window.__ft.viewer });
    // The artifacts tab: a docs page the fake keeps in memory, so a link or an unlink shows on the next read.
    if (url === '/v1/work/features/docs/get') return res(200, window.__ft.docsPage(window.__ft.viewer.role !== 'reviewer' && window.__ft.viewer.decide));
    if (url === '/v1/work/features/docs/link') {
      const d = window.__ft.docs;
      d.push({ a: d.length + 1, kind: body.doc_kind, repo: body.repo, path: body.path, title: body.title, by: 'maintainer', read: null, error: null, failing: false });
      return res(200, { kind: 'doc_linked', offset: 1 });
    }
    // The stored copy of a published commit, for the diff of two commits.
    if (url === '/v1/work/features/spec/copy') {
      const text = (window.__ft.copies ?? {})[body.commit];
      return text === undefined ? res(409, { error: 'ingest has not stored a copy of that commit', why: 'no_copy' }) : res(200, { commit: body.commit, digest: 'b-ZTG6QmFr2eA5jOJ5Fwp9dyEtYcHYvccC4CL3S_2RYLI', text });
    }
    // An analysis agent's link proposals: an accept or reject is kept in the page, as the fold would keep it.
    if (url === '/v1/work/features/analysis/accept' || url === '/v1/work/features/analysis/reject') {
      const l = window.__ft.links.find((x) => x.q === body.proposal);
      if (!l || l.state.state !== 'open') return res(409, { error: 'proposal closed', why: 'proposal_closed' });
      if (url.endsWith('accept') && l.refused) return res(409, { error: 'refused', why: l.refused });
      if (url.endsWith('reject') && !body.reason) return res(409, { error: 'missing field', why: 'missing_field' });
      l.state = { state: url.endsWith('accept') ? 'accepted' : 'rejected', by: 'maintainer', at: 9 };
      return res(200, { proposal: body.proposal });
    }
    // Code links, the symbol search and the call graph's slice, kept in the page as the tracker keeps them.
    if (url === '/v1/work/features/code/link') {
      const c = window.__ft.code;
      if (c.links.some((l) => l.item === body.item && l.repo === body.repo && l.symbol === body.symbol)) return res(409, { error: 'duplicate', why: 'duplicate' });
      c.links.push({ item: body.item, title: null, repo: body.repo, symbol: body.symbol, by: 'maintainer', proposal: null });
      c.version += 1;
      return res(200, { kind: 'item_code_linked', offset: 1 });
    }
    if (url === '/v1/work/features/code/unlink') {
      const c = window.__ft.code;
      c.links = c.links.filter((l) => !(l.item === body.item && l.repo === body.repo && l.symbol === body.symbol));
      c.version += 1;
      return res(200, { kind: 'item_code_unlinked', offset: 1 });
    }
    if (url === '/v1/work/features/code/symbols') {
      const short = (s) => s.slice(s.lastIndexOf(' ') + 1);
      const hits = window.__ft.symbols.filter((s) => s.symbol.startsWith(body.query) || short(s.symbol).startsWith(body.query)).slice(0, 50);
      return res(200, { repo: body.repo, index: { commit: SLICE.commit, digest: SLICE.index }, symbols: hits });
    }
    if (url === '/v1/work/features/code/slice') return res(200, window.__ft.slice ? { repo: body.repo, digest: 'b-s', slice: window.__ft.slice } : { repo: body.repo, slice: null });
    if (url === '/v1/work/features/docs/unlink') {
      window.__ft.docs = window.__ft.docs.filter((x) => x.a !== body.doc);
      return res(200, { kind: 'doc_unlinked', offset: 1 });
    }
    if (url.startsWith('/v1/work/features/')) {
      const f = window.__ft;
      // The first commit carries the page's real version; a later one after a faked refusal carries the refusal's.
      if (url.endsWith('rulings/commit') && f.real === undefined) f.real = body.expected_version;
      if (f.refuse) return res(409, f.refuse);
      const named = {
        'rulings/propose': () => ({ kind: 'ruling_proposed', item: body.feature, p: ++f.p, title: body.title, text: body.text }),
        'rulings/commit': () => ({ kind: 'ruling_committed', item: body.feature, n: ++f.n, title: body.title, text: body.text, expected_version: f.real }),
        'thread': () => ({ kind: 'thread_entry', item: body.feature, n: ++f.t, entry_kind: body.kind, text: body.text, reply_to: body.reply_to }),
        'spec/publish': () => ({ kind: 'spec_published', item: body.feature, commit: body.commit, covers: body.covers }),
        'rulings/writeback/retry': () => ({ kind: 'writeback_retried', item: body.feature, ruling: body.ruling }),
        'spec/link': () => ({ kind: 'spec_linked', item: body.feature, repo: body.repo, path: body.path }),
        'owner': () => ({ kind: 'feature_owner_set', item: body.feature, owner: body.owner }),
        'budget': () => null,
      }[url.slice('/v1/work/features/'.length)];
      if (!named) return res(404, { error: 'no such route' });
      const record = named();
      if (!record) return res(200, { kind: 'feature_budget_raised', offset: window.__ws.liveAt - 1 });
      window.__push({ v: 30, actor: 'person', by: 'maintainer', at_ms: Date.now(), ...record });
      return res(200, { kind: record.kind, offset: window.__ws.liveAt - 1 });
    }
    if (t.refuse[body?.item]) return res(409, t.refuse[body.item]);
    // The real tracker reads an answer's text as content ({ text }) and refuses a bare string.
    if (body && 'text' in body && typeof body.text?.text !== 'string') return res(422, { error: 'text: expected content' });
    if (url.endsWith('/questions/answer') && !body.text === !body.chosen) return res(400, { error: 'answer with one of the options or with text, not both', why: 'invalid' });
    const make = ROUTES[url];
    if (!make) return res(404, { error: 'no such route' });
    window.__push({ actor: 'person', by: 'maintainer', at_ms: Date.now(), ...make(body) });
    return res(200, { kind: make(body).kind, offset: window.__ws.liveAt - 1 });
  };
  window.__push = (record) => window.__ws.reply({ type: 'event', offset: window.__ws.liveAt++, payload: encode(record) });
})();`;

const failures = [];
// In Actions a failure is also an error annotation, so it shows on the pull
// request and through the API without downloading the job log.
const annotate = (title, text) => {
  if (!process.env.GITHUB_ACTIONS) return;
  const esc = String(text).replace(/%/g, '%25').replace(/\r/g, '%0D').replace(/\n/g, '%0A');
  console.log(`::error title=${title}::${esc}`);
};
const check = (ok, what) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) {
    failures.push(what);
    annotate('browser check', what);
  }
};

// CDP modifier bits: Ctrl is 2, Meta is 4. The page reads Cmd as Mod on a Mac.
const MOD = process.platform === 'darwin' ? 4 : 2;
const MOD_NAME = process.platform === 'darwin' ? 'Cmd' : 'Ctrl';
const KEYS = { Escape: 27, Enter: 13, Tab: 9, ArrowDown: 40, ArrowUp: 38, ArrowLeft: 37, ArrowRight: 39, Home: 36, End: 35 };
async function press(page, key, modifiers = 0) {
  const code = KEYS[key];
  // Enter carries text, as on a real keyboard, so a focused link activates.
  const text = key === 'Enter' ? '\r' : code ? undefined : key;
  const base = { key, modifiers, windowsVirtualKeyCode: code ?? key.toUpperCase().charCodeAt(0), code: code ? key : undefined };
  await page.send('Input.dispatchKeyEvent', { type: text && !modifiers ? 'keyDown' : 'rawKeyDown', text: modifiers ? undefined : text, ...base });
  await page.send('Input.dispatchKeyEvent', { type: 'keyUp', ...base });
  await new Promise((ok) => setTimeout(ok, 60));
}

// Served under the image's Content-Security-Policy, so anything it would block shows up as a
// page error. The fake gateway replaces WebSocket, so the gateway list does not matter.
const csp = execFileSync('sh', [fileURLToPath(new URL('../kbl-csp.sh', import.meta.url)), '--print'], {
  encoding: 'utf8',
  env: { PATH: process.env.PATH, KBL_SIGN_IN_FILE: '/nonexistent' },
}).trim();
const server = await serve(fileURLToPath(new URL('../dist', import.meta.url)), { 'content-security-policy': csp });
const page = await launch();
let script = null;
async function status() {
  return page.eval(`document.querySelector('.status')?.textContent ?? ''`);
}
let loaded = null;
// Any exception or console error on a page is a failure, whatever the flow checks said.
function clean() {
  if (loaded !== null) check(page.problems.length === 0, `${loaded}: no page errors${page.problems.length ? ` (${page.problems.join('; ')})` : ''}`);
}
// Runs before the page's own code: seeds local storage (saved views, density) for one load.
const seed = (entries) => `(() => { try { ${Object.entries(entries).map(([k, v]) => `localStorage.setItem(${JSON.stringify(k)}, ${JSON.stringify(v)});`).join(' ')} } catch {} })();`;
let seedScript = null;
async function open(query, { mode = 'live', theme = 'dark', width = 1280, height = 800, storage = null, log = null, pageSize = 20 } = {}) {
  if (seedScript) await page.send('Page.removeScriptToEvaluateOnNewDocument', { identifier: seedScript });
  seedScript = storage ? (await page.send('Page.addScriptToEvaluateOnNewDocument', { source: seed(storage) })).identifier : null;
  clean();
  loaded = `page ${mode} ${theme} ${width}px`;
  if (script) await page.send('Page.removeScriptToEvaluateOnNewDocument', { identifier: script });
  script = (await page.send('Page.addScriptToEvaluateOnNewDocument', { source: fakeGateway(log ?? fixtureLog(), mode, pageSize) })).identifier;
  view = { width, height };
  await page.setViewport(width, height, 1);
  // The tab keeps its session across navigations (session.ts), so a page opened without a
  // token starts from an empty session, as a new tab would.
  if (!query.includes('token=')) await page.eval(`(() => { try { sessionStorage.clear(); } catch {} return true; })()`);
  // Drafts are kept across tabs, so each page starts without the drafts an earlier one kept.
  await page.eval(`(() => { try { for (const k of Object.keys(localStorage)) if (k.startsWith('kbl-draft:')) localStorage.removeItem(k); } catch {} return true; })()`);
  await page.goto(`${server.origin}/index.html?theme=${theme}&${query}`);
  await page.eval(`document.fonts.ready.then(() => true)`);
}
const connected = 'room=kbl&token=t&gateway=ws://127.0.0.1:9/ws';
// A bare address opens Home; the checks that read the work list ask for All work.
const listed = `${connected}&view=all`;
const live = `document.querySelector('.status')?.textContent.includes('Live')`;
const focused = (sel) => page.eval(`document.activeElement?.matches(${JSON.stringify(sel)}) ?? false`);
// With SHOT_MATRIX=1 every screenshot is taken light and dark at 1280 and 390 px wide, full page,
// from the state the flow is in; otherwise one capture at the current size and theme.
const MATRIX = process.env.SHOT_MATRIX === '1';
let view = { width: 1280, height: 800 };
async function capture(file) {
  const { cssContentSize } = await page.send('Page.getLayoutMetrics');
  const height = Math.min(Math.max(Math.ceil(cssContentSize.height), view.height), 4000);
  const shot = await page.send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: true, clip: { x: 0, y: 0, width: view.width, height, scale: 1 } });
  writeFileSync(join(shots, file), Buffer.from(shot.data, 'base64'));
}
// `single` keeps the flow's own size and theme: a pending write or an open drawer does not survive a resize.
async function shoot(name, single = false) {
  if (!shots) return;
  await new Promise((ok) => setTimeout(ok, 200));
  if (!MATRIX || single) return capture(`${name}.png`);
  const base = name.replace(/-(dark|light)$/, '');
  const original = { ...view };
  const theme = await page.eval(`document.documentElement.dataset.theme`);
  for (const t of ['light', 'dark']) for (const width of [1280, 390]) {
    view = { width, height: width === 390 ? 844 : 800 };
    await page.setViewport(view.width, view.height, 1);
    await page.eval(`document.documentElement.dataset.theme = ${JSON.stringify(t)}; true`);
    await new Promise((ok) => setTimeout(ok, 250));
    await capture(`${base}--${t}-${width}.png`);
  }
  view = original;
  await page.setViewport(view.width, view.height, 1);
  await page.eval(`document.documentElement.dataset.theme = ${JSON.stringify(theme)}; true`);
}
async function axe(name) {
  await page.eval(axeSource);
  const result = await page.eval(`axe.run(document, { runOnly: ['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa', 'best-practice'] })
    .then((r) => r.violations.map((v) => ({ id: v.id, impact: v.impact, nodes: v.nodes.length, help: v.help, targets: v.nodes.slice(0, 3).map((n) => n.target.join(' ')), why: v.nodes.slice(0, 3).map((n) => n.failureSummary) })))`);
  const bad = result.filter((v) => v.impact === 'serious' || v.impact === 'critical');
  for (const v of result) console.log(`     axe ${name}: ${v.impact} ${v.id} (${v.nodes}) ${v.help} [${v.targets.join(' | ')}]`);
  for (const v of result) for (const [i, why] of v.why.entries()) console.log(`       ${v.id} ${v.targets[i]}: ${String(why).replace(/\s+/g, ' ')}`);
  check(bad.length === 0, `axe ${name}: no serious or critical violations (${result.length} total)`);
}

try {
  for (const theme of ['dark', 'light']) {
    // Home is the landing view: the flow strip, the queue (signed out: the team's waits) and the agents now.
    await open(connected, { theme });
    await page.waitFor(live);
    await page.waitFor(`!!document.querySelector('.home .flow-seg')`);
    check(await page.eval(`document.querySelector('.nav a[data-view=home]').getAttribute('aria-current') === 'page' && document.querySelector('.topbar h1').textContent === 'Home' && !document.querySelector('.list')`), `${theme}: a bare address opens Home, current in the sidebar`);
    const segs = await page.eval(`[...document.querySelectorAll('.flow-seg')].map((a) => a.dataset.stage).join(' ')`);
    check(segs === 'triage proposed ready held in_review needs_you blocked', `${theme}: the flow strip shows every stage in order (${segs})`);
    check(await page.eval(`document.querySelectorAll('.flow-seg[data-binding]').length <= 1`), `${theme}: at most one stage is marked the slowest`);
    check(await page.eval(`!!document.querySelector('.home-stats') && !!document.querySelector('.home-signin button')`), `${theme}: signed out, Home shows the team's waits and a Sign in button`);
    check(await page.eval(`!!document.querySelector('.home-fleet h2')`), `${theme}: Home has the agents panel`);
    await axe(`home ${theme}`);
    await shoot(`home-${theme}`);

    // Wide screens: no page overflow at any common width, and chart text at the page's own label size.
    for (const width of [1280, 1920, 2560]) {
      await open(connected, { theme, width, height: width === 2560 ? 1300 : 900 });
      await page.waitFor(live);
      await page.waitFor(`!!document.querySelector('.home .age-chart text')`);
      await new Promise((ok) => setTimeout(ok, 200));
      check(await page.eval(`document.documentElement.scrollWidth <= window.innerWidth`), `${theme} ${width}px: Home has no horizontal overflow`);
      const sizes = await page.eval(`(() => {
        const probe = document.createElement('span');
        probe.style.fontSize = 'var(--text-xs)';
        document.body.append(probe);
        const want = getComputedStyle(probe).fontSize;
        probe.remove();
        const have = [...document.querySelectorAll('.age-chart text, .cfd-chart text')].map((t) => getComputedStyle(t).fontSize);
        const scale = [...document.querySelectorAll('.age-chart, .cfd-chart')].every((c) => Math.abs(c.getBoundingClientRect().width - c.viewBox.baseVal.width) < 1);
        return { want, bad: have.filter((f) => f !== want).length, n: have.length, scale };
      })()`);
      check(sizes.n > 0 && sizes.bad === 0, `${theme} ${width}px: all ${sizes.n} chart labels are ${sizes.want}, the page's label size`);
      const ticks = await page.eval(`(() => {
        const r = [...document.querySelectorAll('.age-chart .age-tick')].map((t) => t.getBoundingClientRect());
        const overlap = r.some((a, i) => r.some((b, j) => j > i && a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom));
        return { n: r.length, overlap };
      })()`);
      check(ticks.n <= 8 && !ticks.overlap, `${theme} ${width}px: the aging axis has ${ticks.n} tick labels and none overlap`);
      check(sizes.scale, `${theme} ${width}px: charts draw at their real pixel size, not scaled`);
      check(await page.eval(`document.querySelector('.home').getBoundingClientRect().width <= 1600`), `${theme} ${width}px: Home content is capped at 1600px`);
      if (width !== 1920) await shoot(`home-wide-${width}-${theme}`, true);
    }

    await open(listed, { theme });
    await page.waitFor(live);
    const line = await status();
    check(/^. ?Live, \d+ items( · [\w.:\[\]-]+)?$/.test(line), `${theme}: the fixture folds with nothing refused (${line})`);
    const groups = await page.eval(`[...document.querySelectorAll('[id^=group-]')].map((g) => g.id.slice(6)).join(' ')`);
    check(['needs_you', 'held', 'in_review', 'ready', 'triage'].every((s) => groups.includes(s)), `${theme}: the fixture fills the stages (${groups})`);
    await axe(`list ${theme}`);
    await shoot(`list-${theme}`);

    await press(page, 'k', MOD);
    check(await focused('.palette-input'), `${theme}: ${MOD_NAME}+K opens the palette with focus in its input`);
    check((await page.eval(`[...document.querySelectorAll('.palette-section')].filter((s) => s.textContent === 'Command').length`)) === 1, `${theme}: the palette names the kind once for a run of commands`);
    await axe(`palette ${theme}`);
    await shoot(`palette-${theme}`);
    await press(page, 'Escape');
    check(!(await page.eval(`document.querySelector('dialog.palette').open`)), `${theme}: Esc closes the palette`);

    await press(page, '?');
    check(await page.eval(`document.querySelector('dialog.help').open`), `${theme}: ? opens the shortcuts`);
    await axe(`shortcuts ${theme}`);
    await shoot(`shortcuts-${theme}`);
    await press(page, 'Escape');

    // Spend: the fold's recorded costs per root, tier and repo, said to be a lower bound.
    await page.eval(`[...document.querySelectorAll('.sidebar-foot button')].find((b) => b.textContent === 'Spend').click()`);
    check(await page.eval(`document.querySelector('dialog.spend').open`), `${theme}: the Spend button opens the spend dialog`);
    check(await page.eval(`document.querySelector('.spend-total').textContent.startsWith('$')`), `${theme}: spend shows a total`);
    check(await page.eval(`/lower bound/.test(document.querySelector('.spend-note').textContent)`), `${theme}: spend says it is a lower bound`);
    check(await page.eval(`document.querySelectorAll('#spend-roots ~ table tbody tr').length > 0 && document.querySelectorAll('#spend-repos ~ table tbody tr').length > 0`), `${theme}: spend lists roots and repos`);
    check(await page.eval(`document.querySelector('#spend-tiers ~ table tbody tr[data-key=fast] td')?.textContent === '$0.15'`), `${theme}: spend lists the reviewer tier from the fixture's review`);
    check(await page.eval(`document.querySelector('#spend-models ~ table tbody tr[data-key="claude-opus-5-5"]')?.textContent === 'claude-opus-5-5 check pricingtokens20,000 input, 4,000 output$0.60'`), `${theme}: spend lists a priced model with its usage, cost and the stale-price hint (the fixture's prices date from 2023)`);
    check(await page.eval(`(() => { const r = document.querySelector('#spend-models ~ table tbody tr[data-key="gpt-6"]'); return r?.textContent === 'gpt-6AIC1.5 creditsunpriced'; })()`), `${theme}: spend shows an unpriced model as unpriced with its usage, not $0`);
    check(await focused('dialog.spend button'), `${theme}: the spend dialog takes focus`);
    await axe(`spend ${theme}`);
    await shoot(`spend-${theme}`);
    await page.eval(`document.querySelector('dialog.spend .dialog-body').scrollTop = 1e6`);
    await shoot(`spend-models-${theme}`);
    // Models and prices: reached from Spend, lists every model seen in usage with its unit rows and history.
    await page.eval(`[...document.querySelectorAll('dialog.spend button')].find((b) => b.textContent === 'Models and prices').click()`);
    check(await page.eval(`document.querySelector('dialog.prices').open && !document.querySelector('dialog.spend').open`), `${theme}: Models and prices opens from Spend`);
    check(await page.eval(`!!document.querySelector('dialog.prices section[data-model="claude-opus-5-5"] tr[data-unit=input]') && !!document.querySelector('dialog.prices section[data-model="gpt-6"]')`), `${theme}: the page lists priced and unpriced models seen in usage`);
    check(await page.eval(`document.querySelector('dialog.prices section[data-model="claude-opus-5-5"] tr[data-unit=input]').textContent.includes('person')`), `${theme}: a price shows its source`);
    check(await page.eval(`document.querySelector('dialog.prices section[data-model="claude-opus-5-5"] details summary').textContent.startsWith('History')`), `${theme}: each model has its price history`);
    await axe(`prices ${theme}`);
    await shoot(`prices-${theme}`);
    await press(page, 'Escape');
    check(!(await page.eval(`document.querySelector('dialog.prices').open`)), `${theme}: Esc closes Models and prices`);

    // Metrics: the trust numbers come from the tracker, so with no sign-in the card asks for one.
    await page.eval(`[...document.querySelectorAll('.sidebar-foot button')].find((b) => b.textContent === 'Metrics').click()`);
    check(await page.eval(`document.querySelector('dialog.metrics').open && document.querySelector('#metrics-trust').textContent === 'Trust in summaries'`), `${theme}: the Metrics button opens the trust card`);
    check(await page.eval(`/Sign in/.test(document.querySelector('.metrics-card').textContent)`), `${theme}: signed out, metrics asks to sign in`);
    const flowText = await page.eval(`document.querySelector('.metrics-flow').innerText.replace(/\\s+/g, ' ').trim()`);
    console.log(`${theme}: metrics flow section reads: ${flowText.slice(0, 400)}`);
    check(/Time in each stage|still loading/.test(flowText), `${theme}: metrics shows its flow numbers or says the log is loading`);
    // The day bars' heights are inline styles, which the CSP allows only when set through the CSSOM.
    check(await page.eval(`(() => { const bars = [...document.querySelectorAll('.metrics-bar')]; return bars.length > 0 && bars.every((b) => /^\\d+%$/.test(b.style.height)); })()`), `${theme}: metrics draws its day bars with their heights`);
    const blocked = page.problems.filter((p) => /Content Security Policy/i.test(p));
    check(blocked.length === 0, `${theme}: the Metrics card breaks no Content-Security-Policy rule${blocked.length ? ` (${blocked[0]})` : ''}`);
    await axe(`metrics ${theme}`);
    await press(page, 'Escape');
  }

  // A stage on the flow strip opens All work filtered to it; O comes back home.
  await open(connected);
  await page.waitFor(`!!document.querySelector('.flow-seg[data-stage=in_review]')`);
  await page.eval(`document.querySelector('.flow-seg[data-stage=in_review]').click(); true`);
  await page.waitFor(`location.search.includes('stage=in_review')`);
  check(await page.eval(`!!document.querySelector('.list') && [...document.querySelectorAll('.filters .filter select')].some((s) => s.dataset.facet === 'stage' && s.value === 'in_review')`), 'a flow stage opens All work filtered to that stage');
  await page.eval(`document.activeElement?.blur(); true`);
  await press(page, 'o');
  await page.waitFor(`!!document.querySelector('.home') && !location.search.includes('stage=')`);
  check(true, 'O goes back to Home');

  await open(listed);
  await page.waitFor(live);
  await press(page, 'j');
  await press(page, 'j');
  const second = await page.eval(`document.activeElement?.dataset.id ?? null`);
  check(second === (await page.eval(`document.querySelectorAll('.row')[1].dataset.id`)), 'j moves selection and focus down the list');
  await press(page, 'k', MOD);
  await press(page, 'Escape');
  check(await page.eval(`document.activeElement?.dataset.id === ${JSON.stringify(second)}`), 'closing the palette gives focus back to the row');

  const rowCount = await page.eval(`document.querySelectorAll('.row').length`);
  await page.eval(`window.__push({ kind: 'imported', item: 'gh-2230', source: 'github', title: 'A record that lands while you read', upstream_id: 'gh-2230', actor: 'person', by: 'maintainer', at_ms: 1800000000000 })`);
  await page.waitFor(`document.querySelectorAll('.row').length === ${rowCount + 1}`);
  check(await page.eval(`document.activeElement?.dataset.id === ${JSON.stringify(second)}`), 'a live record does not move the focus off the row');

  await press(page, 'Tab');
  const third = await page.eval(`document.activeElement?.dataset.id ?? null`);
  check(third !== second && (await page.eval(`document.activeElement?.hasAttribute('data-selected') ?? false`)), 'Tab to a row selects it');
  await press(page, 'Enter');
  await page.waitFor(`location.search.includes('item=${third}')`);
  check(await page.eval(`!document.querySelector('.panel').hidden && document.querySelector('.panel .row-id').textContent === ${JSON.stringify(third)}`), 'Enter opens the focused row in the panel and the address');
  check(await focused('.panel'), 'opening an item moves focus into the panel');
  await shoot('panel-dark');
  await press(page, 'Escape');
  check(await page.eval(`document.querySelector('.panel').hidden`), 'Esc closes the panel');
  check(await page.eval(`document.activeElement?.dataset.id === ${JSON.stringify(third)}`), 'closing the panel gives focus back to the row');

  await press(page, 'k', MOD);
  for (const ch of 'shortcuts') await press(page, ch);
  await press(page, 'Enter');
  check(await page.eval(`document.querySelector('dialog.help').open`), 'the palette runs a command by name');
  await press(page, 'Escape');

  await press(page, 'k', MOD);
  for (const ch of 'search') await press(page, ch);
  await press(page, 'Enter');
  check(await focused('#search'), 'Search items from the palette leaves focus in the search field');
  await press(page, 'Escape');

  await press(page, '/');
  check(await focused('#search'), '/ focuses search');
  for (const ch of 'zzqx') await press(page, ch);
  check(await page.eval(`document.querySelector('.empty h2')?.textContent.startsWith('Nothing matches')`), 'a search that matches nothing says so');
  await axe('no matches');
  await shoot('empty-search-dark');
  await press(page, 'Escape');
  check(await page.eval(`document.querySelectorAll('.row').length > 0`), 'Esc clears the search');

  // Board: V switches, j/k move in a column, l/h across, Enter opens; one Tab stop per column.
  await open(listed);
  await page.waitFor(live);
  await press(page, 'j');
  await press(page, 'v');
  await page.waitFor(`!!document.querySelector('.board .column')`);
  check((await page.eval(`document.querySelector('.segment[data-layout=board]').getAttribute('aria-pressed') === 'true'`)), 'V switches to the board and the layout button says so');
  check(await focused('.card[data-selected]'), 'switching layout keeps focus on the selected item');
  const columns = await page.eval(`[...document.querySelectorAll('.column')].map((c) => c.querySelectorAll('.card').length)`);
  check(await page.eval(`[...document.querySelectorAll('.column')].every((c) => c.querySelectorAll('.card[tabindex="0"]').length === 1)`), `each column is one Tab stop (${columns.join(' ')})`);
  await page.waitFor(`location.search.includes('layout=board')`);
  check(true, 'the board is in the address');
  const colOf = `[...document.querySelectorAll('.column')].findIndex((c) => c.contains(document.activeElement))`;
  await press(page, 'l');
  check((await page.eval(colOf)) === 1, 'l moves to the next column');
  await press(page, 'ArrowRight');
  await press(page, 'h');
  check((await page.eval(colOf)) === 1, 'h and the side arrows move back and forth across columns');
  await press(page, 'Tab');
  check((await page.eval(colOf)) === 2, 'Tab goes to the next column, not the next card');
  const card = await page.eval(`document.activeElement.dataset.id`);
  await press(page, 'Enter');
  await page.waitFor(`location.search.includes('item=${card}')`);
  check(await focused('.panel'), 'Enter on a card opens the panel');
  check(await page.eval(`[...document.querySelectorAll('.panel dt')].map((d) => d.textContent).join(',').startsWith('Upstream,Stage')`), 'the panel shows the recorded fields');
  await shoot('board-panel-dark');
  await press(page, 'Escape');
  check(await page.eval(`document.activeElement?.dataset.id === ${JSON.stringify(card)}`), 'closing the panel gives focus back to the card');
  await press(page, 'End');
  const lastInColumn = await page.eval(`(() => { const c = document.activeElement.closest('.column'); return document.activeElement === [...c.querySelectorAll('.card')].at(-1); })()`);
  check(lastInColumn && (await page.eval(colOf)) === 2, 'End goes to the last card of the column, not of the board');

  // Swimlanes: the board grouped by tier is a row per tier under the same stage columns.
  await open(`${connected}&layout=board&group=tier`);
  await page.waitFor(`!!document.querySelector('.board.lanes .lane')`);
  const lanes = await page.eval(`[...document.querySelectorAll('.lane')].map((l) => l.querySelector('.group-toggle .group-name').textContent + ':' + l.querySelector('.group-toggle').getAttribute('aria-expanded') + ':' + l.querySelectorAll('.card').length).join(' ')`);
  console.log(`swimlanes saw: ${lanes}`);
  check(await page.eval(`document.querySelectorAll('.lane').length > 1 && !document.querySelector('#group-by').disabled`), `the board's Group by is enabled and makes lanes (${lanes})`);
  check(await page.eval(`[...document.querySelectorAll('.column')].every((c) => c.closest('.lane'))`), 'every column cell sits in a lane');
  check(await page.eval(`new Set([...document.querySelectorAll('.lane')].map((l) => l.querySelectorAll('.column').length)).size === 1`), 'every lane has the same stage columns');
  await page.eval(`document.querySelector('.group-toggle').focus()`);
  await press(page, 'Enter');
  await page.waitFor(`document.querySelector('.group-toggle').getAttribute('aria-expanded') === 'false'`);
  check(await page.eval(`document.activeElement === document.querySelector('.group-toggle') && document.querySelector('.lane').querySelectorAll('.card').length === 0`), 'Enter on a lane header folds it and keeps the focus on the header');
  await page.eval(`document.querySelectorAll('.card')[0].focus()`);
  await press(page, 'k');
  check(await page.eval(`!!document.activeElement.closest('.card') && !!document.activeElement.closest('.lane') && document.activeElement.closest('.lane') !== document.querySelector('.lane')`), 'k never lands on a card of the folded lane');
  await page.eval(`document.querySelector('.group-toggle').click()`);
  await page.waitFor(`document.querySelector('.group-toggle').getAttribute('aria-expanded') === 'true'`);
  check(await page.eval(`location.search.includes('group=tier') && location.search.includes('layout=board')`), 'the board grouping is in the address, so a saved view keeps it');
  await axe('board swimlanes');

  // Live records on the board: a card that leaves the filter hands the focus to its column,
  // a card that moves column keeps it. Both are announced, and the selection follows.
  // The board was once ?view=board: such a link still opens it, and the address moves to ?layout=board.
  await open(`${connected}&view=board&tier=1`);
  await page.waitFor(live);
  await page.waitFor(`location.search.includes('layout=board') && !location.search.includes('view=')`);
  check(await page.eval(`!!document.querySelector('.board .column')`), 'an old ?view=board link opens the board and is rewritten to ?layout=board');
  const announced = () => page.eval(`document.querySelector('.announce')?.textContent ?? ''`);
  const person = `actor: 'person', by: 'maintainer', at_ms: 1800000000000`;
  await page.eval(`window.__push({ kind: 'imported', item: 'gh-3001', source: 'github', title: 'A second ready card', upstream_id: 'GetFelix/felix#3001', ${person} })`);
  await page.eval(`window.__push({ kind: 'accepted', item: 'gh-3001', tier: 1, ${person} })`);
  await page.waitFor(`!!document.querySelector('.column:has(.card[data-id=gh-2219]) .card[data-id=gh-3001]')`);
  await page.eval(`document.querySelector('.card[data-id=gh-3001]').focus(); true`);
  await page.eval(`window.__push({ kind: 'tier_changed', item: 'gh-3001', tier: 2, ${person} })`);
  await page.waitFor(`!document.querySelector('.card[data-id=gh-3001]')`);
  await page.waitFor(`document.querySelector('.card[data-selected]')?.dataset.id === 'gh-2219'`);
  check(await focused('.card[data-id=gh-2219]'), 'a focused card re-triaged out of the filter hands the focus to its column, and the selection follows');
  check((await announced()) === 'felix#3001 is no longer in this view.', `the card leaving is announced (${await announced()})`);
  await page.eval(`window.__push({ kind: 'claimed', item: 'gh-2219', attempt: 1, deadline_ms: 1900000000000, actor: 'agent', by: 'agent-1', at_ms: 1800000000001 })`);
  await page.waitFor(`!!document.querySelector('.column:has(#column-held) .card[data-id=gh-2219]')`);
  check(await focused('.card[data-id=gh-2219]'), 'a card a record moves to another column keeps the focus');
  check((await announced()) === 'felix#2219 moved to Working.', `the move is announced (${await announced()})`);

  // Child work nests under its root, cards lead with the upstream reference, and the Working column says who holds what.
  await open(`${connected}&layout=board`);
  await page.waitFor(live);
  check(await page.eval(`!document.querySelector('.card[data-id=rev-2300]')`), 'a review child is not a card of its own');
  check(await page.eval(`document.querySelector('.card[data-id=gh-2300] .card-lead').textContent === 'felix#2300'`), 'a card leads with the upstream reference, not the KBL id');
  check(await page.eval(`document.querySelector('[data-chip=gh-2300]')?.textContent.includes('1 sub-task, 1 done')`), 'the root carries a sub-task count and progress chip');
  await shoot('children-collapsed-dark');
  await page.eval(`document.querySelector('[data-chip=gh-2300]').click(); true`);
  await page.waitFor(`!document.querySelector('#children-gh-2300').hidden`);
  check(await page.eval(`(() => { const l = [...document.querySelectorAll('#children-gh-2300 .child-link')]; return l.length > 0 && l.every((a) => { const st = a.querySelector('.child-state'); return st.getClientRects().length === 1 && st.getBoundingClientRect().height < 30 && a.getBoundingClientRect().height < 60 && !a.textContent.includes('gh-2300'); }); })()`), 'an expanded sub-task is one line: kind, state chip on one line, no repeat of the parent');
  await shoot('children-expanded-dark');
  await page.eval(`document.querySelector('[data-chip=gh-2300]').click(); true`);
  check(await page.eval(`document.querySelector('[data-chip=gh-2300]').getAttribute('aria-expanded') === 'false'`), 'the chip starts closed');
  // A script click does not focus a button the way a real one does, so focus first.
  await page.eval(`document.querySelector('[data-chip=gh-2300]').focus(); document.querySelector('[data-chip=gh-2300]').click(); true`);
  await page.waitFor(`document.querySelector('[data-chip=gh-2300]')?.getAttribute('aria-expanded') === 'true'`);
  check(await page.eval(`document.querySelector('#children-gh-2300 .child-link').textContent.includes('Review') && document.querySelector('#children-gh-2300 .child-link').title.includes('Review the cache fix')`), 'the chip opens the children as links');
  check(await focused('[data-chip=gh-2300]'), 'the chip keeps the focus when it opens');
  // Opening a child from its root's chip must leave the selection on a card that is drawn.
  await page.eval(`document.querySelector('#children-gh-2300 .child-link').click(); true`);
  await page.waitFor(`!document.querySelector('.panel').hidden`);
  const picked = await page.eval(`document.querySelector('[data-selected]')?.dataset.id ?? null`);
  console.log(`  after opening rev-2300 from its chip the selection is ${picked}`);
  check(picked === 'gh-2300', 'opening a child from its root chip selects the visible root');
  await press(page, 'Escape');
  await page.waitFor(`document.querySelector('.panel').hidden`);
  check(await page.eval(`document.activeElement?.closest('[data-id]')?.dataset.id === 'gh-2300'`), 'closing the child returns the focus to the root card');
  await page.eval(`document.querySelector('[data-chip=gh-2300]').focus(); true`);
  await axe('board nested');
  await shoot('board-nested-dark');
  check(await page.eval(`document.querySelector('#column-held').textContent.startsWith('Working')`), 'the held column is called Working');
  const working = await page.eval(`document.querySelector('.column:has(#column-held) .card-working')?.textContent ?? ''`);
  check(/ working, attempt 1/.test(working), `a working card names the agent, attempt and last activity (${working})`);
  await shoot('board-working-dark');
  await page.eval(`[...document.querySelectorAll('.filter-bar button')].find((b) => b.textContent.startsWith('Child cards')).click(); true`);
  await page.waitFor(`!!document.querySelector('.card[data-id=rev-2300]')`);
  check(await page.eval(`!document.querySelector('.child-strip') && [...document.querySelectorAll('.filter-bar button')].find((b) => b.textContent.startsWith('Child cards')).getAttribute('aria-pressed') === 'true'`), 'the toggle shows child work as cards and drops the strips');
  check(await page.eval(`!document.querySelector('.nav a[data-view=all] .sub-count')`), 'with Child cards on the All work count has no sub-task note');
  await axe('board child cards');
  await shoot('board-child-cards-dark');
  // The choice is remembered per viewer, so turn it off or the list below shows child cards too.
  await page.eval(`[...document.querySelectorAll('.filter-bar button')].find((b) => b.textContent.startsWith('Child cards')).click(); true`);
  await page.waitFor(`!document.querySelector('.card[data-id=rev-2300]')`);
  check(await page.eval(`(() => { const a = document.querySelector('.nav a[data-view=all]'); const sub = a.querySelector('.sub-count'); return !!sub && /^\\+\\d+$/.test(sub.textContent) && sub.title.includes('sub-task'); })()`), 'with Child cards off the All work count shows the sub-tasks beside it');
  await open(listed);
  await page.waitFor(live);
  check(await page.eval(`!document.querySelector('.row[data-id=rev-2300]') && !!document.querySelector('.row[data-id=gh-2300] ~ .child-strip, li:has(.row[data-id=gh-2300]) .child-strip')`), 'the list nests children under their root too');

  // A filter that takes the focused row away hands the focus to the next row still shown.
  await open(listed);
  await page.waitFor(live);
  await page.eval(`document.querySelector('.row[data-id=gh-2204]').focus(); true`);
  await press(page, 'k', MOD);
  for (const ch of 'tier: 2') await press(page, ch);
  await press(page, 'Enter');
  await page.waitFor(`!document.querySelector('.row[data-id=gh-2204]')`);
  await page.waitFor(`document.querySelector('.row[data-selected]')?.dataset.id === 'gh-2210'`);
  check(await focused('.row[data-id=gh-2210]'), 'a filter that hides the focused row moves the focus to the next row, not the body');
  for (const theme of ['dark', 'light']) for (const density of ['comfortable', 'compact']) {
    await open(`${connected}&layout=board`, { theme, storage: { 'kbl.dashboard.density': density } });
    await page.waitFor(live);
    check((await page.eval(`document.documentElement.dataset.density`)) === density, `${theme} ${density}: density is remembered`);
    await axe(`board ${theme} ${density}`);
    await shoot(`board-${theme}-${density}`);
  }
  await open(listed, { storage: { 'kbl.dashboard.density': 'compact' } });
  await page.waitFor(live);
  await axe('list compact');
  await shoot('list-dark-compact');

  // Filters: a select per recorded facet, a summary, Clear filters, and palette commands.
  await open(listed);
  await page.waitFor(live);
  const offered = await page.eval(`[...document.querySelectorAll('.filters .filter select')].map((s) => s.dataset.facet).join(' ')`);
  check(offered === 'source tier repo stage', `filters offer the recorded facets (${offered})`);
  const shownValues = await page.eval(`[...document.querySelectorAll('.filters .filter select')].map((s) => s.selectedOptions[0]?.textContent ?? '').join(',')`);
  check(shownValues === 'Any,Any,Any,Any', `every filter with no value shows Any, not a blank (${shownValues})`);
  await press(page, 'f');
  check(await focused('#filter-source'), 'F focuses the first filter');
  await page.eval(`(() => { const s = document.querySelector('#filter-repo'); s.value = 'GetFelix/felix'; s.dispatchEvent(new Event('change')); return true; })()`);
  await page.waitFor(`location.search.includes('repo=GetFelix')`);
  const repoRows = await page.eval(`document.querySelectorAll('.row').length`);
  check(repoRows === 6, `a repo filter keeps only that repo's items (${repoRows})`);
  check(await page.eval(`document.querySelector('.filter-summary').textContent === 'Showing 6 of 18: Repo GetFelix/felix'`), 'the summary says what the filters hide');
  await press(page, 'k', MOD);
  for (const ch of 'tier: 2') await press(page, ch);
  await press(page, 'Enter');
  await page.waitFor(`document.querySelectorAll('.row').length === 1`);
  check(await page.eval(`document.querySelector('.row').dataset.id === 'gh-2210'`), 'a palette command adds a filter, and filters combine');
  await axe('filtered');
  await shoot('filters-dark');
  // Focus is back on the filter, which keeps its own typeahead keys; go to search directly.
  await page.eval(`document.querySelector('#search').focus(); true`);
  for (const ch of 'zzqx') await press(page, ch);
  check(await page.eval(`[...document.querySelectorAll('.empty button')].map((b) => b.textContent).join(',') === 'Clear search,Clear filters'`), 'no match inside filters offers Clear search and Clear filters');
  await press(page, 'Escape');
  await page.eval(`[...document.querySelectorAll('.filter-bar button')].find((b) => b.textContent === 'Clear filters').click(); true`);
  await page.waitFor(`document.querySelectorAll('.row').length === 17 && !location.search.includes('tier=')`);
  check(true, 'Clear filters shows everything and clears the address');

  // Saved views: from the address, to the sidebar, rename, delete, and back from storage.
  await open(`${connected}&layout=board&source=github&tier=1`);
  await page.waitFor(live);
  check((await page.eval(`document.querySelectorAll('.card').length`)) === 6, 'a link with a view and filters opens that view');
  await press(page, 'k', MOD);
  for (const ch of 'save this') await press(page, ch);
  await press(page, 'Enter');
  check(await focused('#view-name'), 'Save this view asks for a name');
  check((await page.eval(`document.querySelector('#view-name').value`)) === 'Source github, Tier 1, board', 'the name starts from the filters');
  await axe('save view');
  await shoot('save-view-dark');
  await press(page, 'Enter');
  await page.waitFor(`!!document.querySelector('.saved-row a')`);
  check(await page.eval(`document.querySelector('.saved-row a').getAttribute('aria-current') === 'page' && document.querySelector('.topbar h1').textContent === 'Source github, Tier 1, board'`), 'the saved view is in the sidebar, current, and names the page');
  const saved = await page.eval(`localStorage.getItem('kbl.dashboard.views')`);
  check(saved === '[{"name":"Source github, Tier 1, board","search":"layout=board&source=github&tier=1"}]', 'the view is stored for this viewer');
  await shoot('saved-view-dark');
  await page.eval(`document.querySelector('.saved-row button').click(); true`);
  await page.eval(`(() => { const i = document.querySelector('#view-name'); i.value = 'Urgent GitHub'; return true; })()`);
  await press(page, 'Enter');
  await page.waitFor(`document.querySelector('.saved-row a')?.textContent === 'Urgent GitHub'`);
  check(await focused('.saved-row button[aria-label="Edit view Urgent GitHub"]'), 'Edit renames a view and the focus is back on its Edit button');
  await page.eval(`document.querySelector('.nav a[data-view=all]').click(); true`);
  await page.waitFor(`document.querySelectorAll('.row').length === 17`);
  check(await page.eval(`document.querySelector('.nav a[data-view=all]').getAttribute('aria-current') === 'page' && !document.querySelector('.saved-row a').hasAttribute('aria-current')`), 'All work resets the view');
  await page.eval(`document.querySelector('.saved-row a').click(); true`);
  await page.waitFor(`document.querySelectorAll('.card').length === 6`);
  check(true, 'a saved view opens from the sidebar');
  await page.eval(`document.querySelector('.saved-row button').click(); true`);
  await page.eval(`[...document.querySelectorAll('.view-dialog button')].find((b) => b.textContent === 'Delete view').click(); true`);
  await page.waitFor(`!document.querySelector('.saved-row a')`);
  check((await page.eval(`localStorage.getItem('kbl.dashboard.views')`)) === '[]', 'Delete removes the view from the sidebar and storage');
  check(await page.eval(`document.activeElement?.textContent === 'Save view'`), 'deleting the last view leaves the focus on Save view');
  await open(listed, { storage: { 'kbl.dashboard.views': '[{"name":"Tier 1","search":"tier=1"},{"name":"Tier 2","search":"tier=2"}]' } });
  await page.waitFor(live);
  // Another tab adds a view: this one shows it, and its own next write keeps it.
  await page.eval(`(() => { const v = '[{"name":"Tier 1","search":"tier=1"},{"name":"Tier 2","search":"tier=2"},{"name":"Other tab","search":"source=jira"}]'; localStorage.setItem('kbl.dashboard.views', v); dispatchEvent(new StorageEvent('storage', { key: 'kbl.dashboard.views', newValue: v })); return true; })()`);
  await page.waitFor(`document.querySelectorAll('.saved-row').length === 3`);
  check(true, 'a view saved in another tab shows up');
  await page.eval(`document.querySelector('.saved-row button').click(); true`);
  await page.eval(`[...document.querySelectorAll('.view-dialog button')].find((b) => b.textContent === 'Delete view').click(); true`);
  await page.waitFor(`document.querySelectorAll('.saved-row').length === 2`);
  check(await focused('.saved-row a') && (await page.eval(`document.activeElement.textContent`)) === 'Tier 2', 'deleting a view moves the focus to the next saved view');
  check(JSON.parse(await page.eval(`localStorage.getItem('kbl.dashboard.views')`)).map((v) => v.name).join(',') === 'Tier 2,Other tab', 'a write keeps the view the other tab saved');
  await open(listed, { storage: { 'kbl.dashboard.views': '[{"name":"Tier 2","search":"tier=2"}]' } });
  await page.waitFor(live);
  check((await page.eval(`document.querySelector('.saved-row a')?.textContent`)) === 'Tier 2', 'saved views come back on the next visit');
  await open(listed, { storage: { 'kbl.dashboard.views': '[{"name":"Old board","search":"view=board&tier=1"}]' } });
  await page.waitFor(live);
  await page.eval(`document.querySelector('.saved-row a').click(); true`);
  await page.waitFor(`location.search.includes('layout=board')`);
  check(await page.eval(`!!document.querySelector('.board .column') && document.querySelector('.saved-row a').getAttribute('aria-current') === 'page'`), 'a stored legacy view opens the board and is current in the sidebar');
  await open(listed, { storage: { 'kbl.dashboard.views': 'not json' } });
  await page.waitFor(live);
  check(await page.eval(`!!document.querySelector('.nav-empty')`), 'unreadable storage leaves the sidebar empty, not broken');
  // The Blocked view: reached from the palette, left from the sidebar.
  const rowIds = `[...document.querySelectorAll('.row')].map((r) => r.dataset.id).join(' ')`;
  const rowText = (id) => page.eval(`document.querySelector('.row[data-id=${id}] .row-waits')?.textContent ?? ''`);
  await press(page, 'k', MOD);
  for (const ch of 'blocked') await press(page, ch);
  await press(page, 'Enter');
  await page.waitFor(`location.search.includes('view=blocked')`);
  check((await page.eval(rowIds)) === 'blk-40 blk-41', `the palette opens the Blocked view with only blocked items (${await page.eval(rowIds)})`);
  check(await page.eval(`document.querySelector('h1').textContent === 'Blocked' && document.querySelector('.nav a[aria-current=page]').dataset.view === 'blocked'`), 'the Blocked view is the current sidebar entry and the heading');
  const waits40 = await rowText('blk-40');
  check(waits40 === 'waits on gw-31 (github:GetFelix/felix-gateway), jira-300 (jira)', `a blocked row names blockers in another repo and source (${waits40})`);
  const waits41 = await rowText('blk-41');
  check(waits41 === 'waits on blk-42 release', `a blocker in the same repo awaiting its release says release only (${waits41})`);
  await axe('blocked dark');
  await shoot('blocked-dark');
  await press(page, 'j');
  await press(page, 'Enter');
  await page.waitFor(`location.search.includes('item=blk-40')`);
  const blockers = await page.eval(`[...document.querySelectorAll('.panel .blockers li')].map((l) => l.textContent).join(' | ')`);
  check(
    blockers === 'gw-31 Compare-and-set on the gateway (github:GetFelix/felix-gateway) | jira-300 Agree the write semantics (jira)',
    `the panel lists each blocker with its title and where it lives (${blockers})`,
  );
  await axe('blocked panel');
  await shoot('blocked-panel-dark');
  await page.eval(`document.querySelector('.panel .blockers a[data-item=gw-31]').focus()`);
  await page.eval(`window.__push({ kind: 'linked', item: 'blk-40', to: 'gh-2204', actor: 'person', by: 'maintainer', at_ms: 1800000000040 })`);
  await page.waitFor(`document.querySelector('.panel .blockers')?.textContent.includes('gh-2204')`);
  check(await page.eval(`document.activeElement?.dataset.focus === 'blocker:gw-31'`), 'a live redraw of the panel leaves focus on the same blocker link');
  await page.eval(`document.querySelector('.panel .blockers a[data-item=gw-31]').click()`);
  await page.waitFor(`location.search.includes('item=gw-31')`);
  check(await page.eval(`document.querySelector('.panel .row-id').textContent === 'gw-31'`), 'a blocker link opens that blocker in the panel');
  await press(page, 'Escape');
  await page.eval(`document.querySelector('.nav a[data-view=all]').click()`);
  await page.waitFor(`location.search.includes('view=all') && !location.search.includes('item=')`);
  check((await page.eval(`document.querySelectorAll('.row').length`)) > 2, 'the sidebar goes back to all work');

  // Blocked composes with filters and the board; the palette keeps the filters, and cards say what they wait on.
  await open(`${connected}&tier=1&layout=board`);
  await page.waitFor(live);
  await press(page, 'k', MOD);
  for (const ch of 'show blocked') await press(page, ch);
  await press(page, 'Enter');
  await page.waitFor(`location.search.includes('view=blocked')`);
  check(await page.eval(`location.search.includes('tier=1') && location.search.includes('layout=board')`), 'Show blocked work keeps the filters and the layout');
  const cardIds = await page.eval(`[...document.querySelectorAll('.card')].map((c) => c.dataset.id).sort().join(' ')`);
  check(cardIds === 'blk-40 blk-41', `the Blocked board shows only blocked items inside the filter (${cardIds})`);
  const cardWaits = await page.eval(`document.querySelector('.card[data-id=blk-40] .card-waits')?.textContent ?? ''`);
  check(cardWaits === 'waits on gw-31 (github:GetFelix/felix-gateway), jira-300 (jira)', `a blocked card says what it waits on (${cardWaits})`);
  check(await page.eval(`document.querySelector('#filter-tier')?.selectedOptions[0]?.textContent.startsWith('1') === true`), 'the active filter shows its value');
  await axe('blocked board');
  await shoot('blocked-board-dark');

  // The same on the Blocked board: the focused card leaves, the focus goes to a card in its column, then to main.
  const ids = (n) => `actor: 'person', by: 'maintainer', at_ms: 18000000000${n}`;
  await open(`${connected}&view=blocked&layout=board`);
  await page.waitFor(live);
  await page.eval(`window.__push({ kind: 'imported', item: 'blk-43', source: 'github', title: 'Another card waiting on the history fix', upstream_id: 'GetFelix/felix-blocks#43', ${ids(10)} })`);
  await page.eval(`window.__push({ kind: 'accepted', item: 'blk-43', tier: 1, ${ids(11)} })`);
  await page.eval(`window.__push({ kind: 'linked', item: 'blk-43', to: 'gh-2204', ${ids(12)} })`);
  await page.waitFor(`!!document.querySelector('.card[data-id=blk-43]')`);
  const column = (id) => page.eval(`document.querySelector('.card[data-id=${id}]')?.closest('.column')?.getAttribute('aria-labelledby') ?? ''`);
  check((await column('blk-40')) === (await column('blk-41')) && (await column('blk-41')) === (await column('blk-43')), 'the blocked cards share a column');
  await page.eval(`document.querySelector('.card[data-id=blk-40]').focus()`);
  for (const item of ['gw-31', 'jira-300']) {
    await page.eval(`window.__push({ kind: 'closed', item: '${item}', why: 'merged', ${ids(20)} })`);
  }
  await page.waitFor(`!document.querySelector('.card[data-id=blk-40]')`);
  check(await focused('.card[data-id=blk-41]'), `an unblocked card hands the focus to the next card in its column (${await page.eval('document.activeElement?.dataset.id')})`);
  await page.eval(`window.__push({ kind: 'closed', item: 'gh-2204', why: 'merged', ${ids(30)} })`);
  await page.eval(`window.__push({ kind: 'shipped', item: 'blk-42', release: 'v1', ${ids(31)} })`);
  await page.waitFor(`!document.querySelector('.card')`);
  check((await focused('main')) && (await page.eval(`!!document.querySelector('.empty')`)), 'an emptied Blocked board leaves the focus on main with the empty state');

  // A live record that unblocks the focused row hands the focus to a neighbour, then to main.
  await open(`${connected}&view=blocked`);
  await page.waitFor(live);
  const blockedCount = () => page.eval(`document.querySelector('.nav a[data-view=blocked] .count')?.textContent ?? ''`);
  const onRowOrMain = () => page.eval(`document.activeElement?.matches('.row, main') ?? false`);
  check((await blockedCount()) === '2', 'the sidebar counts the blocked items');
  await page.eval(`document.querySelector('.row[data-id=blk-40]').focus()`);
  for (const item of ['gw-31', 'jira-300']) {
    await page.eval(`window.__push({ kind: 'closed', item: '${item}', why: 'merged', actor: 'person', by: 'maintainer', at_ms: 1800000000001 })`);
  }
  await page.waitFor(`!document.querySelector('.row[data-id=blk-40]')`);
  check((await page.eval(rowIds)) === 'blk-41' && (await blockedCount()) === '1', 'closing both blockers drops the row and the sidebar count');
  check(await focused('.row[data-id=blk-41]'), 'the focus moves to the neighbouring row');
  await page.eval(`window.__push({ kind: 'shipped', item: 'blk-42', release: 'v1', actor: 'person', by: 'maintainer', at_ms: 1800000000002 })`);
  await page.waitFor(`!document.querySelector('.row')`);
  check((await onRowOrMain()) && (await focused('main')), 'an emptied view leaves the focus on main, not the body');

  for (const theme of ['dark', 'light']) {
    await open(`${connected}&view=blocked&item=blk-41`, { theme });
    await page.waitFor(live);
    check((await page.eval(rowIds)) === 'blk-40 blk-41' && !(await page.eval(`document.querySelector('.panel').hidden`)), `${theme}: a link opens the Blocked view with the item`);
    await axe(`blocked link ${theme}`);
  }

  await open(`${connected}&item=gh-2219`);
  await page.waitFor(live);
  const flag = (id) => page.eval(`document.querySelector('.row[data-id=${id}] .row-flag:not([hidden])')?.textContent ?? ''`);
  check((await flag('gh-2219')) === '1 file overlap' && (await flag('gh-2215')) === '1 file overlap', 'both rows of an overlap carry a flag');
  check((await flag('gh-2204')) === '', 'a row without overlaps has no flag');
  const note = await page.eval(`document.querySelector('.panel .overlap')?.textContent ?? ''`);
  check(note.includes('gh-2215') && note.includes('core/src/segment/reader.rs') && note.includes('Suggested: gh-2219 waits on gh-2215.'), `the panel names the other item, the shared file and the suggested link (${note})`);
  await axe('overlap panel');
  await shoot('overlap-dark');
  check(await page.eval(`document.querySelector('.panel .overlap a')?.getAttribute('href')?.includes('item=gh-2215') === true`), 'the other item in a note is a link to it');
  await page.eval(`document.querySelector('.panel .overlap a').focus()`);
  await page.eval(`window.__push({ kind: 'context', item: 'gh-2204', entry: 'files', text: { text: 'core/src/segment/reader.rs' }, actor: 'person', by: 'maintainer', at_ms: 1800000000001 })`);
  await page.waitFor(`document.querySelector('.panel .overlap-notes')?.children.length === 2`);
  check((await flag('gh-2219')) === '2 file overlaps' && (await flag('gh-2204')) === '2 file overlaps', 'a live files entry adds a note and updates the flags');
  check(await page.eval(`document.activeElement?.dataset.focus === 'other:gh-2215'`), 'a rebuild of the panel leaves focus on the same link');
  await open(`${connected}&layout=board`);
  await page.waitFor(live);
  const cardFlag = (id) => page.eval(`document.querySelector('.card[data-id=${id}] .row-flag:not([hidden])')?.textContent ?? ''`);
  check((await cardFlag('gh-2219')) === '1 file overlap' && (await cardFlag('gh-2204')) === '', 'board cards carry the same overlap flag');

  // The story: a cited step is a record the reference lands on, and recorded text (a `"` or `]` in a
  // command) cannot break the panel.
  await open(`${connected}&item=sv-1`);
  await page.waitFor(live);
  const at = () => page.eval('window.__ws.liveAt');
  const rec = (r) => page.eval(`window.__push({ actor: 'agent', by: 'agent-1', at_ms: Date.now(), item: 'sv-1', attempt: 1, ...${JSON.stringify(r)} })`);
  await page.eval(`window.__push({ kind: 'imported', item: 'sv-1', source: 'github', title: 'Story of a fix', upstream_id: 'GetFelix/felix#9001', actor: 'person', by: 'maintainer', at_ms: Date.now() })`);
  await page.eval(`window.__push({ kind: 'accepted', item: 'sv-1', tier: 1, actor: 'person', by: 'maintainer', at_ms: Date.now() })`);
  await rec({ kind: 'claimed', deadline_ms: Date.now() + 3_600_000 });
  const stepAt = await at();
  await rec({ kind: 'step', command: 'grep "a]b" -r core/', exit_code: 1, output: { text: 'nothing' } });
  const decisionAt = await at();
  await rec({ kind: 'decision', phase: 'fix', so_far: 'guarding the read', question: 'how', chosen: 'fill before read', why: 'the tests pass', commit: 'c1', evidence: [{ stream: 'work.events', offset: stepAt }] });
  await page.waitFor(`!!document.querySelector('.panel .story .story-step')`);
  check(await page.eval(`document.querySelector('.panel .story .story-step')?.dataset.at === '${stepAt}'`), 'a step a decision cites is a record in the story');
  await page.eval(`document.querySelector('.story-evidence .story-ref').click()`);
  check(await focused(`.story-step[data-at="${stepAt}"]`), 'a step citation moves the focus to the step');
  await page.eval(`document.querySelector('.panel').focus()`);
  await page.eval(`[...document.querySelectorAll('.story-flag[data-rule=cited_step_failed] .story-ref')].find((b) => b.textContent.startsWith('offset')).click()`);
  check(await focused(`.story-step[data-at="${stepAt}"]`), 'the offset in a failed-step flag moves the focus to the step');
  await page.eval(`document.querySelector('.story-evidence .story-ref').focus()`);
  await rec({ kind: 'edit', file: 'core/src/cache.rs', hunk: { text: '@@ -1 +1 @@' }, decision: decisionAt });
  await page.waitFor(`!!document.querySelector('.story-edit')`);
  check(await page.eval(`document.activeElement?.dataset.focus?.startsWith('ref:') === true && !!document.querySelector('.panel .story')`), 'a rebuild with a quote in a recorded command keeps the panel and the focus');
  await axe('story panel');

  // Item detail: the Now line, the live timeline and the attempts. Times are relative and live, and
  // a fold a person opened stays open when a record redraws the panel.
  const text = (sel) => page.eval(`document.querySelector(${JSON.stringify(sel)})?.textContent ?? ''`);
  check(/^agent-1 is working on this, attempt 1, last tracker write /.test(await text('.panel .now-text')), `the panel says who works on the item (${await text('.panel .now-text')})`);
  const newest = await text('.panel .tl-entry:first-child .tl-head strong');
  check(newest === 'Edited core/src/cache.rs', `the timeline lists the newest record first (saw "${newest}")`);
  check(await page.eval(`!!document.querySelector('.panel .tl-entry time[datetime]')`), 'each timeline entry has a machine-readable time');
  await shoot('panel-now');
  await page.eval(`document.querySelector('.panel .tl-output summary').click()`);
  await page.eval(`document.querySelector('.panel .tl-output summary').focus()`);
  await rec({ kind: 'progress', note: { text: 'moved the fill before the read' } });
  await page.waitFor(`document.querySelector('.panel .tl-entry:first-child .tl-head strong')?.textContent === 'Progress note'`);
  check(await page.eval(`document.querySelector('.panel .tl-output')?.open === true`), 'a live record keeps an opened output open');
  check(await page.eval(`document.activeElement?.dataset.focus?.startsWith('out:') === true`), 'a live record keeps the focus on the output toggle');
  await shoot('panel-timeline');
  await axe('panel timeline');
  // From format 8 a report carries usage and the fold prices it; a reported cost is refused. A record
  // that needs format 8 must say so with `v`, or the fold refuses it as Format.
  await rec({ v: 8, kind: 'done', usage: [{ unit: 'tokens', model: 'claude-opus-5-5', input: 10_000 }] });
  await page.waitFor(`document.querySelector('.panel .attempt')?.textContent.includes('Finished')`);
  check((await text('.panel .attempt')).includes('cost $0.15'), `an attempt shows what it cost (${await text('.panel .attempt')})`);
  check((await text('.panel .attempt')).includes('moved the fill before the read'), `an attempt shows the summary it handed off (saw "${await text('.panel .attempt')}")`);
  check(/^Finished, in review/.test(await text('.panel .now-text')), `the Now line follows the item once the attempt finishes (saw "${await text('.panel .now-text')}")`);
  await page.eval(`document.querySelector('.panel .attempt [data-focus="replay:1"]').click()`);
  check(await focused('.story-decision[data-attempt="1"]'), 'the replay link moves the focus to the attempt\'s first decision');
  await shoot('panel-history');
  await axe('panel history');

  // A fresh page: after a blur, Chrome starts Tab from where focus was, not the top.
  await open(connected);
  await page.waitFor(live);
  await press(page, 'Tab');
  check(await focused('.skip'), 'the first Tab reaches the skip link');

  // A link that names a gateway but carries no token must not move the saved token to it.
  await open(connected);
  await page.waitFor(live);
  check((await status()).includes('127.0.0.1:9'), `the status names the gateway host (saw "${await status()}")`);
  await page.goto(`${server.origin}/index.html?gateway=wss://evil.example/ws&room=kbl`);
  await page.waitFor(live);
  const urls = await page.eval(`JSON.stringify(window.__urls)`);
  console.log(`gateway-only link opened sockets: ${urls}`);
  check(!urls.includes('evil.example'), 'a link with a gateway and no token keeps the saved gateway');
  check(urls.includes('127.0.0.1:9'), 'the saved gateway is the one used');
  await open('room=kbl&token=t&gateway=ws://evil.example/ws');
  await page.waitFor(`document.querySelector('.status')?.textContent.includes('not allowed')`);
  check(await page.eval(`!(window.__urls ?? []).length`), 'a gateway address that is not allowed opens no socket');

  await open('');
  check(await page.eval(`document.querySelector('.empty h2')?.textContent === 'Connect to a gateway'`), 'without a token the page says how to connect');
  await axe('setup');
  await shoot('setup-dark');

  await open(connected, { mode: 'loading' });
  check(await page.eval(`document.querySelector('.list').hasAttribute('aria-busy')`), 'the first read shows placeholder rows');
  await page.waitFor(`document.querySelector('.status')?.textContent.includes('Reading history')`);
  check(true, 'the status says it is reading history');
  await shoot('loading-dark');
  await page.eval(`[...document.querySelectorAll('.sidebar-foot button')].find((b) => b.textContent === 'Spend').click()`);
  check(await page.eval(`document.querySelector('dialog.spend').open && /Still reading/.test(document.querySelector('dialog.spend [role=status]')?.textContent ?? '')`), 'Spend before the history is read says it is still reading, not an empty total');
  await press(page, 'Escape');

  await open(connected, { mode: 'forbidden' });
  await page.waitFor(`document.querySelector('.status')?.dataset.tone === 'error'`);
  check(await page.eval(`!!document.querySelector('[role=alert] button') && document.querySelector('[role=alert]').textContent.includes('sign-in link')`), 'a rejected token stops with a reason, the sign-in hint and a Reload button');
  check(await page.eval(`(() => { const p = [...document.querySelectorAll('[role=alert] p')]; return p[0].textContent === 'Your session ended.' && !/signed_out/.test(p[0].textContent) && p.some((x) => x.dataset.stopDetail !== undefined && x.textContent.startsWith('signed_out')) && !document.querySelector('.status').textContent.includes('signed_out'); })()`), 'a rejected token says the session ended and keeps the raw code in a details line');
  await axe('stopped');
  await shoot('error-dark');

  await open(connected, { mode: 'trimmed' });
  await page.waitFor(`document.querySelector('.status')?.dataset.tone === 'error'`);
  check(await page.eval(`!document.querySelector('[role=alert] button') && !document.querySelector('[role=alert]').textContent.includes('sign-in')`), 'a stop that is not about the token gives no sign-in advice');

  await open(connected, { mode: 'down' });
  await page.waitFor(`document.querySelector('.status')?.textContent.includes('Retrying')`);
  check(await page.eval(`document.querySelector('.empty h2')?.textContent === 'Cannot reach the gateway'`), 'a gateway that is down at open says nothing has been read, not that there is no work');
  await axe('unreachable');
  await shoot('unreachable-dark');

  // The same sub-task rows in the list.
  await open(listed);
  await page.waitFor(live);
  await page.eval(`document.querySelector('[data-chip=gh-2300]').click(); true`);
  await page.waitFor(`!document.querySelector('#children-gh-2300').hidden`);
  check(await page.eval(`(() => { const l = [...document.querySelectorAll('#children-gh-2300 .child-link')]; return l.length > 0 && l.every((a) => { const st = a.querySelector('.child-state'); return st.getClientRects().length === 1 && st.getBoundingClientRect().height < 30 && a.getBoundingClientRect().height < 60; }); })()`), 'in the list, an expanded sub-task is one line with its state chip on one line');
  await shoot('children-list-expanded-dark');
  // The item panel with a linked pull request and child work.
  await page.eval(`document.querySelector('.row[data-id=gh-2300]').click(); true`);
  await page.waitFor(`document.querySelector('.panel-ref')?.textContent === 'felix#2300'`);
  check(await page.eval(`document.querySelector('.panel-head .row-id').textContent === 'gh-2300'`), 'the panel header leads with the upstream reference and keeps the item id beside it');
  check(await page.eval(`(() => { const a = document.querySelector('.linked-work a[data-focus=pr-link]'); return !!a && !/#https?:/.test(a.textContent) && a.textContent.startsWith('PR #2300'); })()`), 'the pull request reads PR #N and links out');
  check(await page.eval(`(() => { const a = document.querySelector('.linked-work .child-link'); return !!a && a.querySelector('.child-state').getClientRects().length === 1 && a.getBoundingClientRect().height < 60 && !a.textContent.includes('Review the cache fix'); })()`), 'the panel lists child work as a compact row, without the parent title repeated');
  check(await page.eval(`![...document.querySelectorAll('.panel dd')].some((d) => /triage:/i.test(d.textContent))`), 'the stage does not lead with triage while a pull request is linked');
  await shoot('panel-linked-dark');
  clean();

  // Board with the item panel open: the columns keep their width and the board scrolls under the panel.
  await open(`${connected}&layout=board`);
  await page.waitFor(live);
  await page.waitFor(`!!document.querySelector('.board .column')`);
  check(await page.eval(`getComputedStyle(document.querySelector('.save-view')).borderTopWidth !== '0px' && getComputedStyle(document.querySelector('.filter-toggle')).display === 'none'`), 'Save view is a bordered button on a desktop and the Filters button is a phone-only control');
  await page.eval(`document.querySelector('.board .card').click(); true`);
  await page.waitFor(`!document.querySelector('.panel').hidden`);
  check(await page.eval(`(() => { const b = document.querySelector('.board'); const cols = [...b.querySelectorAll('.column')]; return b.clientWidth > 1000 && cols.every((c) => c.getBoundingClientRect().width >= 230) && b.scrollWidth > b.clientWidth - 1; })()`), 'with the item panel open, board columns keep their width and the board spans the page');
  await page.eval(`document.querySelector('.board').scrollLeft = 9999; true`);
  check(await page.eval(`(() => { const last = [...document.querySelectorAll('.board .column')].at(-1).getBoundingClientRect(); return last.right <= document.querySelector('.panel').getBoundingClientRect().left + 1; })()`), 'the last column scrolls clear of the open panel');
  await shoot('board-panel-dark');
  clean();

  await open(listed, { width: 390, height: 844 });
  await page.waitFor(live);
  const phoneFilters = await page.eval(`JSON.stringify((() => { const t = document.querySelector('.filter-toggle'); return { toggle: getComputedStyle(t).display, expanded: t.getAttribute('aria-expanded'), filters: getComputedStyle(document.querySelector('.filters')).display, save: document.querySelector('.save-view').getClientRects().length, rowTop: Math.round(document.querySelector('.row').getBoundingClientRect().top) }; })())`);
  const pf = JSON.parse(phoneFilters);
  check(pf.toggle !== 'none' && pf.expanded === 'false' && pf.filters === 'none' && pf.save === 0 && pf.rowTop < 330, `on a phone the filters fold behind one button and the list starts near the top (${phoneFilters})`);
  await page.eval(`document.querySelector('.filter-toggle').click(); true`);
  check(await page.eval(`document.querySelector('.filter-toggle').getAttribute('aria-expanded') === 'true' && getComputedStyle(document.querySelector('.filters')).display !== 'none' && document.querySelector('.save-view').getClientRects().length > 0`), 'the Filters button opens the selects and Save view');
  await page.eval(`document.querySelector('.filter-toggle').click(); true`);
  await axe('phone');
  check(await page.eval(`[...document.querySelectorAll('.row-title')].every((t) => t.clientWidth >= 150 && t.scrollWidth <= t.clientWidth + 1 || t.getClientRects().length === 0 || t.clientHeight > 20)`), 'on a phone, a row keeps room for its title (its details go under it)');
  await shoot('phone-dark');
  await press(page, 'End');
  await press(page, 'Enter');
  const panelState = `JSON.stringify((() => { const a = document.activeElement; const r = document.querySelector('.panel').getBoundingClientRect(); return { panel: !!a?.matches('.panel'), active: a ? a.tagName + '.' + a.className : null, top: Math.round(r.top), height: Math.round(r.height), inner: innerHeight, scrollY: Math.round(scrollY) }; })())`;
  const phoneNow = JSON.parse(await page.eval(panelState));
  await new Promise((ok) => setTimeout(ok, 300));
  const phoneLater = JSON.parse(await page.eval(panelState));
  check(
    phoneNow.panel && phoneNow.top >= 0 && phoneNow.top < phoneNow.inner,
    `on a phone, opening an item moves focus to the panel and scrolls it into view (${JSON.stringify({ now: phoneNow, later: phoneLater })})`,
  );
  await press(page, 'Escape');
  check(await page.eval(`getComputedStyle(document.querySelector('.menu-button')).display !== 'none' && getComputedStyle(document.querySelector('#sidebar')).display === 'none'`), 'on a phone the sidebar is behind a Menu button');
  await page.eval(`document.querySelector('.menu-button').focus(); true`);
  await press(page, 'Enter');
  check(await page.eval(`document.querySelector('.menu-button').getAttribute('aria-expanded') === 'true' && document.querySelector('#sidebar').contains(document.activeElement)`), 'Menu opens the sidebar and moves focus into it');
  check(await page.eval(`[...document.querySelectorAll('#sidebar button')].some((b) => b.textContent.startsWith('Shortcuts'))`), 'Shortcuts and Commands are reachable on a phone (WCAG 3.2.6)');
  check(await page.eval(`document.querySelector('.shell > .main').inert && getComputedStyle(document.querySelector('.drawer-backdrop')).display === 'block'`), 'the open drawer has a backdrop and the page behind it is inert');
  await press(page, 'Tab', 8);
  check(await page.eval(`document.querySelector('#sidebar').contains(document.activeElement)`), 'Shift+Tab from the first stop wraps inside the drawer');
  await press(page, 'Tab');
  check(await page.eval(`document.querySelector('#sidebar').contains(document.activeElement)`), 'Tab from the last stop wraps inside the drawer');
  await axe('phone menu');
  await shoot('phone-menu-dark', true);
  await press(page, 'Escape');
  check(await focused('.menu-button') && (await page.eval(`document.querySelector('.menu-button').getAttribute('aria-expanded') === 'false' && !document.querySelector('.shell > .main').inert`)), 'Esc closes the menu, gives focus back to the button, and the page is live again');
  await open(connected, { width: 390, height: 844, storage: { 'kbl.dashboard.views': '[{"name":"Tier 2","search":"tier=2"}]' } });
  await page.waitFor(live);
  await page.eval(`document.querySelector('.menu-button').click(); true`);
  await page.eval(`document.querySelector('.saved-row button').focus(); true`);
  await press(page, 'Enter');
  check(await page.eval(`document.querySelector('.view-dialog').open && document.querySelector('.menu-button').getAttribute('aria-expanded') === 'false'`), 'on a phone, Edit closes the drawer before its dialog opens');
  await press(page, 'Escape');
  check(await focused('.menu-button'), 'cancelling the dialog returns focus to Menu');

  // Writes: the inbox, sign-in, answer, tier with undo, pending, a refusal, bulk accept and close.
  await open(`${connected}&view=inbox`);
  await page.waitFor(live);
  check((await page.eval(`[...document.querySelectorAll('.row')].map((r) => r.dataset.id).join(',')`)) === 'gh-2204', 'the Needs you inbox lists only the items waiting on a person');
  check(await page.eval(`document.querySelector('.row .row-waits').textContent === 'An agent asked a question'`), 'an inbox row says why it needs you');
  check(await page.eval(`document.querySelector('.nav a[data-view=inbox]').textContent.includes('1')`), 'the sidebar counts what needs you');
  await axe('inbox');
  await shoot('inbox-dark');
  await page.eval(`document.querySelector('.row[data-id=gh-2204]').click(); true`);
  check(await page.eval(`document.querySelector('.actions [data-focus=sign-in]') !== null`), 'signed out, the panel offers Sign in instead of actions');
  await axe('actions signed out');
  await page.eval(`document.querySelector('.actions [data-focus=sign-in]').click(); true`);
  check(await focused('#tracker-token'), 'Sign in asks for the person token, with focus in the field');
  await page.eval(`document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
  check(await page.eval(`document.querySelector('#tracker-token-error').textContent === 'Paste your person token.' && document.querySelector('#tracker-token').getAttribute('aria-invalid') === 'true'`), 'an empty token is named next to the field');
  await page.eval(`document.querySelector('#tracker-token').value = 'wrong'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
  await page.waitFor(`document.querySelector('#tracker-token-error').textContent.includes('does not know')`);
  check(true, 'a token the tracker refuses shows the tracker’s reason');
  await axe('sign in error');
  await shoot('sign-in-dark');
  await page.eval(`document.querySelector('#tracker-token').value = 'person-token'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
  await page.waitFor(`!document.querySelector('.sign-in-dialog').open`);
  // Changing a price in effect: Save waits for the confirm, and a price changed underneath asks again.
  const row = `document.querySelector('dialog.prices button[data-price-row="claude-opus-5-5|input"]')`;
  const saveOff = `document.querySelector('dialog.prices form.price-edit .button:not(.ghost)').disabled`;
  const typePrice = (v) => page.eval(`(() => { const i = document.querySelector('#price-input'); i.value = ${JSON.stringify(v)}; i.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`);
  await page.eval(`[...document.querySelectorAll('.sidebar-foot button')].find((b) => b.textContent === 'Spend').click(); [...document.querySelectorAll('dialog.spend button')].find((b) => b.textContent === 'Models and prices').click(); ${row}.click(); true`);
  check(await focused('#price-input'), 'Change moves focus into the price field');
  await typePrice('20');
  check(await page.eval(saveOff), 'Save stays disabled until the confirm is ticked');
  await page.eval(`document.querySelector('#price-confirm').click(); true`);
  check(!(await page.eval(saveOff)), 'ticking the confirm enables Save');
  await page.eval(`document.querySelector('#price-confirm').click(); true`);
  check(await page.eval(saveOff), 'unticking the confirm disables Save again');
  await page.eval(`document.querySelector('#price-confirm').click(); window.__push({ v: 8, actor: 'person', by: 'maintainer', at_ms: Date.now(), kind: 'price_set', model: 'claude-opus-5-5', unit: 'input', price_micros: 17_000_000 }); true`);
  await new Promise((ok) => setTimeout(ok, 300));
  const calls = await page.eval(`window.__tracker.calls.length`);
  await page.eval(`document.querySelector('dialog.prices form.price-edit .button:not(.ghost)').click(); true`);
  check((await page.eval(`window.__tracker.calls.length`)) === calls, 'a price changed underneath is not posted on the old confirm');
  check(await page.eval(`!document.querySelector('#price-confirm').checked && ${saveOff} && document.querySelector('dialog.prices form.price-edit [role=status]').textContent.includes('$17.00')`), 'it shows the new old-to-new change and asks for the confirm again');
  await page.eval(`document.querySelector('#price-confirm').click(); document.querySelector('dialog.prices form.price-edit .button:not(.ghost)').click(); true`);
  await page.waitFor(`window.__tracker.calls.at(-1).url === '/v1/work/prices'`);
  check(await page.eval(`window.__tracker.calls.at(-1).body.price_micros === 20_000_000`), 'the confirmed change is posted');
  await new Promise((ok) => setTimeout(ok, 300));
  check(await page.eval(`document.querySelector('dialog.prices [role=status]:last-child')?.textContent.startsWith('Price set for claude-opus-5-5')`), 'the saved message stays on the page after the redraw');
  check(await page.eval(`document.activeElement === ${row}`), 'after Save focus returns to the row’s Change button');
  await page.eval(`${row}.click(); true`);
  await page.eval(`[...document.querySelectorAll('dialog.prices form.price-edit .button.ghost')].find((b) => b.textContent === 'Cancel').click(); true`);
  check(await page.eval(`document.activeElement === ${row}`), 'Cancel returns focus to the row’s Change button');
  await press(page, 'Escape');
  check(await page.eval(`!!document.querySelector('.actions form.answer') && document.querySelector('.answer .question').textContent === 'Which client saw it?'`), 'signed in, a question shows its recorded text and an answer form');
  check(await page.eval(`[...document.querySelectorAll('.answer .choice')].map((c) => c.textContent).join('|') === 'Rust client (the agent’s default)|Python client'`), 'the options come from the question, with its default named');
  await page.eval(`document.querySelector('.answer').requestSubmit(); true`);
  check(await page.eval(`document.querySelector('#answer-error').textContent === 'Pick an option, or write an answer.'`) && (await focused('#answer-text')), 'an empty answer is named next to the field and the focus goes there');
  await page.eval(`document.querySelector('#answer-text').value = 'half typed'; true`);
  await page.eval(`window.__push({ actor: 'person', by: 'maintainer', at_ms: 1, kind: 'context', item: 'gh-2204', entry: 'notes', text: { text: 'a live note' } }); true`);
  await new Promise((ok) => setTimeout(ok, 300));
  check((await focused('#answer-text')) && (await page.eval(`document.querySelector('#answer-text').value === 'half typed'`)), 'a live record keeps a half-typed answer and the focus in it');
  await axe('answer form');
  await shoot('answer-dark');
  const sent = await page.eval(`window.__tracker.calls.length`);
  await page.eval(`document.querySelector('.answer input[value="Python client"]').click(); document.querySelector('.answer').requestSubmit(); true`);
  check((await page.eval(`document.querySelector('#answer-error').textContent.includes('not both')`)) && (await page.eval(`window.__tracker.calls.length`)) === sent, 'an option and text together are named before sending, since the tracker takes one');
  await page.eval(`document.querySelector('#answer-text').value = ''; document.querySelector('.answer').requestSubmit(); true`);
  await page.waitFor(`document.querySelector('.activity-text').textContent === 'Answered gh-2204.'`);
  const answered = await page.eval(`JSON.stringify(window.__tracker.calls.at(-1))`);
  check(answered.includes('"url":"/v1/work/questions/answer"') && answered.includes('"auth":"Bearer person-token"') && answered.includes('"chosen":"Python client"'), `the answer goes to the person route with the viewer’s token (${answered})`);
  await page.waitFor(`document.querySelectorAll('.row').length === 0`);
  check(await page.eval(`document.querySelector('.empty h2')?.textContent === 'Nothing needs you'`), 'answered, the item leaves the inbox and the inbox says it is empty');
  await shoot('empty-inbox-dark');

  await page.eval(`document.querySelector('.nav a[data-view=all]').click(); document.querySelector('.row[data-id=gh-2219]').click(); true`);
  const tierOf = `[...document.querySelectorAll('.panel dt')].find((d) => d.textContent === 'Tier')?.nextElementSibling.textContent`;
  await page.eval(`document.querySelector('#panel-tier').value = '3'; document.querySelector('[data-focus=set-tier]').focus(); document.querySelector('[data-focus=set-tier]').click(); true`);
  await page.waitFor(`document.querySelector('.activity-text').textContent === 'Set the tier of gh-2219.'`);
  // The tracker answers before the record comes back on the log, so wait for the fold to show it.
  await page.waitFor(`${tierOf} === '3'`);
  check((await page.eval(tierOf)) === '3' && (await page.eval(`!document.querySelector('.activity button').hidden`)), 'a tier change is written, shown, and offers Undo');
  await axe('tier set');
  await press(page, 'z', MOD);
  await page.waitFor(`document.querySelector('.activity-text').textContent === 'Undid the tier change on gh-2219.'`);
  await page.waitFor(`${tierOf} === '1'`);
  check((await page.eval(tierOf)) === '1' && (await page.eval(`JSON.stringify(window.__tracker.calls.at(-1).body) === '{"item":"gh-2219","tier":1}'`)), `${MOD_NAME}+Z undoes it with a new tier_changed record setting the old tier back`);
  await shoot('undo-dark');
  await page.eval(`document.querySelector('.row[data-id=gh-2210]').click(); true`);
  await page.waitFor(`document.querySelector('.panel .row-id')?.textContent === 'gh-2210'`);
  await shoot('panel-in-review-dark');
  await page.eval(`document.querySelector('.row[data-id=gh-2219]').click(); true`);
  await page.waitFor(`document.querySelector('.panel .row-id')?.textContent === 'gh-2219'`);
  await page.eval(`window.__tracker.delay = 800; document.querySelector('#panel-tier').value = '0'; document.querySelector('[data-focus=set-tier]').focus(); document.querySelector('[data-focus=set-tier]').click(); true`);
  await new Promise((ok) => setTimeout(ok, 150));
  check(await page.eval(`document.querySelector('.actions').hasAttribute('aria-busy') && document.querySelector('.write-status').textContent === 'Setting the tier…' && document.querySelector('.activity-text').textContent === 'Setting the tier of gh-2219…'`), 'a write in flight shows as pending in the panel and the activity line');
  check(await focused('[data-focus=set-tier]'), 'the pending button keeps the focus (aria-disabled, not disabled)');
  await axe('write pending');
  await shoot('pending-dark', true);
  await page.waitFor(`document.querySelector('.activity-text').textContent === 'Set the tier of gh-2219.'`);
  await page.eval(`window.__tracker.delay = 0; window.__tracker.refuse['gh-2221'] = { error: 'the fold refused the record: the item is closed', why: 'closed' }; document.querySelector('.row[data-id=gh-2221]').click(); true`);
  await page.eval(`document.querySelector('#panel-tier').value = '0'; document.querySelector('[data-focus=set-tier]').click(); true`);
  await page.waitFor(`document.querySelector('.activity').dataset.tone === 'error'`);
  check(await page.eval(`document.querySelector('.activity-text').textContent === 'gh-2221: refused, the fold refused the record: the item is closed (closed)' && document.querySelector('.write-status').textContent.includes('the item is closed (closed)')`), 'a refused write shows the tracker’s reason in the activity line and the panel');
  await axe('write refused');
  await shoot('refused-dark');

  await press(page, 'Escape');
  await page.eval(`document.querySelector('.row[data-id=ado-4377]').focus(); true`);
  await press(page, 'x');
  await page.eval(`document.querySelector('.row[data-id=ado-4380]').focus(); true`);
  await press(page, 'x');
  check(await page.eval(`document.querySelector('.bulk-count').textContent === '2 selected' && document.querySelectorAll('.mark:checked').length === 2`), 'X marks the focused row, and the bulk bar counts the marks');
  check(await page.eval(`[...document.querySelectorAll('.bulk button')].filter((b) => !b.hidden).map((b) => b.textContent).join('|') === 'Set tier|Accept 2…|Close 2…|Clear selection'`), 'the bulk bar offers only what the marked items allow');
  await axe('bulk');
  await shoot('bulk-dark');
  await page.eval(`[...document.querySelectorAll('.bulk button')].find((b) => b.textContent.startsWith('Accept')).click(); true`);
  check(await page.eval(`document.querySelector('.confirm-dialog').open && document.querySelector('#confirm-title').textContent === 'Accept 2 items?' && document.querySelector('#confirm-undo').textContent.startsWith('This cannot be undone.')`), 'accepting asks to confirm, lists what it covers, and says it cannot be undone');
  check(await focused('#confirm-tier'), 'the confirm dialog opens on its tier field');
  await axe('confirm');
  await shoot('confirm-dark');
  const before = await page.eval(`window.__tracker.calls.length`);
  await press(page, 'Escape');
  check((await page.eval(`window.__tracker.calls.length`)) === before, 'cancelling sends nothing');
  await page.eval(`[...document.querySelectorAll('.bulk button')].find((b) => b.textContent.startsWith('Accept')).click(); document.querySelector('.confirm-dialog form').requestSubmit(); true`);
  await page.waitFor(`document.querySelector('.activity-text').textContent === 'Accepted 2 items.'`);
  check(await page.eval(`['ado-4377', 'ado-4380'].every((id) => document.querySelector('#group-ready').closest('section').querySelector('[data-id=' + id + ']'))`), 'bulk accept writes one record per item and both move to Ready');
  check(await page.eval(`document.querySelector('.activity button').hidden`), 'an accept offers no Undo, since no record takes it back');
  check(await page.eval(`window.__tracker.calls.slice(-2).every((c) => c.url.endsWith('/proposals/accept') && !('tier' in c.body))`), 'a bulk accept keeps each item’s own tier by default');
  check(await page.eval(`document.querySelector('.bulk').hidden && document.querySelectorAll('.mark:checked').length === 0`), 'the marks clear once their action is sent');
  await page.eval(`document.querySelector('.row[data-id=ado-4377]').focus(); true`);
  await press(page, 'x');
  check(await page.eval(`!document.querySelector('.bulk').hidden`), 'X marks again after a bulk action');
  await press(page, 'Escape');
  check(await page.eval(`document.querySelector('.bulk').hidden && document.querySelectorAll('.mark:checked').length === 0`), 'Esc clears the selection');
  await page.eval(`document.querySelector('.mark[data-mark=gh-2210]').click(); [...document.querySelectorAll('.bulk button')].find((b) => b.textContent.startsWith('Close')).click(); true`);
  check(await page.eval(`document.querySelector('#confirm-why') && document.querySelector('#confirm-undo').textContent.includes('children stay cancelled')`), 'closing asks why and says what cannot be undone');
  await page.eval(`document.querySelector('#confirm-why').value = 'completed'; document.querySelector('.confirm-dialog form').requestSubmit(); true`);
  await page.waitFor(`document.querySelector('.activity-text').textContent === 'Closed gh-2210.'`);
  await page.waitFor(`!!document.querySelector('#group-done')?.closest('section').querySelector('[data-id=gh-2210]')`);
  check(await page.eval(`!!document.querySelector('#group-done')?.closest('section').querySelector('[data-id=gh-2210]')`), 'a checkbox marks a row, and the close lands as completed');
  // A Triage item keeps triage's tier: the panel and the confirm start from it, and the accept sends the tier shown.
  const by = `actor: 'person', by: 'maintainer', at_ms: 1800000000500`;
  await page.eval(`window.__push({ kind: 'imported', item: 'tri-9', source: 'jira', upstream_id: 'FEL-9', title: 'Urgent triage', ${by} }); window.__push({ kind: 'triaged', item: 'tri-9', tier: 0, why: 'urgent', ${by} }); true`);
  await page.waitFor(`!!document.querySelector('.row[data-id=tri-9]')`);
  await page.eval(`document.querySelector('.row[data-id=tri-9]').click(); true`);
  await page.waitFor(`document.querySelector('.panel-head .row-id')?.textContent === 'tri-9' && !!document.querySelector('#panel-tier')`);
  check(await page.eval(`document.querySelector('#panel-tier').value === '0'`), 'the panel shows the tier triage proposed, not a default');
  await page.eval(`document.querySelector('.actions [data-focus=accept]').click(); true`);
  check(await page.eval(`document.querySelector('#confirm-tier').value === '0'`), 'accepting a Triage item starts from its proposed tier');
  await page.eval(`document.querySelector('.confirm-dialog form').requestSubmit(); true`);
  await page.waitFor(`document.querySelector('.activity-text').textContent === 'Accepted tri-9.'`);
  check(await page.eval(`window.__tracker.calls.at(-1).body.item === 'tri-9' && window.__tracker.calls.at(-1).body.tier === 0`), 'an accept left at the proposed tier sends that tier, the one the confirm showed');
  await page.waitFor(`${tierOf} === '0'`);
  check((await page.eval(tierOf)) === '0', 'the accepted item has the tier triage proposed');

  // An item with no tier shows none, and a first tier says it has no Undo.
  await page.eval(`window.__push({ kind: 'imported', item: 'tri-7', source: 'jira', upstream_id: 'FEL-7', title: 'No tier yet', ${by} }); true`);
  await page.waitFor(`!!document.querySelector('.row[data-id=tri-7]')`);
  await page.eval(`document.querySelector('.row[data-id=tri-7]').click(); true`);
  await page.waitFor(`document.querySelector('.panel-head .row-id')?.textContent === 'tri-7' && !!document.querySelector('#panel-tier')`);
  check(await page.eval(`document.querySelector('#panel-tier').value === '' && document.querySelector('#panel-tier').selectedOptions[0].textContent === 'No tier recorded'`), 'an item with no recorded tier shows none in the panel');
  await page.eval(`document.querySelector('#panel-tier').value = '1'; document.querySelector('[data-focus=set-tier]').click(); true`);
  await page.waitFor(`document.querySelector('.activity-text').textContent.startsWith('Set the tier of tri-7.')`);
  check(await page.eval(`document.querySelector('.activity-text').textContent === 'Set the tier of tri-7. No undo for tri-7: it had no tier before, and no record removes a tier.' && document.querySelector('.activity button').hidden`), 'a first tier says it has no Undo');

  // Redo from a decision: a button on the decision and a palette command open a confirm that names the
  // decision and the redos left; the note is written first and the redo names it; the new attempt shows its fork point.
  const agentRec = (r) => page.eval(`window.__push({ actor: 'agent', by: 'agent-1', at_ms: Date.now(), item: 'rd-1', attempt: 1, ...${JSON.stringify(r)} })`);
  await page.eval(`window.__push({ kind: 'imported', item: 'rd-1', source: 'github', upstream_id: 'GetFelix/KBL#9100', title: 'Redo me', ${by} }); window.__push({ kind: 'accepted', item: 'rd-1', tier: 1, ${by} }); true`);
  await agentRec({ kind: 'claimed', deadline_ms: Date.now() + 3_600_000 });
  await agentRec({ kind: 'decision', phase: 'fix', so_far: 'reading', question: 'how', chosen: 'guard the read', why: 'tests', commit: 'c1', evidence: [] });
  const redoDecision = await page.eval('window.__ws.liveAt - 1');
  await agentRec({ v: 8, kind: 'done', usage: [{ unit: 'tokens', model: 'claude-opus-5-5', input: 1000 }] });
  await page.waitFor(`!!document.querySelector('.row[data-id=rd-1]')`);
  await page.eval(`document.querySelector('.row[data-id=rd-1]').click(); true`);
  await page.waitFor(`!!document.querySelector('.panel .story-decision [data-focus="redo:${redoDecision}"]')`);
  const redoBtn = await page.eval(`document.querySelector('[data-focus="redo:${redoDecision}"]').getAttribute('aria-label')`);
  check(redoBtn === `Redo from decision ${redoDecision} on attempt 1`, `a decision offers Redo from here with an accessible name (saw "${redoBtn}")`);
  await page.eval(`document.querySelector('[data-focus="redo:${redoDecision}"]').click(); true`);
  const copy = await page.eval(`document.querySelector('.redo-dialog')?.textContent ?? ''`);
  console.log(`saw redo dialog: ${copy}`);
  check(copy.includes(`from decision ${redoDecision}`) && copy.includes('counts against the redos') && /\d left now/.test(copy), 'the redo confirm names the decision, the budget and what is left');
  check(await focused('#redo-note'), 'the redo confirm puts focus in the optional note');
  await axe('redo confirm');
  await shoot('redo-dialog-dark');
  await page.eval(`document.querySelector('#redo-note').value = 'use the lock instead'; document.querySelector('.redo-dialog form').requestSubmit(); true`);
  await page.waitFor(`document.querySelector('.activity-text').textContent.startsWith('Started a redo of rd-1')`);
  const redoCalls = await page.eval(`JSON.stringify(window.__tracker.calls.slice(-2).map((c) => [c.url, c.body]))`);
  console.log(`saw redo calls: ${redoCalls}`);
  check(await page.eval(`(() => { const [n, r] = window.__tracker.calls.slice(-2); return n.url === '/v1/work/note' && r.url === '/v1/work/redo' && r.body.note === window.__ws.liveAt - 2 && r.body.at === ${redoDecision} && r.body.from_attempt === 1; })()`), 'the note is written first and the redo names it, the decision and its attempt');
  await agentRec({ kind: 'claimed', deadline_ms: Date.now() + 3_600_000, attempt: 2 });
  await agentRec({ kind: 'decision', phase: 'fix', so_far: 'again', question: 'how', chosen: 'take the lock', why: 'redo note', commit: 'c2', evidence: [], attempt: 2 });
  await page.waitFor(`!!document.querySelector('.story-forks li')`);
  const fork = await page.eval(`document.querySelector('.story-forks li').textContent`);
  console.log(`saw fork line: ${fork}`);
  check(fork.startsWith(`Attempt 2 is a redo from decision ${redoDecision} on attempt 1.`), 'the new attempt is linked to its fork point in the panel');
  await page.eval(`document.querySelector('.story-forks .story-ref').click(); true`);
  await page.waitFor(`document.activeElement?.matches('.story-decision[data-at="${redoDecision}"]')`).catch(() => {});
  check(await focused(`.story-decision[data-at="${redoDecision}"]`), 'the fork link moves the focus to the decision it branched from');
  await press(page, 'r');
  const blocked = await page.eval(`document.querySelector('.redo-dialog')?.open ? document.querySelector('.redo-dialog').textContent : ''`);
  console.log(`saw redo while an agent holds the item: ${blocked}`);
  check(blocked.includes('Cannot redo rd-1 now') && blocked.includes('An agent holds the item'), 'R while an agent holds the item says why it cannot redo instead of sending');
  await page.eval(`document.querySelector('.redo-dialog').close(); true`);

  // Triage's own question: the form asks what triage could not settle.
  await page.eval(`window.__push({ kind: 'imported', item: 'tri-8', source: 'jira', upstream_id: 'FEL-8', title: 'Which repo', ${by} }); window.__push({ kind: 'triaged', item: 'tri-8', tier: 1, unclear: 'repo', why: 'which repo', ${by} }); true`);
  await page.waitFor(`!!document.querySelector('.row[data-id=tri-8]')`);
  await page.eval(`document.querySelector('.row[data-id=tri-8]').click(); true`);
  await page.waitFor(`document.querySelector('.panel-head .row-id')?.textContent === 'tri-8' && !!document.querySelector('.answer .question')`);
  check(await page.eval(`document.querySelector('.answer .question').textContent === 'Triage could not tell which repository the work belongs in. Which one is it?'`), 'an unclear item’s answer form says what triage could not settle');
  await axe('unclear answer');

  // Who is signed in, and Sign out.
  check(await page.eval(`document.querySelector('.account-who').textContent === 'Signed in as maintainer' && document.querySelector('.account-button').textContent === 'Sign out'`), 'the sidebar names who is signed in');
  await page.eval(`document.querySelector('.account-button').click(); true`);
  await page.waitFor(`!!document.querySelector('.actions [data-focus=sign-in]')`);
  check(await page.eval(`document.querySelector('.account-who').textContent === 'Viewing (read-only)' && document.querySelector('.account-button').textContent === 'Sign in to act'`), 'Sign out forgets the token and the panel asks to sign in');
  await axe('signed out by hand');
  await page.eval(`document.querySelector('.account-button').click(); true`);
  check(await focused('#tracker-token'), 'Sign in from the sidebar asks for the token');
  await page.eval(`document.querySelector('#tracker-token').value = 'person-token'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
  await page.waitFor(`!document.querySelector('.sign-in-dialog').open && document.querySelector('.account-button').textContent === 'Sign out'`);
  // Workers: a supervisor and its workers as a group, each worker's hold, a finished worker, and stop for one or all.
  {
    const w = (r) => page.eval(`window.__push(${JSON.stringify({ v: 24, actor: 'agent', at_ms: Date.now(), ...r })}); true`);
    const hash = (c) => c.repeat(64);
    await page.eval(`window.__push({ v: 26, kind: 'format_raised', to: 26, actor: 'person', by: 'maintainer', at_ms: Date.now() }); window.__push({ kind: 'imported', item: 'wk-1', source: 'github', title: 'Held by a worker', upstream_id: 'GetFelix/felix#7001', actor: 'tracker', by: 'ingest', at_ms: Date.now() }); window.__push({ kind: 'accepted', item: 'wk-1', tier: 1, actor: 'person', by: 'maintainer', at_ms: Date.now() }); true`);
    for (const [n, c, extra] of [['sup-a', 'a', { vendor: 'anthropic', model: 'sonnet' }], ['sup-b', 'b', { vendor: 'example', profile: 'cloud' }], ['sup-c', 'c', {}], ['sup-d', 'd', {}]]) {
      await w({ by: 'sup', kind: 'worker_started', worker: n, token_sha256: hash(c), supervisor_token_sha256: hash('f'), ...extra });
    }
    await w({ by: 'sup-a', sup: 'sup', kind: 'claimed', item: 'wk-1', attempt: 1, deadline_ms: Date.now() + 3_600_000 });
    await w({ by: 'sup-c', sup: 'sup', kind: 'worker_finished' });
    // The supervisor last vouched for sup-a a moment ago and for sup-b ten minutes ago; a hosted worker has no heartbeat.
    await w({ v: 26, by: 'sup', kind: 'worker_alive', workers: ['sup-a'] });
    await w({ v: 26, by: 'sup', kind: 'worker_alive', workers: ['sup-b'], at_ms: Date.now() - 10 * 60_000 });
    await page.eval(`window.__push({ v: 24, kind: 'worker_stopped', worker: 'sup-d', actor: 'person', by: 'maintainer', at_ms: Date.now() }); true`);
    await page.eval(`window.__pools = { supervisors: [{ supervisor: 'sup', project: { source: 'github', repo: 'GetFelix/felix' }, online: true, seen_ms: Date.now(), live: 2, target: 2, paused: null, busy: 1, request: null }, { supervisor: 'old', project: { source: 'github', repo: 'GetFelix/felix' }, online: false, seen_ms: null, live: 0, target: null, paused: null, busy: 0, request: null }] }; true`);
    await page.eval(`[...document.querySelectorAll('.sidebar-foot button')].find((b) => b.textContent === 'Workers').click(); true`);
    await page.waitFor(`!!document.querySelector('dialog.workers section[data-supervisor=sup] tr[data-worker=sup-d]')`);
    // Start agents: each supervisor's state from the tracker, and a request that names only a supervisor and a count.
    await page.waitFor(`!!document.querySelector('dialog.workers [data-pool=sup] [data-pool-label]')`);
    const poolLabels = await page.eval(`[...document.querySelectorAll('dialog.workers [data-pool]')].map((r) => r.dataset.pool + ':' + r.querySelector('[data-pool-label]').textContent).join('|')`);
    check(poolLabels === 'sup:Running (2/2 live, 1 busy)|old:Supervisor offline', `start agents: a running pool shows its counts and an absent supervisor reads offline (${poolLabels})`);
    await page.eval(`(() => { const i = document.querySelector('dialog.workers [data-pool-count=sup]'); i.value = '3'; i.dispatchEvent(new Event('input')); document.querySelector('dialog.workers [data-pool-start=sup]').click(); return true; })()`);
    await page.waitFor(`document.querySelector('dialog.workers [data-pool=sup] [data-pool-label]')?.textContent === 'Requested'`);
    const asked = await page.eval(`JSON.stringify(window.__tracker.calls.filter((c) => c.url === '/v1/work/pools/request').at(-1))`);
    check(/^\{"url":"\/v1\/work\/pools\/request","auth":"Bearer person-token","body":\{"request":"pool-[a-z0-9]+-[a-z0-9]{8}","supervisor":"sup","count":3\}\}$/.test(asked), `start agents: Start records a request for the supervisor and the count, nothing else (${asked})`);
    await axe('workers-pools');
    const rows = await page.eval(`[...document.querySelectorAll('dialog.workers tr[data-worker]')].map((r) => r.dataset.worker + ':' + r.dataset.state).join(' ')`);
    check(rows === 'sup-a:working sup-b:idle sup-c:finished sup-d:stopped', `workers: one group, live workers first, finished and stopped kept (${rows})`);
    check(await page.eval(`(() => { const b = (n) => document.querySelector('dialog.workers tr[data-worker=' + n + '] [data-beat]'); return b('sup-a')?.dataset.beat === 'running' && b('sup-a').textContent === 'process running' && b('sup-b')?.dataset.beat === 'silent' && /^no heartbeat for 1\\d min$/.test(b('sup-b').textContent) && !b('sup-c') && !b('sup-d'); })()`), 'workers: a recent heartbeat reads as running, an old one as silent, and a worker with none says nothing');
    check(await page.eval(`document.querySelector('dialog.workers tr[data-worker=sup-a] a[data-item=wk-1]')?.textContent === 'wk-1 Held by a worker'`), 'workers: a working worker names the item it holds');
    check(await page.eval(`document.querySelector('dialog.workers tr[data-worker=sup-a]').textContent.includes('anthropic · sonnet') && document.querySelector('dialog.workers tr[data-worker=sup-c]').textContent.includes('finished')`), 'workers: the recorded launch fields and the finish show');
    check(await page.eval(`(() => { const t = (n) => document.querySelector('dialog.workers tr[data-worker=' + n + ']').textContent; return !/not recorded|None/.test(t('sup-c') + t('sup-d')) && t('sup-c').includes('Nothing held') && t('sup-d').includes('Nothing held'); })()`), 'workers: a finished or stopped worker with nothing recorded shows no filler and Nothing held');
    await axe('workers');
    await shoot('workers-dark');
    await page.eval(`document.querySelector('dialog.workers [data-stop=sup-a]').click(); true`);
    // The fake tracker logs only the stop, so the worker shows Releasing while it still holds; the tracker's release then ends it as Stopped.
    await page.waitFor(`document.querySelector('dialog.workers tr[data-worker=sup-a]')?.dataset.state === 'releasing'`);
    check(await page.eval(`!document.querySelector('dialog.workers [data-stop=sup-a]')`), 'workers: a worker being released offers no second Stop');
    await shoot('workers-releasing-dark');
    await page.eval(`window.__push({ kind: 'released', item: 'wk-1', attempt: 1, reason: 'supervisor_gone', actor: 'tracker', by: 'ingest', at_ms: Date.now() }); true`);
    await page.waitFor(`document.querySelector('dialog.workers tr[data-worker=sup-a]')?.dataset.state === 'stopped'`);
    check(await page.eval(`JSON.stringify(window.__tracker.calls.filter((c) => c.url !== '/v1/work/pools').at(-1)) === '{"url":"/v1/work/workers/stop","auth":"Bearer person-token","body":{"worker":"sup-a"}}'`), 'workers: Stop sends that worker to the stop route with the viewer token');
    await page.eval(`document.querySelector('dialog.workers [data-stop-all=sup]').click(); true`);
    check(await page.eval(`!!document.querySelector('dialog.workers [data-confirm-stop=sup]') && !document.querySelector('dialog.workers tr[data-worker=sup-b][data-state=stopped]')`), 'workers: Stop all asks first and stops nothing yet');
    await page.eval(`document.querySelector('dialog.workers [data-confirm-stop=sup]').click(); true`);
    await page.waitFor(`document.querySelector('dialog.workers tr[data-worker=sup-b]')?.dataset.state === 'stopped'`);
    check(await page.eval(`!document.querySelector('dialog.workers [data-stop]') && !document.querySelector('dialog.workers [data-stop-all]')`), 'workers: with none live, no stop control is left');
    await press(page, 'Escape');
  }
  await page.eval(`document.querySelector('.row[data-id=gh-2219]').click(); document.querySelector('[data-focus=needs]').click(); true`);
  await page.waitFor(`document.querySelector('.needs-dialog')?.open === true`);
  await shoot('needs-dialog-dark');
  await press(page, 'Escape');
  await page.eval(`window.__tracker.token = 'rotated'; document.querySelector('.row[data-id=gh-2219]').click(); document.querySelector('[data-focus=set-tier]').click(); true`);
  await page.waitFor(`!!document.querySelector('.actions [data-focus=sign-in]')`);
  check(await page.eval(`document.querySelector('.actions p').textContent.startsWith('Sign in again: the tracker does not know this token')`), 'a token the tracker stops taking signs the page out, with the reason');
  await shoot('signed-out-dark');
  clean();

  // Landmarks and live regions: one main, named navigation, one h1, and announcers that exist before they speak.
  await open(connected);
  await page.waitFor(live);
  const landmarks = await page.eval(`({
    main: document.querySelectorAll('main, [role=main]').length,
    h1: document.querySelectorAll('h1').length,
    unnamedNav: [...document.querySelectorAll('nav')].filter((n) => !n.getAttribute('aria-label') && !n.getAttribute('aria-labelledby')).length,
    nav: document.querySelectorAll('nav').length,
    live: document.querySelectorAll('[aria-live], [role=status], [role=alert]').length,
  })`);
  check(landmarks.main === 1 && landmarks.h1 === 1, `landmarks: one main and one h1 (${landmarks.main}, ${landmarks.h1})`);
  check(landmarks.nav >= 1 && landmarks.unnamedNav === 0, `landmarks: every nav has a name (${landmarks.unnamedNav} of ${landmarks.nav} unnamed)`);
  check(landmarks.live >= 2, `live regions: the status line and the announcer are in the page (${landmarks.live})`);
  check(await page.eval(`document.querySelector('.status').getAttribute('aria-live') === 'polite'`), 'live regions: the connection status is polite, not assertive');

  // Keyboard: Tab walks the page in order, each stop shows a focus indicator, and nothing is a trap.
  await page.eval(`document.activeElement?.blur(); window.scrollTo(0, 0); true`);
  const stops = [];
  for (let i = 0; i < 80; i++) {
    await press(page, 'Tab');
    const stop = await page.eval(`(() => {
      const el = document.activeElement;
      if (!el || el === document.body) return null;
      const seen = (e) => { const c = getComputedStyle(e); return (c.outlineStyle !== 'none' && parseFloat(c.outlineWidth) > 0) || c.boxShadow !== 'none'; };
      // A search field draws its ring on the wrapper that contains the focus.
      const ring = seen(el) || (el.closest('.search') ? seen(el.closest('.search')) : false);
      const r = el.getBoundingClientRect();
      return { name: el.tagName.toLowerCase() + (el.className ? '.' + String(el.className).split(' ')[0] : ''), ring, onscreen: r.width > 0 && r.height > 0 };
    })()`);
    if (!stop) break;
    stops.push(stop);
    if (stops.length > 1 && stop.name === stops[0].name && stops.length > 3 && (await focused('.skip'))) break;
  }
  const noRing = stops.filter((st) => !st.ring).map((st) => st.name);
  const hidden = stops.filter((st) => !st.onscreen).map((st) => st.name);
  check(stops.length >= 5, `keyboard: Tab reaches the page's controls (${stops.length} stops)`);
  check(noRing.length === 0, `keyboard: every Tab stop shows a focus indicator${noRing.length ? ` (missing on ${[...new Set(noRing)].join(', ')})` : ''}`);
  check(hidden.length === 0, `keyboard: no Tab stop is an invisible element${hidden.length ? ` (${[...new Set(hidden)].join(', ')})` : ''}`);
  clean();

  // Group by: headers are buttons, folding hides rows and j/k skip them, the choice is in the address.
  {
    const seen = (js) => page.eval(js);
    await open(`${connected}&group=tier`);
    await page.waitFor(live);
    const names = await seen(`[...document.querySelectorAll('.list .group-toggle')].map((b) => b.querySelector('.group-name').textContent + ' ' + b.querySelector('.count').textContent).join(' | ')`);
    console.log(`     group by tier: ${names}`);
    check(await seen(`document.querySelector('#group-by').value === 'tier' && document.querySelectorAll('.list .group-toggle').length > 1`), 'group by: ?group=tier groups the list by tier and the toolbar shows it');
    check(await seen(`[...document.querySelectorAll('.list .group-toggle')].every((b) => b.getAttribute('aria-expanded') === 'true' && /^(Tier \\d+|No tier)$/.test(b.querySelector('.group-name').textContent))`), 'group by: each header is a button, open, named for its tier');
    const rowsBefore = await seen(`document.querySelectorAll('.list .row').length`);
    const firstCount = Number(await seen(`document.querySelector('.list .group-toggle .count').textContent`));
    await seen(`document.querySelector('.list .group-toggle').focus(); document.querySelector('.list .group-toggle').click(); true`);
    const rowsAfter = await seen(`document.querySelectorAll('.list .row').length`);
    console.log(`     folded the first group: ${rowsBefore} rows -> ${rowsAfter}, count ${firstCount}`);
    check(rowsAfter === rowsBefore - firstCount, 'group by: folding a group hides its rows and keeps its count');
    check(await seen(`document.querySelector('.list .group-toggle').getAttribute('aria-expanded') === 'false'`), 'group by: a folded header says aria-expanded false');
    check(await focused('.list .group-toggle'), 'group by: the header keeps the focus after folding');
    let stray = 0;
    for (let n = 0; n < rowsAfter + 1; n++) {
      await press(page, 'j');
      if (!(await seen(`(() => { const r = document.querySelector('.list .row[data-selected]'); return !!r && r.closest('section').querySelector('.group-toggle').getAttribute('aria-expanded') === 'true'; })()`))) stray++;
    }
    check(stray === 0, `group by: j never selects a row in a folded group (${stray} strays over ${rowsAfter + 1} presses)`);
    await seen(`document.querySelector('.list .row[data-selected]').focus(); true`);
    await seen(`(() => { const s = document.querySelector('#group-by'); s.value = 'repo'; s.dispatchEvent(new Event('change')); return true; })()`);
    check(await seen(`document.activeElement?.classList.contains('row') && document.activeElement.hasAttribute('data-selected')`), 'group by: regrouping keeps the focus on the same row');
    await page.waitFor(`location.search.includes('group=repo')`);
    check(await seen(`[...document.querySelectorAll('.list .group-name')].some((n) => n.textContent === 'GetFelix/felix')`), 'group by: picking repo regroups the list and writes group=repo to the address');
    await seen(`(() => { const s = document.querySelector('#group-by'); s.value = 'none'; s.dispatchEvent(new Event('change')); return true; })()`);
    check(await seen(`document.querySelectorAll('.list .group-toggle').length === 0 && document.querySelectorAll('.list .row').length > 0`), 'group by: None is one list with no headers');
    await open(`${connected}&group=assignee`);
    await page.waitFor(live);
    check(await seen(`document.querySelector('#group-by').value === 'assignee'`), 'group by: a link restores the grouping');
    await open(`${connected}&layout=board&group=tier`);
    await page.waitFor(live);
    check(await seen(`!document.querySelector('#group-by').disabled && document.querySelector('#group-by').value === 'tier' && document.querySelectorAll('.column').length > 1`), 'group by: the board keeps its stage columns and groups them into lanes by the chosen key');
    await axe('group by');
    clean();
  }

  // The Needs-you inbox answers in place: a question by its option key, a triage proposal by Accept.
  {
    const log = fixtureLog();
    let at = 1_900_000_000_000;
    const rec = (r) => log.push({ actor: 'person', by: 'maintainer', at_ms: at++, ...r });
    const agent = (r) => rec({ actor: 'agent', by: 'agent-1', ...r });
    rec({ kind: 'imported', item: 'inb-1', source: 'github', title: 'Which retry policy?', upstream_id: 'GetFelix/felix#9101' });
    rec({ kind: 'triaged', item: 'inb-1', tier: 1, why: 'seen' });
    rec({ kind: 'accepted', item: 'inb-1', tier: 1 });
    agent({ kind: 'claimed', item: 'inb-1', attempt: 1, deadline_ms: at + 3_600_000 });
    agent({ kind: 'question', item: 'inb-1', attempt: 1, text: { text: 'Retry forever or give up after five?' }, options: ['Forever', 'Five tries'], default: 'Five tries' });
    rec({ kind: 'imported', item: 'inb-2', source: 'github', title: 'Slow compaction on cold start', upstream_id: 'GetFelix/felix#9102' });
    rec({ kind: 'triaged', item: 'inb-2', tier: 2, why: 'Compaction waits on the index rebuild' });
    // Opening a view link forgets any person token (session.ts), so sign in through the dialog.
    await open(`${connected}&view=inbox`, { log });
    await page.waitFor(live);
    await page.eval(`document.querySelector('.account-button').click(); true`);
    await page.waitFor(`document.querySelector('.sign-in-dialog')?.open === true`);
    await page.eval(`document.querySelector('#tracker-token').value = 'person-token'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
    await page.waitFor(`document.querySelector('.account-who')?.textContent === 'Signed in as maintainer'`);
    const inboxRows = await page.eval(`[...document.querySelectorAll('.row')].map((r) => r.dataset.id).join(',')`);
    const inboxKinds = await page.eval(`[...document.querySelectorAll('.kinds .kind')].map((b) => b.textContent).join('|')`);
    const inboxQuestion = await page.eval(`[document.querySelector('.inbox-act[data-kind=question] .inbox-question')?.textContent, [...document.querySelectorAll('.inbox-act[data-kind=question] .inbox-options button')].map((b) => b.textContent).join('|')].join(' / ')`);
    // The shared fixture already has one question waiting (gh-2204), oldest of all.
    check(inboxRows === 'gh-2204,inb-1,inb-2', `the inbox lists the questions and the triage proposal, oldest first (${inboxRows}; kinds ${inboxKinds}; question ${inboxQuestion})`);
    check(await page.eval(`document.querySelector('.inbox-item:has(.row[data-id=inb-1]) .inbox-act[data-kind=question] .inbox-question').textContent === 'Retry forever or give up after five?' && [...document.querySelectorAll('.inbox-item:has(.row[data-id=inb-1]) .inbox-act[data-kind=question] .inbox-options button')].map((b) => b.textContent).join('|') === '1 Forever|2 Five tries (recommended)'`), 'a question shows what was asked and its numbered options, the recommendation named');
    check(await page.eval(`[...document.querySelectorAll('.kinds .kind')].map((b) => b.textContent).join('|') === 'Everything3|Questions2|Triage1|Review findings|Decisions|Waiting outside'`), 'the sidebar counts each kind');
    await axe('inbox actions');
    await shoot('inbox-actions-dark');
    await page.eval(`[...document.querySelectorAll('.kinds .kind')].find((b) => b.textContent.startsWith('Triage')).click(); true`);
    check((await page.eval(`[...document.querySelectorAll('.row')].map((r) => r.dataset.id).join(',')`)) === 'inb-2', 'a kind narrows the inbox to that kind');
    check(await page.eval(`document.querySelector('.kinds .kind[aria-pressed=true]').textContent.startsWith('Triage')`), 'the chosen kind is marked pressed');
    await page.eval(`[...document.querySelectorAll('.kinds .kind')].find((b) => b.textContent.startsWith('Everything')).click(); true`);
    await page.eval(`document.querySelector('.row[data-id=inb-1]').focus(); true`);
    await press(page, '2');
    await page.waitFor(`window.__tracker.calls.some((c) => c.url === '/v1/work/questions/answer')`);
    check(await page.eval(`window.__tracker.calls.at(-1).body.chosen === 'Five tries' && window.__tracker.calls.at(-1).body.item === 'inb-1'`), 'one key answers a question with the numbered option, from the list');
    await page.waitFor(`[...document.querySelectorAll('.row')].map((r) => r.dataset.id).join(',') === 'gh-2204,inb-2'`);
    check(true, 'the answered item leaves the inbox');
    await page.eval(`document.querySelector('.inbox-item:has(.row[data-id=inb-2]) .inbox-act [data-focus=accept]').click(); true`);
    await page.waitFor(`window.__tracker.calls.at(-1).url === '/v1/work/proposals/accept'`);
    check(await page.eval(`window.__tracker.calls.at(-1).body.item === 'inb-2' && window.__tracker.calls.at(-1).body.tier === 2`), 'Accept in the list sends the shown tier without a confirm');
    await page.waitFor(`[...document.querySelectorAll('.row')].map((r) => r.dataset.id).join(',') === 'gh-2204'`);
    check(true, 'the accepted proposal leaves the inbox');
    clean();
  }

  // Adjusting triage's advice in the inbox row: opened and saved from the keyboard, the draft and the focus
  // surviving a live record, and the list in the order the items began waiting.
  {
    const log = fixtureLog();
    let at = 1_900_100_000_000;
    const rec = (r) => log.push({ actor: 'person', by: 'maintainer', at_ms: at++, ...r });
    rec({ v: 17, kind: 'format_raised', to: 17 });
    for (const [id, n] of [['adv-1', 1], ['adv-2', 2], ['adv-3', 3]]) rec({ kind: 'imported', item: id, source: 'github', title: `Advice ${n}`, upstream_id: `GetFelix/felix#920${n}` });
    // adv-3 is triaged first, so it has waited longest although its id sorts last.
    rec({ kind: 'triaged', item: 'adv-3', tier: 2, why: 'third', depends_on: ['adv-2'], split: ['half', 'other half'] });
    rec({ kind: 'triaged', item: 'adv-1', tier: 1, why: 'first', depends_on: [], split: [] });
    await open(`${connected}&view=inbox`, { log });
    await page.waitFor(live);
    await page.eval(`document.querySelector('.account-button').click(); true`);
    await page.waitFor(`document.querySelector('.sign-in-dialog')?.open === true`);
    await page.eval(`document.querySelector('#tracker-token').value = 'person-token'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
    await page.waitFor(`document.querySelector('.account-who')?.textContent === 'Signed in as maintainer'`);
    const order = await page.eval(`[...document.querySelectorAll('.row')].map((r) => r.dataset.id).filter((id) => id.startsWith('adv-')).join(',')`);
    check(order === 'adv-3,adv-1', `the inbox lists proposals in the order triage answered (saw ${order})`);
    const rowOf = (id) => `.inbox-item:has(.row[data-id=${id}])`;
    await page.eval(`document.querySelector('.row[data-id=adv-1]').focus(); true`);
    await press(page, '3');
    check(await page.eval(`!document.querySelector('${rowOf('adv-1')} .inbox-advice').hidden && document.activeElement.dataset.focus === 'advice-deps'`), 'key 3 opens the advice editor and focuses the dependencies field');
    check(await page.eval(`document.querySelector('${rowOf('adv-3')} .inbox-advice').hidden`), 'the editor of another row stays closed (scoped to its own row)');
    await page.eval(`(() => { const d = document.activeElement; d.value = 'adv-2'; d.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`);
    // A live record about another item rebuilds the list; the open editor, its text and the focus stay.
    await page.eval(`window.__push({ actor: 'person', by: 'maintainer', at_ms: Date.now(), kind: 'triaged', item: 'adv-2', tier: 2, why: 'late' }); true`);
    await page.waitFor(`[...document.querySelectorAll('.row')].some((r) => r.dataset.id === 'adv-2')`);
    const kept = await page.eval(`JSON.stringify([document.activeElement.dataset.focus, document.activeElement.value, !document.querySelector('${rowOf('adv-1')} .inbox-advice').hidden])`);
    check(kept === '["advice-deps","adv-2",true]', `a live record keeps the open editor, its text and the focus (saw ${kept})`);
    await page.eval(`document.querySelector('${rowOf('adv-1')} [data-focus=advice-split]').focus(); true`);
    await page.eval(`(() => { const t = document.activeElement; t.value = 'part one\\npart two'; t.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`);
    await axe('advice editor open');
    await press(page, 'Enter', MOD);
    await page.waitFor(`window.__tracker.calls.at(-1).url === '/v1/work/proposals/edit'`);
    const sent = await page.eval(`JSON.stringify(window.__tracker.calls.at(-1).body)`);
    const body = JSON.parse(sent);
    check(body.item === 'adv-1' && body.depends_on.join() === 'adv-2' && body.split.join('|') === 'part one|part two' && typeof body.proposal === 'number', `Ctrl or Cmd+Enter saves the advice for the answer that was read (sent ${sent})`);
    await page.waitFor(`document.querySelector('${rowOf('adv-1')} .inbox-act')?.textContent.includes('Waits on adv-2')`);
    const after = await page.eval(`JSON.stringify([document.querySelector('${rowOf('adv-1')} .inbox-act').textContent.includes('Split into part one, part two'), document.querySelector('${rowOf('adv-1')} .inbox-advice').hidden])`);
    check(after === '[true,true]', `the row shows the adjusted advice and the editor closes (saw ${after})`);
    clean();
  }

  // Settings › Sources: the list with status from the fold, a source's detail, its rules as a form and as
  // JSON checked by core as it is typed, a dry run through the check route, and a bulk confirm naming open items.
  for (const theme of ['light', 'dark']) {
    await open(connected, { theme });
    await page.waitFor(live);
    await page.eval(`[...document.querySelectorAll('.sidebar-foot button')].find((b) => b.textContent === 'Sources').click(); true`);
    await page.waitFor(`document.querySelector('dialog.sources-settings')?.open && /Sign in/.test(document.querySelector('dialog.sources-settings').textContent)`);
    check(true, `${theme}: signed out, Sources asks to sign in`);
    await page.eval(`[...document.querySelectorAll('dialog.sources-settings button')].find((b) => b.textContent === 'Sign in').click(); true`);
    await page.waitFor(`document.querySelector('.sign-in-dialog')?.open`);
    await page.eval(`document.querySelector('#tracker-token').value = 'person-token'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
    await page.waitFor(`!document.querySelector('.sign-in-dialog').open && document.querySelector('.account-button').textContent === 'Sign out'`);
    // The chip's Manage sources opens the same view.
    await page.eval(`document.querySelector('.sources-chip').open = true; [...document.querySelectorAll('.sources-chip button')].find((b) => b.textContent === 'Manage sources').click(); true`);
    await page.waitFor(`document.querySelectorAll('dialog.sources-settings .src-table tbody tr').length === 4`);
    check(await focused('dialog.sources-settings [role=tab][aria-selected=true]'), `${theme}: Manage sources in the chip opens Settings › Sources with focus on its tab`);
    const states = await page.eval(`[...document.querySelectorAll('dialog.sources-settings .src-table tbody tr')].map((r) => r.querySelector('.src-open').textContent + '=' + r.querySelector('.src-state').textContent + ':' + r.querySelectorAll('td.num')[0].textContent).join(' ')`);
    check(states === 'github:GetFelix/felix=Running:5 github:GetFelix/felix-blocks=Paused:2 github:GetFelix/felix-gateway=Running:2 jira:example.atlassian.net/OPS=Paused:0', `${theme}: each source shows its status and the open items the fold counts for it (${states})`);
    await axe(`sources list ${theme}`);
    await shoot(`sources-list-${theme}`, true);
    // Arrow keys move between the tabs.
    await press(page, 'ArrowRight');
    await page.waitFor(`/github-main/.test(document.querySelector('dialog.sources-settings [role=tabpanel]')?.textContent ?? '')`);
    check(await focused('dialog.sources-settings [role=tab][aria-selected=true]') && (await page.eval(`document.activeElement.textContent === 'Connections'`)), `${theme}: ArrowRight moves to Connections`);
    await press(page, 'ArrowLeft');
    await page.eval(`document.querySelector('dialog.sources-settings .src-open').click(); true`);
    await page.waitFor(`document.querySelector('dialog.sources-settings .src-side h3')?.textContent === 'github:GetFelix/felix'`);
    check(await page.eval(`/Rules\\s*1 of its own/.test(document.querySelector('.src-side .fields').textContent) && /Open items5/.test(document.querySelector('.src-side .fields').textContent)`), `${theme}: the detail names the rules and open items`);
    await axe(`sources detail ${theme}`);
    await shoot(`sources-detail-${theme}`, true);
    await page.eval(`[...document.querySelectorAll('.src-side button')].find((b) => b.textContent === 'Edit rules').click(); true`);
    await page.waitFor(`!!document.querySelector('.src-side [data-field=labelsAny]')`);
    check(await page.eval(`document.querySelector('.src-side [data-field=labelsAny]').value === 'bug, crash' && !document.querySelector('.src-side [data-field=jql]') && /check out/.test(document.querySelector('.src-verdict').textContent)`), `${theme}: the GitHub rules form shows labels, no Jira fields, and core passes the saved rules`);
    await axe(`sources rules form ${theme}`);
    await shoot(`sources-rules-${theme}`, true);
    // The JSON tab: core's check runs as it is typed, with the tracker's words.
    await page.eval(`[...document.querySelectorAll('.src-side [role=tab]')].find((b) => b.textContent === 'JSON').click(); true`);
    await page.eval(`(() => { const t = document.querySelector('.src-json'); t.value = JSON.stringify([{ name: 'bugs', mode: 'propose', jql: 'type = Bug' }], null, 2); t.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`);
    const refused = await page.eval(`document.querySelector('.src-verdict .field-error')?.textContent ?? ''`);
    check(/jira/i.test(refused) && (await page.eval(`document.querySelector('.src-json').hasAttribute('aria-invalid') && document.querySelector('.src-side .button.primary').disabled`)), `${theme}: JSON naming a Jira field on GitHub is refused as typed and Save waits (${refused})`);
    await axe(`sources json error ${theme}`);
    await shoot(`sources-json-error-${theme}`, true);
    await page.eval(`(() => { const t = document.querySelector('.src-json'); t.value = JSON.stringify([{ name: 'bugs', mode: 'propose', labels_any: ['bug'] }], null, 2); t.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`);
    await page.eval(`[...document.querySelectorAll('.src-side button')].find((b) => b.textContent === 'Dry run').click(); true`);
    await page.waitFor(`!!document.querySelector('.src-side .src-report')`);
    const ask = await page.eval(`JSON.stringify(window.__tracker.calls.find((c) => c.url.endsWith('/check')))`);
    check(ask.includes('"url":"/v1/teams/default/sources/github%3AGetFelix%2Ffelix/check"') && ask.includes('"draft":{"rules":[{"name":"bugs","mode":"propose","labels_any":["bug"]}]}'), `${theme}: Dry run sends the unsaved rules as a draft (${ask})`);
    check(await page.eval(`/14 would come in, 6 already in, 9 no rule takes, 1 warning/.test(document.querySelector('.src-report').textContent) && document.querySelector('.src-report a')?.href === 'https://github.com/GetFelix/felix/issues/2301'`), `${theme}: the dry run shows counts and links each sample issue`);
    await axe(`sources dry run ${theme}`);
    await shoot(`sources-dry-run-${theme}`, true);
    await page.eval(`[...document.querySelectorAll('.src-side button')].find((b) => b.textContent === 'Save rules').click(); true`);
    await page.waitFor(`window.__tracker.calls.some((c) => c.url.endsWith('/rules'))`);
    check(await page.eval(`JSON.stringify(window.__tracker.calls.find((c) => c.url.endsWith('/rules')).body) === '{"rules":[{"name":"bugs","mode":"propose","labels_any":["bug"]}]}'`), `${theme}: Save puts the rules`);
    // Select all, then Remove: the confirm names each source with its open items.
    await page.waitFor(`!!document.querySelector('dialog.sources-settings thead input[type=checkbox]')`);
    await page.eval(`document.querySelector('dialog.sources-settings thead input[type=checkbox]').click(); true`);
    await page.eval(`[...document.querySelectorAll('dialog.sources-settings .src-toolbar button')].find((b) => b.textContent === 'Remove 4').click(); true`);
    await page.waitFor(`document.querySelector('dialog.src-confirm')?.open`);
    const lines = await page.eval(`[...document.querySelectorAll('dialog.src-confirm li')].map((l) => l.textContent).join(' | ')`);
    check(lines.startsWith('github:GetFelix/felix: 5 open items | github:GetFelix/felix-blocks: 2 open items') && (await focused('dialog.src-confirm .button.danger-fill')), `${theme}: the bulk confirm names each source and its open items, with focus on the action (${lines})`);
    await axe(`sources bulk confirm ${theme}`);
    await shoot(`sources-bulk-confirm-${theme}`, true);
    await press(page, 'Escape');
    check(await page.eval(`!document.querySelector('dialog.src-confirm').open && document.querySelector('dialog.sources-settings').open && window.__sources.sources.length === 4`), `${theme}: Esc cancels the bulk remove and leaves Sources open`);
    // Pausing one goes through and the list says so.
    await page.eval(`[...document.querySelectorAll('dialog.sources-settings .src-toolbar button')].find((b) => b.textContent === 'Pause 4').click(); true`);
    await page.waitFor(`document.querySelector('dialog.src-confirm')?.open`);
    await page.eval(`document.querySelector('dialog.src-confirm form').requestSubmit(); true`);
    await page.waitFor(`[...document.querySelectorAll('dialog.sources-settings .src-state')].every((s) => s.textContent === 'Paused')`);
    check(await page.eval(`window.__sources.sources.every((s) => s.paused) && /Paused 4 sources/.test(document.querySelector('.src-status').textContent)`), `${theme}: bulk pause pauses each and the list shows it`);
    clean();
  }

  // Features layout: one column shared by the header, the list and the empty state, at a narrow and a wide screen.
  for (const theme of ['dark', 'light']) for (const width of [1280, 2560]) for (const state of ['empty', 'list']) {
    await open(`${connected}&view=features`, { log: state === 'empty' ? fixtureLog() : featureLog(), theme, width, height: width === 2560 ? 1300 : 900 });
    await page.waitFor(live);
    await page.waitFor(state === 'empty' ? `!!document.querySelector('.feature-list-section .empty')` : `document.querySelectorAll('.feature-row').length === 1`);
    await page.eval(`window.__ft.viewer = ${JSON.stringify({ person: 'maintainer', role: 'org_admin', owner: true, decide: true, comment: true, propose: true, close: true, retry: true })}; window.__ft.create = true; document.querySelector('[data-focus=sign-in]').click(); true`);
    await page.waitFor(`!!document.querySelector('#tracker-token')`);
    await page.eval(`document.querySelector('#tracker-token').value = 'person-token'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
    await page.waitFor(`!document.querySelector('.sign-in-dialog').open && !!document.querySelector('[data-focus^=new-feature]')`);
    await new Promise((ok) => setTimeout(ok, 200));
    const tag = `${theme} ${width}px features ${state}`;
    check(await page.eval(`document.documentElement.scrollWidth <= window.innerWidth`), `${tag}: no horizontal overflow`);
    check(await page.eval(`document.querySelector('.nav a[data-view=features]').getAttribute('aria-current') === 'page' && document.querySelectorAll('.nav a[aria-current]').length === 1`), `${tag}: only Features is current in the sidebar`);
    const n = await page.eval(`document.querySelectorAll('.features [data-focus^=new-feature]').length`);
    check(n === 1, `${tag}: one New feature button (${n})`);
    const geo = await page.eval(`(() => {
      const box = (sel) => document.querySelector(sel)?.getBoundingClientRect();
      const col = box('.features'), head = box('.page-head h2'), first = box(${JSON.stringify(state === 'empty' ? '.feature-list-section .empty' : '.feature-row')}), btn = box('.features [data-focus^=new-feature]');
      const cs = getComputedStyle(document.querySelector('.features'));
      return { colL: col.left + parseFloat(cs.paddingLeft), colR: col.right - parseFloat(cs.paddingRight), width: col.width, headL: head.left, firstL: first.left, firstR: first.right, btnR: btn.right, btnL: btn.left, empty: ${JSON.stringify(state === 'empty')} };
    })()`);
    const near = (a, b) => Math.abs(a - b) <= 1;
    check(geo.width <= 1600 && near(geo.headL, geo.colL), `${tag}: the header starts at the content column's left edge`);
    if (state === 'list') check(near(geo.firstL, geo.colL) && near(geo.firstR, geo.colR) && near(geo.btnR, geo.colR), `${tag}: the list fills the column and the header button sits on its right edge`);
    else check(geo.btnL >= geo.firstL && geo.btnR <= geo.firstR && near((geo.firstL + geo.firstR) / 2, (geo.colL + geo.colR) / 2), `${tag}: the empty state and its button are centred in the content column`);
    const centre = (sel) => page.eval(`(() => { const r = document.querySelector(${JSON.stringify(sel)}).getBoundingClientRect(); return { c: (r.left + r.right) / 2, w: r.width }; })()`);
    const area = await centre('#work');
    const col = await centre('.features');
    check(Math.abs(col.c - area.c) <= 3 && col.w <= 1600, `${tag}: the content column is centred in the content area (${col.c} vs ${area.c})`);
    await shoot(`features-${state}-${width}-${theme}`, true);
    if (state === 'list') {
      await open(`${connected}&view=features&feature=ft-1`, { log: featureLog(), theme, width, height: 1300 });
      await page.waitFor(live);
      await page.waitFor(`!!document.querySelector('.feature-name')`);
      const ptag = `${theme} ${width}px feature page`;
      // Each column is its own stack: no section starts far below the one above it in the same column.
      const gaps = await page.eval(`[...document.querySelectorAll('.feature-col')].flatMap((col) => {
        const secs = [...col.children].filter((e) => !e.hidden && e.getBoundingClientRect().height > 0);
        return secs.slice(1).map((e, i) => Math.round(e.getBoundingClientRect().top - secs[i].getBoundingClientRect().bottom));
      })`);
      check(gaps.length >= 4 && gaps.every((g) => g >= 0 && g <= 48), `${ptag}: no gap over 48 px between sections in a column (${gaps})`);
      const spec = await page.eval(`(() => { const w = document.querySelector('.feature-work').getBoundingClientRect(), s = document.querySelector('.feature-spec').getBoundingClientRect(); return Math.round(s.top - w.bottom); })()`);
      check(spec >= 0 && spec <= 48, `${ptag}: Spec follows Work under it (${spec} px)`);
      // Signed out, the notice is shown once for the page and no section repeats it.
      const signed = await page.eval(`[...document.querySelectorAll('.feature-body section, .feature-body header, .feature-body form, .feature-body footer')].map((e) => (e.innerText.match(/Sign in to act/g) ?? []).length)`);
      const total = await page.eval(`(document.querySelector('.feature-body').innerText.match(/Sign in to act/g) ?? []).length`);
      const out = await page.eval(`/Reading only/.test(document.querySelector('.feature-head').innerText)`);
      check(out && signed.every((n) => n <= 1) && total === 1, `${ptag}: Sign in to act shows at most once per section and once on the page (${total})`);
      const fa = await centre('#work'), fc = await centre('.features');
      check(Math.abs(fc.c - fa.c) <= 3 && fc.w <= 1600, `${tag}: a feature page is centred in the content area too`);
      await shoot(`features-page-${width}-${theme}`, true);
      if (width === 2560) {
      await open(connected, { theme, width, height: 1300 });
      await page.waitFor(`!!document.querySelector('.home .flow-seg')`);
      const ha = await centre('#work'), hc = await centre('.home');
      check(Math.abs(hc.c - fc.c) <= 3 && Math.abs(ha.c - fa.c) <= 3, `${tag}: Features and Home share the same column centre (${fc.c} vs ${hc.c})`);
    }
      }
  }

  // The dependency graph tab: the layered drawing (six items of its own plus the two the fixture already has under ft-1) under the real CSP, its list form, the keys and both themes.
  {
    for (const theme of ['dark', 'light']) {
      const tag = `${theme} dependency graph`;
      await open(`${connected}&view=features&feature=ft-1&tab=graph`, { log: graphLog(), theme, width: 1280, height: 900 });
      await page.waitFor(live);
      await page.waitFor(`document.querySelectorAll('.gnode').length === 8`);
      check(await page.eval(`document.querySelector('.feature-tab[aria-current=page]').textContent.startsWith('Dependency graph') && document.querySelector('.feature-overview').hidden`), `${tag}: the Dependency graph tab is current and the overview is hidden`);
      check(await page.eval(`!document.querySelector('.graph-canvas [style]') && document.querySelectorAll('.graph-canvas .edge').length === 4`), `${tag}: four links, drawn with no style attribute`);
      check(await page.eval(`[...document.querySelectorAll('.gnode.critical')].map((n) => n.dataset.node).sort().join() === 'gt1,gt2,gt3'`), `${tag}: the critical path is outlined`);
      const x = await page.eval(`Object.fromEntries([...document.querySelectorAll('.gnode')].map((n) => [n.dataset.node, n.getAttribute('transform')]))`);
      check(parseFloat(x.gt1.split('(')[1]) < parseFloat(x.gt2.split('(')[1]) && parseFloat(x.gt2.split('(')[1]) < parseFloat(x.gt3.split('(')[1]), `${tag}: what can start is on the left`);
      check(await page.eval(`document.querySelector('.gnode[data-node=gt1] .gline1').textContent.includes('holds 4') && document.querySelector('.gnode[data-node=gt3]').getAttribute('aria-label').includes('waits for gt2')`), `${tag}: a node says what it holds and what it waits for`);
      // Selecting gt3 (a click focuses it too): the chain behind it is highlighted and the address keeps it.
      await page.eval(`document.querySelector('.gnode[data-node=gt3]').dispatchEvent(new MouseEvent('click', { bubbles: true })); true`);
      await page.waitFor(`document.querySelectorAll('.gnode.in-chain').length === 3 && location.search.includes('node=gt3')`);
      check(await page.eval(`document.querySelectorAll('.gnode.dim').length === 5 && /waits for gt2/.test(document.querySelector('.graph-detail').textContent)`), `${tag}: selecting an item highlights the chain behind it and says what holds it`);
      await press(page, 'ArrowLeft');
      check(await page.eval(`document.activeElement.dataset.node === 'gt2'`), `${tag}: the left arrow moves back along a link`);
      const wide = await page.eval(`Number(document.querySelector('.graph-canvas').getAttribute('width'))`);
      await press(page, '+');
      check(await page.eval(`Number(document.querySelector('.graph-canvas').getAttribute('width')) > ${wide}`), `${tag}: plus zooms in`);
      await press(page, '0');
      check(await page.eval(`Number(document.querySelector('.graph-canvas').getAttribute('width')) === ${wide}`), `${tag}: zero resets the zoom`);
      await press(page, 'Enter');
      await page.waitFor(`location.search.includes('item=gt2')`);
      check(await page.eval(`new URLSearchParams(location.search).get('item') === 'gt2'`), `${tag}: Enter opens the focused item`);
      await press(page, 'Escape');
      await axe(`dependency graph ${theme}`);
      await shoot(`feature-graph-${theme}`);
      // The list form: the same items, Ready first, each blocked row saying what it waits for.
      await page.eval(`document.querySelector('[data-focus="mode:list"]').click(); true`);
      await page.waitFor(`document.querySelectorAll('.graph-row').length === 8 && location.search.includes('gview=list')`);
      check(await page.eval(`[...document.querySelectorAll('.graph-group h3')].map((h) => h.firstChild.textContent).join() === 'Ready,Blocked'`), `${tag}: the list has Ready and Blocked groups`);
      check(await page.eval(`document.querySelector('.graph-row[data-item=gt3]').textContent.includes('waits for gt2')`), `${tag}: a blocked row says what it waits for`);
      check(await page.eval(`document.querySelector('.graph-group ul').firstElementChild.dataset.item === 'gt1'`), `${tag}: Ready starts with the critical path`);
      await axe(`dependency graph list ${theme}`);
      await page.eval(`(() => { const s = document.querySelector('.graph-bar select'); s.value = 'ready'; s.dispatchEvent(new Event('change', { bubbles: true })); })()`);
      await page.waitFor(`document.querySelectorAll('.graph-row').length === 4 && location.search.includes('status=ready')`);
      check(await page.eval(`[...document.querySelectorAll('.graph-row')].every((r) => r.classList.contains('s-ready'))`), `${tag}: the status filter keeps what matches and is in the address`);
      // The tab link carries the whole state, and Back undoes a tab switch.
      check(await page.eval(`document.querySelector('[data-focus="tab:graph"]').getAttribute('href').includes('status=ready') && document.querySelector('[data-focus="tab:graph"]').getAttribute('href').includes('gview=list')`), `${tag}: the Dependency graph link keeps the filters and the list form`);
      await page.eval(`document.querySelector('[data-focus="tab:overview"]').click(); true`);
      await page.waitFor(`!location.search.includes('tab=graph') && !document.querySelector('.feature-overview').hidden`);
      await page.eval(`document.querySelector('[data-focus="tab:graph"]').click(); true`);
      await page.waitFor(`location.search.includes('tab=graph') && !document.querySelector('.graph').hidden`);
      await new Promise((ok) => setTimeout(ok, 400));
      await page.eval(`history.back(); true`);
      await page.waitFor(`!location.search.includes('tab=graph') && !document.querySelector('.feature-overview').hidden && document.querySelector('.graph').hidden`);
      check(await page.eval(`document.querySelector('.feature-tab[aria-current=page]').textContent === 'Overview'`), `${tag}: Back from the graph tab returns to the overview`);
    }
  }

  // The Artifacts tab: grouped by kind, link and unlink for someone who may, a reason for someone who may not, both themes.
  {
    for (const theme of ['dark', 'light']) {
      const tag = `${theme} artifacts`;
      await open(`${connected}&view=features&feature=ft-1&tab=artifacts`, { log: featureLog(), theme, width: 1280, height: 900 });
      await page.waitFor(live);
      await page.waitFor(`!!document.querySelector('[data-focus=sign-in]')`);
      check(await page.eval(`document.querySelector('.feature-tab[aria-current=page]').textContent === 'Artifacts' && document.querySelector('.feature-overview').hidden && /Sign in to act/.test(document.querySelector('.docs').textContent)`), `${tag}: signed out, the tab says to sign in`);
      await page.eval(`document.querySelector('[data-focus=sign-in]').click(); true`);
      await page.waitFor(`!!document.querySelector('#tracker-token')`);
      await page.eval(`document.querySelector('#tracker-token').value = 'person-token'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
      await page.waitFor(`document.querySelectorAll('.doc-row').length === 3`);
      check(await page.eval(`[...document.querySelectorAll('.doc-group h3')].map((e) => e.firstChild.textContent.trim()).join() === 'Spec,API (OpenAPI),Data model (JSON Schema)' && document.querySelector('[data-doc="1"]').textContent.includes('3 operations') && document.querySelector('[data-doc="2"]').textContent.includes('does not parse')`), `${tag}: artifacts are grouped by kind with what was read and what failed`);
      check(await page.eval(`document.querySelector('.docs-rels').textContent.includes('read from the file') && document.querySelector('.docs-unlinked').textContent.includes('models/customer.json') && document.querySelector('.docs-edges').textContent.includes('both change api/orders.yaml')`), `${tag}: relations, unlinked references and derived edges are shown with their reason`);
      check(await page.eval(`(() => { const a = document.querySelector('[data-doc="1"] .doc-save a'); return document.querySelector('[data-doc="1"] .doc-save').textContent.includes('Saved by maintainer') && a?.href === 'https://github.com/GetFelix/felix/pull/12' && a.rel === 'noopener noreferrer'; })()`), `${tag}: an artifact's last save shows with a link to its pull request`);
      await axe(`artifacts ${theme}`);
      await shoot(`artifacts-${theme}`);
      // The model form: a change made in the form is typed into the one text box, so undo takes it back; the preview
      // draws the fields and the reference graph under the real CSP.
      await page.eval(`document.querySelector('[data-focus="open:2"]').click(); true`);
      await page.waitFor(`!document.querySelector('.doc-editor').hidden`);
      await page.send('Input.insertText', { text: '{"type":"object","properties":{"id":{"type":"string"},"line":{"$ref":"#/$defs/Line"}},"$defs":{"Line":{"type":"object"}}}' });
      await page.eval(`document.querySelector('[data-focus="editor-form"]').click(); true`);
      await page.waitFor(`!document.querySelector('.model-form').hidden && !!document.querySelector('.model-form select[data-focus="field||id|type"]')`);
      check(await page.eval(`document.querySelector('.model-form h4').textContent === 'The whole file' && document.querySelector('[data-focus="editor-form"]').getAttribute('aria-pressed') === 'true'`), `${tag}: Form shows the model's schemas`);
      await page.eval(`(() => { const s = document.querySelector('.model-form select[data-focus="field||id|type"]'); s.value = 'integer'; s.dispatchEvent(new Event('change')); return true; })()`);
      check(await page.eval(`document.querySelector('.editor-text').value.includes('"id":{"type":"integer"}') && document.activeElement.dataset.focus === 'field||id|type'`), `${tag}: a form change edits the text in place and keeps the keyboard on its control`);
      await page.eval(`document.querySelector('[data-focus="form-undo"]').click(); true`);
      check(await page.eval(`document.querySelector('.editor-text').value.includes('"id":{"type":"string"}') && document.querySelector('.model-form select[data-focus="field||id|type"]').value === 'string'`), `${tag}: Undo in the form takes the change back through the text box's history`);
      await axe(`model form ${theme}`);
      await page.eval(`document.querySelector('[data-focus="editor-preview"]').click(); true`);
      check(await page.eval(`(() => { const p = document.querySelector('.editor-preview'); return !p.hidden && !!p.querySelector('table.mf-table') && p.querySelectorAll('.mf-graph .gnode').length === 2 && p.textContent.includes('Root refers to Line'); })()`), `${tag}: the model preview lists fields and draws the reference graph with the same facts as its list`);
      await axe(`model preview ${theme}`);
      await shoot(`editor-model-${theme}`);
      await page.eval(`document.querySelector('[data-focus="editor-discard"]').click(); true`);
      await page.waitFor(`document.querySelector('dialog.editor-guard[open]')`);
      await page.eval(`[...document.querySelectorAll('dialog.editor-guard[open] button')].find((b) => b.textContent === 'Discard draft').click(); true`);
      await page.eval(`document.querySelector('[data-focus="editor-back"]').click(); true`);
      await page.waitFor(`document.querySelector('.doc-editor').hidden && !document.querySelector('.docs-body').hidden`);
      // The API form: the same one text box under the real CSP. A form change is undone through it, the preview lists
      // the endpoints with the models they take and give, and Link it sends the artifact page's own link request.
      await page.eval(`document.querySelector('[data-focus="open:1"]').click(); true`);
      await page.waitFor(`!document.querySelector('.doc-editor').hidden`);
      await page.send('Input.insertText', { text: "openapi: 3.1.0\ninfo:\n  title: Orders\n  version: '1'\nservers:\n  - url: https://api.example.com\npaths:\n  /orders:\n    post:\n      summary: Place an order\n      requestBody:\n        content:\n          application/json:\n            schema:\n              $ref: ../models/customer.json\n      responses:\n        '200':\n          description: The order\n          content:\n            application/json:\n              schema:\n                $ref: ../models/order.json\n" });
      const summary = 'op|/paths/~1orders/post|summary';
      await page.eval(`document.querySelector('[data-focus="editor-form"]').click(); true`);
      await page.waitFor(`!document.querySelector('.api-form').hidden && !!document.querySelector('.api-form input[data-focus="${summary}"]')`);
      check(await page.eval(`document.querySelector('.api-form .af-op legend').textContent === 'POST /orders' && document.querySelector('.api-form .af-shown').textContent.includes('https://api.example.com') && document.querySelector('.model-form:not(.api-form)').hidden`), `${tag}: Form shows the API's operations, and servers read-only`);
      await page.eval(`(() => { const b = document.querySelector('.api-form input[data-focus="${summary}"]'); b.value = 'Order something'; b.dispatchEvent(new Event('change')); return true; })()`);
      check(await page.eval(`document.querySelector('.editor-text').value.includes('summary: Order something') && document.activeElement.dataset.focus === '${summary}'`), `${tag}: an API form change edits the text in place and keeps the keyboard on its control`);
      await page.eval(`document.querySelector('.api-form [data-focus="form-undo"]').click(); true`);
      check(await page.eval(`document.querySelector('.editor-text').value.includes('summary: Place an order') && document.querySelector('.api-form input[data-focus="${summary}"]').value === 'Place an order'`), `${tag}: Undo in the API form takes the change back through the text box's history`);
      // The problems list repaints once typing has paused, and every form change and undo above is typing, so wait
      // for that pause before checking it.
      await page.waitFor(`[...document.querySelectorAll('.editor-problems-list li')].some((li) => li.textContent.includes('models/customer.json') && !!li.querySelector('[data-focus="problem-link:models/customer.json"]'))`, 3000).catch(() => {});
      check(await page.eval(`[...document.querySelectorAll('.editor-problems-list li')].some((li) => li.textContent.includes('models/customer.json') && !!li.querySelector('[data-focus="problem-link:models/customer.json"]'))`), `${tag}: an unlinked reference is a problem with Link it beside it`);
      await axe(`api form ${theme}`);
      await page.eval(`document.querySelector('[data-focus="editor-preview"]').click(); true`);
      check(await page.eval(`(() => { const p = document.querySelector('.editor-preview'); const row = p.querySelector('table.mf-table tbody tr'); return !p.hidden && !!row && row.textContent.includes('POST') && row.textContent.includes('/orders') && !!row.querySelector('[data-focus="open-doc:2"]') && p.textContent.includes('api/orders.yaml returns models/order.json') && !!p.querySelector('[data-focus="link:models/customer.json"]'); })()`), `${tag}: the API preview lists endpoints with their models, the relations the fold will derive, and what is not linked`);
      await axe(`api preview ${theme}`);
      await shoot(`editor-api-${theme}`);
      await page.eval(`document.querySelector('.editor-preview [data-focus="link:models/customer.json"]').click(); true`);
      await page.waitFor(`document.querySelector('.editor-preview').textContent.includes('api/orders.yaml accepts models/customer.json')`);
      check(await page.eval(`(() => { const c = window.__tracker.calls.findLast((c) => c.url === '/v1/work/features/docs/link'); return c.body.path === 'models/customer.json' && c.body.doc_kind === 'model' && c.body.repo === 'GetFelix/felix' && !document.querySelector('.editor-preview [data-focus="link:models/customer.json"]'); })()`), `${tag}: Link it links the file through the artifact link route and the preview derives the new relation at once`);
      await page.eval(`document.querySelector('[data-focus="editor-discard"]').click(); true`);
      await page.waitFor(`document.querySelector('dialog.editor-guard[open]')`);
      await page.eval(`[...document.querySelectorAll('dialog.editor-guard[open] button')].find((b) => b.textContent === 'Discard draft').click(); true`);
      await page.eval(`document.querySelector('[data-focus="editor-back"]').click(); true`);
      await page.waitFor(`document.querySelector('.doc-editor').hidden && !document.querySelector('.docs-body').hidden && document.querySelectorAll('.doc-row').length === 4`);
      await page.eval(`document.querySelector('[data-focus="unlink:4"]').click(); true`);
      await page.waitFor(`document.querySelectorAll('.doc-row').length === 3`);
      await page.eval(`document.querySelector('[data-focus="unlink:2"]').click(); true`);
      await page.waitFor(`document.querySelectorAll('.doc-row').length === 2`);
      check(await page.eval(`window.__tracker.calls.findLast((c) => c.url === '/v1/work/features/docs/unlink').body.doc === 2`), `${tag}: Unlink sends the artifact to the unlink route`);
      await page.eval(`(() => { const f = document.querySelector('form[aria-label="Link an artifact"]'); f.requestSubmit(); return true; })()`);
      check(await page.eval(`document.querySelector('form[aria-label="Link an artifact"] .field-error').textContent.length > 0`), `${tag}: an empty link form names what is missing`);
      // The editor: a native text box under the real CSP, a preview that draws text and safe links only, Esc that leaves,
      // a draft that survives leaving, and a guard that opens on Cancel.
      await page.eval(`document.querySelector('[data-focus="open:3"]').click(); true`);
      await page.waitFor(`!document.querySelector('.doc-editor').hidden`);
      check(await page.eval(`document.activeElement === document.querySelector('.editor-text') && document.querySelector('.docs-body').hidden && document.querySelector('.editor-text').labels[0].textContent === 'Text of docs/retention.md'`), `${tag}: Open puts the keyboard in a labelled text box`);
      await page.send('Input.insertText', { text: '# Title\n\n[go](javascript:alert(1)) <b>raw</b> and a \u202e hidden mark\n\n[ok](https://example.com/a)\n' });
      await page.waitFor(`document.querySelector('.editor-problems h4').textContent === '1 problem'`);
      check(await page.eval(`document.querySelector('.editor-problems-list').textContent.includes('Hidden character U+202E') && document.querySelector('.editor-problems-list button').textContent.startsWith('Line 3')`), `${tag}: a hidden character is a problem with its line`);
      check(await page.eval(`/draft/i.test(document.querySelector('.doc-editor [role=status]').textContent) && !document.querySelector('[data-focus="editor-discard"]').hidden`), `${tag}: typing keeps a draft and offers to discard it`);
      await page.eval(`document.querySelector('[data-focus="editor-preview"]').click(); true`);
      check(await page.eval(`(() => { const p = document.querySelector('.editor-preview'); return !p.hidden && p.querySelector('h4')?.textContent === 'Title' && !p.querySelector('b, script, img') && ![...p.querySelectorAll('a')].some((a) => !/^https:/.test(a.href)) && p.textContent.includes('<b>raw</b>') && p.textContent.includes('U+202E') && p.querySelector('a').getAttribute('rel') === 'noopener noreferrer' && p.textContent.includes('(example.com)'); })()`), `${tag}: the preview draws raw html as text, drops a script link, shows hidden characters and a link's host`);
      await axe(`editor preview ${theme}`);
      await shoot(`editor-preview-${theme}`);
      await page.eval(`document.querySelector('[data-focus="editor-text"]').click(); true`);
      await axe(`editor text ${theme}`);
      await press(page, 'Escape');
      check(await page.eval(`document.activeElement === document.querySelector('.doc-editor h3') && !document.querySelector('.doc-editor').hidden`), `${tag}: Esc leaves the text box for the editor's heading and keeps the editor open`);
      await press(page, 'Tab');
      check(await page.eval(`document.activeElement !== document.querySelector('.editor-text') && document.querySelector('.doc-editor').contains(document.activeElement)`), `${tag}: Tab moves on, so the editor is not a trap`);
      await page.eval(`document.querySelector('.editor-text').focus(); true`);
      await press(page, 's', MOD);
      check(await page.eval(`document.querySelector('[data-focus="editor-save"]').getAttribute('aria-disabled') === 'true' && /not set up on this tracker/.test(document.querySelector('.editor-actions + .control-reason').textContent) && !window.__tracker.calls.some((c) => c.url === '/v1/work/features/docs/save')`), `${tag}: with saving off, Save stays in the page, disabled, with its reason, and sends nothing`);
      await page.eval(`document.querySelector('[data-focus="editor-back"]').click(); true`);
      await page.waitFor(`document.querySelector('dialog.editor-guard[open]')`);
      check(await page.eval(`document.activeElement.textContent === 'Keep editing'`), `${tag}: the leave guard opens on Keep editing`);
      await axe(`editor guard ${theme}`);
      await page.eval(`document.activeElement.click(); true`);
      check(await page.eval(`!document.querySelector('.doc-editor').hidden`), `${tag}: Keep editing stays`);
      await page.eval(`document.querySelector('[data-focus="editor-back"]').click(); true`);
      await page.waitFor(`document.querySelector('dialog.editor-guard[open]')`);
      await page.eval(`[...document.querySelectorAll('dialog.editor-guard[open] button')].find((b) => b.textContent === 'Leave').click(); true`);
      await page.waitFor(`document.querySelector('.doc-editor').hidden && !document.querySelector('.docs-body').hidden`);
      check(await page.eval(`document.activeElement === document.querySelector('[data-focus="open:3"]')`), `${tag}: leaving returns to the artifact that was open`);
      await page.eval(`document.querySelector('[data-focus="open:3"]').click(); true`);
      await page.waitFor(`!document.querySelector('.doc-editor').hidden`);
      check(await page.eval(`document.querySelector('.editor-text').value.includes('hidden mark') && /restored/i.test(document.querySelector('.doc-editor [role=status]').textContent)`), `${tag}: the draft comes back when the artifact is reopened`);
      await page.eval(`document.querySelector('[data-focus="editor-discard"]').click(); true`);
      await page.waitFor(`document.querySelector('dialog.editor-guard[open]')`);
      await page.eval(`[...document.querySelectorAll('dialog.editor-guard[open] button')].find((b) => b.textContent === 'Discard draft').click(); true`);
      check(await page.eval(`document.querySelector('.editor-text').value === '' && Object.keys(localStorage).every((k) => !k.startsWith('kbl-draft:'))`), `${tag}: Discard draft empties the text and the kept draft`);
      await page.eval(`document.querySelector('[data-focus="editor-back"]').click(); true`);
      await page.waitFor(`document.querySelector('.doc-editor').hidden`);
      await page.eval(`window.__ft.viewer = { person: 'lee', role: 'reviewer', owner: false, decide: false, comment: true, propose: true, close: false, retry: false }; true`);
      await page.eval(`document.querySelector('[data-focus="tab:overview"]').click(); true`);
      await page.waitFor(`!document.querySelector('.feature-overview').hidden`);
      await page.eval(`document.querySelector('[data-focus="tab:artifacts"]').click(); true`);
      await page.waitFor(`!document.querySelector('.docs').hidden`);
    }
  }

  // The modeler views: the decisions margin of a Markdown text, Cover as one step of the text box's undo history,
  // proposals placed at their section with the page's own Accept, the publish dialog's markers and split preview, and
  // the diff of two published commits from the tracker's stored copies.
  {
    const C1 = '7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3';
    const C2 = '8d2fab5c3e4a516273849506b7c8d9e0f1a2b3c4';
    const DIGEST = 'b-ZTG6QmFr2eA5jOJ5Fwp9dyEtYcHYvccC4CL3S_2RYLI';
    for (const theme of ['dark', 'light']) {
      const tag = `${theme} modeler views`;
      await open(`${connected}&view=features&feature=ft-1&tab=artifacts`, { log: featureLog(), theme, width: 1280, height: 900 });
      await page.waitFor(live);
      await page.waitFor(`!!document.querySelector('[data-focus=sign-in]')`);
      // The spec file the feature links, linked as an artifact too; a proposal that names one of its sections; ingest's
      // read of the file at C2 with the decisions its markers name; a second published commit and both stored copies.
      await page.eval(`(() => {
        window.__ft.docs.push({ a: 4, kind: 'spec', repo: 'GetFelix/felix', path: 'docs/design/retention.md', title: 'Retention design', by: 'maintainer', read: null, error: null, failing: false });
        window.__ft.copies = ${JSON.stringify({ [C1]: '# Retention\n\n## Windows\nWhole segments.\n', [C2]: '# Retention\n\n## Windows\n<!-- kbl: D1 -->\nWhole segments only.\n' })};
        const at_ms = Date.now();
        window.__push({ v: 31, actor: 'person', by: 'gabriel', at_ms, kind: 'format_raised', to: 31 });
        window.__push({ v: 31, actor: 'person', by: 'lee', at_ms, kind: 'ruling_proposed', item: 'ft-1', p: 2, title: 'Keep a week', text: 'Seven days.', section: 'windows' });
        window.__push({ v: 31, actor: 'person', by: 'maintainer', at_ms, kind: 'spec_published', item: 'ft-1', commit: '${C2}', covers: [1] });
        window.__push({ v: 31, actor: 'tracker', by: 'ingest-gh', at_ms, kind: 'spec_fetched', item: 'ft-1', commit: '${C1}', digest: '${DIGEST}' });
        window.__push({ v: 31, actor: 'tracker', by: 'ingest-gh', at_ms, kind: 'spec_fetched', item: 'ft-1', commit: '${C2}', digest: '${DIGEST}' });
        window.__push({ v: 31, actor: 'person', by: 'maintainer', at_ms, kind: 'doc_linked', item: 'ft-1', a: 1, doc_kind: 'spec', repo: 'GetFelix/felix', path: 'docs/design/retention.md', title: 'Retention design' });
        window.__push({ v: 31, actor: 'tracker', by: 'tracker', at_ms, kind: 'doc_read', item: 'ft-1', a: 1, commit: '${'c'.repeat(40)}', digest: '${DIGEST}', bytes: 40, summary: { sections: ['retention', 'windows'], covers: [1] } });
        return true;
      })()`);
      await page.eval(`document.querySelector('[data-focus=sign-in]').click(); true`);
      await page.waitFor(`!!document.querySelector('#tracker-token')`);
      await page.eval(`document.querySelector('#tracker-token').value = 'person-token'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
      await page.waitFor(`document.querySelectorAll('.doc-row').length === 4`);
      await page.eval(`document.querySelector('[data-focus="open:4"]').click(); true`);
      await page.waitFor(`!document.querySelector('.doc-editor').hidden`);
      await page.send('Input.insertText', { text: '# Retention\n\n## Windows\n<!-- kbl: D9 -->\nWhole segments.\n\n## Readers\nA reader holds a segment.\n' });
      // The margin repaints once typing pauses, and again when the pushed proposal reaches the page.
      await page.waitFor(`document.querySelectorAll('.spec-margin .margin-section').length === 3 && !!document.querySelector('[data-focus="margin-cover:1"]') && !!document.querySelector('.spec-margin [data-focus="margin-accept:2"]') && !!document.querySelector('.spec-margin .margin-unplaced [data-proposal="1"]')`, 3000).catch(() => {});
      check(await page.eval(`(() => {
        const m = document.querySelector('.spec-margin');
        const win = m.querySelector('.margin-section[data-section="windows"]');
        return !m.hidden && m.querySelectorAll('.margin-section').length === 3
          && win.querySelector('.margin-ruling[data-ruling="9"]').textContent.includes('unknown')
          && !!win.querySelector('.margin-proposal[data-proposal="2"] [data-focus="margin-accept:2"]')
          && !!m.querySelector('.margin-unplaced .margin-proposal[data-proposal="1"]')
          && /Not named in this text \\(1\\)/.test(m.querySelector('.margin-flagged h5').textContent);
      })()`), `${tag}: the margin lists each section's decisions, flags D1, and places P2 at its section and P1 under Not placed`);
      await axe(`decisions margin ${theme}`);
      await shoot(`editor-margin-${theme}`);
      // Cover D1 under Readers: one text edit, the flag goes, the keyboard stays in the margin.
      await page.eval(`(() => { const s = document.querySelector('.spec-margin [data-focus="margin-pick"]'); s.value = 'readers'; s.dispatchEvent(new Event('change')); return true; })()`);
      check(await page.eval(`document.querySelector('[data-focus="margin-cover:1"]').getAttribute('aria-label') === 'Cover D1 under Readers'`), `${tag}: the Cover button names the section it writes under`);
      await page.eval(`document.querySelector('[data-focus="margin-cover:1"]').click(); true`);
      await page.waitFor(`document.activeElement?.dataset.focus === 'margin-section:readers'`, 3000).catch(() => {});
      check(await page.eval(`document.querySelector('.editor-text').value.includes('## Readers\\n<!-- kbl: D1 -->\\nA reader') && !document.querySelector('[data-focus="margin-cover:1"]') && document.activeElement.dataset.focus === 'margin-section:readers'`), `${tag}: Cover adds the marker under the heading, clears the flag and keeps the keyboard in the margin`);
      await page.eval(`document.querySelector('.editor-text').focus(); document.execCommand('undo'); true`);
      check(await page.eval(`!document.querySelector('.editor-text').value.includes('kbl: D1')`), `${tag}: one Undo in the text box takes the marker back`);
      await page.waitFor(`!!document.querySelector('[data-focus="margin-cover:1"]')`, 3000).catch(() => {});
      check(await page.eval(`!!document.querySelector('[data-focus="margin-cover:1"]')`), `${tag}: after the undo the margin flags D1 again`);
      // Accept from the margin opens the page's own commit panel for that proposal; Esc puts the keyboard back.
      await page.eval(`document.querySelector('[data-focus="margin-accept:2"]').click(); true`);
      await page.waitFor(`!!document.querySelector('dialog.decision-panel[open]')`, 3000).catch(() => {});
      check(await page.eval(`!!document.querySelector('dialog.decision-panel[open]') && document.querySelector('dialog.decision-panel[open]').textContent.includes('P2')`), `${tag}: Accept in the margin opens the page's own panel for P2`);
      await press(page, 'Escape');
      await page.waitFor(`!document.querySelector('dialog.decision-panel[open]')`, 3000).catch(() => {});
      check(await page.eval(`document.activeElement?.dataset.focus === 'margin-accept:2'`), `${tag}: closing the panel returns to the margin's Accept`);
      await page.eval(`document.querySelector('[data-focus="editor-discard"]').click(); true`);
      await page.waitFor(`document.querySelector('dialog.editor-guard[open]')`);
      await page.eval(`[...document.querySelectorAll('dialog.editor-guard[open] button')].find((b) => b.textContent === 'Discard draft').click(); true`);
      await page.eval(`document.querySelector('[data-focus="editor-back"]').click(); true`);
      await page.waitFor(`document.querySelector('.doc-editor').hidden`);
      // The overview's Spec section: the diff of the two stored copies.
      await page.eval(`document.querySelector('[data-focus="tab:overview"]').click(); true`);
      await page.waitFor(`!document.querySelector('.feature-overview').hidden && !!document.querySelector('[data-focus="diff-go"]')`);
      await page.eval(`document.querySelector('[data-focus="diff-go"]').click(); true`);
      await page.waitFor(`/added/.test(document.querySelector('.spec-diff [role=status]').textContent)`, 3000).catch(() => {});
      check(await page.eval(`(() => {
        const d = document.querySelector('.spec-diff');
        const lines = [...d.querySelectorAll('.diff-line')];
        return /markers bring in D1/.test(d.querySelector('[role=status]').textContent)
          && lines.some((l) => l.dataset.change === 'added' && l.textContent.includes('Added, line') && l.querySelector('.diff-sign').textContent === '+')
          && lines.some((l) => l.dataset.change === 'removed' && l.textContent.includes('Removed, line'))
          && /the newer publish adds D1/.test(d.textContent)
          && window.__tracker.calls.filter((c) => c.url === '/v1/work/features/spec/copy').length === 2;
      })()`), `${tag}: the diff reads both stored copies and says, in words and marks, what each change brings in`);
      await axe(`spec diff ${theme}`);
      // The publish dialog: the commit ingest read ticks its markers, and the preview runs the fold's own publish.
      await page.eval(`document.querySelector('[data-focus="publish"]').click(); true`);
      await page.waitFor(`!!document.querySelector('dialog.publish-dialog[open] [data-focus="publish-use-read"]')`);
      await page.eval(`document.querySelector('[data-focus="publish-use-read"]').click(); true`);
      check(await page.eval(`document.querySelector('#cover-1').checked && /Ticked from the kbl markers/.test(document.querySelector('#publish-from').textContent) && document.querySelector('#publish-commit').value === '${'c'.repeat(40)}'`), `${tag}: the commit ingest read ticks the decisions its markers name`);
      check(await page.eval(`/opens no split/.test(document.querySelector('.publish-preview').textContent)`), `${tag}: after the first commit the preview says publishing opens no split`);
      await page.eval(`document.querySelector('#publish-resplit').click(); true`);
      check(await page.eval(`/opens the split item/.test(document.querySelector('.publish-preview').textContent) && /depth 1/.test(document.querySelector('.publish-preview').textContent)`), `${tag}: Split the work again previews the split item, its depth and the budget`);
      await axe(`publish preview ${theme}`);
      await press(page, 'Escape');
      check(!(await page.eval(`window.__tracker.calls.some((c) => c.url === '/v1/work/features/spec/publish')`)), `${tag}: the preview and the markers send nothing`);
    }
  }

  // Proposed links: an analysis agent's proposals on the Artifacts tab. Accept is off with the fold's own reason when
  // it would be refused, Reject asks for a reason in place, and the palette takes the keyboard to the queue.
  {
    for (const theme of ['dark', 'light']) {
      const tag = `${theme} proposed links`;
      await open(`${connected}&view=features&feature=ft-1&tab=artifacts`, { log: featureLog(), theme, width: 1280, height: 900 });
      await page.waitFor(live);
      await page.waitFor(`!!document.querySelector('[data-focus=sign-in]')`);
      await page.eval(`(() => {
        const by = { by: 'w1', item: 'fx-a', attempt: 1, at_ms: 1 };
        window.__ft.analysis = 'fx-a';
        window.__ft.links = [
          { q: 1, link: { what: 'edge', item: 'gh-2220', on: 'gh-2219' }, reason: 'gh-2220 reads what gh-2219 changes', docs: [1], at: 5, state: { state: 'open' }, ...by },
          { q: 2, link: { what: 'item_code', item: 'gh-2219', repo: 'GetFelix/felix', symbol: 'felix::retention' }, reason: 'it changes retention', docs: [], at: 6, state: { state: 'open' }, refused: 'not_yet', ...by },
          { q: 3, link: { what: 'doc_rel', from: 1, to: 3, rel: 'references' }, reason: 'the API cites the spec', docs: [], at: 7, state: { state: 'open' }, ...by },
        ];
        return true;
      })()`);
      await page.eval(`document.querySelector('[data-focus=sign-in]').click(); true`);
      await page.waitFor(`!!document.querySelector('#tracker-token')`);
      await page.eval(`document.querySelector('#tracker-token').value = 'person-token'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
      await page.waitFor(`document.querySelectorAll('.link-row').length === 3`);
      check(await page.eval(`(() => {
        const s = document.querySelector('.docs-links');
        const row = (q) => s.querySelector('.link-row[data-link="' + q + '"]');
        return s.tagName === 'SECTION' && /\\(3 open\\)/.test(s.querySelector('h3').textContent) && s.textContent.includes('fx-a')
          && row(1).textContent.includes('gh-2220 waits for gh-2219') && row(1).textContent.includes('Cites api/orders.yaml')
          && row(3).textContent.includes('api/orders.yaml references docs/retention.md')
          && !s.querySelector('[data-focus="analysis-request"]');
      })()`), `${tag}: the queue names what each proposal adds, the agent's reason and the docs it cites`);
      check(await page.eval(`(() => {
        const b = document.querySelector('[data-focus="link-accept:2"]');
        const why = document.getElementById(b.getAttribute('aria-describedby'));
        return b.getAttribute('aria-disabled') === 'true' && /code index/.test(why.textContent) && !why.hidden && document.querySelector('[data-focus="link-reject:2"]').getAttribute('aria-disabled') === null;
      })()`), `${tag}: Accept of a code link is off and says why, and Reject stays open`);
      await axe(`proposed links ${theme}`);
      await shoot(`links-${theme}`);
      await page.eval(`document.querySelector('[data-focus="link-accept:1"]').click(); true`);
      await page.waitFor(`document.querySelector('.link-row[data-link="1"]')?.dataset.state === 'accepted'`, 3000).catch(() => {});
      check(await page.eval(`(() => {
        const c = window.__tracker.calls.findLast((c) => c.url === '/v1/work/features/analysis/accept');
        return c?.body.feature === 'ft-1' && c.body.proposal === 1 && !('reason' in c.body) && document.querySelector('.link-row[data-link="1"]').textContent.includes('Accepted by maintainer');
      })()`), `${tag}: Accept sends the proposal to the accept route and the queue shows it accepted`);
      await page.eval(`document.querySelector('[data-focus="link-reject:3"]').click(); true`);
      await page.waitFor(`document.activeElement?.dataset.focus === 'link-reason:3'`, 3000).catch(() => {});
      check(await page.eval(`document.activeElement?.dataset.focus === 'link-reason:3' && document.activeElement.labels[0].textContent === 'Why reject it'`), `${tag}: Reject asks for a reason in place, with the keyboard in a labelled box`);
      await axe(`reject link ${theme}`);
      await page.eval(`document.querySelector('form.link-reject').requestSubmit(); true`);
      check(await page.eval(`document.querySelector('form.link-reject .field-error').textContent.length > 0 && !window.__tracker.calls.some((c) => c.url === '/v1/work/features/analysis/reject')`), `${tag}: a reject with no reason says so and sends nothing`);
      await page.eval(`(() => { const i = document.querySelector('[data-focus="link-reason:3"]'); i.value = 'The spec does not cite the API'; document.querySelector('form.link-reject').requestSubmit(); return true; })()`);
      await page.waitFor(`document.querySelector('.link-row[data-link="3"]')?.dataset.state === 'rejected'`, 3000).catch(() => {});
      check(await page.eval(`(() => {
        const c = window.__tracker.calls.findLast((c) => c.url === '/v1/work/features/analysis/reject');
        return c?.body.proposal === 3 && c.body.reason === 'The spec does not cite the API' && !document.querySelector('form.link-reject') && document.activeElement?.dataset.focus === 'links-title';
      })()`), `${tag}: the reject sends its reason, the queue shows it rejected, and the keyboard goes back to the queue`);
      // The palette reaches the queue from another tab.
      await page.eval(`document.querySelector('[data-focus="tab:overview"]').click(); true`);
      await page.waitFor(`!document.querySelector('.feature-overview').hidden`);
      await press(page, 'k', MOD);
      for (const ch of 'proposed') await press(page, ch);
      await page.waitFor(`[...document.querySelectorAll('.palette-row')].some((r) => r.textContent.includes('Show proposed links'))`, 3000).catch(() => {});
      await page.eval(`[...document.querySelectorAll('.palette-row')].find((r) => r.textContent.includes('Show proposed links')).click(); true`);
      await page.waitFor(`document.activeElement?.dataset.focus === 'links-title'`, 3000).catch(() => {});
      check(await page.eval(`location.search.includes('tab=artifacts') && document.activeElement?.dataset.focus === 'links-title'`), `${tag}: Show proposed links in the palette opens the Artifacts tab with the keyboard on the queue`);
    }
  }

  // Flowcharts: a flow doc's bound steps on the Artifacts tab, each with the items that change its file at their recorded
  // status as a word and a mark, labels that are markup kept as text, the overlay following a live record in place, the
  // editor's list-form preview with the source as text, and the palette entry. The drawn diagram is not built: both say so.
  {
    for (const theme of ['dark', 'light']) {
      const tag = `${theme} flowcharts`;
      await open(`${connected}&view=features&feature=ft-1&tab=artifacts`, { log: flowLog(), theme, width: 1280, height: 900 });
      await page.waitFor(live);
      await page.waitFor(`!!document.querySelector('[data-focus=sign-in]')`);
      await page.eval(`(() => {
        window.__ft.docs.push({ a: 4, kind: 'flow', repo: 'GetFelix/felix', path: 'docs/order.mmd', title: 'Order flow', by: 'maintainer', read: { commit: '7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3', digest: 'sha256:x', bytes: 120, found: { ops: 0, defs: 0, refs: 0, sections: 0, covers: [], nodes: 3 } }, error: null, failing: false });
        return true;
      })()`);
      await page.eval(`document.querySelector('[data-focus=sign-in]').click(); true`);
      await page.waitFor(`!!document.querySelector('#tracker-token')`);
      await page.eval(`document.querySelector('#tracker-token').value = 'person-token'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
      await page.waitFor(`document.querySelectorAll('.docs-flows .flow-step').length === 3`, 3000).catch(() => {});
      check(await page.eval(`(() => {
        const s = document.querySelector('.docs-flows');
        const step = (id) => s.querySelector('.flow-step[data-step="' + id + '"]');
        const status = (id) => step(id).querySelector('.flow-status').textContent.trim();
        return s.tagName === 'SECTION' && s.querySelector('h3').textContent.startsWith('Flowcharts') && s.querySelector('.flow-not-drawn').textContent.includes('not built yet')
          && status('A') === '◐ In progress' && status('B') === '· Not started' && status('C') === '○ No items'
          && step('A').querySelector('.flow-item[data-item="fl1"] .flow-item-status').textContent.trim() === '‖ Held'
          && step('A').textContent.includes('api/orders.yaml#GET /orders') && step('C').textContent.includes('is not linked to this feature')
          && s.querySelector('.flow-github').href === 'https://github.com/GetFelix/felix/blob/7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3/docs/order.mmd'
          && document.querySelector('[data-doc="4"]').textContent.includes('3 bound steps');
      })()`), `${tag}: each bound step shows its file, its status and its items' status as a word and a mark, and says the drawing is not built`);
      check(await page.eval(`(() => {
        const s = document.querySelector('.docs-flows');
        return !s.querySelector('img, script') && s.querySelector('.flow-item[data-item="fl2"]').textContent.includes(${JSON.stringify(FLOW_HOSTILE)})
          && s.querySelector('.flow-step[data-step="C"]').textContent.includes(${JSON.stringify(FLOW_HOSTILE)});
      })()`), `${tag}: an item title and a section that are markup show as text and make no element`);
      await axe(`flowcharts ${theme}`);
      await shoot(`flowcharts-${theme}`);
      // A record that puts fl1 on a person's question turns step A blocked in place; what is typed in a form stays.
      await page.eval(`(() => { const i = document.querySelector('form[aria-label="Link an artifact"] input[placeholder="owner/name"]'); i.value = 'GetFelix/typed'; return true; })()`);
      await page.eval(`window.__push({ v: 31, actor: 'agent', by: 'w1', at_ms: 1800000000000, kind: 'question', item: 'fl1', attempt: 1, text: { text: 'Which page size?' }, options: ['50', '100'], default: '50' }); true`);
      await page.waitFor(`document.querySelector('.flow-step[data-step="A"] .flow-status')?.textContent.trim() === '■ Blocked'`, 3000).catch(() => {});
      check(await page.eval(`document.querySelector('.flow-step[data-step="A"] .flow-status').textContent.trim() === '■ Blocked' && document.querySelector('.flow-item[data-item="fl1"] .flow-item-status').textContent.trim() === '? Needs you' && document.querySelector('form[aria-label="Link an artifact"] input[placeholder="owner/name"]').value === 'GetFelix/typed'`), `${tag}: a live record moves the step to its items' new status, and the forms keep what was typed`);
      // The palette reaches the flowcharts from another tab.
      await page.eval(`document.querySelector('[data-focus="tab:overview"]').click(); true`);
      await page.waitFor(`!document.querySelector('.feature-overview').hidden`);
      await press(page, 'k', MOD);
      for (const ch of 'flowcharts') await press(page, ch);
      await page.waitFor(`[...document.querySelectorAll('.palette-row')].some((r) => r.textContent.includes('Show flowcharts'))`, 3000).catch(() => {});
      await page.eval(`[...document.querySelectorAll('.palette-row')].find((r) => r.textContent.includes('Show flowcharts')).click(); true`);
      await page.waitFor(`document.activeElement?.dataset.focus === 'flows-title'`, 3000).catch(() => {});
      check(await page.eval(`location.search.includes('tab=artifacts') && document.activeElement?.dataset.focus === 'flows-title'`), `${tag}: Show flowcharts in the palette opens the Artifacts tab with the keyboard on the flowcharts`);
      // The editor's preview: the list form of an unsaved text against the page's fold, the unsupported features named
      // with the way to GitHub, every label as text, and the source as text.
      await page.eval(`document.querySelector('[data-focus="open:4"]').click(); true`);
      await page.waitFor(`!document.querySelector('.doc-editor').hidden && document.activeElement === document.querySelector('.editor-text')`, 3000).catch(() => {});
      await page.send('Input.insertText', { text: `flowchart LR\n  %% kbl A -> api/orders.yaml#GET /orders\n  %% kbl Z ->\n  A["${FLOW_HOSTILE}"] -->|<script>alert(1)</script>| B\n  click A "javascript:alert(1)"\n` });
      await page.eval(`document.querySelector('[data-focus="editor-preview"]').click(); true`);
      await page.waitFor(`!!document.querySelector('.editor-preview .flow-preview')`, 3000).catch(() => {});
      check(await page.eval(`(() => {
        const p = document.querySelector('.editor-preview');
        const u = p.querySelector('.flow-unsupported');
        return !p.hidden && p.querySelector('.flow-not-drawn').textContent.includes('not built yet')
          && u.querySelector('p').textContent === 'This diagram uses features KBL does not draw. Open on GitHub.'
          && u.querySelector('a').href === 'https://github.com/GetFelix/felix/blob/7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3/docs/order.mmd'
          && u.textContent.includes('Line 4: HTML in a label') && u.textContent.includes('Line 5: a click handler')
          && !!p.querySelector('.flow-step[data-step="A"] .flow-item[data-item="fl1"]') && p.querySelector('.flow-problems').textContent.includes('Line 3:');
      })()`), `${tag}: the preview lists the bound steps with their items, names what it does not draw with the way to GitHub, and lists the binding problems`);
      check(await page.eval(`(() => {
        const p = document.querySelector('.editor-preview');
        return !p.querySelector('img, script') && p.querySelector('.flow-nodes').textContent.includes(${JSON.stringify(FLOW_HOSTILE)})
          && p.querySelector('.flow-edges').textContent.includes('<script>alert(1)</script>') && p.querySelector('.flow-source').textContent.includes('click A')
          && p.querySelector('.flow-source').children.length === 0;
      })()`), `${tag}: labels and the source that are markup show as text and make no element`);
      await axe(`flow preview ${theme}`);
      await shoot(`editor-flow-${theme}`);
      await page.eval(`document.querySelector('[data-focus="editor-discard"]').click(); true`);
      await page.waitFor(`document.querySelector('dialog.editor-guard[open]')`, 3000).catch(() => {});
      await page.eval(`[...document.querySelectorAll('dialog.editor-guard[open] button')].find((b) => b.textContent === 'Discard draft').click(); true`);
      await page.eval(`document.querySelector('[data-focus="editor-back"]').click(); true`);
      await page.waitFor(`document.querySelector('.doc-editor').hidden && !document.querySelector('.docs-body').hidden`, 3000).catch(() => {});
    }
  }

  // Code: the Artifacts tab's Code section with a repo's call graph in force, two items that link one symbol, a symbol that
  // is markup kept as text, the search with its Use, a link that shows on the next read, and the slice around the links
  // drawn with the core's placement and listed in words under the drawing.
  {
    const RETAIN = 'rust-analyzer cargo felix 0.4.0 orders/retain().';
    for (const theme of ['dark', 'light']) {
      const tag = `${theme} code`;
      await open(`${connected}&view=features&feature=ft-1&tab=artifacts`, { log: featureLog(), theme, width: 1280, height: 900 });
      await page.waitFor(live);
      await page.waitFor(`!!document.querySelector('[data-focus=sign-in]')`);
      await page.eval(`(() => {
        const s = window.__slice;
        window.__ft.code = {
          repos: [{ repo: 'GetFelix/felix', index: { commit: s.commit, digest: s.index, symbols: 4, edges: 3, at: 7 }, error: null, analysis: { at: 9, edges: 3, overlaps: 1, slice: 'b-s' }, analysed: true }],
          links: [
            { item: 'gh-2219', title: null, repo: 'GetFelix/felix', symbol: ${JSON.stringify(RETAIN)}, by: 'maintainer', proposal: null },
            { item: 'gh-2220', title: null, repo: 'GetFelix/felix', symbol: ${JSON.stringify(RETAIN)}, by: 'maintainer', proposal: 2 },
            { item: 'gh-2220', title: null, repo: 'GetFelix/felix', symbol: ${JSON.stringify(CODE_HOSTILE)}, by: 'maintainer', proposal: null },
          ],
          overlaps: [{ a: 'gh-2219', b: 'gh-2220', symbol: ${JSON.stringify(RETAIN)} }],
          version: 3,
        };
        window.__ft.symbols = s.nodes.map((n) => ({ symbol: n.symbol, file: n.file, line: n.line }));
        window.__ft.slice = s;
        return true;
      })()`);
      await page.eval(`document.querySelector('[data-focus=sign-in]').click(); true`);
      await page.waitFor(`!!document.querySelector('#tracker-token')`);
      await page.eval(`document.querySelector('#tracker-token').value = 'person-token'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
      await page.waitFor(`document.querySelectorAll('.docs-code .code-link-row').length === 3`, 3000).catch(() => {});
      check(await page.eval(`(() => {
        const s = document.querySelector('.docs-code');
        const repo = s.querySelector('.code-repo[data-repo="GetFelix/felix"]');
        const rows = [...s.querySelectorAll('.code-link-row')].map((r) => r.textContent);
        return s.tagName === 'SECTION' && s.querySelector('h3').textContent.startsWith('Code')
          && repo.textContent.includes('Call graph of 5d2c0a7: 4 symbols, 3 calls.') && repo.textContent.includes('3 code edges and 1 overlap from the latest links.')
          && rows.length === 3 && rows[0].includes('gh-2219 changes orders/retain()') && rows[1].includes('accepted from L2 by maintainer')
          && s.querySelector('.docs-overlaps').textContent.includes('gh-2219 and gh-2220 both change orders/retain().');
      })()`), `${tag}: each repo says which call graph is in force and whether the code edges are current, and each link and overlap is listed`);
      check(await page.eval(`(() => {
        const s = document.querySelector('.docs-code');
        const row = [...s.querySelectorAll('.code-link-row')].find((r) => r.querySelector('code[title]').title === ${JSON.stringify(CODE_HOSTILE)});
        return !s.querySelector('img, script') && !!row && row.querySelector('button').getAttribute('aria-label').endsWith(${JSON.stringify(CODE_HOSTILE)});
      })()`), `${tag}: a symbol that is markup is kept as text, in the row's title and its Remove label, and makes no element`);
      await axe(`code ${theme}`);
      await shoot(`code-${theme}`);
      // The search finds symbols by their short name; Use puts the full symbol in the form, and the link lands.
      await page.eval(`(() => { const q = document.querySelector('[data-focus="code-query"]'); q.value = 'orders/'; document.querySelector('[data-focus="code-search"]').click(); return true; })()`);
      await page.waitFor(`document.querySelectorAll('.code-hit').length === 3`, 3000).catch(() => {});
      check(await page.eval(`[...document.querySelectorAll('.code-hit code')].map((c) => c.textContent).join(',') === 'orders/purge(),orders/retain(),orders/sweep()'`), `${tag}: a search by short name lists the matching symbols with where each is defined`);
      await page.eval(`[...document.querySelectorAll('.code-hit')].find((li) => li.querySelector('code').textContent === 'orders/sweep()').querySelector('button').click(); true`);
      await page.waitFor(`document.activeElement?.dataset.focus === 'code-symbol'`, 3000).catch(() => {});
      check(await page.eval(`document.activeElement?.dataset.focus === 'code-symbol' && document.activeElement.value === 'rust-analyzer cargo felix 0.4.0 orders/sweep().'`), `${tag}: Use puts the full symbol in the form with the keyboard on it`);
      await page.eval(`document.querySelector('form[aria-label="Link an item to code"]').requestSubmit(); true`);
      await page.waitFor(`document.querySelectorAll('.docs-code .code-link-row').length === 4`, 3000).catch(() => {});
      check(await page.eval(`(() => {
        const call = window.__tracker.calls.find((c) => c.url === '/v1/work/features/code/link');
        return document.querySelectorAll('.docs-code .code-link-row').length === 4 && !!call && call.body.symbol === 'rust-analyzer cargo felix 0.4.0 orders/sweep().' && call.body.item === 'gh-2219' && call.body.repo === 'GetFelix/felix';
      })()`), `${tag}: the link is sent with the full symbol and shows on the next read`);
      // The slice: why each code edge holds, the drawing, every call in words, and the symbols the graph lacks.
      await page.eval(`document.querySelector('[data-focus="code-slice:GetFelix/felix"]').click(); true`);
      await page.waitFor(`document.querySelectorAll('.code-slice svg .gnode').length === window.__slice.nodes.length`, 3000).catch(() => {});
      check(await page.eval(`(() => {
        const c = document.querySelector('.code-slice');
        const paths = [...c.querySelectorAll('.code-paths li')].map((l) => l.textContent);
        return c.querySelectorAll('svg .gnode').length === window.__slice.nodes.length && c.querySelectorAll('svg .gnode.code-linked').length === window.__slice.nodes.filter((n) => (n.items || []).length).length
          && paths.includes('t2 waits for t1: orders/purge() calls orders/sweep() calls orders/retain().') && paths.includes('t3 waits for t2: users/get() calls orders/purge().')
          && c.querySelector('.code-calls summary').textContent.startsWith('Every call drawn') && c.textContent.includes('Not in the call graph, so no edge: t5 billing/charge()')
          && document.querySelector('[data-focus="code-slice:GetFelix/felix"]').getAttribute('aria-expanded') === 'true' && !c.querySelector('img, script');
      })()`), `${tag}: the slice is drawn as boxes with the linked symbols marked, and each code edge's call path, every call and the symbols not in the graph are listed in words`);
      await axe(`code slice ${theme}`);
      await shoot(`code-slice-${theme}`);
    }
  }

  // Feature spaces: the list, a feature page signed out and as two people, the commit panel and its refusals,
  // the propose form and the keys. Buttons that cannot act stay in the page, say why and are never the only guard.
  {
    const FEATURE = `${connected}&view=features`;
    const PAGE = `${FEATURE}&feature=ft-1`;
    const stopsOnPage = async () => {
      await page.eval(`document.activeElement?.blur(); window.scrollTo(0, 0); true`);
      const stops = [];
      for (let i = 0; i < 90; i++) {
        await press(page, 'Tab');
        const stop = await page.eval(`(() => {
          const el = document.activeElement;
          if (!el || el === document.body) return null;
          const seen = (e) => { const c = getComputedStyle(e); return (c.outlineStyle !== 'none' && parseFloat(c.outlineWidth) > 0) || c.boxShadow !== 'none'; };
          const ring = seen(el) || (el.closest('.search') ? seen(el.closest('.search')) : false);
          const r = el.getBoundingClientRect();
          return { name: el.tagName.toLowerCase() + (el.className ? '.' + String(el.className).split(' ')[0] : ''), ring, onscreen: r.width > 0 && r.height > 0 };
        })()`);
        if (!stop) break;
        stops.push(stop);
        if (stops.length > 3 && stop.name === stops[0].name && (await focused('.skip'))) break;
      }
      return stops;
    };
    for (const theme of ['dark', 'light']) {
      await open(FEATURE, { log: featureLog(), theme });
      await page.waitFor(live);
      await page.waitFor(`document.querySelectorAll('.feature-row').length === 1`);
      check(await page.eval(`document.querySelector('.topbar h1').textContent === 'Features' && document.querySelector('.nav a[data-view=features]').getAttribute('aria-current') === 'page' && document.querySelector('.nav a[data-view=features] .count').textContent === '1'`), `${theme}: Features names itself, is current in the sidebar and counts the feature`);
      check(await page.eval(`(() => { const r = document.querySelector('.feature-row'); return r.querySelector('.light').textContent.trim() === '■ Red' && r.textContent.includes('Retention windows') && r.textContent.includes('1 open proposal'); })()`), `${theme}: a row shows the light as a word and a shape, with the first reasons`);
      await axe(`features list ${theme}`);
      await shoot(`features-list-${theme}`);
      await open(PAGE, { log: featureLog(), theme });
      await page.waitFor(live);
      await page.waitFor(`!!document.querySelector('.feature-name')`);
      check(await page.eval(`document.querySelector('.topbar h1').textContent === 'Retention windows' && document.querySelectorAll('.condition').length === 8 && !!document.querySelector('.condition[data-ok=false]')`), `${theme}: the page lists every condition of the light with a tick or a cross`);
      check(await page.eval(`document.querySelectorAll('.ruling:not(.replaced-ruling)').length === 1 && document.querySelector('.writeback').textContent.includes('Not posted upstream: no write access') && document.querySelectorAll('.proposal').length === 1 && document.querySelectorAll('.thread-entry').length === 2`), `${theme}: decisions, a failed write-back, the proposal and the thread are shown`);
      check(await page.eval(`(() => { const b = document.querySelector('[data-focus=commit]'); return b.getAttribute('aria-disabled') === 'true' && document.getElementById(b.getAttribute('aria-describedby')).textContent === 'Sign in to act.' && !document.querySelector('[data-focus="retry:1"]'); })()`), `${theme}: signed out, Commit stays in the page and says why, and Retry is not offered`);
      await axe(`feature page signed out ${theme}`);
      await shoot(`feature-page-${theme}`);
      const stops = await stopsOnPage();
      const noRing = stops.filter((st) => !st.ring).map((st) => st.name);
      const hidden = stops.filter((st) => !st.onscreen).map((st) => st.name);
      check(stops.length >= 8, `${theme}: Tab reaches the feature page's controls (${stops.length} stops)`);
      check(noRing.length === 0, `${theme}: every feature page Tab stop shows a focus indicator${noRing.length ? ` (missing on ${[...new Set(noRing)].join(', ')})` : ''}`);
      check(hidden.length === 0, `${theme}: no feature page Tab stop is an invisible element${hidden.length ? ` (${[...new Set(hidden)].join(', ')})` : ''}`);
    }
    const signInAs = async (viewer) => {
      await open(PAGE, { log: featureLog() });
      await page.waitFor(live);
      await page.waitFor(`!!document.querySelector('.feature-name')`);
      await page.eval(`window.__ft.viewer = ${JSON.stringify(viewer)}; document.querySelector('[data-focus=sign-in]').click(); true`);
      await page.waitFor(`!!document.querySelector('#tracker-token')`);
      await page.eval(`document.querySelector('#tracker-token').value = 'person-token'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
      await page.waitFor(`!document.querySelector('.sign-in-dialog').open && !document.querySelector('[data-focus=sign-in]')`);
    };
    // A reviewer may comment and propose, and nothing else: the buttons say who to ask.
    await signInAs({ person: 'lee', role: 'reviewer', owner: false, decide: false, comment: true, propose: true, close: false, retry: false });
    await page.waitFor(`document.querySelector('[data-focus=commit]').getAttribute('aria-describedby') !== null && document.getElementById(document.querySelector('[data-focus=commit]').getAttribute('aria-describedby')).textContent !== 'Sign in to act.' && !document.querySelector('#propose-title').form.hidden`);
    check(await page.eval(`document.getElementById(document.querySelector('[data-focus=commit]').getAttribute('aria-describedby')).textContent === 'Only the owner or a decider can commit a decision.'`), 'a reviewer sees Commit disabled with the design’s reason');
    check(await page.eval(`['supersede:1', 'accept:1', 'reject:1', 'publish', 'close'].every((k) => document.querySelector('[data-focus="' + k + '"]').getAttribute('aria-disabled') === 'true') && !document.querySelector('[data-focus="retry:1"]') && document.querySelector('[data-focus=comment]') === null`), 'a reviewer: Supersede, Accept, Reject, Publish and Close are disabled and Retry is not offered');
    await page.eval(`document.querySelector('[data-focus=commit]').click(); true`);
    check(await page.eval(`!document.querySelector('dialog.decision-panel')?.open`), 'a disabled Commit opens nothing when pressed');
    await axe('feature page reviewer');
    // The propose form: bounds are named next to the field, and a good proposal goes to the person route.
    await page.eval(`document.querySelector('#propose-title').form.requestSubmit(); true`);
    check((await page.eval(`document.querySelector('#propose-title').form.querySelector('.field-error').textContent`)) === 'Write the title.' && (await focused('#propose-title')), 'an empty proposal names the title and puts the focus there');
    await page.eval(`(() => { const t = document.querySelector('#propose-title'); t.value = 'x'.repeat(121); t.dispatchEvent(new Event('input', { bubbles: true })); document.querySelector('#propose-text').value = 'body'; t.form.requestSubmit(); return true; })()`);
    check(await page.eval(`document.querySelector('#propose-title').form.querySelector('.field-error').textContent.includes('121 bytes; at most 120') && document.querySelector('#propose-title-count').hasAttribute('data-over')`), 'a title over 120 bytes is named and counted');
    await page.eval(`(() => { const t = document.querySelector('#propose-title'); t.value = 'Windows per tenant'; t.dispatchEvent(new Event('input', { bubbles: true })); document.querySelector('#propose-text').value = 'Keep a window for each tenant.'; t.form.requestSubmit(); return true; })()`);
    await page.waitFor(`window.__tracker.calls.some((c) => c.url === '/v1/work/features/rulings/propose')`);
    check(await page.eval(`JSON.stringify(window.__tracker.calls.findLast((c) => c.url === '/v1/work/features/rulings/propose')) === '{"url":"/v1/work/features/rulings/propose","auth":"Bearer person-token","body":{"feature":"ft-1","title":"Windows per tenant","text":"Keep a window for each tenant."}}'`), 'Propose sends the title and text to the person route with the viewer’s token');
    await page.waitFor(`document.querySelectorAll('.proposal').length === 2`);
    check(await page.eval(`document.querySelector('#propose-title').value === ''`), 'a sent proposal clears the form');
    // Keys: C writes to the thread, J and K walk it.
    await page.eval(`document.activeElement?.blur(); true`);
    await press(page, 'c');
    check(await focused('#feature-comment'), 'C focuses the comment box');
    await page.eval(`document.activeElement.blur(); true`);
    await press(page, 'j');
    check(await focused('.thread-entry'), 'J moves to a thread entry');
    await press(page, 'j');
    check(await page.eval(`document.activeElement?.dataset.entry === '2'`), 'J moves to the next entry and K back');
    await page.eval(`(() => { const c = document.querySelector('#feature-comment'); c.value = 'Agreed.'; c.dispatchEvent(new Event('input', { bubbles: true })); c.form.requestSubmit(); return true; })()`);
    await page.waitFor(`document.querySelectorAll('.thread-entry').length === 3`);
    check(await page.eval(`window.__tracker.calls.findLast((c) => c.url === '/v1/work/features/thread')?.body.kind === 'comment'`), 'a comment goes to the thread route');
    // Escape goes back to the list and the focus returns to the feature's row.
    await page.eval(`document.activeElement?.blur(); true`);
    await press(page, 'Escape');
    await page.waitFor(`!location.search.includes('feature=')`);
    check(await page.eval(`document.activeElement?.dataset.feature === 'ft-1'`), 'Escape returns to the list with the focus on the feature it left');

    // An owner decides: the commit panel by keyboard, its validation, a refusal that keeps what was typed, and the commit.
    await signInAs({ person: 'maintainer', role: 'org_admin', owner: true, decide: true, comment: true, propose: true, close: true, retry: true });
    await page.waitFor(`document.querySelector('[data-focus=commit]').getAttribute('aria-disabled') !== 'true'`);
    check(await page.eval(`['commit', 'supersede:1', 'publish', 'close', 'retry:1'].every((k) => document.querySelector('[data-focus="' + k + '"]').getAttribute('aria-disabled') !== 'true') && !!document.querySelector('[data-focus="accept:1"]') && !!document.querySelector('[data-focus="reject:1"]')`), 'an owner has Commit, Supersede, Accept, Reject, Publish, Close and Retry enabled');
    await page.eval(`document.activeElement?.blur(); true`);
    await press(page, 'd');
    await page.waitFor(`document.querySelector('dialog.decision-panel')?.open`);
    check(await focused('#decision-title-field'), 'D opens the commit panel with the focus in its title');
    await page.eval(`document.querySelector('dialog.decision-panel form').requestSubmit(); true`);
    check((await page.eval(`document.querySelector('dialog.decision-panel .field-error').textContent`)) === 'Write the title.' && (await focused('#decision-title-field')), 'an empty commit names the title and keeps the panel open');
    const fill = (title, text) => page.eval(`(() => { for (const [id, v] of [['decision-title-field', ${JSON.stringify(title)}], ['decision-text', ${JSON.stringify(text)}]]) { const e = document.getElementById(id); e.value = v; e.dispatchEvent(new Event('input', { bubbles: true })); } return true; })()`);
    await fill('Windows apply on rollover', 'A window is checked when a segment rolls over.');
    check(await page.eval(`document.querySelector('dialog.decision-panel .frozen').textContent.includes('A window is checked') && document.querySelector('dialog.decision-panel .preview').textContent.includes('frozen once committed') && !!document.querySelector('#built-gh-2219')`), 'the panel previews the frozen text and lists the built items');
    await axe('commit panel');
    await shoot('commit-panel-dark');
    await page.eval(`window.__ft.refuse = { error: 'refused: rulings_moved', why: 'rulings_moved', version: 99, rulings: [{ n: 1, title: 'Segment-level windows' }], current: [1] }; document.querySelector('dialog.decision-panel form').requestSubmit(); true`);
    await page.waitFor(`!document.querySelector('dialog.decision-panel .moved').hidden`);
    check(await page.eval(`document.querySelector('dialog.decision-panel .moved').textContent.includes('Decisions changed while you were writing. Review and commit again.') && document.getElementById('decision-text').value === 'A window is checked when a segment rolls over.' && document.querySelector('dialog.decision-panel').open`), 'rulings_moved keeps the panel and what was typed, and shows the decisions that changed');
    await page.eval(`window.__ft.refuse = { error: 'refused: too_many_rulings', why: 'too_many_rulings' }; document.querySelector('dialog.decision-panel form').requestSubmit(); true`);
    await page.waitFor(`document.querySelector('dialog.decision-panel .field-error').textContent !== ''`);
    check(await page.eval(`document.querySelector('dialog.decision-panel .field-error').textContent.includes('refused: too_many_rulings')`), 'a refusal shows the tracker’s own words');
    await page.eval(`window.__ft.refuse = null; document.querySelector('dialog.decision-panel form').requestSubmit(); true`);
    await page.waitFor(`window.__tracker.calls.some((c) => c.url === '/v1/work/features/rulings/commit' && c.body.title === 'Windows apply on rollover') && !document.querySelector('dialog.decision-panel').open`);
    check(await page.eval(`window.__tracker.calls.findLast((c) => c.url === '/v1/work/features/rulings/commit').auth === 'Bearer person-token'`), 'Commit sends the typed decision with the viewer’s token');
    await page.waitFor(`document.querySelectorAll('.ruling:not(.replaced-ruling)').length === 2`);
    check(await focused('[data-focus=commit]'), 'after a commit the focus is back on the Commit button');
    // Retry puts the failed write-back back in the queue, and Publish takes a commit or a link to one.
    await page.eval(`document.querySelector('[data-focus="retry:1"]').click(); true`);
    await page.waitFor(`window.__tracker.calls.some((c) => c.url === '/v1/work/features/rulings/writeback/retry')`);
    await page.waitFor(`document.querySelector('.writeback').textContent.includes('Waiting to be posted upstream')`);
    check(true, 'Retry sends the ruling and the write-back shows it is queued');
    await page.eval(`document.querySelector('[data-focus=publish]').click(); true`);
    await page.waitFor(`document.querySelector('dialog.publish-dialog')?.open`);
    check(await focused('#publish-commit'), 'Publish commit opens with the focus in the commit field');
    await page.eval(`document.getElementById('publish-commit').value = 'main'; document.querySelector('dialog.publish-dialog form').requestSubmit(); true`);
    check(await page.eval(`document.querySelector('dialog.publish-dialog .field-error').textContent === 'Enter a 40-character commit id, or a link to a commit.'`), 'a branch name is refused in the dialog before anything is sent');
    await page.eval(`document.getElementById('publish-commit').value = 'https://github.com/GetFelix/felix/commit/8d2fab5c3e4a516273849506b7c8d9e0f1a2b3c4'; document.querySelector('dialog.publish-dialog form').requestSubmit(); true`);
    await page.waitFor(`window.__tracker.calls.some((c) => c.url === '/v1/work/features/spec/publish')`);
    check(await page.eval(`(() => { const c = window.__tracker.calls.findLast((x) => x.url === '/v1/work/features/spec/publish'); return c.body.commit === '8d2fab5c3e4a516273849506b7c8d9e0f1a2b3c4' && c.body.covers.join() === '1,2'; })()`), 'a pasted commit link is sent as the 40-hex commit, covering the decisions no commit covered');
    clean();

    // Making a feature in the page: New feature is for a triager or above, the form checks its fields and shows the tracker's
    // refusal in place, a created feature opens, its spec is linked from the page, and the budget and owner can change.
    for (const theme of ['dark', 'light']) {
      const signInList = async (viewer, create) => {
        await open(FEATURE, { log: featureLog(), theme });
        await page.waitFor(live);
        await page.waitFor(`document.querySelectorAll('.feature-row').length === 1`);
        await page.eval(`window.__ft.viewer = ${JSON.stringify(viewer)}; window.__ft.create = ${create}; document.querySelector('[data-focus=sign-in]').click(); true`);
        await page.waitFor(`!!document.querySelector('#tracker-token')`);
        await page.eval(`document.querySelector('#tracker-token').value = 'person-token'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
        await page.waitFor(`!document.querySelector('.sign-in-dialog').open`);
      };
      const typed = (id, value) => page.eval(`(() => { const e = document.getElementById(${JSON.stringify(id)}); e.value = ${JSON.stringify(value)}; e.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`);
      const dialogStops = async (sel) => {
        const stops = [];
        for (let i = 0; i < 16; i++) {
          await press(page, 'Tab');
          stops.push(await page.eval(`(() => {
            const el = document.activeElement;
            const c = getComputedStyle(el);
            return { inside: !!el.closest(${JSON.stringify(sel)}), ring: (c.outlineStyle !== 'none' && parseFloat(c.outlineWidth) > 0) || c.boxShadow !== 'none', name: el.tagName.toLowerCase() + (el.id ? '#' + el.id : '') };
          })()`));
        }
        return stops;
      };
      // Signed out the list says who can create; a person below triager is told the same.
      await open(FEATURE, { log: featureLog(), theme });
      await page.waitFor(`document.querySelectorAll('.feature-row').length === 1`);
      check(await page.eval(`!document.querySelector('[data-focus=new-feature]') && document.querySelector('.create-notice').textContent.includes('Sign in as a triager or above')`), `${theme}: signed out, the list has no New feature button and says to sign in`);
      await signInList({ person: 'lee', role: 'reviewer', owner: false, decide: false, comment: true, propose: true, close: false, retry: false }, false);
      await page.waitFor(`document.querySelector('.create-notice')?.textContent.includes('Only a triager or above can create a feature')`);
      check(await page.eval(`!document.querySelector('[data-focus=new-feature]')`), `${theme}: a reviewer has no New feature button and is told who can create one`);

      await signInList({ person: 'maintainer', role: 'org_admin', owner: true, decide: true, comment: true, propose: true, close: true, retry: true }, true);
      await page.waitFor(`!!document.querySelector('[data-focus=new-feature]')`);
      await axe(`features list with New feature ${theme}`);
      await page.eval(`document.querySelector('[data-focus=new-feature]').focus(); true`);
      await press(page, 'Enter');
      await page.waitFor(`document.querySelector('dialog.feature-create-dialog')?.open`);
      check(await page.eval(`document.activeElement === document.querySelector('dialog.feature-create-dialog input') && document.querySelector('dialog.feature-create-dialog').getAttribute('aria-labelledby') === 'feature-new-title'`), `${theme}: New feature opens a named dialog with the focus in the title`);
      check(await page.eval(`[...document.querySelectorAll('dialog.feature-create-dialog select option')].map((o) => o.value).join() === 'github,jira' && [...document.querySelectorAll('dialog.feature-create-dialog input')].find((i) => i.getAttribute('aria-describedby') === null) === undefined && document.querySelector('dialog.feature-create-dialog input[list]') !== null`), `${theme}: the source list is the team's sources, and every field has a hint it is described by`);
      check(await page.eval(`[...document.querySelectorAll('dialog.feature-create-dialog label')].every((l) => document.getElementById(l.htmlFor)) && [...document.querySelectorAll('dialog.feature-create-dialog input[type=text]')].find((i) => i.list && i.list.options.length && i.value === 'maintainer') !== undefined`), `${theme}: every field has a label and the owner starts as the signed-in person`);
      await axe(`new feature dialog ${theme}`);
      await shoot(`new-feature-${theme}`);
      const stops = await dialogStops('dialog.feature-create-dialog');
      check(stops.filter((st) => st.inside).length >= 9 && stops.every((st) => st.inside || st.name === 'body'), `${theme}: Tab cycles through the New feature dialog and never reaches the page behind it`);
      check(stops.filter((st) => st.inside).every((st) => st.ring), `${theme}: every New feature Tab stop shows a focus indicator`);
      // Fields are checked before anything is sent.
      await page.eval(`document.querySelector('dialog.feature-create-dialog form').requestSubmit(); true`);
      check(await page.eval(`document.querySelector('dialog.feature-create-dialog .field-error').textContent === 'Write the title.' && document.activeElement.getAttribute('aria-invalid') === 'true' && document.activeElement.getAttribute('aria-describedby').includes(document.querySelector('dialog.feature-create-dialog .field-error').id)`), `${theme}: an empty title is named, marked invalid and focused`);
      const ids = await page.eval(`[...document.querySelectorAll('dialog.feature-create-dialog input[type=text]')].map((i) => i.id)`);
      const [title, repo, owner, upstream, items, depth] = ids;
      await typed(title, 'Windows per tenant');
      await typed(repo, 'felix');
      await page.eval(`document.querySelector('dialog.feature-create-dialog form').requestSubmit(); true`);
      check(await page.eval(`document.querySelector('dialog.feature-create-dialog .field-error').textContent === 'The repo is OWNER/NAME, with no spaces.' && document.activeElement.id === ${JSON.stringify(repo)}`), `${theme}: a repo that is not OWNER/NAME is refused in the dialog`);
      await typed(repo, 'GetFelix/felix');
      await typed(items, '201');
      await page.eval(`document.querySelector('dialog.feature-create-dialog form').requestSubmit(); true`);
      check(await page.eval(`document.querySelector('dialog.feature-create-dialog .field-error').textContent.includes('1 to 200')`), `${theme}: items over the tracker's 200 are refused`);
      await typed(items, '80');
      check(await page.eval(`!window.__tracker.calls.some((c) => c.url === '/v1/work/features')`), `${theme}: nothing was sent while a field was wrong`);
      // The tracker's own refusal is shown in place and what was typed stays.
      await typed(owner, 'ghost');
      await page.eval(`window.__ft.refuse = { error: 'that person is not in this team', why: 'not_member' }; document.querySelector('dialog.feature-create-dialog form').requestSubmit(); true`);
      await page.waitFor(`document.querySelector('dialog.feature-create-dialog .field-error').textContent.includes('not in this team')`);
      check(await page.eval(`document.querySelector('dialog.feature-create-dialog').open && document.getElementById(${JSON.stringify(title)}).value === 'Windows per tenant'`), `${theme}: a refusal keeps the dialog and what was typed`);
      check(await page.eval(`(() => { const o = document.getElementById(${JSON.stringify(owner)}); const err = document.querySelector('dialog.feature-create-dialog .field-error'); return o.getAttribute('aria-invalid') === 'true' && o.getAttribute('aria-describedby').split(' ').includes(err.id); })()`), `${theme}: a refusal about the owner marks the owner invalid and ties the error to it`);
      await typed(owner, 'maintainer');
      check(await page.eval(`(() => { const o = document.getElementById(${JSON.stringify(owner)}); return !o.hasAttribute('aria-invalid') && !o.getAttribute('aria-describedby').includes('ff-error'); })()`), `${theme}: editing the owner clears the mark and the tie to the error`);
      await page.eval(`window.__ft.refuse = null; document.querySelector('dialog.feature-create-dialog form').requestSubmit(); true`);
      await page.waitFor(`!document.querySelector('dialog.feature-create-dialog').open && location.search.includes('feature=ft-2')`);
      check(await page.eval(`(() => { const c = window.__tracker.calls.findLast((x) => x.url === '/v1/work/features'); const { request_key, ...rest } = c.body; return c.auth === 'Bearer person-token' && JSON.stringify(rest) === JSON.stringify({ title: 'Windows per tenant', source: 'github', repo: 'GetFelix/felix', owner: 'maintainer', items: 80 }) && /^nf-[A-Za-z0-9-]{1,61}$/.test(request_key); })()`), `${theme}: Create sends the typed fields, and only those, with a request key and the viewer's token`);
      check(await page.eval(`(() => { const sent = window.__tracker.calls.filter((x) => x.url === '/v1/work/features'); return sent.length === 2 && sent[0].body.request_key === sent[1].body.request_key; })()`), `${theme}: a create sent again from the same dialog carries the same request key`);
      await page.waitFor(`!!document.querySelector('.feature-name') && document.querySelector('.feature-name').textContent === 'Windows per tenant'`);
      check(await focused('.feature-name') && (await page.eval(`document.querySelector('.announce').textContent.includes('Created Windows per tenant.')`)), `${theme}: the new feature opens with the focus on its name, and the creation is announced`);

      // Publish needs a spec, so the page says so and Link spec is the way in.
      await page.waitFor(`document.querySelector('[data-focus=link-spec]')?.getAttribute('aria-disabled') !== 'true'`);
      check(await page.eval(`(() => { const b = document.querySelector('[data-focus=publish]'); return b.getAttribute('aria-disabled') === 'true' && document.getElementById(b.getAttribute('aria-describedby')).textContent === 'Link the spec file first. Publish needs one.'; })()`), `${theme}: with no spec linked, Publish is off and says to link one`);
      await axe(`new feature page ${theme}`);
      await page.eval(`document.querySelector('[data-focus=link-spec]').click(); true`);
      await page.waitFor(`document.querySelector('dialog.feature-edit-dialog')?.open`);
      check(await page.eval(`document.activeElement.value === 'GetFelix/felix' && document.querySelector('dialog.feature-edit-dialog h2').textContent === 'Link the spec file'`), `${theme}: Link spec opens with the feature's repo filled in and the focus there`);
      await axe(`link spec dialog ${theme}`);
      const [specRepo, specPath] = await page.eval(`[...document.querySelectorAll('dialog.feature-edit-dialog input')].map((i) => i.id)`);
      await typed(specPath, '/docs/windows.md');
      await page.eval(`document.querySelector('dialog.feature-edit-dialog form').requestSubmit(); true`);
      check(await page.eval(`document.querySelector('dialog.feature-edit-dialog .field-error').textContent.includes('does not start with a slash') && document.activeElement.id === ${JSON.stringify(specPath)}`), `${theme}: a path that starts with a slash is refused in the dialog`);
      await typed(specPath, 'docs/windows.md');
      await page.eval(`window.__ft.refuse = { error: 'refused: no_change', why: 'no_change' }; document.querySelector('dialog.feature-edit-dialog form').requestSubmit(); true`);
      await page.waitFor(`document.querySelector('dialog.feature-edit-dialog .field-error').textContent.includes('That changes nothing.')`);
      await page.eval(`window.__ft.refuse = null; document.querySelector('dialog.feature-edit-dialog form').requestSubmit(); true`);
      await page.waitFor(`!document.querySelector('dialog.feature-edit-dialog').open && document.querySelector('.feature-spec code')?.textContent === 'docs/windows.md'`);
      check(await page.eval(`JSON.stringify(window.__tracker.calls.findLast((c) => c.url === '/v1/work/features/spec/link').body) === JSON.stringify({ feature: 'ft-2', repo: 'GetFelix/felix', path: 'docs/windows.md' })`), `${theme}: Link spec sends the feature, repo and path`);
      check(await focused('[data-focus=link-spec]') && (await page.eval(`document.querySelector('[data-focus=link-spec]').textContent === 'Change spec file…' && document.querySelector('[data-focus=publish]').getAttribute('aria-disabled') !== 'true' && document.querySelector('.announce').textContent === 'Linked the spec.'`)), `${theme}: after linking, the focus is back on the button, Publish is on and the link is announced`);

      // The owner and the budget.
      await page.eval(`document.querySelector('[data-focus=raise-budget]').click(); true`);
      await page.waitFor(`document.querySelector('dialog.feature-edit-dialog')?.open`);
      await page.eval(`document.querySelector('dialog.feature-edit-dialog form').requestSubmit(); true`);
      check(await page.eval(`document.querySelector('dialog.feature-edit-dialog .field-error').textContent === 'Give a new item count, a new depth, or both.'`), `${theme}: raising the budget with nothing filled in says what to give`);
      const [budgetItems] = await page.eval(`[...document.querySelectorAll('dialog.feature-edit-dialog input')].map((i) => i.id)`);
      await typed(budgetItems, '100');
      await page.eval(`window.__ft.refuse = { error: 'refused: budget_not_raised', why: 'budget_not_raised' }; document.querySelector('dialog.feature-edit-dialog form').requestSubmit(); true`);
      await page.waitFor(`document.querySelector('dialog.feature-edit-dialog .field-error').textContent !== 'Give a new item count, a new depth, or both.' && document.querySelector('dialog.feature-edit-dialog .field-error').textContent !== ''`);
      check(await page.eval(`document.querySelector('dialog.feature-edit-dialog .field-error').textContent.includes('budget_not_raised')`), `${theme}: the tracker's budget refusal is shown in the dialog`);
      await page.eval(`window.__ft.refuse = null; document.querySelector('dialog.feature-edit-dialog form').requestSubmit(); true`);
      await page.waitFor(`!document.querySelector('dialog.feature-edit-dialog').open`);
      check(await page.eval(`JSON.stringify(window.__tracker.calls.findLast((c) => c.url === '/v1/work/features/budget').body) === JSON.stringify({ feature: 'ft-2', items: 100 })`), `${theme}: Raise budget sends only the number given`);
      await page.eval(`document.querySelector('[data-focus=change-owner]').click(); true`);
      await page.waitFor(`document.querySelector('dialog.feature-edit-dialog')?.open`);
      const [newOwner] = await page.eval(`[...document.querySelectorAll('dialog.feature-edit-dialog input')].map((i) => i.id)`);
      await typed(newOwner, 'lee');
      await page.eval(`document.querySelector('dialog.feature-edit-dialog form').requestSubmit(); true`);
      await page.waitFor(`!document.querySelector('dialog.feature-edit-dialog').open && document.querySelector('.feature-head').textContent.includes('owner lee')`);
      check(await page.eval(`JSON.stringify(window.__tracker.calls.findLast((c) => c.url === '/v1/work/features/owner').body) === JSON.stringify({ feature: 'ft-2', owner: 'lee' })`), `${theme}: Change owner sends the new owner`);

      // Back on the list the new feature is there beside the first.
      await page.eval(`document.activeElement?.blur(); true`);
      await press(page, 'Escape');
      await page.waitFor(`!location.search.includes('feature=') && document.querySelectorAll('.feature-row').length === 2`);
      check(await page.eval(`[...document.querySelectorAll('.feature-row')].some((r) => r.textContent.includes('Windows per tenant') && r.textContent.includes('owner lee'))`), `${theme}: the new feature is listed with its owner`);
      await axe(`features list after create ${theme}`);
      clean();
    }

    // G then F from Home opens Features; the sidebar link and the palette do too.
    await open(connected, { log: featureLog() });
    await page.waitFor(live);
    await press(page, 'g');
    await press(page, 'f');
    await page.waitFor(`location.search.includes('view=features')`);
    check(await page.eval(`document.querySelector('.topbar h1').textContent === 'Features'`), 'G then F opens Features');
    await press(page, 'k', MOD);
    await page.waitFor(`document.querySelector('.palette-input')`);
    await page.eval(`(() => { const i = document.querySelector('.palette-input'); i.value = 'Go to feature: Retention'; i.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`);
    check(await page.eval(`document.querySelector('.palette-row .palette-label')?.textContent === 'Go to feature: Retention windows'`), 'the palette lists a feature to go to');
    await press(page, 'Enter');
    await page.waitFor(`location.search.includes('feature=ft-1')`);
    check(await page.eval(`document.activeElement?.classList.contains('feature-name')`), 'going to a feature puts the focus on its name');

    // Home's feature lights: signed out there are none; the owner sees the red feature, why, and a link to its page.
    for (const theme of ['dark', 'light']) {
      await open(connected, { log: featureLog(), theme });
      await page.waitFor(live);
      await page.waitFor(`!!document.querySelector('.home .flow-seg')`);
      check(await page.eval(`document.querySelector('.home-lights').hidden`), `${theme}: signed out, Home shows no feature lights`);
      await page.eval(`document.querySelector('.home-signin button').click(); true`);
      await page.waitFor(`!!document.querySelector('#tracker-token')`);
      await page.eval(`document.querySelector('#tracker-token').value = 'person-token'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
      await page.waitFor(`!document.querySelector('.home-lights').hidden`);
      // The sign-in dialog and the tracker's answer settle before Tab is pressed: a press while the dialog still closes lands nowhere.
      await page.waitFor(`!document.querySelector('.sign-in-dialog').open && window.__tracker.calls.some((c) => c.url === '/v1/work/features/mine')`);
      check(await page.eval(`(() => { const r = document.querySelector('.home-light'); return !!r && r.querySelector('.light').textContent.trim() === '■ Red' && r.textContent.includes('Retention windows') && r.textContent.includes('1 open proposal') && r.textContent.includes('1 open question') && r.querySelector('a').getAttribute('href').includes('feature=ft-1'); })()`), `${theme}: Home names the red feature, its light as a word and a shape, and why`);
      check(await page.eval(`window.__tracker.calls.some((c) => c.url === '/v1/work/features/mine' && c.auth === 'Bearer person-token')`), `${theme}: Home asks the tracker which features the person may decide`);
      check(await page.eval(`document.querySelector('.announce').getAttribute('aria-live') === 'polite'`), `${theme}: light changes go to a polite live region`);
      await axe(`home feature lights ${theme}`);
      await shoot(`home-lights-${theme}`);
      let stops = await stopsOnPage();
      if (stops.length === 0) stops = await stopsOnPage();
      const noRing = stops.filter((x) => !x.ring).map((x) => x.name);
      const hidden = stops.filter((x) => !x.onscreen).map((x) => x.name);
      check(stops.length >= 8, `${theme}: Tab reaches Home's controls (${stops.length} stops)`);
      check(noRing.length === 0, `${theme}: every Home Tab stop shows a focus indicator${noRing.length ? ` (missing on ${[...new Set(noRing)].join(', ')})` : ''}`);
      check(hidden.length === 0, `${theme}: no Home Tab stop is an invisible element${hidden.length ? ` (${[...new Set(hidden)].join(', ')})` : ''}`);
      await page.eval(`document.querySelector('.home-light a').click(); true`);
      await page.waitFor(`location.search.includes('feature=ft-1') && !!document.querySelector('.feature-name')`);
      check(true, `${theme}: the light's link opens the feature page`);
    }
    clean();
  }

  // Home's Needs you cards stay inside their column: a long question, an unbroken id and the Answer strip
  // must not run under the Agents now panel, at the narrowest and the widest desktop.
  for (const theme of ['dark', 'light']) for (const width of [1280, 2560]) {
    await open(connected, { log: homeOverflowLog(), theme, width, height: width === 2560 ? 1300 : 900 });
    await page.waitFor(live);
    await page.waitFor(`!!document.querySelector('.home .flow-seg')`);
    await page.eval(`document.querySelector('.home-signin button').click(); true`);
    await page.waitFor(`!!document.querySelector('#tracker-token')`);
    await page.eval(`document.querySelector('#tracker-token').value = 'person-token'; document.querySelector('.sign-in-dialog form').requestSubmit(); true`);
    await page.waitFor(`document.querySelectorAll('.home-queue-item').length >= 3 && !document.querySelector('.sign-in-dialog').open && document.querySelectorAll('.fleet-line').length >= 5`);
    const geo = await page.eval(`(() => {
      const col = document.querySelector('.home-queue').getBoundingClientRect();
      const fleet = document.querySelector('.home-fleet').getBoundingClientRect();
      const cards = [...document.querySelectorAll('.home-queue-item')];
      const right = (e) => e.getBoundingClientRect().right;
      const sends = [...document.querySelectorAll('.home-queue-item .inbox-answer button[type=submit]')];
      return {
        cards: cards.length,
        cardsOut: cards.filter((c) => right(c) > col.right + 0.5).length,
        innerOut: [...document.querySelectorAll('.home-queue-item *')].filter((e) => right(e) > col.right + 0.5 && e.getClientRects().length).length,
        overlap: col.right > fleet.left + 0.5 && col.left < fleet.right && col.bottom > fleet.top && col.top < fleet.bottom,
        sends: sends.length,
        sendsHidden: sends.filter((b) => { const r = b.getBoundingClientRect(); return r.left < col.left || r.right > col.right + 0.5 || r.width === 0; }).length,
        wide: document.documentElement.scrollWidth > window.innerWidth,
      };
    })()`);
    const tag = `${theme} ${width}px`;
    check(geo.cards >= 3 && geo.cardsOut === 0 && geo.innerOut === 0, `${tag}: every Needs you card and everything in it stays inside its column (${JSON.stringify(geo)})`);
    check(!geo.overlap, `${tag}: the Needs you column does not run under Agents now`);
    check(geo.sends >= 2 && geo.sendsHidden === 0, `${tag}: every Send button is fully visible`);
    check(!geo.wide, `${tag}: Home has no horizontal overflow`);
    await shoot(`home-needs-you-${width}-${theme}`, true);
  }

  // Performance budget: a log of ITEMS items (check/budget.mjs). The fold time is the page's own, from the
  // wasm; the first useful paint is the first list row on screen. Numbers go in the log so a budget is set from them.
  await open(listed, { log: bigLog(ITEMS), pageSize: 500 });
  await page.eval(`(() => {
    window.__firstRow = null;
    const mark = () => { if (!document.querySelector('.row')) return false; window.__firstRow = performance.now(); return true; };
    if (!mark()) new MutationObserver((_, o) => mark() && o.disconnect()).observe(document, { childList: true, subtree: true });
    return true;
  })()`);
  await page.waitFor(`performance.getEntriesByName('kbl-live').length > 0`, 120000);
  const perf = await page.eval(`(() => {
    const live = performance.getEntriesByName('kbl-live')[0];
    const fcp = performance.getEntriesByName('first-contentful-paint')[0];
    return { foldMs: live.detail.foldMs, liveMs: live.startTime, firstRowMs: window.__firstRow, fcpMs: fcp ? fcp.startTime : null, rows: document.querySelectorAll('.row').length };
  })()`);
  console.log(`     perf: ${JSON.stringify(perf)}`);
  check(perf.rows > 0 && perf.firstRowMs !== null, `perf: the ${ITEMS}-item log lists rows (${perf.rows})`);
  check(perf.foldMs <= FOLD_BUDGET_MS.browser, `perf: folding ${ITEMS} items took ${Math.round(perf.foldMs)} ms, budget ${FOLD_BUDGET_MS.browser} ms`);
  check(perf.firstRowMs !== null && perf.firstRowMs <= PAINT_BUDGET_MS.firstUseful, `perf: first useful paint (first row) at ${Math.round(perf.firstRowMs)} ms, budget ${PAINT_BUDGET_MS.firstUseful} ms`);
  check(perf.liveMs <= PAINT_BUDGET_MS.fullLoad, `perf: live with the whole log at ${Math.round(perf.liveMs)} ms, budget ${PAINT_BUDGET_MS.fullLoad} ms`);

  // The sidebar stays put while the page scrolls, and scrolls on its own when the viewport is short.
  for (const theme of ['dark', 'light']) for (const [width, height] of [[1280, 800], [2560, 1400], [1280, 500]]) {
    const tag = `${theme} ${width}x${height}`;
    await open(listed, { theme, width, height, log: bigLog(150), pageSize: 500 });
    await page.waitFor(live);
    await page.waitFor(`document.querySelectorAll('.row').length > 20`);
    const probe = `(() => {
      const r = (el) => { const b = el.getBoundingClientRect(); return { top: b.top, bottom: b.bottom }; };
      const sb = document.querySelector('.sidebar');
      const home = [...sb.querySelectorAll('.nav a')].find((a) => a.dataset.view === 'home');
      const help = [...sb.querySelectorAll('button')].find((b) => b.textContent.startsWith('Shortcuts'));
      return { sb: r(sb), home: r(home), help: r(help), y: window.scrollY, doc: document.documentElement.scrollHeight, vh: window.innerHeight,
        sbScroll: sb.scrollHeight > sb.clientHeight, wide: document.documentElement.scrollWidth > window.innerWidth, top: r(document.querySelector('.topbar')).top };
    })()`;
    const before = await page.eval(probe);
    await page.eval(`window.scrollTo(0, document.documentElement.scrollHeight); true`);
    await new Promise((ok) => setTimeout(ok, 200));
    const after = await page.eval(probe);
    check(after.doc > after.vh && after.y > 0, `${tag}: the page is long enough to scroll (scrolled ${Math.round(after.y)})`);
    check(after.sb.top === before.sb.top && after.sb.bottom === before.sb.bottom, `${tag}: the sidebar did not move when the page scrolled`);
    check(after.top === 0, `${tag}: the top bar stays at the top of the viewport`);
    check(!after.wide, `${tag}: no horizontal overflow`);
    if (height >= 800) {
      check(after.home.top >= 0 && after.home.bottom <= after.vh && after.help.top >= 0 && after.help.bottom <= after.vh, `${tag}: Home and Shortcuts are both inside the viewport at the bottom of the page`);
    } else {
      check(after.sbScroll, `${tag}: a short viewport makes the sidebar scroll on its own`);
      await page.eval(`(() => { const sb = document.querySelector('.sidebar'); sb.scrollTop = sb.scrollHeight; return true; })()`);
      const end = await page.eval(probe);
      check(end.help.bottom <= end.vh && end.y === after.y, `${tag}: scrolling the sidebar to its end reaches Shortcuts without moving the page`);
    }
    if (width === 1280 && height === 800 || width === 2560) if (shots) {
      // The viewport as the user sees it; a full-page capture draws sticky parts at the scrolled offset.
      const shot = await page.send('Page.captureScreenshot', { format: 'png' });
      writeFileSync(join(shots, `shell-scrolled-${width}-${theme}.png`), Buffer.from(shot.data, 'base64'));
    }
  }
  await open(listed, { width: 390, height: 844, log: bigLog(150), pageSize: 500 });
  await page.waitFor(live);
  check(await page.eval(`getComputedStyle(document.querySelector('.sidebar')).display === 'none' && document.documentElement.scrollWidth <= window.innerWidth`), `390px: the sidebar is still hidden behind the menu and the page does not overflow`);
  clean();
} catch (e) {
  const st = await status().catch(() => '?');
  const body = await page.eval(`document.body.innerText.slice(0, 300)`).catch(() => '?');
  console.error('page problems:', page.problems);
  console.error('status:', st, '| body:', body);
  annotate('browser check stopped', `${e?.stack ?? e}\nstatus: ${st}\nbody: ${body}\nproblems: ${JSON.stringify(page.problems ?? []).slice(0, 1000)}`);
  throw e;
} finally {
  await page.close();
  await server.close();
}
if (failures.length) {
  console.error(`${failures.length} check(s) failed`);
  process.exit(1);
}
