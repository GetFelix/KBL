// Features: the list of feature spaces and one feature's page. Every field shown was recorded on the log;
// the light is the fold's own, read through the wasm build. A button is enabled by what the tracker says the
// signed-in person may do (features.ts `controls`), says why when it is not, and the server still decides.
import {
  conditions,
  controls,
  lightGlyph,
  lightReason,
  lightWord,
  LIMITS,
  proposalRows,
  rulingRows,
  safeUrl,
  shortCommit,
  sortRows,
  specHref,
  staleText,
  threadRows,
  threadRequest,
  resolveRequest,
  retryRequest,
  workSummary,
  writebackText,
  fieldProblem,
  proposeRequest,
  refusalText,
  rulingProblem,
  bytesLeft,
  type Control,
  type ControlContext,
  type FeatureLight,
  type FeaturePage,
  type FeatureRow,
  type LightName,
  onceAtATime,
  viewerStamp,
  type TrackerPage,
  REASONS,
} from '../features.ts';
import { ago } from '../card.ts';
import { stageLabel } from '../stages.ts';
import { toAddress, type ViewState } from '../state.ts';
import { decisionPanel, publishDialog, reasonDialog, type Done, type Send } from './feature-dialogs.ts';
import { createDialog, editDialog, type EditKind } from './feature-form-dialogs.ts';
import { createNotice, formControls, knownPeople, publishControl, rightAfter, rightBackoff, rightNeedsRead, type CreateRight, type RightState, type SourceChoices } from '../feature-forms.ts';
import { byFocus, fill, h } from './dom.ts';
import { docsView } from './docs-view.ts';
import { parsePreview } from '../spec-marks.ts';
import { specDiffView } from './spec-diff-view.ts';
import { graphView } from './graph-view.ts';
import { NO_GRAPH, type GraphView } from '../feature-graph.ts';

export interface FeatureHandlers {
  /** Opens a feature's page (a plain click) or, with null, the list. */
  openFeature(id: string | null): void;
  openItem(id: string): void;
  /** Changes the open feature's tab, or the graph's form, filters or selection. */
  setGraph(change: Partial<GraphView>): void;
  signIn(): void;
  send: Send;
  /** The tracker's read of one feature: what the signed-in person may do, and the built items. A string is why it failed. */
  readTracker(feature: string): Promise<TrackerPage | string>;
  /** The features this person owns, holds work under or may decide, for Home. A string is why it could not say. */
  mine(): Promise<{ ids: string[]; truncated: boolean } | string>;
  /** Whether the signed-in person may create a feature, or why the tracker could not say. */
  createRight(): Promise<CreateRight | string>;
  /** The team's connected sources, or why they could not be read. */
  sources(): Promise<SourceChoices | string>;
  /** The tracker's publish run on the page's own fold (`Folder.publish_preview`), as JSON, or null before the fold loads. */
  previewPublish?(feature: string, by: string, commit: string, covers: number[], resplit: boolean): string | null;
  /** The steps an unsaved flow text binds, on the page's own fold (`Folder.flow_preview`), as JSON, or null before the fold loads. */
  flowPreview?(feature: string, a: number, text: string): string | null;
}

/** The address of a feature page, or of the list, keeping the page's own parameters such as the gateway. */
export const featureHref = (id: string | null): string => toAddress(location.search, { view: 'features', feature: id, open: null, query: '', filters: {}, layout: 'list' }) || '?';

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** A link that opens in place with a plain click and in a new tab with a modified one. */
function go(href: string, onclick: () => void, attrs: Record<string, string> = {}, ...children: (Node | string | null)[]): HTMLAnchorElement {
  return h('a', {
    href,
    ...attrs,
    onclick: (e) => {
      const m = e as MouseEvent;
      if (m.metaKey || m.ctrlKey || m.shiftKey || m.button !== 0) return;
      e.preventDefault();
      onclick();
    },
  }, ...children);
}

/** The light as a word and a shape, never a colour alone. */
export function lightChip(l: LightName): HTMLElement {
  return h('span', { class: 'light', 'data-light': l }, h('span', { class: 'light-glyph', 'aria-hidden': 'true' }, lightGlyph(l)), ` ${lightWord(l)}`);
}

let nextId = 0;

/** The line a group of disabled buttons shares. Focusable so a click on a disabled button can land on it. */
function reasonLine(c: Control, extra = ''): HTMLElement {
  const el = h('p', { id: `reason-${++nextId}`, class: 'muted small control-reason', tabindex: '-1' }, c.enabled ? '' : `${c.reason}${extra}`);
  // Signed out, the page says "Sign in to act" once; the line stays in the DOM so aria-describedby still reads it.
  el.hidden = c.enabled || c.reason === REASONS.signedOut;
  return el;
}

export function featuresView(on: FeatureHandlers, say: (text: string) => void) {
  const el = h('div', { class: 'features' });
  const panel = decisionPanel(on.send, (d) => finished(d));
  const publish = publishDialog(on.send, (d) => finished(d), (feature, commit, covers, resplit) => {
    // The person who would publish: the fold checks nothing of them, the tracker's role check is the button's.
    const by = latest?.tracker.kind === 'signed-in' ? latest.tracker.person : 'viewer';
    const json = on.previewPublish?.(feature, by, commit, covers, resplit);
    return json ? parsePreview(json) : null;
  });
  const reason = reasonDialog(on.send, (d) => finished(d));
  let focusName: string | null = null;
  const created = createDialog(on.send, (id, said) => {
    say(said);
    if (!id) return;
    // The record may land after the page opens; the focus goes to the name once the page is drawn.
    focusName = id;
    on.openFeature(id);
  });
  const edit = editDialog(on.send, (said) => finished({ said }));
  el.append(panel.el, publish.el, reason.el, created.el, edit.el);
  const list = h('section', { class: 'feature-list-section', 'aria-labelledby': 'features-title' });
  const page = h('div', { class: 'feature-page', hidden: true });
  el.append(list, page);

  /**
   * A button that stays in the page when it cannot act: `aria-disabled` keeps it focusable, so a keyboard or
   * screen reader user reaches it and hears why. `reason` is the visible line it is described by.
   */
  function action(label: string, c: Control, run: (button: HTMLButtonElement) => void, reason: HTMLElement | null, attrs: Record<string, string> = {}): HTMLButtonElement {
    const b = h('button', { type: 'button', class: 'button small', ...attrs }, label);
    if (!c.enabled) {
      b.setAttribute('aria-disabled', 'true');
      b.classList.add('is-disabled');
      if (reason) b.setAttribute('aria-describedby', reason.id);
    }
    b.addEventListener('click', () => {
      if (!c.enabled) return say(c.reason);
      run(b);
    });
    return b;
  }

  // What the tracker said the person may do, for the feature and person it was read for.
  let tracker: { key: string; data: TrackerPage | null; problem: string; checking: boolean } | null = null;
  let latest: ViewState | null = null;
  let lastRows: readonly FeatureRow[] | undefined;
  let lastPage: FeaturePage | undefined;
  let lastCtx = '';
  let replyTo: number | null = null;
  // A redraw while a dialog is open drops its opener; focus goes to the same control once the dialog is gone.
  let returnTo: string | null = null;

  const finished = (d: Done) => {
    say(d.said);
    // The live fold brings the new record; the tracker's read follows it so the buttons are current.
    void refreshTracker(true);
  };

  const context = (s: ViewState): ControlContext => ({
    signedIn: s.tracker.kind === 'signed-in',
    checking: tracker?.checking ?? false,
    viewer: tracker?.data?.viewer ?? null,
  });

  async function refreshTracker(force = false) {
    const s = latest;
    if (!s || s.tracker.kind !== 'signed-in' || !s.feature) return;
    const key = `${s.feature}|${s.tracker.person}`;
    if (!force && tracker?.key === key) return;
    tracker = { key, data: tracker?.key === key ? tracker.data : null, problem: '', checking: true };
    const got = await on.readTracker(s.feature);
    // The person moved on while the tracker answered.
    if (tracker?.key !== key) return;
    tracker = typeof got === 'string' ? { key, data: null, problem: got, checking: false } : { key, data: got, problem: '', checking: false };
    lastCtx = '';
    if (latest) render(latest);
  }

  // What the tracker says of the signed-in person on the list: may they create a feature. An answer is kept for a
  // minute, an error only until its backoff passes, and signing out drops both.
  let right: RightState | null = null;
  let lastRight = '';
  let rightTimer: ReturnType<typeof setTimeout> | undefined;

  async function readRight(s: ViewState) {
    if (s.tracker.kind !== 'signed-in') {
      right = null;
      clearTimeout(rightTimer);
      return;
    }
    const person = s.tracker.person;
    if (!rightNeedsRead(right, person, Date.now())) return;
    const prev: RightState | null = right?.person === person ? right : null;
    right = { person, got: null, at: Date.now(), fails: prev?.fails ?? 0 };
    const got = await on.createRight();
    if (right?.person !== person) return;
    right = rightAfter(prev, person, got, Date.now());
    clearTimeout(rightTimer);
    if (typeof got === 'string') rightTimer = setTimeout(() => latest && !latest.feature && void readRight(latest).then(() => latest && !latest.feature && renderList(latest)), rightBackoff(right.fails) + 50);
    if (latest && !latest.feature) renderList(latest);
  }

  const rightOf = (s: ViewState): CreateRight | string | null => (s.tracker.kind === 'signed-in' && right?.person === s.tracker.person ? right.got : null);

  /** The people the log names, for the owner fields. */
  const people = (s: ViewState): string[] =>
    knownPeople(
      s.tracker.kind === 'signed-in' ? s.tracker.person : null,
      [...(s.features ?? []).map((f) => f.owner), ...(s.featurePage ? [s.featurePage.owner] : [])],
      s.items.flatMap((i) => (i.assignee && 'person' in i.assignee ? [i.assignee.person] : [])),
    );

  const openCreate = onceAtATime(() => created.isOpen(), async (opener: HTMLElement, key: string) => {
    const s = latest;
    if (!s || s.tracker.kind !== 'signed-in') return;
    const sources = await on.sources();
    created.open({ person: s.tracker.person, people: people(s), sources }, () => byFocus(list, key) ?? opener);
  });

  /** The list's top line: the New feature button for a person who may create one, else who can. */
  function createLine(s: ViewState, key = 'new-feature', buttonOnly = false): HTMLElement | null {
    const signedIn = s.tracker.kind === 'signed-in';
    const got = rightOf(s);
    const notice = createNotice(signedIn, got);
    if (notice === null) return h('button', { type: 'button', class: 'button primary small', 'data-focus': key, onclick: (e) => void openCreate(e.currentTarget as HTMLElement, key) }, 'New feature');
    if (buttonOnly) return null;
    return h('p', { class: 'muted small create-notice' }, notice, ' ', signedIn ? null : h('button', { type: 'button', class: 'button ghost small', 'data-focus': 'sign-in', onclick: () => on.signIn() }, 'Sign in'));
  }

  // The list ---------------------------------------------------------------

  function renderList(s: ViewState) {
    const rows = s.features ?? [];
    void readRight(s);
    const rightKey = s.tracker.kind === 'signed-in' ? JSON.stringify(rightOf(s)) : s.tracker.kind;
    if (rows === lastRows && rightKey === lastRight) return;
    lastRows = rows;
    lastRight = rightKey;
    const focused = list.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.focus : undefined;
    const sorted = sortRows(rows);
    const head = createLine(s);
    fill(list, 
      // The header button only once there is a list; an empty list has its own call to action below.
      h('div', { class: 'page-head' },
        h('h2', { id: 'features-title' }, 'Features', sorted.length ? h('span', { class: 'count muted' }, ` ${sorted.length}`) : null),
        sorted.length || head?.tagName !== 'BUTTON' ? head : null),
      sorted.length
        ? h('ul', { class: 'feature-rows', 'aria-label': `${plural(sorted.length, 'feature')}, most urgent first` },
            ...sorted.map((f) =>
              h('li', { class: 'feature-row-item' },
                go(featureHref(f.id), () => on.openFeature(f.id), { class: 'feature-row', 'data-focus': `feature:${f.id}`, 'data-feature': f.id },
                  lightChip(f.light.light),
                  h('span', { class: 'feature-title', dir: 'auto' }, f.title ?? f.id),
                  h('span', { class: 'muted small feature-why' }, lightReason(f.light)),
                  h('span', { class: 'muted small feature-meta' }, [`owner ${f.owner}`, f.repo, f.spec?.commit ? `spec @ ${shortCommit(f.spec.commit)}` : 'no spec commit', plural(f.rulings, 'decision')].filter(Boolean).join(' · '))))))
        : h('div', { class: 'empty' },
            h('p', {}, s.synced ? 'No features yet.' : 'Reading the log.'),
            h('p', { class: 'muted small' }, 'A feature holds one spec, its decisions and the work under it. A triager or above can create the first one.'),
            s.synced ? createLine(s, 'new-feature-empty', true) : null),
    );
    if (focused) byFocus(list, focused)?.focus({ preventScroll: true });
  }

  // The page ---------------------------------------------------------------

  // Forms outlive redraws: a live record must not clear what someone is typing.
  const commentText = h('textarea', { id: 'feature-comment', class: 'field', rows: '3', 'aria-describedby': 'feature-comment-count feature-comment-reason', 'aria-label': 'Write a comment' }) as HTMLTextAreaElement;
  const commentKind = h('select', { id: 'feature-comment-kind', class: 'field select', 'aria-label': 'Comment or question' }, h('option', { value: 'comment' }, 'Comment'), h('option', { value: 'question' }, 'Question, holds the light red until a decider resolves it')) as HTMLSelectElement;
  const commentCount = h('p', { id: 'feature-comment-count', class: 'muted small field-count' });
  const commentError = h('p', { class: 'field-error', role: 'alert' });
  const commentReason = h('p', { id: 'feature-comment-reason', class: 'muted small control-reason' });
  const replying = h('p', { class: 'muted small', hidden: true });
  const commentSend = h('button', { type: 'submit', class: 'button primary small' }, 'Comment');
  const commentForm = h('form', { class: 'feature-form', novalidate: true },
    h('label', { for: commentText.id, class: 'field-label' }, 'Add to the thread'),
    commentText, commentCount, replying, h('div', { class: 'form-row' }, commentKind, commentSend), commentError, commentReason);

  const proposeTitle = h('input', { id: 'propose-title', type: 'text', class: 'field', autocomplete: 'off', 'aria-describedby': 'propose-title-count propose-reason', 'aria-required': 'true' }) as HTMLInputElement;
  const proposeText = h('textarea', { id: 'propose-text', class: 'field', rows: '4', 'aria-describedby': 'propose-text-count propose-reason', 'aria-required': 'true' }) as HTMLTextAreaElement;
  const proposeTitleCount = h('p', { id: 'propose-title-count', class: 'muted small field-count' });
  const proposeTextCount = h('p', { id: 'propose-text-count', class: 'muted small field-count' });
  const proposeError = h('p', { class: 'field-error', role: 'alert' });
  const proposeReason = h('p', { id: 'propose-reason', class: 'muted small control-reason' });
  const proposeSend = h('button', { type: 'submit', class: 'button primary small' }, 'Propose');
  const proposeForm = h('form', { class: 'feature-form', 'aria-labelledby': 'propose-heading', novalidate: true },
    h('h3', { id: 'propose-heading' }, 'Propose a decision'),
    h('p', { class: 'muted small' }, 'A proposal commits nothing. The owner or a decider accepts or rejects it.'),
    h('label', { for: proposeTitle.id, class: 'field-label' }, 'Title'), proposeTitle, proposeTitleCount,
    h('label', { for: proposeText.id, class: 'field-label' }, 'Text'), proposeText, proposeTextCount,
    h('div', { class: 'form-row' }, proposeSend), proposeError, proposeReason);

  const counts = () => {
    const t = bytesLeft(proposeTitle.value, LIMITS.title);
    const x = bytesLeft(proposeText.value, LIMITS.ruling);
    const c = bytesLeft(commentText.value, LIMITS.thread);
    const say = (left: number, max: number) => (left >= 0 ? `${left} of ${max} bytes left` : `${-left} bytes over the ${max} allowed`);
    proposeTitleCount.textContent = say(t, LIMITS.title);
    proposeTextCount.textContent = say(x, LIMITS.ruling);
    commentCount.textContent = say(c, LIMITS.thread);
    proposeTitleCount.toggleAttribute('data-over', t < 0);
    proposeTextCount.toggleAttribute('data-over', x < 0);
    commentCount.toggleAttribute('data-over', c < 0);
  };
  for (const f of [proposeTitle, proposeText, commentText]) f.addEventListener('input', counts);
  counts();

  const submitting = async (button: HTMLButtonElement, fail: HTMLElement, run: () => ReturnType<Send>, ok: () => void) => {
    if (button.getAttribute('aria-disabled') === 'true') return;
    button.setAttribute('aria-disabled', 'true');
    const { outcome } = await run().finally(() => button.removeAttribute('aria-disabled'));
    if (outcome.status === 'ok') {
      fail.textContent = '';
      return ok();
    }
    fail.textContent = refusalText(outcome);
  };

  proposeForm.addEventListener('submit', (e) => {
    e.preventDefault();
    const f = latest?.featurePage;
    if (!f) return;
    // A disabled form names why and sends nothing; the tracker would refuse the same call.
    const c = controls(f, context(latest!)).propose;
    if (!c.enabled) return void (proposeError.textContent = c.reason);
    const problem = rulingProblem(proposeTitle.value, proposeText.value);
    if (problem) {
      proposeError.textContent = problem;
      const field = fieldProblem('title', proposeTitle.value, LIMITS.title) ? proposeTitle : proposeText;
      field.setAttribute('aria-invalid', 'true');
      return field.focus();
    }
    proposeTitle.removeAttribute('aria-invalid');
    proposeText.removeAttribute('aria-invalid');
    void submitting(proposeSend, proposeError, () => on.send(proposeRequest(f.id, { title: proposeTitle.value, text: proposeText.value })), () => {
      proposeTitle.value = '';
      proposeText.value = '';
      counts();
      say('Proposed a decision.');
      proposeTitle.focus();
    });
  });

  commentForm.addEventListener('submit', (e) => {
    e.preventDefault();
    const f = latest?.featurePage;
    if (!f) return;
    const c = controls(f, context(latest!)).comment;
    if (!c.enabled) return void (commentError.textContent = c.reason);
    const problem = fieldProblem('comment', commentText.value, LIMITS.thread);
    if (problem) {
      commentError.textContent = problem;
      commentText.setAttribute('aria-invalid', 'true');
      return commentText.focus();
    }
    commentText.removeAttribute('aria-invalid');
    const req = threadRequest(f.id, { kind: commentKind.value === 'question' ? 'question' : 'comment', text: commentText.value, replyTo });
    void submitting(commentSend, commentError, () => on.send(req), () => {
      commentText.value = '';
      setReply(null);
      counts();
      say(req.body.kind === 'question' ? 'Asked the question.' : 'Commented.');
      commentText.focus();
    });
  });

  const setReply = (n: number | null) => {
    replyTo = n;
    replying.hidden = n === null;
    fill(replying, ...(n === null ? [] : [`Replying to #${n}. `, h('button', { type: 'button', class: 'button ghost small', onclick: () => (setReply(null), commentText.focus()) }, 'Cancel reply')]));
  };

  const head = h('header', { class: 'feature-head' });
  const lightBox = h('section', { class: 'feature-light-box', 'aria-labelledby': 'feature-light-title' });
  const decisions = h('section', { class: 'feature-decisions', 'aria-labelledby': 'feature-decisions-title' });
  const proposals = h('section', { class: 'feature-proposals', 'aria-labelledby': 'feature-proposals-title' });
  const work = h('section', { class: 'feature-work', 'aria-labelledby': 'feature-work-title' });
  const spec = h('section', { class: 'feature-spec', 'aria-labelledby': 'feature-spec-title' });
  const thread = h('section', { class: 'feature-thread', 'aria-labelledby': 'feature-thread-title' });
  const foot = h('footer', { class: 'feature-foot' });
  const threadList = h('div', { class: 'thread-list' });
  const note = h('p', { class: 'muted small', role: 'status' });
  const msg = h('div', { class: 'feature-msg' });
  const body = h('div', { class: 'feature-body', hidden: true });
  const tabs = h('nav', { class: 'feature-tabs', 'aria-label': 'Feature sections' });
  const overview = h('div', { class: 'feature-overview' },
    h('div', { class: 'feature-columns' },
      h('div', { class: 'feature-col' }, lightBox, work, spec),
      h('div', { class: 'feature-col' }, decisions, proposals, proposeForm, thread, threadList, commentForm)),
    foot);
  const graph = graphView({
    set: (change) => on.setGraph(change),
    itemHref: (id) => (latest?.featurePage ? itemHref(latest.featurePage, id) : '?'),
    openItem: (id) => on.openItem(id),
    say,
  });
  const diff = specDiffView(on.send, say);
  const docs = docsView({
    send: on.send,
    say,
    signIn: () => on.signIn(),
    // The editor's margin opens the same dialogs as the page's own Accept and Reject, with the same checks.
    accept: (p, b) => void openPanel('accept', undefined, p, b).then(() => {
      // The margin's button is in the editor, not the overview, so the overview does not take the keyboard back to it.
      if (returnTo?.startsWith('margin-')) returnTo = null;
    }),
    reject: (p, b) => {
      const f = latest?.featurePage;
      if (f) reason.open('reject', f, p, b);
    },
    flowPreview: (feature, a, text) => on.flowPreview?.(feature, a, text) ?? null,
  });
  page.append(msg, body);
  body.append(head, note, tabs, overview, graph.el, docs.el);
  let tabsKey = '';
  /** The feature's tabs as links, so each has an address of its own; a plain click switches in place. */
  function renderTabs(s: ViewState, f: FeaturePage) {
    const key = `${f.id}|${f.items.length}|${JSON.stringify(s.graph)}`;
    if (key === tabsKey) return;
    tabsKey = key;
    // Each link carries the whole current state, so a copied or opened link shows the same filters and selection.
    const tab = (which: GraphView['tab'], label: string, extra = '') =>
      go(toAddress(location.search, { view: 'features', feature: f.id, open: null, query: '', filters: {}, layout: 'list', graph: which === 'graph' ? { ...s.graph, tab: 'graph' } : which === 'artifacts' ? { ...NO_GRAPH, tab: 'artifacts' } : NO_GRAPH }) || '?',
        () => { on.setGraph({ tab: which }); if (which === 'graph') queueMicrotask(() => graph.focus()); },
        { class: 'feature-tab', 'data-focus': `tab:${which}`, ...(s.graph.tab === which ? { 'aria-current': 'page' } : {}) }, label, extra);
    const had = tabs.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.focus : undefined;
    fill(tabs, tab('overview', 'Overview'), tab('graph', 'Dependency graph', f.items.length ? ` (${f.items.length})` : ''), tab('artifacts', 'Artifacts'));
    if (had) byFocus(tabs, had)?.focus({ preventScroll: true });
  }

  const itemHref = (f: FeaturePage, item: string) => toAddress(location.search, { view: 'features', feature: f.id, open: item, query: '', filters: {}, layout: 'list' }) || '?';

  function renderPage(s: ViewState, f: FeaturePage) {
    const ctx = context(s);
    const c = controls(f, ctx);
    const rows = rulingRows(f, ctx);
    const props = proposalRows(f, ctx);
    const focused = page.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.focus : undefined;
    const reasonFor = (control: Control, extra = '') => reasonLine(control, extra);
    const decide = reasonFor(c.commit);
    const accept = reasonFor(c.accept);
    const closeReason = reasonFor(f.closed ? c.reopen : c.close);
    const fc = formControls(f, ctx);
    const pub = publishControl(c.publish, f);
    const publishReason = reasonFor(pub);
    const linkReason = reasonFor(fc.linkSpec);
    const ownerReason = reasonFor(fc.owner);
    const budgetReason = reasonFor(fc.budget);
    const editing = (kind: EditKind, key: string) => (b: HTMLButtonElement) => {
      returnTo = key;
      edit.open(kind, f, people(s), () => byFocus(page, key) ?? b);
    };

    fill(head, 
      h('nav', { 'aria-label': 'Breadcrumb', class: 'crumbs' }, go(featureHref(null), () => on.openFeature(null), { 'data-focus': 'crumb' }, 'Features'), ' / ', h('span', {}, f.title ?? f.id)),
      h('div', { class: 'feature-title-row' }, h('h2', { class: 'feature-name', tabindex: '-1', 'data-focus': 'name' }, f.title ?? f.id), lightChip(f.light.light), h('span', { class: 'muted small' }, lightReason(f.light))),
      h('p', { class: 'muted small' },
        `owner ${f.owner}`, f.repo ? ` · ${f.source ?? ''}:${f.repo}` : '',
        f.upstream ? ` · upstream ${f.upstream}` : '',
        f.closed ? ` · closed by ${f.closed.by}` : ''),
      h('p', { class: 'feature-edits' },
        action('Change owner…', fc.owner, editing('owner', 'change-owner'), ownerReason, { 'data-focus': 'change-owner' }),
        action('Raise budget…', fc.budget, editing('budget', 'raise-budget'), budgetReason, { 'data-focus': 'raise-budget' })),
      ownerReason, budgetReason,
      tracker?.problem ? h('p', { class: 'field-error', role: 'alert' }, `Could not read what you may do: ${tracker.problem}`) : null,
      s.tracker.kind !== 'signed-in' ? h('p', { class: 'muted small' }, 'Reading only. ', h('button', { type: 'button', class: 'button ghost small', onclick: () => on.signIn(), 'data-focus': 'sign-in' }, 'Sign in to act')) : null,
    );

    const conds = conditions(f.light);
    fill(lightBox, 
      h('h2', { id: 'feature-light-title' }, 'Light'),
      h('ul', { class: 'conditions' }, ...conds.map((k) =>
        h('li', { class: 'condition', 'data-ok': String(k.ok) },
          h('span', { class: 'condition-mark', 'aria-hidden': 'true' }, k.ok ? '✓' : '✗'),
          h('span', { class: 'sr-only' }, k.ok ? 'Met: ' : 'Not met: '),
          h('span', {}, k.text),
          k.refs.length ? h('span', { class: 'muted small condition-refs' }, ' ', ...k.refs.slice(0, 8).flatMap((r, i) => [i ? ', ' : '', refLink(f, r)])) : null,
          k.refs.length > 8 ? h('span', { class: 'muted small' }, ` and ${k.refs.length - 8} more`) : null))),
    );

    const current = rows.filter((r) => r.current);
    const replaced = rows.filter((r) => !r.current);
    const finish = f.reserved ? f.proposals.find((p) => p.p === f.reserved) : undefined;
    fill(decisions, 
      h('div', { class: 'section-head' },
        h('h2', { id: 'feature-decisions-title' }, 'Decisions', h('span', { class: 'count muted' }, ` ${current.length}`)),
        action(finish ? `Finish the decision for P${finish.p}` : 'Commit decision', c.commit, (b) => openPanel(finish ? 'finish' : 'commit', undefined, finish, b), decide, { 'data-focus': 'commit', class: 'button small primary' })),
      decide,
      current.length ? h('ul', { class: 'rulings' }, ...current.map((r) => rulingItem(f, r, c.supersede, decide))) : h('p', { class: 'muted' }, 'No decision committed yet.'),
      replaced.length
        ? h('details', { class: 'replaced' }, h('summary', {}, `Replaced decisions (${replaced.length})`),
            h('ul', { class: 'rulings' }, ...replaced.map((r) => rulingItem(f, r, c.supersede, decide))))
        : null,
    );

    const open_ = props.filter((p) => p.open);
    const decided = props.filter((p) => !p.open);
    fill(proposals, 
      h('h2', { id: 'feature-proposals-title' }, 'Proposals', h('span', { class: 'count muted' }, ` ${open_.length}`)),
      accept,
      open_.length ? h('ul', { class: 'proposals' }, ...open_.map((p) => proposalItem(f, p, accept))) : h('p', { class: 'muted' }, 'No open proposals.'),
      decided.length
        ? h('details', { class: 'replaced' }, h('summary', {}, `Decided proposals (${decided.length})`), h('ul', { class: 'proposals' }, ...decided.map((p) => proposalItem(f, p, accept))))
        : null,
    );

    const under = f.items;
    fill(work, 
      h('h2', { id: 'feature-work-title' }, 'Work under it', h('span', { class: 'count muted' }, ` ${under.length}`)),
      h('p', { class: 'muted small' }, workSummary(under, f.light)),
      under.length
        ? h('ul', { class: 'feature-items' }, ...under.map((i) =>
            h('li', { class: 'feature-item', 'data-item': i.id },
              go(itemHref(f, i.id), () => on.openItem(i.id), { class: 'row-id', 'data-focus': `item:${i.id}` }, i.id),
              h('span', {}, ` ${i.title} `),
              h('span', { class: 'muted small' }, `${i.work.replaceAll('_', ' ')} · ${i.stage ? stageLabel(i.stage) : 'unknown'}${i.holder ? ` · held by ${i.holder}` : ''}`),
              i.stale ? h('span', { class: 'stale-label' }, ` ${staleText(i)}`) : null)))
        : h('p', { class: 'muted' }, 'Nothing is built yet.'),
    );

    const newest = f.published.at(-1);
    const link = f.spec && specHref(f.source, f.spec, newest?.commit ?? null);
    fill(spec, 
      h('div', { class: 'section-head' },
        h('h2', { id: 'feature-spec-title' }, 'Spec'),
        h('div', { class: 'section-actions' },
          action(f.spec ? 'Change spec file…' : 'Link spec…', fc.linkSpec, editing('link-spec', 'link-spec'), linkReason, { 'data-focus': 'link-spec' }),
          action('Publish commit…', pub, (b) => { returnTo = b.dataset.focus ?? null; publish.open(f, b); }, publishReason, { 'data-focus': 'publish' }))),
      linkReason,
      publishReason,
      f.spec
        ? h('p', {}, h('code', {}, f.spec.path), ` in ${f.spec.repo}`, newest ? ` at ${shortCommit(newest.commit)}` : ', nothing published yet', link ? [' ', h('a', { href: link, target: '_blank', rel: 'noopener', 'data-focus': 'spec-link' }, 'Open on GitHub')] : null)
        : h('p', { class: 'muted' }, 'No spec file is linked yet.'),
      f.published.length
        ? h('ol', { class: 'commits', reversed: true }, ...[...f.published].reverse().map((p) =>
            h('li', {}, h('code', {}, shortCommit(p.commit)), ` published by ${p.by}, `,
              p.covers?.length ? `covers ${p.covers.map((n) => `D${n}`).join(', ')}` : 'covers no decision',
              p.digest ? (p.fetched_ms ? ` · copy fetched ${ago(p.fetched_ms, Date.now())}` : ' · copy stored') : ' · no copy fetched yet')))
        : null,
      f.published.length ? diff.el : null,
    );
    diff.render(f, ctx.signedIn);

    const resolveReason = reasonFor(c.resolve);
    fill(thread, h('h2', { id: 'feature-thread-title' }, 'Thread', h('span', { class: 'count muted' }, ` ${f.thread.length}`)), f.thread.some((e) => e.kind === 'question' && !e.resolved) ? resolveReason : null);
    fill(threadList, ...(f.thread.length ? [h('ul', { class: 'thread' }, ...threadRows(f.thread).map(({ entry: e, depth }) =>
      h('li', { class: 'thread-entry', 'data-entry': String(e.n), 'data-kind': e.kind, 'data-depth': String(depth), tabindex: '-1', 'data-focus': `entry:${e.n}` },
        h('p', { class: 'muted small' },
          h('strong', {}, e.by), ` #${e.n} `,
          h('span', { class: 'kind-tag' }, e.kind === 'finding' ? 'finding (agent)' : e.kind),
          e.reply_to ? ` · reply to #${e.reply_to}` : '',
          e.kind === 'question' ? (e.resolved ? ' · resolved' : ' · open') : ''),
        h('p', { class: 'thread-text', dir: 'auto' }, e.text ?? '(text not read)'),
        h('p', { class: 'thread-actions' },
          e.kind === 'finding' ? null : h('button', { type: 'button', class: 'button ghost small', 'data-focus': `reply:${e.n}`, onclick: () => (setReply(e.n), commentText.focus()) }, 'Reply'),
          e.kind === 'question' && !e.resolved ? action('Resolve', c.resolve, () => void resolve(f, e.n), resolveReason, { 'data-focus': `resolve:${e.n}` }) : null))))] : [h('p', { class: 'muted' }, 'Nothing said yet.')]));

    fill(foot, 
      f.closed
        ? action('Reopen feature', c.reopen, (b) => { returnTo = b.dataset.focus ?? null; reason.open('reopen', f, null, b); }, closeReason, { 'data-focus': 'reopen' })
        : action('Close feature', c.close, (b) => { returnTo = b.dataset.focus ?? null; reason.open('close', f, null, b); }, closeReason, { 'data-focus': 'close' }),
      closeReason,
    );

    commentSend.setAttribute('aria-disabled', String(!c.comment.enabled));
    commentReason.textContent = c.comment.enabled ? '' : c.comment.reason;
    commentReason.hidden = c.comment.reason === REASONS.signedOut;
    proposeSend.setAttribute('aria-disabled', String(!c.propose.enabled));
    proposeReason.textContent = c.propose.enabled ? '' : c.propose.reason;
    proposeReason.hidden = c.propose.reason === REASONS.signedOut;
    // Shown to anyone who may propose; a person the tracker says may not (a viewer) does not see it.
    proposeForm.hidden = ctx.signedIn && ctx.viewer !== null && !ctx.viewer.propose;
    const back = !focused && returnTo && !isOpen() ? returnTo : null;
    if (back) returnTo = null;
    const key = focused ?? back;
    if (key) byFocus(page, key)?.focus({ preventScroll: true });
  }

  function refLink(f: FeaturePage, r: { kind: 'item' | 'proposal' | 'entry' | 'ruling'; id: string }): Node | string {
    if (r.kind === 'item') return go(itemHref(f, r.id), () => on.openItem(r.id), { 'data-focus': `ref:item:${r.id}` }, r.id);
    const label = r.kind === 'proposal' ? `P${r.id}` : r.kind === 'ruling' ? `D${r.id}` : `#${r.id}`;
    const target = r.kind === 'proposal' ? `[data-proposal="${r.id}"]` : r.kind === 'ruling' ? `[data-ruling="${r.id}"]` : `[data-entry="${r.id}"]`;
    return h('button', { type: 'button', class: 'link-button', 'data-focus': `ref:${r.kind}:${r.id}`, onclick: () => page.querySelector<HTMLElement>(target)?.focus() }, label);
  }

  function rulingItem(f: FeaturePage, row: ReturnType<typeof rulingRows>[number], supersede: Control, decide: HTMLElement): HTMLElement {
    const r = row.ruling;
    const back = row.writeback;
    const text = writebackText(back);
    const url = back?.state.state === 'posted' ? safeUrl(back.state.url) : null;
    return h('li', { class: row.current ? 'ruling' : 'ruling replaced-ruling', 'data-ruling': String(r.n), tabindex: '-1', 'data-focus': `ruling:${r.n}` },
      h('p', {}, h('strong', {}, `D${r.n}`), ' ', row.current ? h('span', { class: 'ruling-title', dir: 'auto' }, r.title) : h('s', { class: 'ruling-title', dir: 'auto' }, r.title),
        row.replacement ? [` replaced by `, h('button', { type: 'button', class: 'link-button', 'data-focus': `to:${row.replacement.n}`, onclick: () => page.querySelector<HTMLElement>(`[data-ruling="${row.replacement!.n}"]`)?.focus() }, `D${row.replacement.n}`)] : null),
      h('p', { class: 'ruling-text', dir: 'auto' }, r.text),
      h('p', { class: 'muted small' },
        `committed by ${r.by}`,
        r.spec_commit ? ` · spec ${shortCommit(r.spec_commit)}` : ' · before any spec commit',
        r.supersedes ? ` · replaces D${r.supersedes}` : '',
        r.from_proposal ? ` · from P${r.from_proposal}` : ''),
      text
        ? h('p', { class: 'writeback small', 'data-state': back!.state.state },
            h('span', {}, `${text} `),
            url ? h('a', { href: url, target: '_blank', rel: 'noopener', 'data-focus': `wb:${r.n}` }, 'View comment') : null,
            row.retry ? retryButton(f, r.n, row.retry) : null)
        : null,
      row.supersede ? h('p', {}, action('Supersede', supersede, (b) => openPanel('supersede', r, undefined, b), decide, { 'data-focus': `supersede:${r.n}` })) : null);
  }

  function retryButton(f: FeaturePage, n: number, c: Control): HTMLElement {
    const line = reasonLine(c);
    return h('span', { class: 'retry' }, action('Retry', c, () => void retry(f, n), line, { 'data-focus': `retry:${n}` }), line);
  }

  function proposalItem(f: FeaturePage, row: ReturnType<typeof proposalRows>[number], reasonEl: HTMLElement): HTMLElement {
    const p = row.proposal;
    const url = p.source?.kind === 'upstream' ? safeUrl(p.source.url) : null;
    return h('li', { class: 'proposal', 'data-proposal': String(p.p), tabindex: '-1', 'data-focus': `proposal:${p.p}`, 'data-state': row.open ? 'open' : row.became ? 'accepted' : 'rejected' },
      h('p', {}, h('strong', {}, `P${p.p}`), ' ', p.title, row.became ? ` (accepted as D${row.became})` : row.open ? '' : ' (rejected)'),
      h('p', { class: 'ruling-text', dir: 'auto' }, p.text),
      h('p', { class: 'muted small' }, row.source, url ? [' · ', h('a', { href: url, target: '_blank', rel: 'noopener', 'data-focus': `src:${p.p}` }, 'source comment')] : null),
      row.flag ? h('p', { class: 'source-flag small' }, row.flag) : null,
      row.open
        ? h('p', { class: 'proposal-actions' },
            action('Accept', row.accept, (b) => openPanel('accept', undefined, p, b), reasonEl, { 'data-focus': `accept:${p.p}` }),
            action('Reject', row.reject, (b) => { returnTo = b.dataset.focus ?? null; reason.open('reject', f, p, b); }, reasonEl, { 'data-focus': `reject:${p.p}` }))
        : null);
  }

  /** Reads what the tracker says now, then opens the panel, so the built list and the permissions are current. */
  const openPanel = onceAtATime(() => panel.isOpen(), async (mode: 'commit' | 'supersede' | 'accept' | 'finish', ruling: ReturnType<typeof rulingRows>[number]['ruling'] | undefined, proposal: FeaturePage['proposals'][number] | undefined, opener: HTMLElement) => {
    const f = latest?.featurePage;
    if (!f) return;
    await refreshTracker(true);
    const built = tracker?.data?.built ?? [];
    returnTo = opener.dataset.focus ?? null;
    panel.open({ mode, feature: latest?.featurePage ?? f, built, ruling, proposal }, opener);
  });

  async function resolve(f: FeaturePage, n: number) {
    const { outcome } = await on.send(resolveRequest(f.id, n));
    note.textContent = outcome.status === 'ok' ? '' : refusalText(outcome);
    if (outcome.status === 'ok') say(`Resolved #${n}.`);
  }

  async function retry(f: FeaturePage, n: number) {
    const { outcome } = await on.send(retryRequest(f.id, n));
    note.textContent = outcome.status === 'ok' ? '' : refusalText(outcome);
    if (outcome.status === 'ok') say(`Put the comment for D${n} back in the queue.`);
  }

  let formsFor: string | null = null;
  let viewerFor = '';
  let lastFeature: string | null = null;
  let msgKey = '';

  function render(s: ViewState) {
    latest = s;
    const showPage = s.feature !== null;
    list.hidden = showPage;
    page.hidden = !showPage;
    if (!showPage) return renderList(s);
    // Back on the list the right is read again, so a role change since is not hidden by an old answer.
    if (right && typeof right.got !== 'string') right = { ...right, at: 0 };
    void refreshTracker();
    lastFeature = s.feature;
    if (formsFor !== s.feature) {
      // Another feature's page: nothing typed for the last one is sent to this one.
      formsFor = s.feature;
      for (const f of [proposeTitle, proposeText, commentText]) f.value = '';
      setReply(null);
      counts();
      lastPage = undefined;
    }
    const f = s.featurePage;
    if (!f) {
      const key = `${f}|${s.synced}`;
      body.hidden = true;
      msg.hidden = false;
      if (key !== msgKey) {
        msgKey = key;
        fill(msg, f === null && s.synced
          ? h('div', { class: 'empty' }, h('p', {}, 'The log has no such feature.'), go(featureHref(null), () => on.openFeature(null), { 'data-focus': 'crumb' }, 'Back to features'))
          : h('p', { class: 'muted' }, 'Reading the log.'));
      }
      return;
    }
    // Another person's record can change what this one may do; the tracker's answer follows it.
    const stamp = viewerStamp(f);
    if (viewerFor && viewerFor !== stamp && viewerFor.startsWith(`${f.id}|`)) void refreshTracker(true);
    viewerFor = stamp;
    msgKey = '';
    msg.hidden = true;
    body.hidden = false;
    overview.hidden = s.graph.tab !== 'overview';
    renderTabs(s, f);
    graph.render(s);
    docs.render(s, context(s));
    if (overview.hidden) return;
    const key = `${s.tracker.kind === 'signed-in' ? s.tracker.person : ''}|${tracker?.checking}|${tracker?.problem}|${JSON.stringify(tracker?.data?.viewer ?? null)}`;
    if (f === lastPage && key === lastCtx) return;
    lastPage = f;
    lastCtx = key;
    renderPage(s, f);
    if (focusName === f.id) {
      focusName = null;
      page.querySelector<HTMLElement>('.feature-name')?.focus();
    }
  }

  /** The commit panel for the open feature, from the palette and `D`; a disabled one says why instead. */
  const trigger = (which: 'commit' | 'publish' | 'propose' | 'comment') => {
    const s = latest;
    const f = s?.featurePage;
    if (!s || !f) return false;
    const c = controls(f, context(s));
    if (which === 'comment') {
      commentText.focus();
      return true;
    }
    if (which === 'propose') {
      if (!c.propose.enabled) return (say(c.propose.reason), false);
      proposeTitle.focus();
      return true;
    }
    const control = which === 'commit' ? c.commit : publishControl(c.publish, f);
    if (!control.enabled) return (say(control.reason), false);
    const opener = page.querySelector<HTMLElement>(`[data-focus="${which}"]`);
    if (which === 'publish') publish.open(f, opener);
    else {
      const reserved = f.reserved ? f.proposals.find((p) => p.p === f.reserved) : undefined;
      void openPanel(reserved ? 'finish' : 'commit', undefined, reserved, opener as HTMLElement);
    }
    return true;
  };

  /** Moves the keyboard to the next or previous thread entry (J and K), or the next feature in the list. */
  const move = (step: number) => {
    const s = latest;
    if (!s) return;
    const stops = Array.from(el.querySelectorAll<HTMLElement>(s.feature ? (s.graph.tab === 'graph' ? '.gnode, .graph-row a' : '.thread-entry') : '.feature-row'));
    if (!stops.length) return;
    const at = stops.findIndex((x) => x === document.activeElement || x.contains(document.activeElement));
    const next = at < 0 ? (step > 0 ? 0 : stops.length - 1) : Math.max(0, Math.min(stops.length - 1, at + step));
    stops[next]!.focus();
    stops[next]!.scrollIntoView({ block: 'nearest' });
  };

  const isOpen = () => panel.isOpen() || publish.isOpen() || reason.isOpen() || created.isOpen() || edit.isOpen() || docs.isOpen();

  return { el, render, trigger, move, isOpen, focusLinks: () => docs.focusLinks(), focusFlows: () => docs.focusFlows(), editorOpen: docs.editorOpen, confirmLeave: docs.confirmLeave, editorCommand: docs.editorCommand, toggleGraphMode: () => graph.toggleMode(), /** After opening a feature the focus is on its name; back on the list it returns to the row it left. */
    focus: () => {
      if (latest?.feature) return page.querySelector<HTMLElement>('.feature-name')?.focus();
      (list.querySelector<HTMLElement>(`.feature-row[data-feature="${CSS.escape(lastFeature ?? '')}"]`) ?? list.querySelector<HTMLElement>('.feature-row'))?.focus();
    },
  };
}

export type { FeatureLight };
