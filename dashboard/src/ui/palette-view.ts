// The Cmd+K palette: a combobox over every command in the registry and every item.
// The input keeps focus; arrows move aria-activedescendant through the listbox.
import { COMMANDS, displayChord, type CommandId } from '../keys.ts';
import { rank, type Entry } from '../palette.ts';
import { inScope, stageLabel } from '../list.ts';
import type { ViewState } from '../state.ts';
import { FLAG_COMMANDS, logTakesAssignees, logTakesFlags, logTakesNeeds } from '../writes.ts';
import { facetValueLabel, facets, type Facet } from '../views.ts';
import { lightWord } from '../features.ts';
import { effectiveGroup, GROUP_KEYS, NO_GROUP } from '../group-by.ts';
import { modal } from './dialog.ts';
import { h, kbd } from './dom.ts';

export interface PaletteHandlers {
  run(id: CommandId): void;
  openItem(id: string): void;
  filter(facet: Facet, value: string | null): void;
  group(by: string): void;
  openView(search: string): void;
  openFeature(id: string): void;
}

const MAX_ROWS = 50;

/** Commands that act on the open feature page, so they are listed only there. */
const FEATURE_PAGE_COMMANDS: ReadonlySet<string> = new Set(['commitDecision', 'publishSpec', 'proposeDecision', 'featureGraph', 'linkProposals', 'flowcharts']);

/** `editor` is true while an artifact is open in the editor, which is when its commands are listed. */
export function entries(s: ViewState, editor = false): Entry[] {
  return [
    ...COMMANDS.filter((c) => c.id !== 'palette' && (c.scope !== 'editor' || editor) && (!FLAG_COMMANDS.has(c.id) || logTakesFlags(s.items)) && (c.id !== 'assign' || (logTakesAssignees(s.items) && s.tracker.kind === 'signed-in')) && (c.id !== 'needs' || (logTakesNeeds(s.items) && s.tracker.kind === 'signed-in')) && (c.id !== 'redo' || s.tracker.kind === 'signed-in') && (!FEATURE_PAGE_COMMANDS.has(c.id) || (s.view === 'features' && s.feature !== null)) && (c.id !== 'goFeature' || (s.featureCount ?? 0) > 0)).map((c) => ({ key: `cmd:${c.id}`, label: c.label, section: 'Commands' })),
    // One entry per recorded filter value, so "tier 1" or a repo name is a few keystrokes away.
    ...facets(inScope(s), s.filters).flatMap(({ facet, label, values }) =>
      values.map(([v, n]) => ({
        key: `filter:${facet}:${v}`,
        label: s.filters[facet] === v ? `Remove filter ${label.toLowerCase()} ${facetValueLabel(facet, v)}` : `Filter by ${label.toLowerCase()}: ${facetValueLabel(facet, v)}`,
        hint: `${n} ${n === 1 ? 'item' : 'items'}`,
        section: 'Commands',
      })),
    ),
    ...[[NO_GROUP, 'None'], ...GROUP_KEYS.map((k) => [k.id, k.label])]
      .filter(([id]) => id !== effectiveGroup(s.view, s.group))
      .map(([id, label]) => ({ key: `group:${id}`, label: `Group by: ${label}`, section: 'Commands' })),
    ...(s.features ?? []).map((f) => ({ key: `feature:${f.id}`, label: `Go to feature: ${f.title ?? f.id}`, hint: `${lightWord(f.light.light)} · ${f.id}`, section: 'Commands' })),
    ...s.saved.map((v) => ({ key: `view:${v.search}`, label: `Open view: ${v.name}`, section: 'Commands' })),
    ...s.items.map((i) => ({ key: `item:${i.id}`, label: i.title, hint: `${i.id} · ${stageLabel(i.stage)}`, section: 'Items' })),
  ];
}

export function paletteView(getState: () => ViewState, on: PaletteHandlers, mac: boolean, editorOpen: () => boolean = () => false) {
  const m = modal('Command palette', 'palette');
  const input = h('input', {
    type: 'text',
    class: 'palette-input',
    role: 'combobox',
    'aria-expanded': 'true',
    'aria-controls': 'palette-list',
    'aria-autocomplete': 'list',
    'aria-label': 'Type a command or search items',
    placeholder: 'Type a command or search items',
    autocomplete: 'off',
    spellcheck: 'false',
  });
  const list = h('ul', { id: 'palette-list', role: 'listbox', 'aria-label': 'Results' });
  const none = h('p', { class: 'muted palette-none', role: 'status' });
  m.body.append(input, list, none);
  let shown: Entry[] = [];
  let active = 0;

  const choose = (e: Entry | undefined) => {
    if (!e) return;
    m.close();
    const [kind, id] = [e.key.slice(0, e.key.indexOf(':')), e.key.slice(e.key.indexOf(':') + 1)];
    if (kind === 'cmd') on.run(id as CommandId);
    else if (kind === 'view') on.openView(id);
    else if (kind === 'feature') on.openFeature(id);
    else if (kind === 'group') on.group(id);
    else if (kind === 'filter') {
      const facet = id.slice(0, id.indexOf(':')) as Facet;
      const value = id.slice(id.indexOf(':') + 1);
      on.filter(facet, getState().filters[facet] === value ? null : value);
    } else on.openItem(id);
  };

  const paint = () => {
    shown = rank(entries(getState(), editorOpen()), input.value).slice(0, MAX_ROWS);
    active = Math.min(active, Math.max(0, shown.length - 1));
    none.textContent = shown.length ? '' : `No command or item matches “${input.value}”.`;
    list.replaceChildren(
      ...shown.map((e, i) => {
        const cmd = COMMANDS.find((c) => `cmd:${c.id}` === e.key);
        return h('li', {
          id: `pal-${i}`,
          role: 'option',
          class: 'palette-row',
          'aria-selected': i === active ? 'true' : 'false',
          onclick: () => choose(e),
          onmousemove: () => {
            if (active !== i) {
              active = i;
              mark();
            }
          },
        },
          // The kind is said once per run of rows, as section headings do elsewhere.
          h('span', { class: 'palette-section', 'aria-hidden': i > 0 && shown[i - 1]!.section === e.section ? 'true' : undefined }, i > 0 && shown[i - 1]!.section === e.section ? '' : e.section === 'Items' ? 'Item' : 'Command'),
          h('span', { class: 'palette-label' }, e.label),
          e.hint ? h('span', { class: 'palette-hint' }, e.hint) : null,
          cmd?.keys[0] ? kbd(displayChord(cmd.keys[0], mac)) : null,
        );
      }),
    );
    mark();
  };
  const mark = () => {
    list.querySelectorAll('[role="option"]').forEach((li, i) => li.setAttribute('aria-selected', String(i === active)));
    if (shown.length) input.setAttribute('aria-activedescendant', `pal-${active}`);
    else input.removeAttribute('aria-activedescendant');
    list.querySelector(`#pal-${active}`)?.scrollIntoView({ block: 'nearest' });
  };

  input.addEventListener('input', () => {
    active = 0;
    paint();
  });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (shown.length) active = (active + (e.key === 'ArrowDown' ? 1 : -1) + shown.length) % shown.length;
      mark();
    } else if (e.key === 'Enter') {
      e.preventDefault();
      choose(shown[active]);
    }
  });

  return {
    el: m.el,
    isOpen: m.isOpen,
    open(query = '') {
      input.value = query;
      active = 0;
      paint();
      m.open();
      input.focus();
    },
  };
}
