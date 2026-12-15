// The Sources view's logic, kept free of the DOM so it is tested in node: reading the
// tracker's sources, connections, templates and checks, each source's status, the
// friendly rules form and its JSON, the typed list of sources to add, and the text of
// a bulk confirm. Rule checks run in core through WASM (`check_source_rules`), so the
// page refuses what the tracker refuses, in the same words.

export type Vendor = 'github' | 'gitlab' | 'jira' | 'ado';
export const VENDORS: readonly Vendor[] = ['github', 'gitlab', 'jira', 'ado'];

export interface Connection {
  name: string;
  vendor: Vendor;
  group: string;
  pool: string;
  /** `none` or `file:<name>`: a name, never a secret. */
  secret: string;
  sources: number;
  activeSources: number;
}

export interface SourceRow {
  source: string;
  connection: string;
  vendor: Vendor;
  level: 'read' | 'write';
  paused: boolean;
  template: string | null;
  /** How many rules of its own the source has. */
  rules: number;
  changedMs: number;
}

/** A source's rules as saved: a template with overrides, or a list of its own. */
export interface RuleChoice {
  template: string | null;
  overrides: Record<string, unknown>;
  rules: Record<string, unknown>[];
}

export interface SourceDetail extends SourceRow {
  choice: RuleChoice;
  /** The rules as the worker reads them, or null when they no longer resolve. */
  effective: Record<string, unknown>[] | null;
}

export interface Template {
  name: string;
  rules: Record<string, unknown>[];
}

export interface Page<T> {
  rows: T[];
  next: string | null;
}

export interface Finding {
  level: 'ok' | 'warn' | 'error';
  scope: string;
  message: string;
}

export interface Pick {
  issue: string;
  title: string;
  tier: number;
  target: string | null;
}

export interface RulePreview {
  rule: string;
  repo: string;
  mode: string;
  skipsTriage: boolean;
  cap: number | null;
  openNow: number;
  wouldImport: Pick[];
  wouldImportTotal: number;
  overCap: Pick[];
  overCapTotal: number;
  alreadyImported: number;
}

export interface CheckReport {
  ok: boolean;
  findings: Finding[];
  rules: RulePreview[];
  unmatched: number;
  trimmed: boolean;
}

export interface Check {
  id: string;
  state: 'pending' | 'done';
  draft: boolean;
  askedMs: number;
  expiresMs: number;
  report: CheckReport | null;
}

const obj = (v: unknown): Record<string, unknown> => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : {});
const str = (v: unknown, or = ''): string => (typeof v === 'string' ? v : or);
const num = (v: unknown, or = 0): number => (typeof v === 'number' && Number.isFinite(v) ? v : or);
const arr = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
const objs = (v: unknown): Record<string, unknown>[] => arr(v).filter((x) => x && typeof x === 'object' && !Array.isArray(x)) as Record<string, unknown>[];
const vendor = (v: unknown): Vendor | null => (VENDORS.includes(v as Vendor) ? (v as Vendor) : null);
const next = (b: Record<string, unknown>): string | null => (typeof b.next === 'string' && b.next ? b.next : null);

export function parseConnections(body: unknown): Page<Connection> {
  const b = obj(body);
  const rows: Connection[] = [];
  for (const c of objs(b.connections)) {
    const v = vendor(c.vendor);
    if (!v || typeof c.name !== 'string') continue;
    rows.push({ name: c.name, vendor: v, group: str(c.group), pool: str(c.pool), secret: str(c.secret, 'none'), sources: num(c.sources), activeSources: num(c.active_sources) });
  }
  return { rows, next: next(b) };
}

function sourceRow(s: Record<string, unknown>): SourceRow | null {
  const v = vendor(s.vendor) ?? vendor(str(s.source).split(':')[0]);
  if (!v || typeof s.source !== 'string') return null;
  return {
    source: s.source,
    connection: str(s.connection),
    vendor: v,
    level: s.level === 'write' ? 'write' : 'read',
    paused: s.paused === true,
    template: typeof s.template === 'string' ? s.template : null,
    rules: num(s.rules),
    changedMs: num(s.changed_ms),
  };
}

export function parseSources(body: unknown): Page<SourceRow> {
  const b = obj(body);
  return { rows: objs(b.sources).map(sourceRow).filter((r): r is SourceRow => r !== null), next: next(b) };
}

export function parseDetail(body: unknown): SourceDetail | null {
  const b = obj(body);
  const row = sourceRow({ ...b, rules: 0 });
  if (!row) return null;
  const r = obj(b.rules);
  const choice: RuleChoice = { template: typeof r.template === 'string' ? r.template : null, overrides: obj(r.overrides), rules: objs(r.rules) };
  return { ...row, rules: choice.rules.length, choice, effective: Array.isArray(b.effective) ? objs(b.effective) : null };
}

export function parseTemplates(body: unknown): Page<Template> {
  const b = obj(body);
  const rows = objs(b.templates)
    .filter((t) => typeof t.name === 'string')
    .map((t) => ({ name: t.name as string, rules: objs(t.rules) }));
  return { rows, next: next(b) };
}

function picks(v: unknown): Pick[] {
  return objs(v).map((p) => ({ issue: str(p.issue), title: str(p.title), tier: num(p.tier), target: typeof p.target === 'string' ? p.target : null }));
}

export function parseReport(body: unknown): CheckReport | null {
  if (!body || typeof body !== 'object') return null;
  const b = obj(body);
  const findings = objs(b.findings).map((f) => ({
    level: (f.level === 'error' || f.level === 'warn' ? f.level : 'ok') as Finding['level'],
    scope: str(f.scope),
    message: str(f.message),
  }));
  const rules = objs(b.rules).map((r) => {
    const wouldImport = picks(r.would_import);
    const overCap = picks(r.over_cap);
    return {
      rule: str(r.rule),
      repo: str(r.repo),
      mode: str(r.mode),
      skipsTriage: r.skips_triage === true,
      cap: typeof r.cap === 'number' ? r.cap : null,
      openNow: num(r.open_now),
      wouldImport,
      wouldImportTotal: num(r.would_import_total, wouldImport.length),
      overCap,
      overCapTotal: num(r.over_cap_total, overCap.length),
      alreadyImported: num(r.already_imported),
    };
  });
  return { ok: b.ok === true, findings, rules, unmatched: num(b.unmatched), trimmed: b.trimmed === true };
}

export function parseCheck(body: unknown): Check | null {
  const b = obj(body);
  if (typeof b.id !== 'string') return null;
  return {
    id: b.id,
    state: b.state === 'done' ? 'done' : 'pending',
    draft: b.draft === true,
    askedMs: num(b.asked_ms),
    expiresMs: num(b.expires_ms),
    report: parseReport(b.report),
  };
}

// --- Status ---

/** Open and newly arrived roots by upstream place, from the fold's `places_json`. */
export interface Place {
  vendor: string;
  place: string;
  open: number;
  arrived: number;
  lastMs: number;
}

export function parsePlaces(text: string): Place[] {
  try {
    return objs(JSON.parse(text)).map((p) => ({ vendor: str(p.vendor), place: str(p.place), open: num(p.open), arrived: num(p.arrived), lastMs: num(p.last_ms) }));
  } catch {
    return [];
  }
}

export interface Stalled {
  source: string;
  repo: string;
  status: number;
}

export type State = 'running' | 'paused' | 'failing';

export interface Status {
  state: State;
  /** The HTTP status the worker last got reading it, when it is failing. */
  failing: number | null;
  open: number;
  arrived: number;
  /** When the source's latest root arrived, 0 for never. */
  lastMs: number;
}

/** `owner/name`, `group/project`, `site/PROJ` or `org/Project`: the source id after its vendor. */
export function repoOf(source: string): string {
  const i = source.indexOf(':');
  return i < 0 ? source : source.slice(i + 1);
}

/**
 * The key the work log files a source's roots under: the repository, or for Jira the
 * project, whose issue keys (`PROJ-12`) carry no site. Upstream names compare without case.
 */
function placeKey(vendor: string, repo: string): string {
  const r = vendor === 'jira' ? (repo.split('/').pop() ?? repo) : repo;
  return `${vendor}:${r.toLowerCase()}`;
}

export function statusOf(row: SourceRow, places: Place[], stalled: Stalled[]): Status {
  const key = placeKey(row.vendor, repoOf(row.source));
  let open = 0;
  let arrived = 0;
  let lastMs = 0;
  for (const p of places) {
    if (placeKey(p.vendor, p.place) !== key) continue;
    open += p.open;
    arrived += p.arrived;
    lastMs = Math.max(lastMs, p.lastMs);
  }
  const stall = stalled.find((s) => s.source === row.vendor && (placeKey(s.source, s.repo) === key || s.repo.toLowerCase() === repoOf(row.source).toLowerCase()));
  const state: State = row.paused ? 'paused' : stall ? 'failing' : 'running';
  return { state, failing: stall ? stall.status : null, open, arrived, lastMs };
}

export const STATE_TEXT: Readonly<Record<State, string>> = { running: 'Running', paused: 'Paused', failing: 'Failing' };

/** Rows whose id, connection or template holds `query`, and in `state` when one is given. */
export function filterSources<T extends SourceRow>(rows: T[], query: string, state: State | null = null, status?: (r: T) => Status): T[] {
  const q = query.trim().toLowerCase();
  return rows.filter((r) => {
    if (q && ![r.source, r.connection, r.template ?? ''].some((s) => s.toLowerCase().includes(q))) return false;
    return state === null || !status || status(r).state === state;
  });
}

// --- Adding sources ---

/** Sources one `sources_connected` may carry. */
export const MAX_CONNECT = 100;

/**
 * Turns what a person typed or pasted, one per line or comma separated, into source
 * ids for `vendor`. A link to the repository or project is read too. `problem` is the
 * core check (`source_id_problem`), which answers an empty string for a good id.
 */
export function typedSources(v: Vendor, text: string, problem: (vendor: string, source: string) => string): { ids: string[]; problems: string[] } {
  const ids: string[] = [];
  const problems: string[] = [];
  const seen = new Set<string>();
  for (const raw of text.split(/[\n,]+/)) {
    const t = raw.trim();
    if (!t) continue;
    const id = `${v}:${bare(v, t)}`;
    const why = problem(v, id);
    if (why) problems.push(`${t}: ${why}`);
    else if (!seen.has(id.toLowerCase())) {
      seen.add(id.toLowerCase());
      ids.push(id);
    }
  }
  if (ids.length > MAX_CONNECT) problems.push(`${ids.length} sources: add at most ${MAX_CONNECT} at once.`);
  return { ids, problems };
}

function bare(v: Vendor, t: string): string {
  const prefixed = t.startsWith(`${v}:`) ? t.slice(v.length + 1) : t;
  let url: URL | null = null;
  try {
    url = /^https?:\/\//.test(prefixed) ? new URL(prefixed) : null;
  } catch {
    url = null;
  }
  if (!url) return prefixed.replace(/\/+$/, '');
  const parts = url.pathname.split('/').filter(Boolean).map(decodeURIComponent);
  switch (v) {
    case 'github':
      return parts.slice(0, 2).join('/');
    case 'gitlab': {
      const end = parts.indexOf('-');
      return (end < 0 ? parts : parts.slice(0, end)).join('/');
    }
    case 'jira': {
      // https://site/browse/PROJ-12 or https://site/jira/software/projects/PROJ/...
      const browse = parts.indexOf('browse');
      const projects = parts.indexOf('projects');
      const key = browse >= 0 ? parts[browse + 1]?.replace(/-\d+$/, '') : projects >= 0 ? parts[projects + 1] : parts[0];
      return `${url.host}/${key ?? ''}`;
    }
    case 'ado':
      // https://dev.azure.com/org/Project/... ; a visualstudio.com host names the organization.
      return url.host.endsWith('.visualstudio.com') ? `${url.host.split('.')[0]}/${parts[0] ?? ''}` : parts.slice(0, 2).join('/');
  }
}

export const SOURCE_HINT: Readonly<Record<Vendor, string>> = {
  github: 'owner/name, or a link to the repository',
  gitlab: 'group/project or group/subgroup/project, or a link',
  jira: 'site/PROJECT, such as example.atlassian.net/PROJ, or a link',
  ado: 'organization/project, or a dev.azure.com link',
};

/** Why `name` cannot be a connection or template name, or an empty string. */
export function keyProblem(name: string): string {
  if (!name) return 'Give it a name.';
  if (name.length > 64) return 'At most 64 characters.';
  return /^[A-Za-z0-9_-]+$/.test(name) ? '' : 'Letters, digits, - and _ only.';
}

/** Why `secret` cannot be a connection's secret reference, or an empty string. */
export function secretProblem(secret: string): string {
  if (secret === 'none') return '';
  if (!secret.startsWith('file:')) return 'Use none, or file: and the name of a file in the worker’s secrets folder.';
  const why = keyProblem(secret.slice('file:'.length));
  return why ? `The file name: ${why}` : '';
}

// --- Rules form ---

/** The fields of a rule the form edits, as text. Others in the rule are kept as they are. */
export interface RuleForm {
  name: string;
  /** Empty on a new rule until a person chooses: who reviews imports is not a default (#596). */
  mode: 'admit' | 'propose' | '';
  triage: 'run' | 'skip';
  labelsAll: string;
  labelsAny: string;
  labelsExcluded: string;
  milestone: string;
  assignee: string;
  type: string;
  jql: string;
  components: string;
  adoQuery: string;
  areaPaths: string;
  priorityLabels: string;
  milestoneTiers: string;
  defaultTier: string;
  cap: string;
  targetRepo: string;
}

type Field = keyof RuleForm;

/** The form fields each vendor's rules take; a field another vendor owns is refused by core. */
export const VENDOR_FIELDS: Readonly<Record<Vendor, readonly Field[]>> = {
  github: ['labelsAll', 'labelsAny', 'labelsExcluded', 'milestone', 'assignee', 'type'],
  gitlab: ['labelsAll', 'labelsAny', 'labelsExcluded', 'milestone', 'assignee', 'type'],
  jira: ['jql', 'components', 'labelsAll', 'labelsAny', 'labelsExcluded', 'milestone', 'assignee', 'type'],
  ado: ['adoQuery', 'areaPaths', 'labelsAll', 'labelsAny', 'labelsExcluded', 'milestone', 'assignee', 'type'],
};

/** Shown with every vendor, and for a template, which names none. */
export const COMMON_FIELDS: readonly Field[] = ['name', 'mode', 'triage', 'priorityLabels', 'milestoneTiers', 'defaultTier', 'cap', 'targetRepo'];

const LISTS = { labelsAll: 'labels_all', labelsAny: 'labels_any', labelsExcluded: 'labels_excluded' } as const;
const TEXTS = { milestone: 'milestone', assignee: 'assignee', type: 'type', jql: 'jql', adoQuery: 'ado_query', targetRepo: 'target_repo' } as const;
const MAPS = { components: 'components', areaPaths: 'area_paths' } as const;
const TIERS = { priorityLabels: 'priority_labels', milestoneTiers: 'milestone_tiers' } as const;

const listText = (v: unknown) => arr(v).filter((x): x is string => typeof x === 'string').join(', ');
const mapText = (v: unknown) =>
  Object.entries(obj(v))
    .map(([k, x]) => `${k} = ${String(x)}`)
    .join('\n');

export function formOf(rule: Record<string, unknown>): RuleForm {
  const f = {
    name: str(rule.name),
    // Core's default for a rule that names no mode is propose; only a new rule's empty mode is unchosen.
    mode: rule.mode === 'admit' ? 'admit' : rule.mode === '' ? '' : 'propose',
    triage: rule.triage === 'skip' ? 'skip' : 'run',
    defaultTier: rule.default_tier === undefined ? '' : String(rule.default_tier),
    cap: rule.cap === undefined || rule.cap === null ? '' : String(rule.cap),
  } as RuleForm;
  for (const [k, j] of Object.entries(LISTS)) f[k as keyof typeof LISTS] = listText(rule[j]);
  for (const [k, j] of Object.entries(TEXTS)) f[k as keyof typeof TEXTS] = str(rule[j]);
  for (const [k, j] of Object.entries({ ...MAPS, ...TIERS })) f[k as keyof typeof MAPS] = mapText(rule[j]);
  return f;
}

/** Lines of `key = value`, split at the last `=`, so an ADO area path or Jira component may hold one. */
function pairs(text: string, label: string): { map: Record<string, string>; errors: string[] } {
  const map: Record<string, string> = {};
  const errors: string[] = [];
  for (const line of text.split('\n')) {
    const t = line.trim();
    if (!t) continue;
    const at = t.lastIndexOf('=');
    const k = at < 0 ? '' : t.slice(0, at).trim();
    const v = at < 0 ? '' : t.slice(at + 1).trim();
    if (!k || !v) errors.push(`${label}: “${t}” is not name = value.`);
    else map[k] = v;
  }
  return { map, errors };
}

function tierOf(text: string): number | null {
  return /^\d{1,2}$/.test(text) ? Number(text) : null;
}

/**
 * The rule `base` with the form's fields set: an empty field is left out of the
 * rule, so core's default holds. Fields the form does not show are kept. Errors name
 * a field the form could not read; core checks the rest.
 */
export function ruleOf(form: RuleForm, base: Record<string, unknown> = {}): { rule: Record<string, unknown>; errors: string[] } {
  const rule: Record<string, unknown> = { ...base };
  const errors: string[] = [];
  const set = (k: string, v: unknown, empty: boolean) => {
    if (empty) delete rule[k];
    else rule[k] = v;
  };
  set('name', form.name.trim(), !form.name.trim());
  rule.mode = form.mode;
  if (!form.mode) errors.push('Choose who reviews what this rule imports: Review imports myself, or Let agents triage.');
  set('triage', form.triage, form.triage === 'run');
  for (const [k, j] of Object.entries(LISTS)) {
    const list = form[k as keyof typeof LISTS].split(/[,\n]/).map((s) => s.trim()).filter(Boolean);
    set(j, list, list.length === 0);
  }
  for (const [k, j] of Object.entries(TEXTS)) {
    const t = form[k as keyof typeof TEXTS].trim();
    set(j, t, !t);
  }
  for (const [k, j] of Object.entries(MAPS)) {
    const { map, errors: e } = pairs(form[k as keyof typeof MAPS], j);
    errors.push(...e);
    set(j, map, Object.keys(map).length === 0);
  }
  for (const [k, j] of Object.entries(TIERS)) {
    const { map, errors: e } = pairs(form[k as keyof typeof TIERS], j);
    errors.push(...e);
    const tiers: Record<string, number> = {};
    for (const [label, t] of Object.entries(map)) {
      const n = tierOf(t);
      if (n === null) errors.push(`${j}: the tier of “${label}” is a number, 0 the highest.`);
      else tiers[label] = n;
    }
    set(j, tiers, Object.keys(tiers).length === 0);
  }
  const tier = form.defaultTier.trim();
  if (tier && tierOf(tier) === null) errors.push('default_tier is a number, 0 the highest.');
  set('default_tier', Number(tier), !tier || tierOf(tier) === null);
  const cap = form.cap.trim();
  if (cap && !/^\d{1,6}$/.test(cap)) errors.push('cap is a whole number of open roots.');
  set('cap', Number(cap), !cap || !/^\d{1,6}$/.test(cap));
  return { rule, errors };
}

/**
 * A new rule a person starts from, with its mode unchosen: whether agents triage what it imports
 * is the person's choice, said in the form, not a default they may not see (#596).
 */
export function blankRule(n: number): Record<string, unknown> {
  return { name: n ? `rule-${n + 1}` : 'issues', mode: '' };
}

// --- Checks in core ---

export interface RulesCheck {
  ok: boolean;
  error: string;
  findings: Finding[];
  effective: Record<string, unknown>[];
}

export function readRulesCheck(text: string): RulesCheck {
  const b = obj(JSON.parse(text));
  return {
    ok: b.ok === true,
    error: str(b.error),
    findings: objs(b.findings).map((f) => ({ level: (f.level === 'error' || f.level === 'warn' ? f.level : 'ok') as Finding['level'], scope: str(f.scope), message: str(f.message) })),
    effective: objs(b.effective),
  };
}

/** The rule list in a JSON tab: a list, or one rule object. Null with why when it is not JSON. */
export function parseRulesText(text: string): { rules: Record<string, unknown>[] } | { error: string } {
  let v: unknown;
  try {
    v = JSON.parse(text);
  } catch (e) {
    return { error: `rules are not valid JSON: ${(e as Error).message}` };
  }
  if (Array.isArray(v) && v.every((x) => x && typeof x === 'object' && !Array.isArray(x))) return { rules: v as Record<string, unknown>[] };
  return { error: 'rules are a JSON list of rule objects' };
}

export function parseOverridesText(text: string): { overrides: Record<string, unknown> } | { error: string } {
  if (!text.trim()) return { overrides: {} };
  let v: unknown;
  try {
    v = JSON.parse(text);
  } catch (e) {
    return { error: `overrides are not valid JSON: ${(e as Error).message}` };
  }
  return v && typeof v === 'object' && !Array.isArray(v) ? { overrides: v as Record<string, unknown> } : { error: 'overrides are a JSON object of rule fields' };
}

/** The body of `PUT .../rules`, of a dry run's `draft`, or of a source in `POST .../sources`. */
export function choiceBody(c: RuleChoice): Record<string, unknown> {
  return c.template ? { template: c.template, ...(Object.keys(c.overrides).length ? { overrides: c.overrides } : {}) } : { rules: c.rules };
}

// --- Dry runs ---

/** Seconds between reads of a pending check: soon at first, since the worker gets it at once, then slower. */
export function checkDelayMs(attempt: number): number {
  return Math.min(1000 * 2 ** Math.max(0, attempt), 8000);
}

/** A link to an upstream issue the check listed (`owner/name#12`), on the vendor's public host; null when it cannot say. */
export function issueLink(source: string, issue: string): string | null {
  const v = source.split(':')[0];
  const hash = issue.lastIndexOf('#');
  if (hash < 0) return null;
  const repo = issue.slice(0, hash);
  const n = issue.slice(hash + 1);
  if (!/^\d+$/.test(n) || !repo) return null;
  const path = (r: string) => r.split('/').map(encodeURIComponent).join('/');
  switch (v) {
    case 'github':
      return `https://github.com/${path(repo)}/issues/${n}`;
    case 'gitlab':
      return `https://gitlab.com/${path(repo)}/-/issues/${n}`;
    case 'jira': {
      const [site, project] = repo.split('/');
      return site && project && /^[A-Za-z0-9.-]+$/.test(site) ? `https://${site}/browse/${encodeURIComponent(project)}-${n}` : null;
    }
    case 'ado':
      return `https://dev.azure.com/${path(repo)}/_workitems/edit/${n}`;
    default:
      return null;
  }
}

/**
 * What a dry run's count rests on: a listing that failed says the count is not known, never zero;
 * a listing that worked and matched nothing says so.
 */
export function previewVerdict(r: CheckReport): { kind: 'failed' | 'empty' | 'found'; text: string } {
  const listing = r.findings.find((f) => f.level === 'error' && /listing/.test(f.message));
  if (listing) return { kind: 'failed', text: `The listing failed, so how many issues match is not known, not zero: ${listing.message}` };
  const total = r.rules.reduce((n, p) => n + p.wouldImportTotal + p.overCapTotal + p.alreadyImported, 0);
  if (total === 0) return { kind: 'empty', text: 'The listing worked and no open issue matches these rules.' };
  return { kind: 'found', text: '' };
}

/** One line for a dry run: `12 would come in, 3 held by the cap, 4 already in`. */
export function reportSummary(r: CheckReport): string {
  const sum = (f: (p: RulePreview) => number) => r.rules.reduce((n, p) => n + f(p), 0);
  const parts = [`${sum((p) => p.wouldImportTotal)} would come in`];
  const capped = sum((p) => p.overCapTotal);
  if (capped) parts.push(`${capped} held by a cap`);
  const already = sum((p) => p.alreadyImported);
  if (already) parts.push(`${already} already in`);
  if (r.unmatched) parts.push(`${r.unmatched} no rule takes`);
  const errors = r.findings.filter((f) => f.level === 'error').length;
  const warns = r.findings.filter((f) => f.level === 'warn').length;
  if (errors) parts.push(`${errors} error${errors === 1 ? '' : 's'}`);
  if (warns) parts.push(`${warns} warning${warns === 1 ? '' : 's'}`);
  return parts.join(', ');
}

// --- Bulk ---

export type Bulk = 'pause' | 'resume' | 'remove';

/** The confirm for a bulk action, naming each source and the open items it holds. */
export function bulkConfirm(verb: Bulk, rows: { source: string; open: number }[]): { title: string; lines: string[]; note: string; action: string } {
  const n = rows.length;
  const open = rows.reduce((s, r) => s + r.open, 0);
  const what = `${n} source${n === 1 ? '' : 's'}`;
  const lines = rows.map((r) => `${r.source}: ${r.open} open item${r.open === 1 ? '' : 's'}`);
  const held = `${open} open item${open === 1 ? '' : 's'}`;
  switch (verb) {
    case 'pause':
      return { title: `Pause ${what}?`, lines, note: `Workers stop reading them before the next repository. The ${held} stay as they are.`, action: `Pause ${what}` };
    case 'resume':
      return { title: `Resume ${what}?`, lines, note: 'Workers read them again from the next config poll, with their saved rules.', action: `Resume ${what}` };
    case 'remove':
      return {
        title: `Remove ${what}?`,
        lines,
        note: `No worker reads them again, and the tracker refuses imports from them. The ${held} stay in the tracker; close them there if they should go. Adding one again starts paused.`,
        action: `Remove ${what}`,
      };
  }
}
