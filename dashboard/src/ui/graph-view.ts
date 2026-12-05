// The dependency graph tab of a feature: the same structure drawn as a layered graph and listed as rows, so the two
// cannot disagree. The fold lays it out (feature-graph.ts reads it); this file only draws it and moves focus. The SVG is
// built with createElementNS, one element per node and link, and carries no style attribute (the page's CSP).
import {
  BOX,
  cellX,
  cellY,
  chainOf,
  drawn,
  edgePath,
  extent,
  filterText,
  listGroups,
  neighbour,
  nodeLabel,
  readyText,
  shown,
  statusesIn,
  statusOf,
  STATUS_WORDS,
  tabOrder,
  waitText,
  type Cell,
  type Drawn,
  type FeatureGraph,
  type GraphNode,
  type GraphView,
} from '../feature-graph.ts';
import { stageLabel } from '../stages.ts';
import type { ViewState } from '../state.ts';
import { fill, h, svg } from './dom.ts';

export interface GraphHandlers {
  /** Changes the graph tab's form, filters or selection. */
  set(change: Partial<GraphView>): void;
  /** The address of an item's panel, kept as a real link. */
  itemHref(id: string): string;
  openItem(id: string): void;
  say(text: string): void;
}

const ZOOMS = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 2] as const;
const PAN = 80;

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
const clip = (s: string, max: number) => (s.length > max ? `${s.slice(0, max - 1)}…` : s);

export function graphView(on: GraphHandlers) {
  const el = h('section', { class: 'graph', 'aria-labelledby': 'graph-title', hidden: true });
  const title = h('h2', { id: 'graph-title' }, 'Dependency graph');
  const summary = h('p', { class: 'muted small', role: 'status' });
  const bar = h('div', { class: 'graph-bar' });
  const legend = h('p', { class: 'muted small graph-legend' });
  const scroll = h('div', { class: 'graph-scroll', tabindex: '0', role: 'group', 'aria-label': 'Dependency graph. Tab visits each item. Arrow keys move along links, plus and minus zoom, zero resets, Enter opens the item.' });
  const detail = h('p', { class: 'graph-detail', 'aria-live': 'polite' });
  const rows = h('div', { class: 'graph-list' });
  const empty = h('p', { class: 'muted' });
  el.append(title, summary, bar, legend, empty, scroll, detail, rows);

  let zoom = 1;
  let latest: ViewState | null = null;
  let graph: FeatureGraph | null = null;
  let cells: Cell[] = [];
  let links: Drawn['edges'] = [];
  let opened = new Set<string>();
  let built = '';
  const nodeEls = new Map<string, SVGGElement>();
  const edgeEls: { el: SVGPathElement; from: string; to: string }[] = [];
  let canvas: SVGSVGElement | null = null;
  let size = { w: 0, h: 0 };

  const apply = () => {
    if (!canvas) return;
    canvas.setAttribute('width', String(Math.round(size.w * zoom)));
    canvas.setAttribute('height', String(Math.round(size.h * zoom)));
  };
  const setZoom = (z: number) => {
    zoom = z;
    apply();
    on.say(`Zoom ${Math.round(z * 100)} percent.`);
  };
  const step = (dir: 1 | -1) => {
    const at = ZOOMS.findIndex((z) => z >= zoom - 1e-6);
    const next = ZOOMS[Math.max(0, Math.min(ZOOMS.length - 1, (at < 0 ? ZOOMS.length - 1 : at) + dir))]!;
    setZoom(next);
  };
  const fit = () => {
    if (!size.w) return;
    const z = Math.min(1, scroll.clientWidth / size.w, scroll.clientHeight / size.h);
    // A hidden or unmeasured box has no size; leave the zoom alone then.
    if (z > 0) setZoom(Math.max(0.1, Math.floor(z * 100) / 100));
  };

  const select = (id: string | null, focus = false) => {
    on.set({ node: id ?? undefined });
    if (focus && id) nodeEls.get(id)?.focus();
  };

  scroll.addEventListener('keydown', (e) => {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const target = e.target as Element;
    const onNode = target.closest('[data-node]') as SVGGElement | null;
    const id = onNode?.dataset.node ?? null;
    if (e.key === '+' || e.key === '=') (e.preventDefault(), step(1));
    else if (e.key === '-' || e.key === '_') (e.preventDefault(), step(-1));
    else if (e.key === '0') (e.preventDefault(), setZoom(1));
    else if (id && (e.key === 'Enter' || e.key === ' ')) {
      e.preventDefault();
      const c = cells.find((x) => x.id === id);
      if (c?.node) on.openItem(c.id);
      else if (c) expand(c);
    } else if (['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(e.key)) {
      e.preventDefault();
      if (id) {
        const next = neighbour(cells, links, id, e.key as 'ArrowLeft');
        if (next) nodeEls.get(next)?.focus();
        else on.say('Nothing further that way.');
      } else {
        scroll.scrollBy({ left: e.key === 'ArrowLeft' ? -PAN : e.key === 'ArrowRight' ? PAN : 0, top: e.key === 'ArrowUp' ? -PAN : e.key === 'ArrowDown' ? PAN : 0 });
      }
    }
  });
  // Focus is the selection: the chain behind the focused item is the one highlighted.
  scroll.addEventListener('focusin', (e) => {
    const id = (e.target as Element).closest('[data-node]')?.getAttribute('data-node');
    if (id && latest?.graph.node !== id) select(id);
  });
  scroll.addEventListener('click', (e) => {
    const g = (e.target as Element).closest('[data-node]') as SVGGElement | null;
    const c = cells.find((x) => x.id === g?.dataset.node);
    if (!g || !c) return;
    if (!c.node) return expand(c);
    g.focus();
    select(c.id);
  });
  scroll.addEventListener('dblclick', (e) => {
    const id = (e.target as Element).closest('[data-node]')?.getAttribute('data-node');
    if (id && cells.find((x) => x.id === id)?.node) on.openItem(id);
  });

  const expand = (c: Cell) => {
    opened = new Set([...opened, ...c.folded]);
    built = '';
    if (latest) render(latest);
    const first = c.folded[0];
    if (first) nodeEls.get(first)?.focus();
    on.say(`Showing ${plural(c.folded.length, 'finished item')}.`);
  };

  /** Everything the drawing is built from, so a status change alone restyles nodes and lays out nothing. */
  const shape = (d: Drawn) => JSON.stringify([d.nodes.map((c) => [c.id, c.col, c.row, c.folded.length]), d.edges.map((e) => [e.from, e.to, e.held, e.kind])]);

  function build(d: Drawn) {
    cells = tabOrder(d.nodes);
    links = d.edges;
    size = extent(d.nodes);
    nodeEls.clear();
    edgeEls.length = 0;
    const at = new Map(d.nodes.map((c) => [c.id, c]));
    const paths = d.edges.map((e) => {
      const from = at.get(e.from)!;
      const to = at.get(e.to)!;
      const p = svg('path', { d: edgePath(from, to), class: `edge${e.held ? ' held' : ' resolved'}${e.kind === 'derived' ? ' derived' : ''}`, 'marker-end': 'url(#graph-arrow)', ...(e.kind === 'derived' ? { 'marker-start': 'url(#graph-derived)' } : {}), fill: 'none' }, svg('title', {}, `${e.from} must finish before ${e.to}${e.held ? '' : ' (done)'}${e.kind === 'derived' && e.reason ? ` (derived: ${e.reason})` : ''}`));
      edgeEls.push({ el: p, from: e.from, to: e.to });
      return p;
    });
    const boxes = cells.map((c) => {
      const g = svg('g', { class: 'gnode', 'data-node': c.id, tabindex: '0', role: 'button', transform: `translate(${cellX(c.col)} ${cellY(c.row)})` });
      g.append(svg('rect', { class: 'gbox', width: String(BOX.w), height: String(BOX.h), rx: '6' }), svg('text', { class: 'gline1', x: '10', y: '20' }), svg('text', { class: 'gline2', x: '10', y: '38' }), svg('title', {}));
      nodeEls.set(c.id, g);
      return g;
    });
    canvas = svg('svg', { class: 'graph-canvas', viewBox: `0 0 ${size.w} ${size.h}`, role: 'presentation', focusable: 'false' },
      svg('defs', {}, svg('marker', { id: 'graph-arrow', viewBox: '0 0 10 10', refX: '9', refY: '5', markerWidth: '8', markerHeight: '8', orient: 'auto-start-reverse' }, svg('path', { d: 'M0 0L10 5L0 10z', class: 'arrowhead' })), svg('marker', { id: 'graph-derived', viewBox: '0 0 10 10', refX: '5', refY: '5', markerWidth: '6', markerHeight: '6' }, svg('circle', { cx: '5', cy: '5', r: '4', class: 'arrowhead' }))),
      ...paths, ...boxes);
    apply();
    fill(scroll, canvas);
  }

  /** Restyles every node and link in place: status, badges, selection and the highlighted chain. */
  function paint(g: FeatureGraph, d: Drawn, v: GraphView) {
    const chain = v.node ? chainOf(g, v.node) : new Set<string>();
    const dim = chain.size > 1;
    for (const c of d.nodes) {
      const ge = nodeEls.get(c.id);
      if (!ge) continue;
      const [l1, l2, tip] = [ge.children[1]!, ge.children[2]!, ge.children[3]!];
      if (c.node) {
        const n = c.node;
        const st = statusOf(n);
        l1.textContent = `${STATUS_WORDS[st].glyph} ${n.id} · ${n.cycle ? 'cycle' : STATUS_WORDS[st].label}${n.holds ? ` · holds ${n.holds}` : ''}`;
        l2.textContent = clip(n.title, 30);
        tip.textContent = nodeLabel(n);
        ge.setAttribute('aria-label', nodeLabel(n));
        ge.setAttribute('aria-pressed', String(v.node === n.id));
        ge.setAttribute('class', ['gnode', `s-${st}`, n.critical ? 'critical' : '', n.holds ? 'holder' : '', n.cycle ? 'cycle' : '', n.behind_cycle ? 'behind-cycle' : '', v.node === n.id ? 'selected' : '', chain.has(n.id) ? 'in-chain' : '', dim && !chain.has(n.id) ? 'dim' : ''].filter(Boolean).join(' '));
      } else {
        l1.textContent = `✓ ${plural(c.folded.length, 'finished item')}`;
        l2.textContent = 'Press Enter to show';
        const word = `${plural(c.folded.length, 'finished item')}, folded. Press Enter to show them.`;
        tip.textContent = word;
        ge.setAttribute('aria-label', word);
        ge.setAttribute('aria-expanded', 'false');
        ge.setAttribute('class', ['gnode', 'folded', 'dim'].join(' '));
      }
    }
    for (const e of edgeEls) {
      const inChain = chain.has(e.from) && chain.has(e.to);
      const base = e.el.getAttribute('class')!.split(' ').filter((x) => x === 'edge' || x === 'held' || x === 'resolved' || x === 'derived');
      e.el.setAttribute('class', [...base, inChain && dim ? 'in-chain' : '', dim && !inChain ? 'dim' : ''].filter(Boolean).join(' '));
    }
  }

  function renderBar(g: FeatureGraph, v: GraphView) {
    const mode = (m: GraphView['mode'], label: string) => h('button', { type: 'button', class: 'button small', 'aria-pressed': String(v.mode === m), 'data-focus': `mode:${m}`, onclick: () => on.set({ mode: m }) }, label);
    const statuses = statusesIn(g);
    const select_ = h('select', { class: 'field select small', 'aria-label': 'Filter by status', 'data-focus': 'status', onchange: (e) => {
      const value = (e.currentTarget as HTMLSelectElement).value;
      on.set({ status: value ? (value as GraphView['status']) : undefined });
    } },
      h('option', { value: '' }, 'Any status'),
      ...statuses.map((s) => h('option', { value: s, selected: v.status === s }, STATUS_WORDS[s].label)));
    const check = (key: 'blocked' | 'critical', label: string) =>
      h('label', { class: 'check small' }, h('input', { type: 'checkbox', checked: !!v[key], 'data-focus': key, onchange: (e) => on.set({ [key]: (e.currentTarget as HTMLInputElement).checked || undefined }) }), ` ${label}`);
    const tools = [
      v.mode === 'graph'
        ? h('span', { class: 'graph-zoom', role: 'group', 'aria-label': 'Zoom' },
            h('button', { type: 'button', class: 'button small', 'aria-label': 'Zoom out', onclick: () => step(-1) }, '−'),
            h('button', { type: 'button', class: 'button small', 'aria-label': 'Zoom in', onclick: () => step(1) }, '+'),
            h('button', { type: 'button', class: 'button small', onclick: () => setZoom(1) }, '100%'),
            h('button', { type: 'button', class: 'button small', onclick: fit }, 'Fit'))
        : null,
    ];
    fill(bar,
      h('span', { class: 'graph-modes', role: 'group', 'aria-label': 'Show as' }, mode('graph', 'Graph'), mode('list', 'List')),
      select_, check('blocked', 'Blocked only'), check('critical', 'Critical path only'),
      v.status || v.blocked || v.critical ? h('button', { type: 'button', class: 'button ghost small', onclick: () => on.set({ status: undefined, blocked: undefined, critical: undefined }) }, 'Clear filters') : null,
      ...tools);
  }

  function renderList(g: FeatureGraph, keep: readonly GraphNode[]) {
    fill(rows, ...listGroups(g, keep).map((grp) =>
      h('section', { class: 'graph-group', 'aria-labelledby': `graph-group-${grp.key}` },
        h('h3', { id: `graph-group-${grp.key}` }, grp.label, h('span', { class: 'count muted' }, ` ${grp.rows.length}`)),
        h('ul', { class: 'graph-rows' }, ...grp.rows.map((n) => {
          const st = statusOf(n);
          const why = grp.key === 'ready' ? readyText(g, n) : waitText(n);
          return h('li', { class: `graph-row s-${st}`, 'data-item': n.id },
            h('span', { class: 'graph-status' }, h('span', { 'aria-hidden': 'true' }, STATUS_WORDS[st].glyph), ` ${STATUS_WORDS[st].label}`),
            ' ', h('a', { href: on.itemHref(n.id), class: 'row-id', 'data-focus': `row:${n.id}`, onclick: (e) => {
              const m = e as MouseEvent;
              if (m.metaKey || m.ctrlKey || m.shiftKey || m.button !== 0) return;
              e.preventDefault();
              on.openItem(n.id);
            } }, n.id),
            h('span', { dir: 'auto' }, ` ${n.title}`),
            n.holder && grp.key !== 'ready' ? h('span', { class: 'muted small' }, ` · held by ${n.holder}`) : null,
            why ? h('span', { class: 'muted small' }, ` · ${why}`) : null,
            n.stale ? h('span', { class: 'stale-label' }, ' · stale') : null,
            n.cycle ? h('span', { class: 'stale-label' }, ' · on a cycle') : null);
        })))));
  }

  function render(s: ViewState) {
    latest = s;
    const g = s.featureGraph ?? null;
    const v = s.graph;
    el.hidden = v.tab !== 'graph';
    if (el.hidden) return;
    if (!g || g.id !== s.feature) {
      scroll.hidden = rows.hidden = bar.hidden = legend.hidden = detail.hidden = true;
      empty.hidden = false;
      empty.textContent = s.synced ? 'The log has no graph for this feature.' : 'Reading the log.';
      summary.textContent = '';
      return;
    }
    empty.hidden = true;
    bar.hidden = legend.hidden = detail.hidden = false;
    graph = g;
    const keep = shown(g, v);
    const focused = el.contains(document.activeElement) ? (document.activeElement as HTMLElement) : null;
    const key = focused?.dataset.focus ?? (focused?.closest('[data-node]') as HTMLElement | null)?.dataset.node;
    const barKey = JSON.stringify([v.mode, v.status, v.blocked, v.critical, g.nodes.map((n) => statusOf(n))]);
    if (barKey !== bar.dataset.key) {
      bar.dataset.key = barKey;
      renderBar(g, v);
    }
    const open = g.nodes.filter((n) => !['done', 'closed'].includes(n.stage ?? '')).length;
    const crit = g.critical.length;
    const f = filterText(v);
    summary.textContent = `${plural(g.nodes.length, 'item')}, ${open} not finished, ${g.ready.length} ready${crit ? `, critical path ${crit} long: ${g.critical.join(' then ')}` : ', nothing waits on anything open'}${f ? `. Showing ${keep.length} (${f})` : ''}${g.cyclic.length ? `. ${plural(g.cyclic.length, 'item')} on a dependency cycle (${g.cyclic.join(', ')}) sit in the first column` : ''}${g.behind_cycle.length ? `, and ${g.behind_cycle.join(', ')} only wait${g.behind_cycle.length === 1 ? 's' : ''} on it` : ''}.`;
    fill(legend, 'An arrow runs from what must finish first to what waits for it. A heavy outline marks the critical path. A box that says "holds N" keeps N open items from starting. A dashed arrow is a link already satisfied. Focus an item to highlight what must finish before it.');

    scroll.hidden = v.mode !== 'graph';
    rows.hidden = v.mode !== 'list';
    if (v.mode === 'graph') {
      const d = drawn(g, keep, opened);
      const sig = shape(d);
      if (sig !== built) {
        built = sig;
        build(d);
      }
      paint(g, d, v);
      const sel = v.node ? g.nodes.find((n) => n.id === v.node) : undefined;
      fill(detail, sel
        ? [h('strong', {}, sel.id), ` ${sel.title}: ${STATUS_WORDS[statusOf(sel)].label}`, sel.stage ? ` (${stageLabel(sel.stage)})` : '', waitText(sel) ? `, ${waitText(sel)}` : '', sel.holds ? `, holds back ${plural(sel.holds, 'item')}` : '', ' ', h('a', { href: on.itemHref(sel.id), onclick: (e) => {
            const m = e as MouseEvent;
            if (m.metaKey || m.ctrlKey || m.shiftKey || m.button !== 0) return;
            e.preventDefault();
            on.openItem(sel.id);
          }, 'data-focus': 'open-selected' }, 'Open item')]
        : [h('span', { class: 'muted small' }, d.omitted ? `${plural(d.omitted, 'link')} left out of the drawing. The list form names every one.` : keep.length ? 'Focus or click an item to see what holds it.' : 'No item matches the filters.')]);
    } else {
      renderList(g, keep);
      detail.replaceChildren();
      if (!keep.length) rows.append(h('p', { class: 'muted' }, 'No item matches the filters.'));
    }
    if (key) (el.querySelector<HTMLElement>(`[data-focus="${CSS.escape(key)}"]`) ?? nodeEls.get(key))?.focus({ preventScroll: true });
  }

  return {
    el,
    render,
    /** Moves the keyboard to the graph, or to the list when that is the form shown. */
    focus: () => (latest?.graph.mode === 'list' ? rows.querySelector<HTMLElement>('a') : scroll)?.focus(),
    /** Switches between the graph and its list form. */
    toggleMode: () => latest && on.set({ mode: latest.graph.mode === 'list' ? 'graph' : 'list' }),
    clearFilters: () => on.set({ status: undefined, blocked: undefined, critical: undefined }),
    graph: () => graph,
  };
}
