// The dialogs that make a feature and change one: New feature, Link spec, Change owner and Raise budget. Each
// checks its fields with feature-forms.ts, sends through the viewer's token, and shows a refusal in place with
// what was typed kept. Native modal dialogs hold the focus; closing returns it to the button that opened them.
import { refusalText, type FeaturePage } from '../features.ts';
import { budgetRequest, createdId, describedBy, FORM_LIMITS, newRequestKey, refusedField, isInvalid, linkSpecRequest, newFeatureRequest, ownerRequest, type FormField, type Invalid, type SourceChoices, DEFAULT_SOURCE } from '../feature-forms.ts';
import type { Request } from '../writes.ts';
import { sending, type Send } from './feature-dialogs.ts';
import { modal } from './dialog.ts';
import { h } from './dom.ts';

let ids = 0;

/** A labelled input with a hint the field is described by. */
function field(label: string, input: HTMLInputElement | HTMLSelectElement, hint: string, required = false): { id: string; el: HTMLElement } {
  const id = `ff-${++ids}`;
  input.id = id;
  const hintId = `${id}-hint`;
  input.setAttribute('aria-describedby', hintId);
  if (required) input.setAttribute('aria-required', 'true');
  return { id, el: h('div', { class: 'form-field' }, h('label', { for: id, class: 'field-label' }, label, required ? '' : ' (optional)'), input, h('p', { id: hintId, class: 'muted small field-count' }, hint)) };
}

const text = (extra: Record<string, string> = {}): HTMLInputElement => h('input', { type: 'text', class: 'field', autocomplete: 'off', spellcheck: 'false', ...extra }) as HTMLInputElement;
const number = (): HTMLInputElement => text({ inputmode: 'numeric' });

/** The button to return the focus to: a getter finds it again when a redraw replaced the one clicked. */
type Opener = HTMLElement | (() => HTMLElement | null) | null | undefined;

interface Shell {
  dialog: ReturnType<typeof modal>;
  /** Fills the dialog and opens it; focus goes to `first`. */
  show(opener: Opener, first: HTMLElement, ...body: (Node | string)[]): void;
  keep(): void;
}

/** One dialog element, reused for each opening. `keep` stops the focus returning to the opener when the page moves on. */
function shell(label: string, className: string, titleId: string): Shell {
  const m = modal(label, className);
  m.el.setAttribute('aria-labelledby', titleId);
  m.el.removeAttribute('aria-label');
  let kept = false;
  return {
    dialog: m,
    keep: () => (kept = true),
    show(opener, first, ...body) {
      kept = false;
      m.body.replaceChildren(...body.map((b) => (typeof b === 'string' ? document.createTextNode(b) : b)));
      m.el.addEventListener('close', () => {
        const back = typeof opener === 'function' ? opener() : opener;
        if (!kept && back?.isConnected) back.focus();
      }, { once: true });
      m.open();
      first.focus();
    },
  };
}

type Fields = Partial<Record<FormField, HTMLElement>>;

/** Marks `el` invalid and ties the error to it, or undoes both. */
function mark(el: HTMLElement, error: HTMLElement, on: boolean): void {
  if (on) el.setAttribute('aria-invalid', 'true');
  else el.removeAttribute('aria-invalid');
  el.setAttribute('aria-describedby', describedBy(el.getAttribute('aria-describedby'), error.id, on));
}

/** Clears every mark and the error text. A field clears its own mark as soon as it is edited. */
function unflag(fields: Fields, error: HTMLElement): void {
  for (const el of Object.values(fields)) if (el) mark(el, error, false);
  error.textContent = '';
}

function watch(fields: Fields, error: HTMLElement): void {
  for (const el of Object.values(fields)) el?.addEventListener('input', () => mark(el, error, false));
}

/** Puts a problem next to its field and, for a form check, the focus on it. A refusal the tracker named a field for marks that one. */
function flag(bad: { field: FormField | null; problem: string }, fields: Fields, error: HTMLElement, focus: boolean): void {
  unflag(fields, error);
  error.textContent = bad.problem;
  const at = (bad.field && fields[bad.field]) || Object.values(fields)[0];
  if (!at) return;
  mark(at, error, true);
  if (focus) at.focus();
}

function actions(m: Shell, submit: HTMLButtonElement): HTMLElement {
  return h('div', { class: 'dialog-actions' }, h('span', { class: 'spacer' }), h('button', { type: 'button', class: 'button ghost', onclick: () => m.dialog.close() }, 'Cancel'), submit);
}

export interface CreateArgs {
  person: string;
  people: string[];
  /** The connected sources, or why they could not be read (the form then offers GitHub, the tracker's default). */
  sources: SourceChoices | string;
}

/** The New feature dialog. `done` gets the new feature's id so the page can open it. */
export function createDialog(send: Send, done: (id: string | null, said: string) => void) {
  const s = shell('New feature', 'feature-form-dialog feature-create-dialog', 'feature-new-title');
  return {
    el: s.dialog.el,
    isOpen: s.dialog.isOpen,
    open(a: CreateArgs, opener?: Opener) {
      const sources = typeof a.sources === 'string' ? { vendors: [], repos: {} } : a.sources;
      const vendors = sources.vendors.length ? sources.vendors : [DEFAULT_SOURCE];
      const title = text({ maxlength: String(FORM_LIMITS.title) });
      const source = h('select', { class: 'field select' }, ...vendors.map((v) => h('option', { value: v }, v))) as HTMLSelectElement;
      const repo = text({ placeholder: 'OWNER/NAME' });
      const repoList = h('datalist', { id: `ff-repos-${++ids}` });
      repo.setAttribute('list', repoList.id);
      const owner = text();
      owner.value = a.person;
      const ownerList = h('datalist', { id: `ff-people-${++ids}` }, ...a.people.map((p) => h('option', { value: p })));
      owner.setAttribute('list', ownerList.id);
      const upstream = text();
      const items = number();
      const depth = number();
      const paintRepos = () => repoList.replaceChildren(...(sources.repos[source.value] ?? []).map((r) => h('option', { value: r })));
      source.addEventListener('change', paintRepos);
      paintRepos();
      const error = h('p', { id: `ff-error-${++ids}`, class: 'field-error', role: 'alert' });
      const requestKey = newRequestKey();
      const go = h('button', { type: 'submit', class: 'button primary' }, 'Create feature') as HTMLButtonElement;
      const fields = { title, source, repo, owner, upstream, items, depth };
      watch(fields, error);
      const sourceHint =
        typeof a.sources === 'string' ? `Could not read the team's sources (${a.sources}). GitHub is the default.` : sources.vendors.length ? 'The repo is read through this source.' : 'No source is connected yet, so GitHub, the default, is used.';
      const form = h('form', { method: 'dialog', novalidate: true },
        h('h2', { id: 'feature-new-title' }, 'New feature'),
        h('p', { class: 'muted small' }, 'A feature holds one spec, its decisions and the work under it. You can link the spec file once it exists.'),
        field('Title', title, `At most ${FORM_LIMITS.title} bytes.`, true).el,
        field('Source', source, sourceHint, true).el,
        field('Repo', repo, 'Where the work lands, as OWNER/NAME.', true).el,
        repoList,
        field('Owner', owner, 'A person of the team. It is you unless you change it.', true).el,
        ownerList,
        field('Upstream issue', upstream, 'The issue the feature tracks, as its id. Leave empty if there is none.').el,
        field('Items', items, `Most work items under it, 1 to ${FORM_LIMITS.items}. Empty means ${FORM_LIMITS.defaultItems}.`).el,
        field('Depth', depth, `Most levels of work under it, 1 to ${FORM_LIMITS.depth}. Empty means ${FORM_LIMITS.defaultDepth}.`).el,
        error,
        actions(s, go));
      form.addEventListener('submit', (e) => {
        e.preventDefault();
        const built = newFeatureRequest({ title: title.value, source: source.value, repo: repo.value, owner: owner.value, upstream: upstream.value, items: items.value, depth: depth.value }, requestKey);
        if (isInvalid(built)) return flag(built, fields, error, true);
        unflag(fields, error);
        void sending(go, 'Sending…', async () => {
          const { outcome, body } = await send(built.request);
          if (outcome.status === 'ok') {
            s.keep();
            s.dialog.close();
            done(createdId(body), `Created ${title.value.trim()}.`);
            return true;
          }
          flag({ field: outcome.status === 'refused' ? refusedField(outcome.why) : null, problem: refusalText(outcome) }, fields, error, false);
          return false;
        });
      });
      s.show(opener, title, form);
    },
  };
}

export type EditKind = 'link-spec' | 'owner' | 'budget';

/** The three small forms on a feature page, each one FeatureAct. `done` says what happened. */
export function editDialog(send: Send, done: (said: string) => void) {
  const s = shell('Change the feature', 'feature-form-dialog feature-edit-dialog', 'feature-edit-title');
  return {
    el: s.dialog.el,
    isOpen: s.dialog.isOpen,
    open(kind: EditKind, f: FeaturePage, people: string[], opener?: Opener) {
      const error = h('p', { id: `ff-error-${++ids}`, class: 'field-error', role: 'alert' });
      let heading = '';
      let lead = '';
      let label = '';
      let said = '';
      const inputs: Partial<Record<FormField, HTMLInputElement>> = {};
      const body: HTMLElement[] = [];
      let build: () => { request: Request } | Invalid;
      if (kind === 'link-spec') {
        heading = 'Link the spec file';
        lead = 'The file in the repo that holds the feature’s spec. Publishing a commit needs it.';
        label = 'Link spec';
        said = 'Linked the spec.';
        const repo = text({ placeholder: 'OWNER/NAME' });
        repo.value = f.spec?.repo ?? f.repo ?? '';
        const path = text({ placeholder: 'docs/design/feature.md' });
        path.value = f.spec?.path ?? '';
        Object.assign(inputs, { repo, path });
        body.push(field('Repo', repo, 'The repo that holds the file, as OWNER/NAME.', true).el, field('Path', path, 'The file’s path inside the repo.', true).el);
        build = () => linkSpecRequest(f.id, f.source ?? DEFAULT_SOURCE, repo.value, path.value);
      } else if (kind === 'owner') {
        heading = 'Change the owner';
        lead = 'The owner may decide, close and reopen the feature. They must be a person of the team.';
        label = 'Change owner';
        const owner = text();
        owner.value = f.owner;
        Object.assign(inputs, { owner });
        const list = h('datalist', { id: `ff-people-${++ids}` }, ...people.map((p) => h('option', { value: p })));
        owner.setAttribute('list', list.id);
        body.push(field('New owner', owner, `Now ${f.owner}.`, true).el, list);
        build = () => {
          said = `The owner is now ${owner.value.trim()}.`;
          return ownerRequest(f.id, owner.value, f.owner);
        };
      } else {
        heading = 'Raise the work budget';
        lead = `The budget only goes up, to at most ${FORM_LIMITS.items} items and depth ${FORM_LIMITS.depth}. Fill in one or both.`;
        label = 'Raise budget';
        said = 'Raised the budget.';
        const items = number();
        const depth = number();
        Object.assign(inputs, { items, depth });
        body.push(field('Items', items, `A new most, up to ${FORM_LIMITS.items}.`).el, field('Depth', depth, `A new most levels, up to ${FORM_LIMITS.depth}.`).el);
        build = () => budgetRequest(f.id, items.value, depth.value);
      }
      const go = h('button', { type: 'submit', class: 'button primary' }, label) as HTMLButtonElement;
      const form = h('form', { method: 'dialog', novalidate: true }, h('h2', { id: 'feature-edit-title' }, heading), h('p', { class: 'muted small' }, lead), ...body, error, actions(s, go));
      form.addEventListener('submit', (e) => {
        e.preventDefault();
        const built = build();
        if (isInvalid(built)) return flag(built, inputs, error, true);
        unflag(inputs, error);
        void sending(go, 'Sending…', async () => {
          const { outcome } = await send(built.request);
          if (outcome.status === 'ok') {
            s.dialog.close();
            done(said);
            return true;
          }
          flag({ field: outcome.status === 'refused' ? refusedField(outcome.why) : null, problem: refusalText(outcome) }, inputs, error, false);
          return false;
        });
      });
      watch(inputs, error);
      s.show(opener, Object.values(inputs)[0]!, form);
    },
  };
}
