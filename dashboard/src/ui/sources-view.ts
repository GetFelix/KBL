// Settings › Sources: what the team's ingest workers read, under which rules, and whether
// they read it now. A source is added through a connection (org admins only, saved
// paused), given a template with overrides or rules of its own, tried with a dry run
// against the upstream before it is saved or resumed, and paused, resumed or removed in
// bulk. Every write goes to the tracker's org log; the workers pick it up from their
// config poll, so nothing here restarts anything.
import {
  blankRule,
  bulkConfirm,
  checkDelayMs,
  choiceBody,
  COMMON_FIELDS,
  filterSources,
  formOf,
  issueLink,
  keyProblem,
  MAX_CONNECT,
  parseCheck,
  parseConnections,
  parseDetail,
  parseOverridesText,
  parseRulesText,
  parseSources,
  parseTemplates,
  readRulesCheck,
  previewVerdict, reportSummary,
  ruleOf,
  secretProblem,
  SOURCE_HINT,
  STATE_TEXT,
  statusOf,
  typedSources,
  VENDOR_FIELDS,
  VENDORS,
  type Bulk,
  type Check,
  type CheckReport,
  type Connection,
  type Place,
  type RuleChoice,
  type RuleForm,
  type SourceDetail,
  type SourceRow,
  type Stalled,
  type State,
  type Status,
  type Template,
  type Vendor,
} from '../sources.ts';
import type { Outcome } from '../writes.ts';
import { ago } from '../card.ts';
import { accessMessage, refusalMessage, type SourcesAccess } from '../sources-access.ts';
import { modal } from './dialog.ts';
import { h } from './dom.ts';

export interface SourcesHandlers {
  /** A call under the viewer's team, or null when no one is signed in. */
  call(method: string, path: string, body?: unknown): Promise<{ outcome: Outcome; body: unknown }> | null;
  /** Whether the signed-in person is an org admin, which connecting sources needs. */
  orgAdmin(): boolean;
  access(): SourcesAccess;
  signIn(): void;
  /** Open and new roots by upstream place, and the repositories workers cannot read, from the fold; null while it loads. */
  health(): { places: Place[]; stalled: Stalled[] } | null;
  /** Core's rule checks through WASM, loaded before the first call. */
  core(): Promise<{
    checkSource(vendor: string, source: string, level: string, template: string, overrides: string, rules: string): string;
    checkTemplate(rules: string): string;
    sourceProblem(vendor: string, source: string): string;
  }>;
  openSpend(): void;
  now(): number;
}

type Core = Awaited<ReturnType<SourcesHandlers['core']>>;

const FIELD_LABEL: Readonly<Record<keyof RuleForm, string>> = {
  name: 'Rule name',
  mode: 'Who reviews imports',
  triage: 'Triage',
  labelsAll: 'Labels, all of',
  labelsAny: 'Labels, any of',
  labelsExcluded: 'Labels excluded',
  milestone: 'Milestone',
  assignee: 'Assignee',
  type: 'Issue type',
  jql: 'JQL filter',
  components: 'Components to repositories',
  adoQuery: 'Saved query',
  areaPaths: 'Area paths to repositories',
  priorityLabels: 'Priority labels to tiers',
  milestoneTiers: 'Milestones to tiers',
  defaultTier: 'Default tier',
  cap: 'Open roots at most',
  targetRepo: 'Repository agents work in',
};

const FIELD_HINT: Partial<Record<keyof RuleForm, string>> = {
  mode: 'Review imports myself queues no agent work: each issue waits in Triage for you. Let agents triage gives each issue a triage and an augment item, which agents take.',
  triage: 'Skipping triage is an advanced choice: an issue goes straight to implementation with the rule’s tier.',
  labelsAll: 'Comma separated. Tags on Azure DevOps.',
  jql: 'Combined with the project. No ORDER BY.',
  components: 'One per line: Component = owner/repo',
  adoQuery: 'An id, or a path such as Shared Queries/Agent',
  areaPaths: 'One per line: Project\\Area = owner/repo',
  priorityLabels: 'One per line: label = 0. The lowest tier wins.',
  milestoneTiers: 'One per line: milestone = 1',
  defaultTier: 'Blank for 2.',
  cap: 'Blank for no cap.',
  targetRepo: 'Blank for the issue’s own.',
};

const MULTILINE = new Set<keyof RuleForm>(['components', 'areaPaths', 'priorityLabels', 'milestoneTiers', 'jql']);

let ids = 0;
const uid = (p: string) => `${p}-${++ids}`;

function labelled(field: HTMLElement, label: string, hint?: string, error?: HTMLElement): HTMLElement {
  const id = field.id || uid('f');
  field.id = id;
  const hintEl = hint ? h('p', { class: 'muted small field-hint', id: `${id}-hint` }, hint) : null;
  if (hintEl) field.setAttribute('aria-describedby', hintEl.id);
  return h('div', { class: 'src-field' }, h('label', { class: 'field-label', for: id }, label), field, hintEl, error ?? null);
}

function input(value: string, attrs: Record<string, string> = {}): HTMLInputElement {
  const el = h('input', { class: 'field', type: 'text', autocomplete: 'off', spellcheck: 'false', ...attrs });
  el.value = value;
  return el;
}

function area(value: string, rows: number, attrs: Record<string, string> = {}): HTMLTextAreaElement {
  const el = h('textarea', { class: 'field src-area', rows: String(rows), spellcheck: 'false', ...attrs });
  el.value = value;
  return el;
}

function select(value: string, options: [string, string][], attrs: Record<string, string> = {}): HTMLSelectElement {
  const el = h('select', { class: 'field select', ...attrs }, ...options.map(([v, t]) => h('option', { value: v }, t)));
  el.value = value;
  return el;
}

/** A tab list with the arrow keys moving between tabs, as the ARIA tabs pattern has it. */
function tabs(label: string, names: string[], current: number, pick: (i: number) => void): HTMLElement {
  const list = h('div', { class: 'src-tabs', role: 'tablist', 'aria-label': label });
  const buttons = names.map((n, i) =>
    h('button', { type: 'button', role: 'tab', class: 'src-tab', 'aria-selected': String(i === current), tabindex: i === current ? '0' : '-1', onclick: () => pick(i) }, n),
  );
  list.addEventListener('keydown', (e) => {
    const k = (e as KeyboardEvent).key;
    const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (at < 0) return;
    const to = k === 'ArrowRight' ? (at + 1) % names.length : k === 'ArrowLeft' ? (at + names.length - 1) % names.length : k === 'Home' ? 0 : k === 'End' ? names.length - 1 : -1;
    if (to < 0) return;
    e.preventDefault();
    pick(to);
    // Picking redraws the view, so the tab to focus is the one now in the page.
    const now = list.isConnected ? list : document.querySelector(`[role=tablist][aria-label="${label}"]`);
    now?.querySelectorAll<HTMLButtonElement>('[role=tab]')[to]?.focus();
  });
  list.append(...buttons);
  return list;
}

function stateBadge(s: Status): HTMLElement {
  return h('span', { class: `src-state ${s.state}` }, STATE_TEXT[s.state], s.failing ? ` (HTTP ${s.failing})` : '');
}

const refusal = refusalMessage;

/** The rules editor: a template with overrides, or rules of the source's own as a form or JSON. */
interface Editor {
  el: HTMLElement;
  /** The rules as they stand, or null with the form or JSON unreadable. */
  choice(): RuleChoice | null;
  focus(): void;
}

interface EditorOptions {
  /** Null for a template, which names no vendor or repository. */
  source: { vendor: Vendor; source: string; level: 'read' | 'write' } | null;
  initial: RuleChoice;
  templates: Template[];
  core: Core;
  /** Called after each edit with whether the rules pass core's checks. */
  changed(ok: boolean): void;
}

function rulesEditor(o: EditorOptions): Editor {
  let useTemplate = o.source !== null && o.initial.template !== null;
  let rules: Record<string, unknown>[] = o.initial.rules.length ? o.initial.rules.map((r) => ({ ...r })) : [blankRule(0)];
  let at = 0;
  let mode: 'form' | 'json' = 'form';
  let jsonText = JSON.stringify(rules, null, 2);
  let jsonError = '';
  let formErrors: string[] = [];
  const template = select(o.initial.template ?? o.templates[0]?.name ?? '', o.templates.map((t) => [t.name, t.name]), { 'aria-label': 'Template' });
  const overrides = area(Object.keys(o.initial.overrides).length ? JSON.stringify(o.initial.overrides, null, 2) : '', 4, { placeholder: '{ "labels_any": ["bug"], "cap": 5 }' });
  const verdict = h('div', { class: 'src-verdict', id: 'src-rules-verdict', role: 'status', 'aria-live': 'polite' });
  const body = h('div', { class: 'src-editor-body' });
  const el = h('div', { class: 'src-editor' });

  const vendorFields = o.source ? VENDOR_FIELDS[o.source.vendor] : [...new Set(Object.values(VENDOR_FIELDS).flat())];
  const fields = [...COMMON_FIELDS.slice(0, 3), ...vendorFields, ...COMMON_FIELDS.slice(3)];

  const choice = (): RuleChoice | null => {
    if (useTemplate) {
      const ov = parseOverridesText(overrides.value);
      return 'error' in ov ? null : { template: template.value || null, overrides: ov.overrides, rules: [] };
    }
    if (mode === 'json') {
      const r = parseRulesText(jsonText);
      return 'error' in r ? null : { template: null, overrides: {}, rules: r.rules };
    }
    return { template: null, overrides: {}, rules };
  };

  const check = () => {
    let error = '';
    let findings: { level: string; message: string; scope: string }[] = [];
    if (mode === 'json' && !useTemplate && jsonError) error = jsonError;
    else if (!useTemplate && mode === 'form' && formErrors.length) error = formErrors[0];
    else if (useTemplate && !template.value) error = 'Pick a template, or add one under Templates.';
    else {
      const c = choice();
      const ov = parseOverridesText(overrides.value);
      if (!c) error = 'error' in ov ? ov.error : 'The rules cannot be read.';
      else if (!o.source) {
        const r = readRulesCheck(o.core.checkTemplate(JSON.stringify(c.rules)));
        error = r.ok ? '' : r.error;
      } else {
        const t = c.template ? o.templates.find((x) => x.name === c.template) : undefined;
        const r = readRulesCheck(
          o.core.checkSource(o.source.vendor, o.source.source, o.source.level, t ? JSON.stringify(t.rules) : '', c.template ? JSON.stringify(c.overrides) : '', c.template ? '' : JSON.stringify(c.rules)),
        );
        error = r.ok ? '' : r.error;
        findings = r.findings;
      }
    }
    verdict.replaceChildren(
      error
        ? h('p', { class: 'field-error' }, error)
        : h('p', { class: 'src-ok' }, o.source ? 'The rules check out.' : 'The template checks out; each source that uses it is checked too.'),
      ...(findings.length ? [h('ul', { class: 'src-findings' }, ...findings.map((f) => h('li', { class: f.level }, `${f.scope}: ${f.message}`)))] : []),
    );
    for (const field of [overrides, body.querySelector('textarea.src-json')]) {
      if (field) field.toggleAttribute('aria-invalid', !!error);
    }
    o.changed(!error);
  };

  const formPanel = (): HTMLElement => {
    const form = formOf(rules[at] ?? blankRule(at));
    const picker = h('div', { class: 'src-rule-pick' },
      labelled(select(String(at), rules.map((r, i) => [String(i), typeof r.name === 'string' && r.name ? r.name : `rule ${i + 1}`]), {
        onchange: (e: Event) => {
          at = Number((e.target as HTMLSelectElement).value);
          render();
        },
      } as never), 'Rule'),
      h('button', { type: 'button', class: 'button small', onclick: () => {
        rules.push(blankRule(rules.length));
        at = rules.length - 1;
        render();
      } }, 'Add rule'),
      rules.length > 1 ? h('button', { type: 'button', class: 'button small danger', onclick: () => {
        rules.splice(at, 1);
        at = Math.max(0, at - 1);
        render();
      } }, 'Delete rule') : null,
    );
    const grid = h('div', { class: 'src-form' });
    const read = () => {
      const f = { ...form };
      for (const k of fields) {
        const el = grid.querySelector<HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>(`[data-field="${k}"]`);
        if (el) (f as Record<string, string>)[k] = el.value;
      }
      const r = ruleOf(f, rules[at]);
      rules[at] = r.rule;
      formErrors = r.errors;
      jsonText = JSON.stringify(rules, null, 2);
      check();
    };
    for (const k of fields) {
      const v = form[k];
      const el =
        k === 'mode'
          ? select(v, [...(v ? [] : [['', 'Choose...'] as [string, string]]), ['propose', 'Review imports myself'], ['admit', 'Let agents triage']])
          : k === 'triage'
            ? select(v, [['run', 'Triage first'], ['skip', 'Advanced: skip triage (with Let agents triage only)']])
            : MULTILINE.has(k)
              ? area(v, 3)
              : input(v, k === 'defaultTier' || k === 'cap' ? { inputmode: 'numeric' } : {});
      el.dataset.field = k;
      el.addEventListener('input', read);
      el.addEventListener('change', read);
      grid.append(labelled(el, FIELD_LABEL[k], FIELD_HINT[k]));
    }
    return h('div', { role: 'tabpanel', class: 'src-panel' }, picker, grid);
  };

  const jsonPanel = (): HTMLElement => {
    const ta = area(jsonText, 14, { class: 'field src-area src-json', 'aria-label': 'Rules as JSON', 'aria-describedby': 'src-rules-verdict' });
    ta.addEventListener('input', () => {
      jsonText = ta.value;
      const r = parseRulesText(jsonText);
      jsonError = 'error' in r ? r.error : '';
      if (!('error' in r)) rules = r.rules.length ? r.rules : [blankRule(0)];
      check();
    });
    return h('div', { role: 'tabpanel', class: 'src-panel' }, ta);
  };

  const render = () => {
    const pick = (i: number) => {
      if (i === 1) {
        mode = 'json';
        jsonText = JSON.stringify(rules, null, 2);
        jsonError = '';
      } else if (jsonError) {
        // A form cannot show JSON it cannot read; the JSON tab says why.
        check();
        return;
      } else {
        mode = 'form';
        at = Math.min(at, rules.length - 1);
      }
      render();
    };
    const own = useTemplate
      ? h('div', { class: 'src-panel' },
          labelled(template, 'Template', 'Its rules, each with this source’s repository.'),
          labelled(overrides, 'Overrides', 'A JSON object of fields set on each of the template’s rules. Not name or repo.'))
      : h('div', {}, tabs('Rules as', ['Form', 'JSON'], mode === 'form' ? 0 : 1, pick), mode === 'form' ? formPanel() : jsonPanel());
    body.replaceChildren(own);
    check();
  };

  if (o.source) {
    const name = uid('rules-from');
    const radio = (value: boolean, text: string) =>
      h('label', { class: 'src-radio' },
        h('input', { type: 'radio', name, checked: useTemplate === value, disabled: value && !o.templates.length, onchange: () => {
          useTemplate = value;
          render();
        } }),
        text);
    el.append(h('fieldset', { class: 'src-choice' }, h('legend', {}, 'Rules from'), radio(true, o.templates.length ? 'A template, with overrides' : 'A template (none yet)'), radio(false, 'Rules of its own')));
  }
  template.addEventListener('change', check);
  overrides.addEventListener('input', check);
  el.append(body, verdict);
  render();
  return { el, choice, focus: () => el.querySelector<HTMLElement>('input,select,textarea')?.focus() };
}

function reportView(source: string, r: CheckReport, now: number, check: Check): HTMLElement {
  return h('div', { class: 'src-report', role: 'region', 'aria-label': 'Dry run result' },
    h('p', { class: r.ok ? 'src-ok' : 'field-error' }, `${r.ok ? 'Dry run passed' : 'Dry run found problems'}: ${reportSummary(r)}.`),
    ((v) => (v.text ? h('p', { class: v.kind === 'failed' ? 'field-error' : 'muted', 'data-preview': v.kind }, v.text) : null))(previewVerdict(r)),
    h('p', { class: 'muted small' }, `Read-only listing, ${ago(check.askedMs, now)}; ${check.draft ? 'unsaved rules' : 'saved rules'}.${r.trimmed ? ' Trimmed to fit.' : ''}`),
    r.findings.length ? h('ul', { class: 'src-findings' }, ...r.findings.map((f) => h('li', { class: f.level }, `${f.scope}: ${f.message}`))) : null,
    ...r.rules.map((p) =>
      h('section', { class: 'src-preview' },
        h('h4', {}, `${p.rule} · ${p.mode}${p.skipsTriage ? ', no triage' : ''}${p.cap !== null ? ` · cap ${p.cap}, ${p.openNow} open` : ''}`),
        h('p', { class: 'muted small' }, `${p.wouldImportTotal} would come in${p.overCapTotal ? `, ${p.overCapTotal} wait for the cap` : ''}${p.alreadyImported ? `, ${p.alreadyImported} already in` : ''}.`),
        p.wouldImport.length
          ? h('ul', { class: 'src-picks' },
              ...p.wouldImport.map((i) => {
                const link = issueLink(source, i.issue);
                return h('li', {}, link ? h('a', { href: link, target: '_blank', rel: 'noopener noreferrer' }, i.issue) : h('span', {}, i.issue), ' ', i.title, h('span', { class: 'muted small' }, ` · tier ${i.tier}${i.target ? ` → ${i.target}` : ' → no repository mapped'}`));
              }),
              p.wouldImportTotal > p.wouldImport.length ? h('li', { class: 'muted' }, `and ${p.wouldImportTotal - p.wouldImport.length} more`) : null)
          : null,
      ),
    ),
  );
}

export function sourcesView(on: SourcesHandlers) {
  const m = modal('Settings: Sources', 'sources-settings');
  let tab = 0;
  let rows: SourceRow[] = [];
  let next: string | null = null;
  let loaded = false;
  let connections: Connection[] = [];
  let templates: Template[] = [];
  let query = '';
  let stateFilter: State | null = null;
  const selected = new Set<string>();
  let detail: SourceDetail | null = null;
  let pane: 'detail' | 'rules' | 'template' | null = null;
  let editingTemplate: Template | null = null;
  let status = '';
  let busy = false;

  const statusEl = h('p', { class: 'muted small src-status', role: 'status', 'aria-live': 'polite' });
  const setStatus = (s: string) => {
    status = s;
    statusEl.textContent = s;
  };
  const health = () => on.health() ?? { places: [], stalled: [] };
  const statusFor = (r: SourceRow) => statusOf(r, health().places, health().stalled);

  const call = async (method: string, path: string, body?: unknown) => {
    const p = on.call(method, path, body);
    if (!p) return { outcome: { status: 'failed', reason: accessMessage(on.access()) } as Outcome, body: null };
    return p;
  };

  const loadAll = async (more = false) => {
    const page = await call('GET', `sources?limit=50${more && next ? `&after=${encodeURIComponent(next)}` : ''}`);
    if (page.outcome.status !== 'ok') return setStatus(refusal(page.outcome));
    const p = parseSources(page.body);
    rows = more ? [...rows, ...p.rows] : p.rows;
    next = p.next;
    loaded = true;
    if (!more) {
      const [c, t] = await Promise.all([call('GET', 'connections?limit=200'), call('GET', 'rule-templates?limit=200')]);
      if (c.outcome.status === 'ok') connections = parseConnections(c.body).rows;
      if (t.outcome.status === 'ok') templates = parseTemplates(t.body).rows;
    }
    render();
  };

  const openDetail = async (source: string) => {
    const r = await call('GET', `sources/${encodeURIComponent(source)}`);
    if (r.outcome.status !== 'ok') return setStatus(refusal(r.outcome));
    detail = parseDetail(r.body);
    pane = detail ? 'detail' : null;
    render();
    m.body.querySelector<HTMLElement>('.src-side h3')?.focus();
  };

  // --- Dry runs ---
  /** Asks a worker for a read-only listing and waits for it: the check, or why there is none. */
  const runCheck = async (source: string, draft: RuleChoice | null, alive: () => boolean): Promise<Check | string | null> => {
    const asked = await call('POST', `sources/${encodeURIComponent(source)}/check`, draft ? { draft: choiceBody(draft) } : {});
    if (asked.outcome.status !== 'ok') {
      return (asked.body as { why?: string } | null)?.why === 'too_many_checks' ? 'Too many dry runs are waiting; try again in a minute.' : refusal(asked.outcome);
    }
    let c = parseCheck(asked.body);
    for (let i = 0; c && c.state === 'pending' && i < 12; i++) {
      await new Promise((ok) => setTimeout(ok, checkDelayMs(i)));
      if (!alive()) return null;
      const r = await call('GET', `sources/${encodeURIComponent(source)}/check/${encodeURIComponent(c.id)}`);
      if (r.outcome.status !== 'ok') return refusal(r.outcome);
      c = parseCheck(r.body) ?? c;
    }
    if (!c || c.state === 'pending' || !c.report) return 'No worker answered. A source’s worker must hold its group’s lease: is ingest running?';
    return c;
  };

  const dryRun = async (source: string, draft: RuleChoice | null, out: HTMLElement) => {
    out.replaceChildren(h('p', { class: 'muted' }, 'Asking a worker for a read-only listing…'));
    const c = await runCheck(source, draft, () => out.isConnected);
    if (c === null) return;
    if (typeof c === 'string') return void out.replaceChildren(h('p', { class: 'field-error' }, c));
    out.replaceChildren(reportView(source, c.report!, on.now(), c));
    out.scrollIntoView?.({ block: 'nearest' });
  };

  // --- Bulk ---
  const confirmBox = modal('Confirm', 'src-confirm');
  const bulk = (verb: Bulk, sources: string[]) => {
    const list = sources.map((s) => ({ source: s, open: (() => { const r = rows.find((x) => x.source === s); return r ? statusFor(r).open : 0; })() }));
    const c = bulkConfirm(verb, list);
    const SHOW = 12;
    const go = h('button', { type: 'submit', class: verb === 'remove' ? 'button danger-fill' : 'button primary' }, c.action);
    const form = h('form', { method: 'dialog' },
      h('h2', { id: 'src-confirm-title' }, c.title),
      h('ul', { class: 'confirm-items' }, ...c.lines.slice(0, SHOW).map((l) => h('li', {}, l)), c.lines.length > SHOW ? h('li', { class: 'muted' }, `and ${c.lines.length - SHOW} more`) : null),
      h('p', { id: 'src-confirm-does' }, c.note),
      h('div', { class: 'dialog-actions' }, h('span', { class: 'spacer' }), h('button', { type: 'button', class: 'button ghost', onclick: () => confirmBox.close() }, 'Cancel'), go),
    );
    form.addEventListener('submit', async (e) => {
      e.preventDefault();
      confirmBox.close();
      busy = true;
      render();
      let done = 0;
      let why = '';
      for (let i = 0; i < sources.length && !why; i += MAX_CONNECT) {
        const chunk = sources.slice(i, i + MAX_CONNECT);
        const r = await call('POST', `sources/${verb}`, { sources: chunk });
        if (r.outcome.status === 'ok') done += chunk.length;
        else why = refusal(r.outcome);
      }
      busy = false;
      selected.clear();
      setStatus(why ? `${done} done; then the tracker refused: ${why}` : `${verb === 'pause' ? 'Paused' : verb === 'resume' ? 'Resumed' : 'Removed'} ${done} source${done === 1 ? '' : 's'}.`);
      if (detail && sources.includes(detail.source)) {
        if (verb === 'remove') {
          detail = null;
          pane = null;
        } else void openDetail(detail.source);
      }
      await loadAll();
    });
    confirmBox.el.setAttribute('aria-labelledby', 'src-confirm-title');
    confirmBox.el.setAttribute('aria-describedby', 'src-confirm-does');
    confirmBox.el.removeAttribute('aria-label');
    confirmBox.body.replaceChildren(form);
    confirmBox.open();
    go.focus();
  };

  // --- Adding ---
  const addBox = modal('Add sources', 'src-add');
  const openAdd = async () => {
    const core = await on.core();
    if (!connections.length) {
      tab = 1;
      setStatus('Add a connection first: sources are read through one.');
      render();
      return;
    }
    const conn = select(connections[0].name, connections.map((c) => [c.name, `${c.name} (${c.vendor})`]), { id: 'src-add-conn' });
    const typed = area('', 5, { id: 'src-add-typed', placeholder: 'owner/name\nowner/other' });
    const hint = h('p', { class: 'muted small', id: 'src-add-hint' });
    const level = select('read', [['read', 'Read only'], ['write', 'Read and write back']], { id: 'src-add-level' });
    const tmpl = select('', [['', 'Rules of their own (one proposing rule to start)'], ...templates.map((t): [string, string] => [t.name, `Template: ${t.name}`])], { id: 'src-add-template' });
    const filter = input('', { type: 'search', placeholder: 'Filter the list', 'aria-label': 'Filter the sources to add' });
    const all = h('input', { type: 'checkbox', id: 'src-add-all' });
    const list = h('ul', { class: 'src-add-list', 'aria-label': 'Sources to add' });
    const problems = h('ul', { class: 'field-error src-add-problems' });
    const resume = h('input', { type: 'checkbox', id: 'src-add-resume' });
    const error = h('p', { class: 'field-error', role: 'alert' });
    const save = h('button', { type: 'submit', class: 'button primary' }, 'Add, paused');
    const picked = new Set<string>();
    let found: string[] = [];
    const vendorOf = () => connections.find((c) => c.name === conn.value)?.vendor ?? 'github';
    const refresh = () => {
      const v = vendorOf();
      hint.textContent = `One per line or comma separated: ${SOURCE_HINT[v]}.`;
      const t = typedSources(v, typed.value, core.sourceProblem);
      for (const id of found) if (!t.ids.includes(id)) picked.delete(id);
      for (const id of t.ids) if (!found.includes(id)) picked.add(id);
      found = t.ids;
      problems.replaceChildren(...t.problems.map((p) => h('li', {}, p)));
      const shown = found.filter((id) => id.toLowerCase().includes(filter.value.trim().toLowerCase()));
      list.replaceChildren(
        ...shown.map((id) => {
          const box = h('input', { type: 'checkbox', checked: picked.has(id), onchange: (e: Event) => {
            if ((e.target as HTMLInputElement).checked) picked.add(id);
            else picked.delete(id);
            refresh();
          } } as never);
          const known = rows.some((r) => r.source.toLowerCase() === id.toLowerCase());
          return h('li', {}, h('label', {}, box, ` ${id}`, known ? h('span', { class: 'muted small' }, ' (already connected: its rules are replaced)') : null));
        }),
      );
      all.checked = shown.length > 0 && shown.every((id) => picked.has(id));
      all.indeterminate = !all.checked && shown.some((id) => picked.has(id));
      const n = [...picked].filter((id) => found.includes(id)).length;
      save.textContent = n ? `Add ${n}, paused` : 'Add, paused';
      save.toggleAttribute('disabled', n === 0 || n > MAX_CONNECT);
      resume.nextSibling!.textContent = ` Resume ${n === 1 ? 'it' : 'them'} after a dry run passes`;
    };
    all.addEventListener('change', () => {
      for (const id of found.filter((x) => x.toLowerCase().includes(filter.value.trim().toLowerCase()))) {
        if (all.checked) picked.add(id);
        else picked.delete(id);
      }
      refresh();
    });
    for (const el of [conn, typed, filter]) el.addEventListener('input', refresh);
    conn.addEventListener('change', refresh);
    const form = h('form', { method: 'dialog', class: 'src-add-form' },
      h('h2', { id: 'src-add-title' }, 'Add sources'),
      h('p', { class: 'muted small' }, 'Org admins only. Sources are saved paused: check the rules with a dry run, then resume them.', on.orgAdmin() ? '' : ' You are not an org admin, so the tracker will refuse this.'),
      labelled(conn, 'Connection'),
      labelled(typed, 'Repositories or projects', undefined, hint),
      problems,
      h('div', { class: 'src-add-pick' }, h('label', { class: 'src-radio' }, all, ' Select all'), filter),
      list,
      labelled(level, 'Access'),
      labelled(tmpl, 'Rules'),
      h('label', { class: 'src-radio' }, resume, ' Resume after a dry run passes'),
      error,
      h('div', { class: 'dialog-actions' }, h('span', { class: 'spacer' }), h('button', { type: 'button', class: 'button ghost', onclick: () => addBox.close() }, 'Cancel'), save),
    );
    form.addEventListener('submit', async (e) => {
      e.preventDefault();
      const chosen = found.filter((id) => picked.has(id));
      if (!chosen.length) return;
      const rules: RuleChoice = tmpl.value ? { template: tmpl.value, overrides: {}, rules: [] } : { template: null, overrides: {}, rules: [blankRule(0)] };
      save.setAttribute('aria-disabled', 'true');
      const r = await call('POST', 'sources', { connection: conn.value, sources: chosen.map((source) => ({ source, level: level.value, ...choiceBody(rules) })) });
      save.removeAttribute('aria-disabled');
      if (r.outcome.status !== 'ok') {
        error.textContent = refusal(r.outcome);
        return;
      }
      addBox.close();
      setStatus(`Added ${chosen.length} source${chosen.length === 1 ? '' : 's'}, paused.`);
      await loadAll();
      if (resume.checked) {
        // Each is resumed only once a worker's read-only listing of it passes.
        const ok: string[] = [];
        for (const s of chosen) {
          setStatus(`Dry run of ${s}…`);
          const c = await runCheck(s, null, () => true);
          if (c && typeof c !== 'string' && c.report?.ok) ok.push(s);
        }
        if (ok.length) await call('POST', 'sources/resume', { sources: ok });
        setStatus(`Added ${chosen.length}; resumed the ${ok.length} whose dry run passed.`);
        await loadAll();
      }
    });
    addBox.el.setAttribute('aria-labelledby', 'src-add-title');
    addBox.el.removeAttribute('aria-label');
    addBox.body.replaceChildren(form);
    refresh();
    addBox.open();
    typed.focus();
  };

  // --- Panes ---
  const detailPane = (d: SourceDetail): HTMLElement => {
    const s = statusFor(d);
    const out = h('div', { class: 'src-dry' });
    return h('aside', { class: 'src-side', 'aria-labelledby': 'src-side-title' },
      h('div', { class: 'dialog-head' },
        h('h3', { id: 'src-side-title', tabindex: '-1' }, d.source),
        h('button', { type: 'button', class: 'button ghost small', 'aria-label': 'Close the detail', onclick: () => { pane = null; detail = null; render(); } }, '×')),
      h('dl', { class: 'fields' },
        h('dt', {}, 'Status'), h('dd', {}, stateBadge(s)),
        h('dt', {}, 'Connection'), h('dd', {}, `${d.connection} (${d.vendor})`),
        h('dt', {}, 'Access'), h('dd', {}, d.level === 'write' ? 'Read and write back' : 'Read only'),
        h('dt', {}, 'Rules'), h('dd', {}, d.choice.template ? `Template ${d.choice.template}${Object.keys(d.choice.overrides).length ? ', with overrides' : ''}` : `${d.choice.rules.length} of its own`),
        h('dt', {}, 'Open items'), h('dd', {}, String(s.open)),
        h('dt', {}, 'In, last day'), h('dd', {}, String(s.arrived)),
        h('dt', {}, 'Last import'), h('dd', {}, s.lastMs ? ago(s.lastMs, on.now()) : 'none yet'),
        h('dt', {}, 'Changed'), h('dd', {}, d.changedMs ? ago(d.changedMs, on.now()) : '')),
      h('div', { class: 'dialog-actions' },
        h('button', { type: 'button', class: 'button primary', onclick: () => { pane = 'rules'; render(); } }, 'Edit rules'),
        h('button', { type: 'button', class: 'button', onclick: () => void dryRun(d.source, null, out) }, 'Dry run'),
        h('button', { type: 'button', class: 'button', onclick: () => bulk(d.paused ? 'resume' : 'pause', [d.source]) }, d.paused ? 'Resume' : 'Pause'),
        h('button', { type: 'button', class: 'button danger', onclick: () => bulk('remove', [d.source]) }, 'Remove')),
      out,
      d.effective
        ? h('details', { class: 'src-effective' }, h('summary', {}, `Rules as the worker reads them (${d.effective.length})`), h('pre', { class: 'src-pre' }, JSON.stringify(d.effective, null, 2)))
        : h('p', { class: 'field-error' }, 'These rules no longer resolve: its template may have changed. Edit them.'),
    );
  };

  const rulesPane = (d: SourceDetail, core: Core): HTMLElement => {
    const out = h('div', { class: 'src-dry' });
    const error = h('p', { class: 'field-error', role: 'alert' });
    const save = h('button', { type: 'button', class: 'button primary' }, 'Save rules');
    const dry = h('button', { type: 'button', class: 'button' }, 'Dry run');
    const ed = rulesEditor({
      source: { vendor: d.vendor, source: d.source, level: d.level },
      initial: d.choice,
      templates,
      core,
      changed: (ok) => {
        save.toggleAttribute('disabled', !ok);
        dry.toggleAttribute('disabled', !ok);
      },
    });
    dry.addEventListener('click', () => {
      const c = ed.choice();
      if (c) void dryRun(d.source, c, out);
    });
    save.addEventListener('click', async () => {
      const c = ed.choice();
      if (!c) return;
      const r = await call('PUT', `sources/${encodeURIComponent(d.source)}/rules`, choiceBody(c));
      if (r.outcome.status !== 'ok') {
        error.textContent = (r.body as { why?: string } | null)?.why === 'bad_rules' ? `The tracker refused the rules: ${refusal(r.outcome)}` : refusal(r.outcome);
        return;
      }
      setStatus(`Saved the rules of ${d.source}${d.paused ? '; it is still paused' : ''}.`);
      await openDetail(d.source);
      await loadAll();
    });
    return h('aside', { class: 'src-side', 'aria-labelledby': 'src-side-title' },
      h('div', { class: 'dialog-head' }, h('h3', { id: 'src-side-title', tabindex: '-1' }, `Rules of ${d.source}`)),
      ed.el,
      error,
      h('div', { class: 'dialog-actions' }, dry, h('span', { class: 'spacer' }), h('button', { type: 'button', class: 'button ghost', onclick: () => { pane = 'detail'; render(); } }, 'Cancel'), save),
      out,
    );
  };

  const templatePane = (t: Template, isNew: boolean, core: Core): HTMLElement => {
    const name = input(t.name, { id: 'src-template-name' });
    const error = h('p', { class: 'field-error', role: 'alert' });
    const save = h('button', { type: 'button', class: 'button primary' }, 'Save template');
    const ed = rulesEditor({ source: null, initial: { template: null, overrides: {}, rules: t.rules }, templates, core, changed: (ok) => save.toggleAttribute('disabled', !ok) });
    save.addEventListener('click', async () => {
      const c = ed.choice();
      const n = name.value.trim();
      const why = keyProblem(n);
      if (why) return void (error.textContent = `Name: ${why}`);
      if (!c) return;
      const r = await call('PUT', `rule-templates/${encodeURIComponent(n)}`, { rules: c.rules });
      if (r.outcome.status !== 'ok') return void (error.textContent = refusal(r.outcome));
      setStatus(`Saved the template ${n}. Sources that use it read it from their next config poll.`);
      editingTemplate = null;
      pane = null;
      await loadAll();
    });
    return h('aside', { class: 'src-side', 'aria-labelledby': 'src-side-title' },
      h('div', { class: 'dialog-head' }, h('h3', { id: 'src-side-title', tabindex: '-1' }, isNew ? 'New template' : `Template ${t.name}`)),
      isNew ? labelled(name, 'Name', 'Letters, digits, - and _.') : null,
      h('p', { class: 'muted small' }, 'A template names no repository: each source that uses it adds its own.'),
      ed.el,
      error,
      h('div', { class: 'dialog-actions' }, h('span', { class: 'spacer' }), h('button', { type: 'button', class: 'button ghost', onclick: () => { pane = null; editingTemplate = null; render(); } }, 'Cancel'), save),
    );
  };

  // --- Tabs ---
  const sourcesPanel = (): HTMLElement => {
    const shown = filterSources(rows, query, stateFilter, statusFor);
    const search = input(query, { type: 'search', placeholder: 'Search sources', 'aria-label': 'Search sources', id: 'src-search' });
    search.addEventListener('input', () => {
      query = search.value;
      render();
      m.body.querySelector<HTMLInputElement>('#src-search')?.focus();
    });
    const state = select(stateFilter ?? '', [['', 'Any status'], ['running', 'Running'], ['paused', 'Paused'], ['failing', 'Failing']], { 'aria-label': 'Status' });
    state.addEventListener('change', () => {
      stateFilter = (state.value || null) as State | null;
      render();
    });
    const picked = shown.filter((r) => selected.has(r.source));
    const all = h('input', { type: 'checkbox', 'aria-label': 'Select all shown sources', checked: shown.length > 0 && picked.length === shown.length });
    all.indeterminate = picked.length > 0 && picked.length < shown.length;
    all.addEventListener('change', () => {
      for (const r of shown) if (all.checked) selected.add(r.source);
      else selected.delete(r.source);
      render();
    });
    const bulkButton = (verb: Bulk, text: string) =>
      h('button', { type: 'button', class: verb === 'remove' ? 'button small danger' : 'button small', disabled: picked.length === 0 || busy, onclick: () => bulk(verb, picked.map((r) => r.source)) }, picked.length ? `${text} ${picked.length}` : text);
    const hp = health();
    const totals = rows.reduce((t, r) => { const s = statusFor(r); t.open += s.open; t.arrived += s.arrived; if (s.state === 'failing') t.failing++; if (s.state === 'paused') t.paused++; return t; }, { open: 0, arrived: 0, failing: 0, paused: 0 });
    return h('div', { role: 'tabpanel', class: 'src-panel', 'aria-label': 'Sources' },
      h('div', { class: 'src-health', role: 'group', 'aria-label': 'Health' },
        h('span', {}, h('strong', {}, String(rows.length)), ` source${rows.length === 1 ? '' : 's'}${next ? '+' : ''}`),
        h('span', {}, h('strong', {}, String(totals.arrived)), ' in, last day'),
        h('span', {}, h('strong', {}, String(totals.open)), ' open'),
        h('span', { class: totals.failing ? 'warn' : '' }, h('strong', {}, String(totals.failing)), ' failing'),
        h('span', {}, h('strong', {}, String(totals.paused)), ' paused'),
        hp.stalled.length ? h('span', { class: 'warn' }, `${hp.stalled.length} repositor${hp.stalled.length === 1 ? 'y' : 'ies'} cannot be read`) : null,
        h('button', { type: 'button', class: 'button ghost small', onclick: () => { m.close(); on.openSpend(); } }, 'Spend')),
      h('div', { class: 'src-toolbar' },
        search,
        state,
        h('span', { class: 'spacer' }),
        bulkButton('pause', 'Pause'),
        bulkButton('resume', 'Resume'),
        bulkButton('remove', 'Remove'),
        h('button', { type: 'button', class: 'button primary small', onclick: () => void openAdd() }, 'Add sources')),
      !loaded
        ? h('p', { class: 'muted' }, 'Loading…')
        : !rows.length
          ? h('div', { class: 'src-empty' }, h('p', {}, 'No sources yet.'), h('p', { class: 'muted small' }, 'Add a connection, then add the repositories or projects it reads. They start paused.'))
          : h('table', { class: 'spend-table src-table' },
              h('thead', {}, h('tr', {}, h('th', { scope: 'col', class: 'src-check' }, all), ...['Source', 'Status', 'Rules'].map((c) => h('th', { scope: 'col' }, c)), ...['Open', 'In, day', 'Last import'].map((c) => h('th', { scope: 'col', class: 'num' }, c)))),
              h('tbody', {},
                ...shown.map((r) => {
                  const s = statusFor(r);
                  const box = h('input', { type: 'checkbox', 'aria-label': `Select ${r.source}`, checked: selected.has(r.source) });
                  box.addEventListener('change', () => {
                    if (box.checked) selected.add(r.source);
                    else selected.delete(r.source);
                    render();
                  });
                  return h('tr', { class: detail?.source === r.source ? 'src-row current' : 'src-row' },
                    h('td', { class: 'src-check' }, box),
                    h('th', { scope: 'row' }, h('button', { type: 'button', class: 'src-open', 'aria-current': detail?.source === r.source ? 'true' : undefined, onclick: () => void openDetail(r.source) }, r.source), h('span', { class: 'muted small' }, ` ${r.connection}`)),
                    h('td', {}, stateBadge(s)),
                    h('td', {}, r.template ? `Template ${r.template}` : `${r.rules} rule${r.rules === 1 ? '' : 's'}`),
                    h('td', { class: 'num' }, String(s.open)),
                    h('td', { class: 'num' }, String(s.arrived)),
                    h('td', { class: 'num' }, s.lastMs ? ago(s.lastMs, on.now()) : '—'));
                })),
            ),
      loaded && rows.length && !shown.length ? h('p', { class: 'muted' }, 'No source matches.') : null,
      next ? h('button', { type: 'button', class: 'button small', onclick: () => void loadAll(true) }, 'Load more') : null,
      next && query ? h('p', { class: 'muted small' }, 'The search covers the sources loaded so far.') : null,
      h('p', { class: 'muted small' }, 'Last import is when the latest item came in. Per-source poll times, hook health and request spend arrive with the sources status and webhooks milestones.'),
    );
  };

  const connectionsPanel = (): HTMLElement => {
    const name = input('', { id: 'src-conn-name' });
    const vendor = select('github', VENDORS.map((v) => [v, v === 'ado' ? 'Azure DevOps' : v === 'github' ? 'GitHub' : v === 'gitlab' ? 'GitLab' : 'Jira']), { id: 'src-conn-vendor' });
    const group = input('default', { id: 'src-conn-group' });
    const pool = input('default', { id: 'src-conn-pool' });
    const secret = input('none', { id: 'src-conn-secret', placeholder: 'none, or file:github-token' });
    const error = h('p', { class: 'field-error', role: 'alert' });
    const form = h('form', { class: 'src-conn-form' },
      h('h4', {}, 'New connection'),
      h('div', { class: 'src-form' },
        labelled(name, 'Name'),
        labelled(vendor, 'Vendor'),
        labelled(group, 'Worker group', 'The ingest workers that read its sources.'),
        labelled(pool, 'Budget pool', 'Requests to the vendor are counted here.'),
        labelled(secret, 'Secret', 'none, or file: and a file name in the worker’s secrets folder. Never the token itself.')),
      error,
      h('div', { class: 'dialog-actions' }, h('button', { type: 'submit', class: 'button primary small' }, 'Add connection')),
    );
    form.addEventListener('submit', async (e) => {
      e.preventDefault();
      const why = keyProblem(name.value.trim()) || keyProblem(group.value.trim()) || keyProblem(pool.value.trim()) || secretProblem(secret.value.trim());
      if (why) return void (error.textContent = why);
      const r = await call('POST', 'connections', { name: name.value.trim(), vendor: vendor.value, group: group.value.trim(), pool: pool.value.trim(), secret: secret.value.trim() });
      if (r.outcome.status !== 'ok') return void (error.textContent = refusal(r.outcome));
      setStatus(`Added the connection ${name.value.trim()}.`);
      await loadAll();
    });
    return h('div', { role: 'tabpanel', class: 'src-panel', 'aria-label': 'Connections' },
      connections.length
        ? h('table', { class: 'spend-table src-table' },
            h('thead', {}, h('tr', {}, ...['Name', 'Vendor', 'Secret', 'Group', 'Pool'].map((c) => h('th', { scope: 'col' }, c)), h('th', { scope: 'col', class: 'num' }, 'Sources'), h('th', { scope: 'col' }, h('span', { class: 'sr-only' }, 'Actions')))),
            h('tbody', {}, ...connections.map((c) =>
              h('tr', {},
                h('th', { scope: 'row' }, c.name),
                h('td', {}, c.vendor),
                h('td', {}, h('code', {}, c.secret)),
                h('td', {}, c.group),
                h('td', {}, c.pool),
                h('td', { class: 'num' }, `${c.activeSources} of ${c.sources}`),
                h('td', {}, h('button', { type: 'button', class: 'button small danger', disabled: c.sources > 0, title: c.sources > 0 ? 'Remove its sources first' : '', onclick: async () => {
                  const r = await call('DELETE', `connections/${encodeURIComponent(c.name)}`);
                  setStatus(r.outcome.status === 'ok' ? `Removed the connection ${c.name}.` : refusal(r.outcome));
                  await loadAll();
                } }, 'Remove'))),
            )))
        : h('p', { class: 'muted' }, 'No connections yet.'),
      form,
    );
  };

  const templatesPanel = (): HTMLElement =>
    h('div', { role: 'tabpanel', class: 'src-panel', 'aria-label': 'Templates' },
      h('div', { class: 'src-toolbar' },
        h('p', { class: 'muted small' }, 'Rules many sources share. A source names one and sets overrides on its rules.'),
        h('span', { class: 'spacer' }),
        h('button', { type: 'button', class: 'button primary small', onclick: () => { editingTemplate = { name: '', rules: [blankRule(0)] }; pane = 'template'; render(); } }, 'New template')),
      templates.length
        ? h('table', { class: 'spend-table src-table' },
            h('thead', {}, h('tr', {}, h('th', { scope: 'col' }, 'Template'), h('th', { scope: 'col', class: 'num' }, 'Rules'), h('th', { scope: 'col', class: 'num' }, 'Sources'))),
            h('tbody', {}, ...templates.map((t) =>
              h('tr', {},
                h('th', { scope: 'row' }, h('button', { type: 'button', class: 'src-open', onclick: () => { editingTemplate = t; pane = 'template'; render(); } }, t.name)),
                h('td', { class: 'num' }, String(t.rules.length)),
                h('td', { class: 'num' }, String(rows.filter((r) => r.template === t.name).length))))))
        : h('p', { class: 'muted' }, 'No templates yet.'),
    );

  let coreReady: Core | null = null;
  const render = () => {
    const close = h('button', { type: 'button', class: 'button ghost', onclick: () => m.close() }, 'Close');
    const access = on.access();
    let side: HTMLElement | null = null;
    if (coreReady && pane === 'detail' && detail) side = detailPane(detail);
    else if (coreReady && pane === 'rules' && detail) side = rulesPane(detail, coreReady);
    else if (coreReady && pane === 'template' && editingTemplate) side = templatePane(editingTemplate, !templates.some((t) => t.name === editingTemplate!.name), coreReady);
    const panel = tab === 0 ? sourcesPanel() : tab === 1 ? connectionsPanel() : templatesPanel();
    // A redraw keeps the focus on a tab that had it, so a list that loads after a tab change
    // does not drop the keyboard to the page.
    const had = document.activeElement;
    const tabFocus = had instanceof HTMLElement && had.getAttribute('role') === 'tab' && m.body.contains(had)
      ? { label: had.parentElement?.getAttribute('aria-label') ?? '', name: had.textContent }
      : null;
    m.body.replaceChildren(
      h('div', { class: 'dialog-head' }, h('h2', {}, h('span', { class: 'muted' }, 'Settings › '), 'Sources'), close),
      access.kind !== 'ready'
        ? h('div', { class: 'src-empty' }, h('p', {}, accessMessage(access)), ...(access.kind === 'signed-out' ? [h('button', { type: 'button', class: 'button primary', onclick: () => { m.close(); on.signIn(); } }, 'Sign in')] : []))
        : h('div', {},
            tabs('Sources settings', ['Sources', 'Connections', 'Templates'], tab, (i) => { tab = i; pane = i === 0 && detail ? pane : i === 2 && editingTemplate ? 'template' : null; render(); }),
            h('div', { class: side ? 'src-layout split' : 'src-layout' }, panel, side)),
      statusEl,
    );
    statusEl.textContent = status;
    if (tabFocus) {
      const again = Array.from(m.body.querySelectorAll<HTMLElement>('[role=tablist]'))
        .filter((l) => l.getAttribute('aria-label') === tabFocus.label)
        .flatMap((l) => Array.from(l.querySelectorAll<HTMLElement>('[role=tab]')))
        .find((t) => t.textContent === tabFocus.name);
      again?.focus();
    }
  };

  // A redraw of the open view, so status from the fold keeps up; an edit in progress is left alone.
  const refresh = () => {
    if (!m.isOpen() || pane === 'rules' || pane === 'template' || busy) return;
    const focused = document.activeElement as HTMLElement | null;
    const key = focused?.id;
    render();
    if (key) document.getElementById(key)?.focus();
  };

  return {
    el: m.el,
    extra: [addBox.el, confirmBox.el],
    isOpen: () => m.isOpen() || addBox.isOpen() || confirmBox.isOpen(),
    refresh,
    async open() {
      m.open();
      render();
      coreReady = await on.core();
      if (on.access().kind === 'ready') await loadAll();
      else render();
      m.body.querySelector<HTMLElement>('[role=tab][aria-selected=true]')?.focus();
    },
  };
}
