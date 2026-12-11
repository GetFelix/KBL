// The preview of a model file: each schema's fields as a table, and the references between schemas drawn with the
// dependency graph's layered layout (the core places the boxes). The drawing has the same facts as the list under it,
// for anyone who does not see it. Built with createElementNS and classes only, as the page's CSP needs.
import { BOX, cellX, cellY, edgePath, extent } from '../feature-graph.ts';
import { graphLines, typeWords, type Form, type RefGraph } from '../model-form.ts';
import { h, svg } from './dom.ts';

function table(s: Form['schemas'][number]): HTMLElement {
  const caption = h('caption', {}, s.pointer === '' ? 'The whole file' : s.name);
  if (!s.fields.length) return h('div', {}, h('h4', {}, caption.textContent ?? ''), h('p', { class: 'muted small' }, s.type ? `A ${s.type} with no fields.` : 'No fields.'));
  return h('table', { class: 'mf-table' }, caption,
    h('thead', {}, h('tr', {}, h('th', { scope: 'col' }, 'Field'), h('th', { scope: 'col' }, 'Type'), h('th', { scope: 'col' }, 'Required'), h('th', { scope: 'col' }, 'Description'))),
    h('tbody', {}, ...s.fields.map((f) => h('tr', {},
      h('th', { scope: 'row' }, f.name),
      h('td', {}, typeWords(f)),
      h('td', {}, f.required ? 'Yes' : 'No'),
      h('td', {}, f.description ?? '')))));
}

function drawing(g: RefGraph): SVGSVGElement {
  const size = extent(g.nodes);
  const lines = graphLines(g);
  const out = svg('svg', { class: 'graph-canvas mf-graph', width: String(size.w), height: String(size.h), viewBox: `0 0 ${size.w} ${size.h}`, role: 'img', 'aria-label': `Reference graph: ${lines.length} ${lines.length === 1 ? 'reference' : 'references'}, listed below.` });
  // The referenced schema sits to the left, so each line runs from it to the schema that uses it.
  for (const [from, to] of g.edges) out.append(svg('path', { class: 'edge', d: edgePath(g.nodes[to], g.nodes[from]), fill: 'none' }));
  for (const n of g.nodes) {
    const x = cellX(n.col);
    const y = cellY(n.row);
    out.append(svg('g', { class: n.external ? 'gnode mf-external' : 'gnode' },
      svg('rect', { class: 'gbox', x: String(x), y: String(y), width: String(BOX.w), height: String(BOX.h), rx: '6' }),
      svg('text', { class: 'gline1', x: String(x + 10), y: String(y + 22) }, n.label.length > 28 ? `${n.label.slice(0, 27)}…` : n.label),
      svg('text', { class: 'gline2', x: String(x + 10), y: String(y + 40) }, n.external ? 'another file' : 'this file')));
  }
  return out;
}

/** The preview for a model text. */
export function renderModelPreview(read: { form: Form } | { error: string }, graph: RefGraph | null): HTMLElement {
  if ('error' in read) return h('p', {}, read.error);
  const lines = graph ? graphLines(graph) : [];
  return h('div', { class: 'mf-preview' },
    ...read.form.schemas.map(table),
    h('h4', {}, 'References'),
    !graph || !lines.length
      ? h('p', { class: 'muted small' }, 'No schema refers to another.')
      : h('div', {},
          h('div', { class: 'graph-scroll', tabindex: '0', role: 'group', 'aria-label': 'Reference graph' }, drawing(graph)),
          h('ul', { class: 'plain-list small' }, ...lines.map((l) => h('li', {}, l))),
          graph.omitted ? h('p', { class: 'muted small' }, `${graph.omitted} more ${graph.omitted === 1 ? 'reference is' : 'references are'} not drawn, to keep the drawing readable.`) : null));
}
