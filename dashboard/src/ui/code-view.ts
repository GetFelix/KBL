// The Artifacts tab's Code section (docs/design/spec-editor.md#call-graph): which symbols each item changes, each
// repo's call graph in force, the items that link one symbol in common, and the slice of the call graph around the
// links, drawn with the dependency graph's boxes (the core places them) and listed under the drawing for anyone who
// does not see it. A symbol is picked from a search of CI's graph or typed. Everything is text; nothing here works out
// a call. The routes decide again on every write.
import init, { slice_view } from '../wasm/kbl_wasm.js';
import {
  analysisText,
  callLines,
  codeControls,
  codeLinkRequest,
  codeSliceRequest,
  codeSymbolsRequest,
  codeUnlinkRequest,
  CODE_LIMITS,
  indexText,
  leftOutText,
  parseSliceView,
  parseSymbols,
  pathLines,
  queryProblem,
  symbolLabel,
  symbolProblem,
  type SliceView,
  type SymbolHit,
} from '../code.ts';
import type { DocsPage } from '../feature-docs.ts';
import { BOX, cellX, cellY, edgePath, extent } from '../feature-graph.ts';
import { refusalText } from '../features.ts';
import type { Request } from '../writes.ts';
import type { Send } from './feature-dialogs.ts';
import { h, svg } from './dom.ts';

export interface CodeHandlers {
  send: Send;
  say(text: string): void;
  /** Sends one write, shows a refusal in `err`, and reads the page again when it lands. */
  write(req: Request, err: HTMLElement, button: HTMLButtonElement, said: string): Promise<boolean>;
  /** Draws the tab again, keeping the keyboard where it was. */
  redraw(): void;
}

let ids = 0;

/** The slice drawn as boxes, a callee left of its callers; linked symbols are marked and name their items. */
function drawing(v: SliceView): SVGSVGElement {
  const size = extent(v.nodes);
  const out = svg('svg', { class: 'graph-canvas code-graph', width: String(size.w), height: String(size.h), viewBox: `0 0 ${size.w} ${size.h}`, role: 'img', 'aria-label': `Call graph of ${v.repo}: ${v.nodes.length} symbols and ${v.edges.length} calls, listed below.` });
  for (const [caller, callee] of v.edges) out.append(svg('path', { class: 'edge', d: edgePath(v.nodes[callee]!, v.nodes[caller]!), fill: 'none' }));
  for (const n of v.nodes) {
    const x = cellX(n.col);
    const y = cellY(n.row);
    const label = n.label.length > 28 ? `${n.label.slice(0, 27)}…` : n.label;
    const second = n.items.length ? n.items.join(', ') : `${n.file}:${n.line}`;
    out.append(svg('g', { class: n.items.length ? 'gnode code-linked' : 'gnode' },
      svg('title', {}, n.symbol),
      svg('rect', { class: 'gbox', x: String(x), y: String(y), width: String(BOX.w), height: String(BOX.h), rx: '6' }),
      svg('text', { class: 'gline1', x: String(x + 10), y: String(y + 22) }, label),
      svg('text', { class: 'gline2', x: String(x + 10), y: String(y + 40) }, second.length > 30 ? `${second.slice(0, 29)}…` : second)));
  }
  return out;
}

/** A slice as the page shows it: why each code edge holds, the drawing, every call as a line, and what was left out. */
export function renderSlice(v: SliceView): HTMLElement {
  const paths = pathLines(v);
  const calls = callLines(v);
  const left = leftOutText(v);
  return h('div', { class: 'code-slice' },
    h('h5', {}, `Around the linked code at ${v.commit.slice(0, 7)}`),
    paths.length ? h('ul', { class: 'plain-list small code-paths' }, ...paths.map((l) => h('li', {}, l))) : h('p', { class: 'muted small' }, 'No linked symbol calls another within two calls.'),
    v.nodes.length ? h('div', { class: 'graph-scroll', tabindex: '0', role: 'group', 'aria-label': `Call graph of ${v.repo}` }, drawing(v)) : null,
    calls.length ? h('details', { class: 'code-calls' }, h('summary', {}, `Every call drawn (${calls.length})`), h('ul', { class: 'plain-list small' }, ...calls.map((l) => h('li', {}, l)))) : null,
    v.not_in_index.length ? h('p', { class: 'muted small' }, `Not in the call graph, so no edge: ${v.not_in_index.map((n) => `${n.item} ${symbolLabel(n.symbol)}`).join('; ')}.`) : null,
    left ? h('p', { class: 'small code-left-out', role: 'note' }, left) : null);
}

export function codeView(on: CodeHandlers) {
  /** The last search, by repo: what was asked and what came back. */
  let search: { repo: string; query: string; hits: SymbolHit[]; none: string } | null = null;
  /** The symbol picked from a search or typed, kept across redraws. */
  let symbol = '';
  let item = '';
  let repo = '';
  /** The slice shown, by repo, as the core placed it, or the sentence that says why not. */
  const slices = new Map<string, SliceView | string>();
  let feature = '';
  let core: { slice_view(text: string): string } | null = null;

  async function loadCore(): Promise<boolean> {
    if (core) return true;
    try {
      await init();
      core = { slice_view };
      return true;
    } catch {
      on.say('The call graph view could not load. The lists still work.');
      return false;
    }
  }

  async function showSlice(r: string, b: HTMLButtonElement): Promise<void> {
    if (slices.has(r)) {
      slices.delete(r);
      return on.redraw();
    }
    if (b.getAttribute('aria-disabled') === 'true') return;
    b.setAttribute('aria-disabled', 'true');
    try {
      const sent = await on.send(codeSliceRequest(feature, r));
      if (sent.outcome.status !== 'ok') {
        slices.set(r, refusalText(sent.outcome));
      } else {
        const body = sent.body as { slice?: unknown } | null;
        if (!body?.slice) slices.set(r, 'Ingest has not worked out the code edges for these links yet.');
        else if (!(await loadCore())) slices.set(r, 'The call graph view could not load.');
        else slices.set(r, parseSliceView(core!.slice_view(JSON.stringify(body.slice))) ?? 'The tracker answered with a slice this page does not read.');
      }
      on.redraw();
    } finally {
      b.removeAttribute('aria-disabled');
    }
  }

  async function runSearch(r: string, query: string, err: HTMLElement, b: HTMLButtonElement): Promise<void> {
    const why = queryProblem(query);
    err.textContent = why;
    if (why || b.getAttribute('aria-disabled') === 'true') return;
    b.setAttribute('aria-disabled', 'true');
    try {
      const sent = await on.send(codeSymbolsRequest(feature, r, query));
      if (sent.outcome.status !== 'ok') {
        err.textContent = refusalText(sent.outcome);
        return;
      }
      const found = parseSymbols(sent.body);
      search = {
        repo: r,
        query,
        hits: found.symbols,
        none: !found.index ? `${r} has no call graph yet, so there is nothing to search. Type the symbol instead.` : 'No symbol starts with that.',
      };
      on.say(found.symbols.length ? `${found.symbols.length} ${found.symbols.length === 1 ? 'symbol' : 'symbols'} found.` : search.none);
      on.redraw();
    } finally {
      b.removeAttribute('aria-disabled');
    }
  }

  const field = (label: string, input: HTMLElement, hint = '') => {
    const id = `code-f-${++ids}`;
    input.id = id;
    return h('div', { class: 'field' }, h('label', { for: id }, label), input, hint ? h('p', { class: 'muted small' }, hint) : null);
  };
  const note = (enabled: boolean, reason: string) => {
    const p = h('p', { class: 'muted small control-reason', id: `code-r-${++ids}`, tabindex: '-1' }, enabled ? '' : reason);
    p.hidden = enabled;
    return p;
  };
  const off = (b: HTMLButtonElement, n: HTMLElement) => {
    b.setAttribute('aria-disabled', 'true');
    b.setAttribute('aria-describedby', n.id);
  };

  function linkForm(p: DocsPage, c: ReturnType<typeof codeControls>): HTMLElement {
    const repos = p.code.repos.map((r) => r.repo);
    if (!repos.includes(repo)) repo = repos[0] ?? '';
    const none: [string, string][] = [['', 'None yet']];
    const opts = (o: [string, string][]) => (o.length ? o : none).map(([v, l]) => h('option', { value: v }, l));
    const itemSel = h('select', {}, ...opts(p.items.map((i) => [i.id, `${i.id}  ${i.title}`])));
    if (p.items.some((i) => i.id === item)) itemSel.value = item;
    const repoSel = h('select', {}, ...opts(repos.map((r) => [r, r])));
    repoSel.value = repo;
    const query = h('input', { type: 'search', autocomplete: 'off', spellcheck: 'false', maxlength: String(CODE_LIMITS.query), placeholder: 'orders/retain', 'data-focus': 'code-query' });
    if (search?.repo === repo) (query as HTMLInputElement).value = search.query;
    const sym = h('input', { type: 'text', autocomplete: 'off', spellcheck: 'false', maxlength: String(CODE_LIMITS.symbol), 'data-focus': 'code-symbol' });
    (sym as HTMLInputElement).value = symbol;
    const searchErr = h('p', { class: 'field-error', role: 'alert' });
    const err = h('p', { class: 'field-error', role: 'alert' });
    const searchNote = note(c.search.enabled, c.search.reason);
    const find = h('button', { type: 'button', class: 'button small', 'data-focus': 'code-search' }, 'Search');
    if (!c.search.enabled) off(find, searchNote);
    find.addEventListener('click', () => (c.search.enabled ? void runSearch(repoSel.value, (query as HTMLInputElement).value, searchErr, find) : on.say(c.search.reason)));
    query.addEventListener('keydown', (e) => {
      if ((e as KeyboardEvent).key === 'Enter') {
        e.preventDefault();
        find.click();
      }
    });
    itemSel.addEventListener('change', () => (item = itemSel.value));
    repoSel.addEventListener('change', () => (repo = repoSel.value));
    sym.addEventListener('input', () => (symbol = (sym as HTMLInputElement).value));
    const hits = search && search.repo === repo
      ? (search.hits.length
        ? h('ul', { class: 'plain-list code-hits', 'aria-label': 'Symbols found' }, ...search.hits.map((s, i) => h('li', { class: 'code-hit' },
          h('button', { type: 'button', class: 'button small', 'data-focus': `code-hit:${i}`, 'aria-label': `Use ${s.symbol}` }, 'Use'),
          ' ', h('code', {}, symbolLabel(s.symbol)), ' ', h('span', { class: 'muted small' }, `${s.file}:${s.line}`))))
        : h('p', { class: 'muted small' }, search.none))
      : null;
    hits?.querySelectorAll<HTMLButtonElement>('.code-hit button').forEach((b, i) => b.addEventListener('click', () => {
      symbol = search!.hits[i]!.symbol;
      on.redraw();
      document.querySelector<HTMLElement>('[data-focus="code-symbol"]')?.focus();
    }));
    const linkNote = note(c.link.enabled && p.items.length > 0 && repos.length > 0, c.link.enabled ? 'The feature needs an item first.' : c.link.reason);
    const add = h('button', { type: 'submit', class: 'button small' }, 'Link item to code');
    const ok = c.link.enabled && p.items.length > 0 && repos.length > 0;
    if (!ok) off(add, linkNote);
    const form = h('form', { class: 'docs-form code-form', 'aria-label': 'Link an item to code', novalidate: true },
      h('h4', {}, 'Which code an item changes'),
      field('Item', itemSel), field('Repo', repoSel),
      field('Search the call graph', query, `Symbols whose name, such as orders/retain, or full SCIP symbol starts with what you type. At most ${CODE_LIMITS.results}.`), h('div', { class: 'link-actions' }, find, searchNote, searchErr), hits,
      field('Symbol', sym, 'The full SCIP symbol. Pick one from the search, or type it.'), err, add, linkNote);
    form.addEventListener('submit', (e) => {
      e.preventDefault();
      if (!ok) return on.say(c.link.enabled ? 'The feature needs an item first.' : c.link.reason);
      const why = symbolProblem((sym as HTMLInputElement).value);
      err.textContent = why;
      if (why) return void sym.focus();
      void on.write(codeLinkRequest(feature, { item: itemSel.value, repo: repoSel.value, symbol: (sym as HTMLInputElement).value }), err, add, 'Item linked to code.').then((done) => {
        if (!done) return;
        symbol = '';
        on.redraw();
      });
    });
    return form;
  }

  /** The section for docs page `p`, drawn again on every draw of the tab. */
  function section(p: DocsPage, ctx: { signedIn: boolean; checking: boolean }): HTMLElement {
    if (p.feature !== feature) {
      feature = p.feature;
      search = null;
      symbol = '';
      item = '';
      repo = '';
      slices.clear();
    }
    const c = codeControls({ ...ctx, closed: p.closed, codeLink: p.viewer.codeLink, codeSearch: p.viewer.codeSearch, known: true });
    const code = p.code;
    const repoRows = code.repos.map((r) => {
      const links = code.links.filter((l) => l.repo === r.repo);
      const shown = slices.get(r.repo);
      const toggle = h('button', { type: 'button', class: 'button small', 'data-focus': `code-slice:${r.repo}`, 'aria-expanded': shown ? 'true' : 'false', 'aria-label': `${shown ? 'Hide' : 'Show'} the call graph around the code linked in ${r.repo}` }, shown ? 'Hide call graph' : 'Show call graph');
      toggle.addEventListener('click', () => void showSlice(r.repo, toggle));
      const linkRows = links.map((l) => h('li', { class: 'code-link-row' },
        h('code', {}, l.item), ' changes ', h('code', { title: l.symbol }, symbolLabel(l.symbol)), ' ',
        h('span', { class: 'muted small' }, l.proposal !== null ? `accepted from L${l.proposal} by ${l.by}` : `by ${l.by}`), ' ',
        unlinkButton(l, c)));
      return h('li', { class: 'code-repo', 'data-repo': r.repo },
        h('div', { class: 'doc-head' }, h('strong', {}, r.repo)),
        h('p', { class: r.error && !r.index ? 'small doc-failing' : 'muted small' }, indexText(r)),
        h('p', { class: 'muted small' }, analysisText(r, links.length)),
        linkRows.length ? h('ul', { class: 'plain-list' }, ...linkRows) : null,
        links.length && r.analysis ? h('div', { class: 'link-actions' }, toggle) : null,
        typeof shown === 'string' ? h('p', { class: 'muted small', role: 'status' }, shown) : shown ? renderSlice(shown) : null);
    });
    const overlaps = code.overlaps.length
      ? h('ul', { class: 'plain-list docs-overlaps' }, ...code.overlaps.map((o) => h('li', { class: 'small' }, `${o.a} and ${o.b} both change ${symbolLabel(o.symbol)}.`)))
      : null;
    return h('section', { class: 'docs-code', 'aria-labelledby': 'docs-code-title' },
      h('h3', { id: 'docs-code-title', tabindex: '-1', 'data-focus': 'code-title' }, 'Code', ' ', h('span', { class: 'muted small' }, `(${code.links.length} ${code.links.length === 1 ? 'link' : 'links'})`)),
      h('p', { class: 'muted small' }, 'An item that changes code another item’s code calls, in one or two calls, waits for it. CI writes the call graph; KBL only reads it.'),
      repoRows.length ? h('ul', { class: 'plain-list' }, ...repoRows) : h('p', { class: 'muted' }, 'This feature names no repo yet.'),
      overlaps,
      linkForm(p, c));
  }

  function unlinkButton(l: DocsPage['code']['links'][number], c: ReturnType<typeof codeControls>): HTMLElement {
    const err = h('p', { class: 'field-error', role: 'alert' });
    const n = note(c.link.enabled, c.link.reason);
    const b = h('button', { type: 'button', class: 'button small', 'data-focus': `code-unlink:${l.item}:${l.symbol}`, 'aria-label': `Remove: ${l.item} changes ${l.symbol}` }, 'Remove');
    if (!c.link.enabled) off(b, n);
    b.addEventListener('click', () => (c.link.enabled ? void on.write(codeUnlinkRequest(feature, l), err, b, 'Code link removed.') : on.say(c.link.reason)));
    return h('span', { class: 'mini' }, b, n, err);
  }

  return { section };
}
