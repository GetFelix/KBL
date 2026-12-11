// The preview of an API file: its endpoints as a table with the models each accepts and returns, the rels the fold will
// derive from this text once it is merged and read, and the files it names that are not linked, each with a Link it
// button. Read only apart from those buttons and the ones that open a linked model; nothing here is live.
import { relLines, splitKey, type ApiPreview, type Named } from '../api-form.ts';
import type { Control } from '../features.ts';
import { pathProblem, type DocsPage } from '../feature-docs.ts';
import { h } from './dom.ts';

export interface ApiPreviewHandlers {
  /** Opens a linked artifact in the editor, after the leave guard. */
  open(doc: number): void;
  /** Links the repo file at `path` to the feature. */
  link(path: string): void;
}

function named(n: Named, page: DocsPage, on: ApiPreviewHandlers): HTMLElement {
  if (n.doc === undefined) return h('span', {}, h('code', {}, n.ref), ' ', h('span', { class: 'muted small' }, '(not linked)'));
  const doc = n.doc;
  const title = page.docs.find((d) => d.a === doc)?.title ?? n.path;
  return h('button', { type: 'button', class: 'button small ghost', 'data-focus': `open-doc:${doc}`, 'aria-label': `Open ${n.path} in the editor`, onclick: () => on.open(doc) }, title);
}

function sides(list: readonly Named[], page: DocsPage, on: ApiPreviewHandlers): HTMLElement {
  return list.length ? h('ul', { class: 'plain-list' }, ...list.map((n) => h('li', {}, named(n, page, on)))) : h('span', { class: 'muted' }, 'None');
}

let ids = 0;

/** The "Link it" button for a file. It stays in the page when this person may not link, and says why beside it. `where` keeps
 * its focus key apart from the same file's button elsewhere on the page. */
export function linkButton(path: string, control: Control, on: { link(path: string): void; say(text: string): void }, where = 'link'): HTMLElement {
  const bad = pathProblem(path);
  const reason = bad || control.reason;
  const off = Boolean(bad) || !control.enabled;
  const b = h('button', { type: 'button', class: 'button small', 'data-focus': `${where}:${path}`, 'aria-label': `Link ${path} to this feature` }, 'Link it');
  const note = h('span', { class: 'muted small control-reason', id: `link-r-${++ids}` }, off ? ` ${reason}` : '');
  if (off) {
    b.setAttribute('aria-disabled', 'true');
    b.setAttribute('aria-describedby', note.id);
  }
  b.addEventListener('click', () => (off ? on.say(reason) : on.link(path)));
  return h('span', { class: 'mini' }, b, off ? note : null);
}

/** The preview for an API text among the feature's artifacts. */
export function renderApiPreview(read: ApiPreview | { error: string }, page: DocsPage | null, link: Control, on: ApiPreviewHandlers & { say(text: string): void }): HTMLElement {
  if ('error' in read) return h('p', {}, read.error);
  if (!page) return h('p', {}, 'The feature’s artifacts are still being read.');
  const rels = relLines(page, read);
  return h('div', { class: 'mf-preview api-preview' },
    read.ops.length
      ? h('table', { class: 'mf-table' },
          h('caption', {}, 'Endpoints'),
          h('thead', {}, h('tr', {}, h('th', { scope: 'col' }, 'Method'), h('th', { scope: 'col' }, 'Path'), h('th', { scope: 'col' }, 'Summary'), h('th', { scope: 'col' }, 'Accepts'), h('th', { scope: 'col' }, 'Returns'))),
          h('tbody', {}, ...read.ops.map((o) => {
            const k = splitKey(o.key);
            return h('tr', {},
              h('td', {}, k.method),
              h('th', { scope: 'row' }, h('code', {}, k.path)),
              h('td', {}, o.summary ?? ''),
              h('td', {}, sides(o.accepts, page, on)),
              h('td', {}, sides(o.returns, page, on)));
          })))
      : h('p', { class: 'muted small' }, 'No endpoints yet.'),
    h('h4', {}, 'Relations once this is merged'),
    h('p', { class: 'muted small' }, 'Read from this text the way ingest reads the file on the default branch, so the artifact page shows the same once the pull request merges.'),
    rels.length ? h('ul', { class: 'plain-list small' }, ...rels.map((l) => h('li', {}, l))) : h('p', { class: 'muted small' }, 'None: no endpoint accepts or returns a linked artifact.'),
    read.unlinked.length
      ? h('section', { class: 'docs-unlinked', 'aria-label': 'Files named here that are not linked' },
          h('h4', {}, 'Mentioned but not linked'),
          h('p', { class: 'muted small' }, 'Link a file to make its relation count.'),
          h('ul', { class: 'plain-list' }, ...read.unlinked.map((p) => h('li', { class: 'af-unlinked' }, h('code', {}, p), ' ', linkButton(p, link, on)))))
      : null);
}
