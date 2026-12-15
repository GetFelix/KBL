// The artifact editor (docs/design/spec-editor.md#the-editor): one text buffer in a native textarea, so undo, redo, input
// methods and selection are the browser's own and there is a single history. Text and Preview modes, a Form mode for
// models and APIs, a problems list that offers to link a file the text names, the keys from the registry, a draft kept in this browser, and a guard before leaving with changes.
// A form change is applied to the textarea as typed text (execCommand insertText), so it joins that single history.
// The text leaves the browser only when the person saves: it goes to the tracker, the browser goes to GitHub to approve the
// save, and the draft stays in this browser for when it comes back.
import {
  authorizeUrl,
  baseOf,
  decodeFile,
  draftKey,
  dropDraft,
  EDIT_MAX_BYTES,
  editorControls,
  findProblems,
  hasForm,
  hasPreview,
  holdDraft,
  MAX_PROBLEMS,
  nextMode,
  type EditorMode,
  INDENT,
  keepDraft,
  lineOf,
  loadDraft,
  MARKDOWN_KINDS,
  nextProblem,
  offsetOfLine,
  openedAt,
  problemCount,
  saveControl,
  saveLabel,
  saveRefusal,
  compareUrl,
  otherDrafts,
  type DraftStore,
  type EditorContext,
  type Problem,
} from '../doc-editor.ts';
import { refusalText, specHref, type Proposal } from '../features.ts';
import { parseFlowPreview, parseFlowRead } from '../flow.ts';
import { renderFlowPreview } from './flow-view.ts';
import { coverEdit, isSpecFile, margin as marginOf, readOutline, sectionAt, type SpecCore } from '../spec-marks.ts';
import { docControls, kindFor, saveRequest, saveState, type DocKind, type DocRow } from '../feature-docs.ts';
import type { Send } from './feature-dialogs.ts';
import { editorCommandFor, type CommandId } from '../keys.ts';
import { editText, linkedPaths, mergeProblems, modelProblems, readForm, readGraph, refChoices, type Edit, type ModelCore } from '../model-form.ts';
import { apiEditText, apiProblems, linkKind, readApiForm, readApiPreview, schemaChoices, type ApiCore, type ApiEdit } from '../api-form.ts';
import init, { api_edit, api_form, api_preview, api_problems, flow_read, model_edit, model_form, model_graph, model_problems, spec_cover, spec_diff, spec_outline } from '../wasm/kbl_wasm.js';
import { modal } from './dialog.ts';
import { apiFormView } from './api-form-view.ts';
import { linkButton, renderApiPreview } from './api-preview.ts';
import { modelFormView } from './model-form-view.ts';
import { specMargin } from './spec-margin.ts';
import { renderModelPreview } from './model-preview.ts';
import { renderMarkdown } from './markdown-view.ts';
import { h } from './dom.ts';

export interface EditorHandlers {
  say(text: string): void;
  /** Leaves the editor for the artifact list, after the guard. */
  leave(): void;
  /** Leaves the editor and puts the keyboard on the form that links an artifact. */
  link(): void;
  send: Send;
  /** Sends the browser to GitHub to approve a save. */
  go(url: string): void;
  /** The page's own address, for GitHub to send the browser back to. */
  here(): string;
  /** Links a repo file the text names to the feature, in the artifact's repo. Resolves to whether it was linked. */
  linkFile(path: string, kind: DocKind): Promise<boolean>;
  /** Opens another linked artifact in the editor, after the leave guard. */
  openDoc(a: number): void;
  /** The feature page's own Accept and Reject for an open proposal in the margin. */
  accept(p: Proposal, opener: HTMLElement): void;
  reject(p: Proposal, opener: HTMLElement): void;
  /** The steps a flow text binds against the page's own fold (`Folder.flow_preview`), as JSON, or null before it loads. */
  flowPreview?(a: number, text: string): string | null;
}

/** Whether a kind is read by the core's forms, so the editor needs the wasm for its form, problems and preview. */
const structured = (kind: DocKind | undefined): boolean => kind === 'model' || kind === 'api';
/** Whether a kind's preview reads its text through the core: a flow's list form, before the page's fold loads. */
const flowing = (kind: DocKind | undefined): boolean => kind === 'flow';
/** Whether a kind has the decisions margin, which reads the text's markers through the core. */
const marked = (kind: DocKind | undefined): boolean => !!kind && MARKDOWN_KINDS.has(kind);

let ids = 0;

export function docEditor(on: EditorHandlers, mac: boolean, store: DraftStore & { length: number; key(i: number): string | null }) {
  const n = ++ids;
  const titleId = `ed-title-${n}`;
  const el = h('section', { class: 'doc-editor', 'aria-labelledby': titleId, hidden: true });
  const title = h('h3', { id: titleId, tabindex: '-1' });
  const back = h('button', { type: 'button', class: 'button small', 'data-focus': 'editor-back' }, 'Back to artifacts');
  const opened = h('p', { class: 'muted small' });
  const source = h('p', { class: 'muted small', role: 'status' });
  // Where the text stands: Draft in this browser, Save pending, PR open or Published at a commit.
  const label = h('p', { class: 'small editor-save-label' });
  // A draft this browser kept under an older base commit, offered with what saving it would do.
  const older = h('div', { class: 'editor-older', role: 'region', 'aria-label': 'An older draft' });
  older.hidden = true;
  const reason = h('p', { class: 'muted small control-reason', id: `ed-reason-${n}` });
  const textMode = h('button', { type: 'button', class: 'button small', 'data-focus': 'editor-text', 'aria-pressed': 'true' }, 'Text');
  const formMode = h('button', { type: 'button', class: 'button small', 'data-focus': 'editor-form', 'aria-pressed': 'false' }, 'Form');
  const previewMode = h('button', { type: 'button', class: 'button small', 'data-focus': 'editor-preview', 'aria-pressed': 'false' }, 'Preview');
  const fileInput = h('input', { type: 'file', hidden: true, tabindex: '-1', accept: '.md,.markdown,.txt,.json,.yaml,.yml,.mmd,.mermaid,text/*,application/json', 'aria-hidden': 'true' });
  const openFile = h('button', { type: 'button', class: 'button small', 'data-focus': 'editor-file' }, 'Open a copy from your computer');
  const tabId = `ed-tab-${n}`;
  const tabIndent = h('input', { type: 'checkbox', id: tabId });
  const text = h('textarea', { class: 'editor-text', id: `ed-text-${n}`, spellcheck: 'false', autocomplete: 'off', autocapitalize: 'off', wrap: 'off', maxlength: String(EDIT_MAX_BYTES), 'aria-describedby': `ed-hint-${n} ed-reason-${n}` });
  const textLabel = h('label', { for: text.id, class: 'editor-label' });
  const preview = h('div', { class: 'editor-preview', role: 'region', tabindex: '0', hidden: true });
  const hint = h('p', { class: 'muted small', id: `ed-hint-${n}` });
  const problemsHead = h('h4', {}, 'No problems');
  const problemsList = h('ul', { class: 'plain-list editor-problems-list' });
  const problemsBox = h('section', { class: 'editor-problems', 'aria-labelledby': `ed-problems-${n}`, tabindex: '-1' }, problemsHead, problemsList);
  problemsHead.id = `ed-problems-${n}`;
  const save = h('button', { type: 'button', class: 'button small primary', 'data-focus': 'editor-save' }, 'Save as pull request');
  const discard = h('button', { type: 'button', class: 'button small', 'data-focus': 'editor-discard' }, 'Discard draft');
  const saveNote = h('p', { class: 'muted small control-reason', id: `ed-save-${n}`, role: 'status' });
  const lastSave = h('p', { class: 'small editor-last-save' });
  const fileErr = h('p', { class: 'field-error', role: 'alert' });
  const guard = modal('Leave the editor', 'editor-guard');
  const discardBox = modal('Discard the draft', 'editor-guard');
  const modelForm = modelFormView({
    apply: (e, focus) => applyEdit(e, focus),
    undo: () => history('undo'),
    redo: () => history('redo'),
    say: (t) => on.say(t),
  });
  const margin = specMargin({
    goTo: (line) => goTo(line),
    cover: (slug, num) => cover(slug, num),
    accept: (p, b) => on.accept(p, b),
    reject: (p, b) => on.reject(p, b),
    say: (t) => on.say(t),
  });
  const apiForm = apiFormView({
    apply: (e, focus) => applyEdit(e, focus),
    undo: () => history('undo'),
    redo: () => history('redo'),
    say: (t) => on.say(t),
  });

  el.append(
    h('div', { class: 'editor-head' }, title, back),
    opened, label, source, older, reason,
    h('div', { class: 'editor-bar', role: 'group', 'aria-label': 'Editor modes and actions' }, textMode, formMode, previewMode, openFile, h('label', { class: 'editor-tab', for: tabId }, tabIndent, ' Tab indents'), fileInput),
    fileErr,
    h('div', { class: 'editor-main' },
      h('div', { class: 'editor-pane' }, textLabel, text, modelForm.el, apiForm.el, preview),
      margin.el),
    hint,
    problemsBox,
    h('div', { class: 'editor-actions' }, save, discard),
    saveNote,
    lastSave,
    guard.el, discardBox.el,
  );

  let doc: DocRow | null = null;
  let ctx: EditorContext = { signedIn: false, checking: false, page: null };
  let key = '';
  /** The commit the open text is based on, for the comparison after a conflicting save. */
  let openedBase = '';
  let original = '';
  let mode: EditorMode = 'text';
  // The core's form functions, loaded on the first model or API opened. The page has usually loaded them already.
  let core: (ModelCore & ApiCore & SpecCore & { flow_read(text: string): string }) | null = null;
  let problems: Problem[] = [];
  let announced = -1;
  let timer = 0;
  let isOpen = false;
  let kept = true;
  let who = '';
  let feature = '';
  /** A save is on its way to the tracker. */
  let saving = false;
  /** The browser is leaving for GitHub with the draft kept, so the guard stays quiet. */
  let leaving = false;
  /** The tracker's refusal of the last save, shown until the next try. */
  let refusal = '';

  const controls = () => editorControls(ctx);
  const dirty = () => isOpen && text.value !== original;
  const chord = (id: CommandId) => (id === 'docSave' ? (mac ? '⌘ S' : 'Ctrl S') : id === 'docMode' ? (mac ? '⌘ Option M' : 'Ctrl Alt M') : '');

  const beforeUnload = (e: BeforeUnloadEvent) => {
    if (leaving || !dirty()) return;
    e.preventDefault();
    e.returnValue = '';
  };
  window.addEventListener('beforeunload', beforeUnload);

  function paintProblems(speak: boolean): void {
    if (!doc) return;
    problems = findProblems(text.value, doc.kind, doc.path);
    const linked = linkedPaths(doc, ctx.page?.docs ?? []);
    if (doc.kind === 'model' && core) problems = mergeProblems(problems, modelProblems(core, doc.path, text.value, linked), MAX_PROBLEMS);
    if (doc.kind === 'api' && core) problems = mergeProblems(problems, apiProblems(core, doc.path, text.value, linked), MAX_PROBLEMS);
    const link = docControls(ctx).link;
    problemsHead.textContent = problemCount(problems.length);
    problemsList.replaceChildren(...problems.map((p, i) => h('li', {},
      p.line > 0
        ? h('button', { type: 'button', class: 'button small ghost', 'data-focus': `problem:${i}`, onclick: () => goTo(p.line) }, `Line ${p.line}: ${p.message}`)
        : h('span', { class: 'small' }, p.message),
      // A file the text names that is not linked: the same link the artifact page makes, with the same checks.
      p.link ? [' ', linkButton(p.link, link, { link: (path) => void linkIt(path), say: on.say }, 'problem-link')] : null)));
    // A change in the count is said once, politely. Focus stays where the person is typing.
    if (speak && problems.length !== announced) on.say(problemCount(problems.length));
    announced = problems.length;
  }

  function goTo(line: number): void {
    setMode('text');
    const at = offsetOfLine(text.value, line);
    text.focus();
    text.setSelectionRange(at, at);
    // A textarea does not scroll to a programmatic selection everywhere, so put the line near the top by its height.
    const lh = parseFloat(getComputedStyle(text).lineHeight) || 18;
    text.scrollTop = Math.max(0, (line - 3) * lh);
  }

  /** Links a file the text names, then puts the keyboard back in the editor: the button it was on is gone once linked. */
  async function linkIt(path: string): Promise<void> {
    if (!doc) return;
    const ok = await on.linkFile(path, linkKind(path, kindFor));
    if (!ok || !isOpen) return;
    const active = document.activeElement;
    if (!active || active === document.body || !el.contains(active)) (mode === 'preview' ? preview : problemsBox).focus({ preventScroll: true });
  }

  function paintPreview(): void {
    if (doc?.kind === 'api') {
      if (!core) return void preview.replaceChildren(h('p', {}, 'Loading the preview.'));
      const docs = ctx.page?.docs ?? [];
      preview.replaceChildren(renderApiPreview(readApiPreview(core, doc, text.value, docs), ctx.page, docControls(ctx).link, {
        open: (a) => on.openDoc(a),
        link: (path) => void linkIt(path),
        say: on.say,
      }));
      return;
    }
    if (doc?.kind === 'model') {
      if (!core) return void preview.replaceChildren(h('p', {}, 'Loading the preview.'));
      preview.replaceChildren(renderModelPreview(readForm(core, doc.path, text.value), readGraph(core, doc.path, text.value)));
      return;
    }
    if (doc?.kind === 'flow') return paintFlowPreview(doc);
    preview.replaceChildren(renderMarkdown(text.value));
  }

  /**
   * The list form of a flow text: the page's fold reads it and joins its steps to the items' recorded status. Before the
   * fold loads, the core's read alone shows the bindings without their items.
   */
  function paintFlowPreview(d: DocRow): void {
    const href = specHref(ctx.feature?.source ?? null, d, d.read?.commit ?? null);
    const live = parseFlowPreview(on.flowPreview?.(d.a, text.value) ?? null);
    const read = live ?? (core ? (() => {
      const r = parseFlowRead(core.flow_read(text.value));
      return r ? { read: r, steps: null } : null;
    })() : null);
    if (!read) return void preview.replaceChildren(h('p', {}, 'Loading the preview.'));
    // Typing repaints the preview: the keyboard stays where it was when it was inside.
    const active = document.activeElement;
    const key = active instanceof HTMLElement && preview.contains(active) ? active.dataset.focus : undefined;
    preview.replaceChildren(renderFlowPreview(read, text.value, href, { open: (a) => on.openDoc(a) }));
    if (key) preview.querySelector<HTMLElement>(`[data-focus="${CSS.escape(key)}"]`)?.focus({ preventScroll: true });
  }

  /** What the margin was last painted from, so a sync that changes nothing leaves it alone. */
  let marginKey = '';
  let marginText: string | null = null;

  /** The decisions margin of a Markdown text, from the core's walk of the text and the fold's feature page. */
  function paintMargin(force = false): void {
    margin.el.hidden = !marked(doc?.kind);
    if (!doc || margin.el.hidden) return;
    if (!core) return void (margin.el.hidden = true);
    const key = JSON.stringify([ctx.feature?.rulings, ctx.feature?.proposals, ctx.feature?.spec, ctx.decide?.viewer, ctx.decide?.signedIn, ctx.decide?.checking, controls().edit]);
    if (!force && key === marginKey && text.value === marginText) return;
    marginKey = key;
    marginText = text.value;
    const o = readOutline(core, text.value);
    const m = marginOf(o, ctx.feature ?? null, ctx.decide ?? { signedIn: ctx.signedIn, checking: ctx.checking, viewer: null }, isSpecFile(ctx.feature ?? null, doc));
    margin.paint(m, controls().edit, sectionAt(o, lineOf(text.value, text.selectionStart)));
  }

  /** Names decision `num` under the heading `slug`, typed into the text box so it is one step of its undo history. */
  function cover(slug: string, num: number): boolean {
    if (!doc || !core) return false;
    if (!controls().edit.enabled) return (on.say(controls().edit.reason), false);
    const r = coverEdit(core, text.value, slug, num);
    if ('error' in r) return (on.say(r.error), false);
    // The text box is hidden in Preview mode, and typing needs it focused.
    if (mode === 'preview') setMode('text');
    typeInto(r);
    paintMargin(true);
    return true;
  }

  /** Types a replacement into the text box as the person would, so it joins the single undo history. */
  function typeInto(r: { start: number; end: number; text: string }): void {
    text.focus({ preventScroll: true });
    text.setSelectionRange(r.start, r.end);
    // insertText keeps the single undo history; an empty replacement is a delete. Only into the text box itself.
    const done = document.activeElement === text && (r.text ? document.execCommand('insertText', false, r.text) : r.start === r.end || document.execCommand('delete'));
    if (!done) {
      // A browser without insertText on a textarea: the change still lands, outside the undo history.
      text.setRangeText(r.text, r.start, r.end, 'end');
      changed();
    }
  }

  /** The reason the form is locked, as last painted, so a sync that changes nothing leaves the form alone. */
  let formLock: string | null = null;

  /** The form view for the open artifact's kind. */
  const formView = () => (doc?.kind === 'api' ? apiForm : modelForm);

  function paintForm(focus?: string): void {
    if (!doc || !core) return;
    const c = controls();
    formLock = c.edit.enabled ? '' : c.edit.reason;
    // Painting replaces the controls, so the keyboard goes back to the one it was on.
    const view = formView();
    const active = document.activeElement;
    const key = focus ?? (active instanceof HTMLElement && view.el.contains(active) ? (active.dataset.focus ?? '') : undefined);
    const docs = ctx.page?.docs ?? [];
    if (doc.kind === 'api') {
      const read = readApiForm(core, doc.path, text.value);
      apiForm.paint(read, 'form' in read ? schemaChoices(doc, read.form, docs) : [], formLock);
    } else {
      const read = readForm(core, doc.path, text.value);
      modelForm.paint(read, 'form' in read ? refChoices(doc, read.form, docs) : [], formLock);
    }
    if (key !== undefined) view.focus(key);
  }

  /** Loads the core's model functions once. Failing leaves Text mode, which needs nothing. */
  async function loadCore(): Promise<boolean> {
    if (core) return true;
    try {
      await init();
      core = { model_form, model_problems, model_edit, model_graph, api_form, api_problems, api_edit, api_preview, spec_outline, spec_cover, spec_diff, flow_read };
      return true;
    } catch {
      on.say(marked(doc?.kind) ? 'The decisions margin could not load. Text mode still works.' : 'The form could not load. Text mode still works.');
      return false;
    }
  }

  function setMode(next: EditorMode): void {
    if (next === 'preview' && !(doc && hasPreview(doc.kind))) return void on.say('This kind of artifact has no preview yet.');
    if (next === 'form' && !(doc && hasForm(doc.kind))) return void on.say('This kind of artifact has no form.');
    if (next !== 'text' && structured(doc?.kind) && !core) {
      // The wasm is usually loaded with the page; when it is not, the mode follows once it is.
      void loadCore().then((ok) => {
        if (ok && isOpen) (paintProblems(false), setMode(next));
      });
      return;
    }
    mode = next;
    textMode.setAttribute('aria-pressed', String(next === 'text'));
    formMode.setAttribute('aria-pressed', String(next === 'form'));
    previewMode.setAttribute('aria-pressed', String(next === 'preview'));
    // In Form mode the text box stays in the page, out of sight, because form changes are typed into it.
    text.hidden = next === 'preview';
    text.classList.toggle('sr-only', next === 'form');
    text.tabIndex = next === 'form' ? -1 : 0;
    textLabel.classList.toggle('sr-only', next === 'form');
    modelForm.el.hidden = next !== 'form' || doc?.kind !== 'model';
    apiForm.el.hidden = next !== 'form' || doc?.kind !== 'api';
    preview.hidden = next !== 'preview';
    if (next === 'preview') paintPreview();
    if (next === 'form') return paintForm('');
    (next === 'text' ? text : preview).focus({ preventScroll: true });
  }

  /**
   * Applies a form change as typed text, so it is one step of the text box's history, then paints the form again and
   * puts the keyboard back on the control that made it.
   */
  function applyEdit(e: Edit | ApiEdit, focus: string): void {
    if (!doc || !core) return;
    if (!controls().edit.enabled) return on.say(controls().edit.reason);
    const r = doc.kind === 'api' ? apiEditText(core, doc.path, text.value, e as ApiEdit) : editText(core, doc.path, text.value, e as Edit);
    if ('error' in r) {
      on.say(r.error);
      return paintForm(focus);
    }
    typeInto(r);
    paintForm(focus);
  }

  /** Undo or redo from the form: the text box's own history, which holds the form's changes too. */
  function history(which: 'undo' | 'redo'): void {
    if (!controls().edit.enabled) return on.say(controls().edit.reason);
    const before = text.value;
    text.focus({ preventScroll: true });
    document.execCommand(which);
    if (text.value === before) on.say(which === 'undo' ? 'Nothing to undo.' : 'Nothing to redo.');
    paintForm(which === 'undo' ? 'form-undo' : 'form-redo');
  }

  function remember(): void {
    kept = keepDraft(store, key, text.value, original);
    const said = kept ? 'Changes kept as a draft in this browser, for you, until you save, discard or sign out. They are not in the repo.' : 'This text is too large or the browser will not keep it, so there is no draft.';
    // Only when it changes, so a screen reader does not read it again on every key.
    if (dirty() && source.textContent !== said) source.textContent = said;
    discard.hidden = !dirty();
  }

  function changed(): void {
    remember();
    margin.typed();
    window.clearTimeout(timer);
    timer = window.setTimeout(() => {
      paintProblems(true);
      paintSave();
      paintMargin();
      if (mode === 'preview') paintPreview();
    }, 300);
  }

  /** The save button, its reason, and the artifact's last save with its pull request. */
  function paintSave(): void {
    const c = controls();
    const s = doc ? saveControl(ctx, doc, who, text.value) : c.save;
    const enabled = s.enabled && !saving;
    if (enabled) save.removeAttribute('aria-disabled');
    else save.setAttribute('aria-disabled', 'true');
    save.setAttribute('aria-describedby', saveNote.id);
    saveNote.textContent = saving ? 'Sending the text to the tracker.' : refusal || (s.enabled ? 'Saving opens GitHub to approve it, then comes back here.' : s.reason);
    const said = doc ? saveState(doc) : '';
    const pr = doc?.pr?.pr ?? null;
    // A save that ran into a newer version: what changed on GitHub between the text's base and that version.
    const moved = doc?.save?.state === 'failed' && doc.save.code === 'conflict' ? compareUrl(doc.repo, openedBase, doc.pr?.head ?? doc.read?.commit ?? '') : null;
    lastSave.replaceChildren(
      ...(said ? [said] : []),
      ...(pr ? [' ', h('a', { href: pr, rel: 'noopener noreferrer', target: '_blank' }, 'Open the pull request')] : []),
      ...(moved ? [' ', h('a', { href: moved, rel: 'noopener noreferrer', target: '_blank', 'data-compare': '' }, 'See what changed since your text’s base')] : []),
    );
    lastSave.hidden = !said && !pr;
    if (doc) {
      const l = saveLabel(doc, dirty());
      label.replaceChildren(h('strong', { 'data-save-label': l.kind }, l.text), h('span', { class: 'muted' }, ` · ${l.detail}`));
    }
  }

  async function startSave(): Promise<void> {
    if (!doc || saving) return;
    const req = saveRequest(feature, doc, who, text.value, on.here());
    if (!req) return on.say(saveControl(ctx, doc, who, text.value).reason);
    saving = true;
    refusal = '';
    paintSave();
    // Kept before the text leaves, so the draft is here when GitHub sends the browser back.
    kept = holdDraft(store, key, text.value);
    try {
      const r = await on.send(req);
      if (r.outcome.status !== 'ok') {
        refusal = (r.outcome.status === 'refused' && saveRefusal(r.outcome.why)) || refusalText(r.outcome);
        on.say(refusal);
        return;
      }
      const url = authorizeUrl(r.body);
      if (!url) {
        refusal = 'The tracker did not say where to approve the save. Your draft stays in this browser.';
        on.say(refusal);
        return;
      }
      leaving = true;
      on.say('Opening GitHub to approve the save. Your draft stays in this browser.');
      on.go(url);
    } finally {
      saving = false;
      paintSave();
    }
  }

  function paintControls(): void {
    const c = controls();
    text.readOnly = !c.edit.enabled;
    text.setAttribute('aria-readonly', String(!c.edit.enabled));
    reason.textContent = c.edit.enabled ? '' : c.edit.reason;
    reason.hidden = c.edit.enabled;
    for (const b of [openFile]) {
      if (c.edit.enabled) b.removeAttribute('aria-disabled');
      else b.setAttribute('aria-disabled', 'true');
    }
    paintSave();
    const modes = doc && hasForm(doc.kind) ? 'text, form and preview' : 'text and preview';
    hint.textContent = `Esc leaves the text box. ${tabIndent.checked ? 'Tab inserts two spaces; Esc then Tab moves on.' : 'Tab moves on; tick “Tab indents” to indent with it.'} Undo and redo work as in any text box${doc && hasPreview(doc.kind) ? `. ${chord('docMode')} switches between ${modes}.` : '.'}`;
    if (mode === 'form' && formLock !== (c.edit.enabled ? '' : c.edit.reason)) paintForm();
    paintMargin();
  }

  function run(id: CommandId): boolean {
    if (!isOpen || !doc) return false;
    if (id === 'docSave') {
      const c = saveControl(ctx, doc, who, text.value);
      if (saving) on.say('The save is on its way.');
      else if (c.enabled) void startSave();
      else on.say(c.reason);
      return true;
    }
    if (id === 'docMode') {
      if (!hasPreview(doc.kind)) return (on.say('This kind of artifact has no preview yet.'), true);
      setMode(nextMode(mode, doc.kind));
      return true;
    }
    if (id === 'docProblem') {
      const next = nextProblem(problems, lineOf(text.value, text.selectionStart));
      if (next) goTo(next.line);
      else on.say(problemCount(problems.length));
      return true;
    }
    if (id === 'docProblems') {
      problemsBox.focus();
      problemsBox.scrollIntoView({ block: 'nearest' });
      return true;
    }
    if (id === 'docDiscard') return (askDiscard(), true);
    if (id === 'docLink') return (on.link(), true);
    if (id === 'docLeave') return (title.focus(), true);
    return false;
  }

  el.addEventListener('keydown', (e) => {
    if (e.isComposing || (e.target as Element).closest('dialog')) return;
    // On a Mac Option changes the letter, so the key is read from the physical key when Option is down.
    const k = e.altKey && e.code.startsWith('Key') ? e.code.slice(3).toLowerCase() : e.key;
    const id = editorCommandFor({ key: k, metaKey: e.metaKey, ctrlKey: e.ctrlKey, altKey: e.altKey }, mac);
    // Esc leaves the text box only; anywhere else it keeps its page meaning (close the feature).
    if (id === 'docLeave' && e.target !== text && e.target !== preview) return;
    if (id) {
      e.preventDefault();
      e.stopPropagation();
      run(id);
      return;
    }
    if (e.key === 'Tab' && !e.shiftKey && e.target === text && tabIndent.checked && !text.readOnly && text.selectionStart === text.selectionEnd && !e.metaKey && !e.ctrlKey && !e.altKey) {
      e.preventDefault();
      // insertText keeps the browser's single undo history, which setRangeText would break.
      document.execCommand('insertText', false, INDENT);
    }
  });

  text.addEventListener('input', changed);
  // Leaving the text box for the margin: its section picker follows the caret.
  text.addEventListener('blur', () => {
    if (core && marked(doc?.kind)) margin.caret(sectionAt(readOutline(core, text.value), lineOf(text.value, text.selectionStart)));
  });
  tabIndent.addEventListener('change', paintControls);
  textMode.addEventListener('click', () => setMode('text'));
  formMode.addEventListener('click', () => setMode('form'));
  previewMode.addEventListener('click', () => setMode('preview'));
  back.addEventListener('click', () => leave());
  save.addEventListener('click', () => run('docSave'));
  discard.addEventListener('click', () => askDiscard());
  openFile.addEventListener('click', () => {
    if (!controls().edit.enabled) return on.say(controls().edit.reason);
    fileInput.click();
  });
  fileInput.addEventListener('change', async () => {
    const f = fileInput.files?.[0];
    fileInput.value = '';
    if (!f || !doc) return;
    fileErr.textContent = '';
    // Checked before it is read, so a huge file is never pulled into memory.
    if (f.size > EDIT_MAX_BYTES) return void (fileErr.textContent = `That file is over ${EDIT_MAX_BYTES / 1024} KiB, the most an artifact holds here.`);
    const r = decodeFile(new Uint8Array(await f.arrayBuffer()));
    if ('error' in r) return void (fileErr.textContent = r.error);
    text.value = r.text;
    original = r.text;
    source.textContent = `Opened from ${f.name.slice(0, 80)} on your computer.`;
    dropDraft(store, key);
    discard.hidden = true;
    paintProblems(true);
    paintMargin();
    if (mode === 'preview') paintPreview();
    if (mode === 'form') return paintForm('');
    text.focus();
  });

  function dialogActions(box: ReturnType<typeof modal>, heading: string, why: string, cancel: string, go: string, danger: boolean, act: () => void): void {
    const keep = h('button', { type: 'button', class: 'button', onclick: () => box.close() }, cancel);
    const yes = h('button', { type: 'button', class: danger ? 'button danger' : 'button', onclick: () => { box.close(); act(); } }, go);
    box.body.replaceChildren(h('h2', {}, heading), h('p', {}, why), h('div', { class: 'dialog-actions' }, h('span', { class: 'spacer' }, ''), yes, keep));
    box.open();
    // The safe choice has the focus, as the other destructive dialogs do.
    keep.focus();
  }

  /** Runs `go` at once, or after the person confirms when there are changes. Used for every way out of the editor. */
  function confirmLeave(go: () => void): void {
    if (!dirty()) return go();
    const why = kept
      ? 'Your changes are kept as a draft in this browser, and come back when you open this artifact again. Leaving does not save them to the repo.'
      : 'These changes are too large to keep as a draft, so leaving loses them. Any earlier draft of this artifact stays.';
    dialogActions(guard, 'Leave the editor?', why, 'Keep editing', 'Leave', !kept, go);
  }

  function leave(): void {
    confirmLeave(() => (close(), on.leave()));
  }

  function askDiscard(): void {
    if (!dirty()) return on.say('There is no draft to discard.');
    dialogActions(discardBox, 'Discard the draft?', 'The text goes back to the version you opened. This cannot be undone.', 'Keep the draft', 'Discard draft', true, () => {
      text.value = original;
      dropDraft(store, key);
      discard.hidden = true;
      source.textContent = 'Draft discarded.';
      on.say('Draft discarded.');
      paintProblems(false);
      paintMargin();
      if (mode === 'preview') paintPreview();
      if (mode === 'form') return paintForm('');
      text.focus();
    });
  }

  /**
   * Offers a draft kept under an older base, newest offer first. It is not restored on its own: saving it would replace
   * the file with text written against an older commit and undo what changed since, so the offer says so and links
   * GitHub's comparison of the two commits.
   */
  function paintOlder(found: { key: string; base: string; text: string }[]): void {
    const o = found[0];
    older.hidden = !o || !doc;
    if (!o || !doc) return older.replaceChildren();
    const now = baseOf(doc);
    const diff = compareUrl(doc.repo, o.base, now);
    const restore = h('button', { type: 'button', class: 'button small', 'data-focus': 'older-restore', onclick: () => {
      text.value = o.text;
      // Kept under the current base from now on; the old key goes, so it is offered only once.
      keepDraft(store, key, o.text, original);
      dropDraft(store, o.key);
      paintOlder([]);
      source.textContent = 'The older draft is restored. Bring over what changed on GitHub since its base before you save.';
      on.say('Older draft restored.');
      changed();
      text.focus();
    } }, 'Restore it here');
    const drop = h('button', { type: 'button', class: 'button small ghost', 'data-focus': 'older-discard', onclick: () => {
      dropDraft(store, o.key);
      paintOlder(found.slice(1));
      on.say('Older draft discarded.');
    } }, 'Discard it');
    older.replaceChildren(
      h('p', { class: 'small' }, `A draft of this artifact based on ${o.base.slice(0, 7)} is kept in this browser. The file has moved on since${now !== 'none' ? ` (now ${now.slice(0, 7)})` : ''}: saving that draft would replace the file and undo what changed. Compare first, then bring your changes over.`),
      h('div', { class: 'editor-actions' },
        diff ? h('a', { href: diff, rel: 'noopener noreferrer', target: '_blank', class: 'button small', 'data-compare': '' }, 'See what changed on GitHub') : null,
        restore, drop),
    );
  }

  function close(): void {
    window.clearTimeout(timer);
    isOpen = false;
    el.hidden = true;
  }

  /** The feature's artifacts as the references read them, so a sync knows when they changed. */
  let docsKey = '';
  const keyOfDocs = (docs: readonly DocRow[]) => JSON.stringify(docs.map((x) => [x.a, x.kind, x.repo, x.path]));

  /** Opens a doc. A draft kept in this browser for the same person, doc and base comes back. */
  function open(d: DocRow, person: string, f: string, c: EditorContext): void {
    doc = d;
    ctx = c;
    docsKey = keyOfDocs(c.page?.docs ?? []);
    kept = true;
    who = person;
    feature = f;
    refusal = '';
    leaving = false;
    openedBase = baseOf(d);
    key = draftKey(location.origin, feature, who, d.a, openedBase);
    original = '';
    const draft = loadDraft(store, key);
    paintOlder(draft === null ? otherDrafts(store, location.origin, feature, who, d.a, openedBase) : []);
    text.value = draft ?? '';
    title.textContent = `Editing ${d.path}`;
    textLabel.textContent = `Text of ${d.path}`;
    preview.setAttribute('aria-label', `Preview of ${d.path}`);
    opened.textContent = openedAt(d);
    source.textContent = draft !== null ? 'Draft restored from this browser. It was not saved to the repo.' : 'Empty. Open a copy of the file from your computer to start from the repo’s text.';
    fileErr.textContent = '';
    previewMode.hidden = !hasPreview(d.kind);
    formMode.hidden = !hasForm(d.kind);
    isOpen = true;
    el.hidden = false;
    setMode('text');
    discard.hidden = !dirty();
    announced = -1;
    marginKey = '';
    marginText = null;
    paintControls();
    paintProblems(false);
    text.focus();
    // The model and API checks and the decisions margin come from the core; they are painted again once it is here.
    if ((structured(d.kind) || marked(d.kind) || flowing(d.kind)) && !core) void loadCore().then((ok) => ok && isOpen && doc === d && (paintProblems(false), paintMargin()));
  }

  /** Called when the page's answer changes, so a role change shows at once. */
  function sync(c: EditorContext): void {
    ctx = c;
    if (!isOpen) return;
    // A failed re-read is not an unlink: keep the editor and let the controls say why they are off.
    if (!c.page) return paintControls();
    const d = c.page.docs.find((x) => x.a === doc?.a);
    // The artifact was unlinked under the editor: the draft stays in this browser, the editor closes.
    if (!d) return (close(), on.say('This artifact was unlinked, so the editor closed. Your draft stays in this browser.'), on.leave());
    const docsBefore = docsKey;
    doc = d;
    paintControls();
    // A link or an unlink changes what the text's references resolve to, so the lists that read them are painted again.
    docsKey = keyOfDocs(c.page.docs);
    if (docsKey !== docsBefore) {
      paintProblems(false);
      if (mode === 'preview') paintPreview();
      if (mode === 'form') paintForm();
    }
  }

  return {
    el,
    open,
    sync,
    close,
    leave,
    confirmLeave,
    run,
    isOpen: () => isOpen,
    /** The guard dialogs, which hold the keyboard while open. */
    dialogOpen: () => guard.isOpen() || discardBox.isOpen(),
    dirty,
    // Still the last artifact after close(), so Back can put the focus on its row.
    docNumber: () => (doc ? doc.a : null),
    focus: () => (!isOpen ? undefined : mode === 'form' ? formView().focus() : text.focus()),
  };
}
