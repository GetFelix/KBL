// Queue triage for existing issues: the project's imported issues that wait for a person with no
// agent work, what queuing does, then what was created, skipped and failed, each with a link.
// The tracker rechecks each issue when it writes, so a decision made after the preview stands.
import { backfillLine, SKIP_TEXT, waitingLine, type Backfill, type Waiting } from '../admission.ts';
import { modal } from './dialog.ts';
import { h } from './dom.ts';

export interface BackfillHandlers {
  /** The shown project's waiting issues, or why the tracker would not say. */
  preview(): Promise<Waiting | string>;
  /** Queues triage for the named issues; the result, or why not. */
  queue(items: string[]): Promise<Backfill | string>;
  /** An item's address and a way to open it, after the dialog closed. */
  href(id: string): string;
  open(id: string): void;
}

/** How many issues the preview and the result list by name. */
const SHOWN = 20;

export function backfillView(on: BackfillHandlers) {
  const m = modal('Queue triage for existing issues', 'backfill');
  const close = h('button', { type: 'button', class: 'button ghost', onclick: () => m.close() }, 'Close');
  const status = h('p', { class: 'muted small', role: 'status' });

  const link = (id: string, title?: string) =>
    h('a', {
      href: on.href(id),
      'data-item': id,
      onclick: (e) => {
        const k = e as MouseEvent;
        if (k.metaKey || k.ctrlKey || k.shiftKey || k.button !== 0) return;
        e.preventDefault();
        m.close();
        on.open(id);
      },
    }, title ? `${id} ${title}` : id);

  const draw = (...parts: (Node | null)[]) => {
    m.body.replaceChildren(h('header', { class: 'dialog-head' }, h('h2', {}, 'Queue triage for existing issues'), close), ...parts.filter((p): p is Node => p !== null), status);
  };

  const result = (r: Backfill) => {
    const list = (title: string, rows: { item: string; why?: string }[], attr: string) =>
      rows.length
        ? h('section', { [attr]: '' }, h('h3', {}, title), h('ul', { class: 'backfill-list' }, ...rows.slice(0, SHOWN).map((r) => h('li', {}, link(r.item), r.why ? h('span', { class: 'muted small' }, ` · ${SKIP_TEXT[r.why] ?? r.why}`) : null)), rows.length > SHOWN ? h('li', { class: 'muted' }, `and ${rows.length - SHOWN} more`) : null))
        : null;
    draw(
      h('p', { 'data-backfill-result': '' }, backfillLine(r)),
      list('Queued', r.created.map((item) => ({ item })), 'data-backfill-created'),
      list('Skipped', r.skipped, 'data-backfill-skipped'),
      list('Failed', r.failed, 'data-backfill-failed'),
    );
  };

  const preview = (w: Waiting) => {
    const ids = w.items.map((i) => i.item);
    const go = h('button', {
      type: 'button',
      class: 'button primary',
      'data-backfill-confirm': '',
      disabled: ids.length === 0,
      onclick: async () => {
        go.setAttribute('disabled', '');
        status.textContent = `Queuing triage for ${ids.length}...`;
        const r = await on.queue(ids);
        status.textContent = typeof r === 'string' ? r : '';
        if (typeof r === 'string') go.removeAttribute('disabled');
        else result(r);
      },
    }, `Queue triage for ${ids.length}`);
    draw(
      h('p', { 'data-backfill-waiting': String(w.waiting) }, waitingLine(w)),
      w.items.length ? h('ul', { class: 'backfill-list' }, ...w.items.slice(0, SHOWN).map((i) => h('li', {}, link(i.item, i.title))), w.items.length > SHOWN ? h('li', { class: 'muted' }, `and ${w.items.length - SHOWN} more`) : null) : null,
      h('p', { class: 'muted small' }, 'This queues work for the issues already imported; to change what happens to issues imported from now on, change the source rule’s mode in Settings: Sources.'),
      h('div', { class: 'dialog-actions' }, go),
    );
  };

  return {
    el: m.el,
    async open() {
      status.textContent = '';
      draw(h('p', { class: 'muted', role: 'status' }, 'Reading the issues that wait...'));
      if (!m.isOpen()) {
        m.open();
        close.focus();
      }
      const w = await on.preview();
      if (typeof w === 'string') draw(h('p', { class: 'field-error' }, w));
      else preview(w);
    },
  };
}
