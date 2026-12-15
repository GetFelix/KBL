// Below Needs you: the answers on their way to a worker, and, under a project, how much waits
// in the others. Drawn from decisions.ts; links only, so it takes no part in the list's
// selection or keys.
import { answeredRows, answeredStatus, waitingElsewhere } from '../decisions.ts';
import type { ViewState } from '../state.ts';
import { h } from './dom.ts';
import { itemHref } from './item-list.ts';

export function inboxExtras(on: { project(project: string | null): void }) {
  const el = h('div', { class: 'inbox-extras' });
  let shown = '';
  return {
    el,
    render(s: ViewState) {
      const viewer = s.tracker.kind === 'signed-in' ? s.tracker.person : null;
      const rows = s.view === 'inbox' ? answeredRows(s.items, s.answered ?? new Map()) : [];
      const elsewhere = s.view === 'inbox' ? waitingElsewhere(s.items, s.everything?.items, viewer, s.project) : 0;
      const key = JSON.stringify([rows, elsewhere, s.project]);
      if (key === shown) return;
      shown = key;
      const parts: HTMLElement[] = [];
      if (elsewhere > 0) {
        parts.push(h('p', { class: 'muted small inbox-elsewhere' },
          `${elsewhere} more wait${elsewhere === 1 ? 's' : ''} on you in other projects. `,
          h('button', { type: 'button', class: 'button small', onclick: () => on.project(null) }, 'Show all projects')));
      }
      if (rows.length) {
        parts.push(h('section', { class: 'group answered', 'aria-labelledby': 'answered-title' },
          h('h2', { id: 'answered-title', class: 'group-title' }, 'Answered', h('span', { class: 'count' }, String(rows.length))),
          h('ul', {}, ...rows.map((r) => h('li', { class: 'row-item answered-item', 'data-id': r.item },
            h('a', { href: itemHref(r.item, s), class: 'row-title' }, `${r.item} ${r.title}`),
            h('p', { class: 'small' }, `${r.by || 'Someone'} answered: ${r.answer}`),
            h('p', { class: `muted small answered-status${r.holder ? ' picked' : ''}` }, answeredStatus(r)))))));
      }
      el.replaceChildren(...parts);
    },
  };
}
