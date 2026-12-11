// Flow docs in list form (docs/design/spec-editor.md#flowcharts): each bound step, the file and section it names, the
// items that change that file with their status as a word and a mark, and in the editor's preview the diagram's nodes,
// edges and notes and the source as text. Every label is text in a text node, never HTML, so a label that holds markup
// shows as the characters it is. Classes only, as the page's CSP needs. The drawn diagram is not built.
import {
  bindingText,
  diagramNote,
  flowHref,
  itemsText,
  itemStatus,
  labelOf,
  NOT_DRAWN_LINE,
  stepStatus,
  unsupportedKinds,
  UNSUPPORTED_WORDS,
  type FlowOverlay,
  type FlowPreview,
  type FlowStep,
} from '../flow.ts';
import { h } from './dom.ts';

export interface FlowHandlers {
  /** Opens a linked artifact in the editor. */
  open(a: number): void;
}

/** The status of a step: a mark the reader is told the meaning of, and the word. */
function stepBadge(s: FlowStep): HTMLElement {
  const st = stepStatus(s);
  return h('span', { class: `flow-status s-${st.status}` }, h('span', { 'aria-hidden': 'true' }, st.glyph), ` ${st.label}`);
}

/**
 * One step: its status, its id, the file and section it names, and the items that change that file. `on` is null
 * before the page's fold loads: the step shows its binding alone.
 */
function stepRow(s: FlowStep, on: FlowHandlers | null): HTMLElement {
  if (!on) {
    return h('li', { class: 'flow-step', 'data-step': s.id },
      h('div', { class: 'flow-step-head' }, h('strong', { class: 'flow-step-id' }, s.id), ' ', h('span', { class: 'muted small' }, 'binds '), h('code', {}, bindingText(s))));
  }
  const target = bindingText(s);
  const open = on && s.a !== null
    ? h('button', { type: 'button', class: 'button small', 'data-focus': `flow-open:${s.id}:${s.a}`, 'aria-label': `Open ${s.doc} in the editor`, onclick: () => on.open(s.a!) }, 'Open')
    : null;
  const items = s.items.map((i) => {
    const st = itemStatus(i);
    return h('li', { class: `flow-item s-${st.status}`, 'data-item': i.item },
      h('span', { class: 'flow-item-status' }, h('span', { 'aria-hidden': 'true' }, st.glyph), ` ${st.label}`), ' ',
      h('code', {}, i.item), ' ', h('span', {}, i.title),
      i.section ? h('span', { class: 'muted small' }, ` in ${i.section}`) : null);
  });
  return h('li', { class: `flow-step s-${s.status}`, 'data-step': s.id },
    h('div', { class: 'flow-step-head' }, stepBadge(s), ' ', h('strong', { class: 'flow-step-id' }, s.id), ' ',
      h('span', { class: 'muted small' }, 'binds '), h('code', {}, target), open ? [' ', open] : null),
    s.a === null
      ? h('p', { class: 'muted small' }, `${s.doc} is not linked to this feature, so no item shows here. Link it to see the items that change it.`)
      : h('p', { class: 'muted small' }, itemsText(s.items)),
    items.length ? h('ul', { class: 'plain-list flow-items', 'aria-label': `Items that change ${s.doc}` }, ...items) : null);
}

/** The steps of one flow, or what to do when it binds none. */
function stepList(steps: readonly FlowStep[], on: FlowHandlers | null, label: string): HTMLElement {
  if (!steps.length) return h('p', { class: 'muted' }, 'No step is bound. A line such as %% kbl A -> docs/api.yaml#GET /orders binds step A to a file.');
  return h('ul', { class: 'plain-list flow-steps', 'aria-label': label }, ...steps.map((s) => stepRow(s, on)));
}

/** The Artifacts tab's Flowcharts section: every linked flow doc with the steps ingest read and their live status. */
export function renderFlows(flows: readonly FlowOverlay[], source: string | null, on: FlowHandlers): HTMLElement {
  const docs = flows.map((f) => {
    const href = flowHref(source, f);
    const state = f.commit === null
      ? 'Ingest has not read this file yet, so no step shows.'
      : `${f.steps.length} bound ${f.steps.length === 1 ? 'step' : 'steps'}, read at ${f.commit.slice(0, 7)}.`;
    return h('li', { class: 'flow-doc', 'data-flow': String(f.a) },
      h('div', { class: 'doc-head' }, h('strong', {}, f.title), ' ', h('code', {}, f.path), ' ', h('span', { class: 'muted small' }, f.repo),
        href ? [' ', h('a', { href, rel: 'noopener noreferrer', target: '_blank', class: 'flow-github', 'aria-label': `Open ${f.path} on GitHub` }, 'Open on GitHub')] : null),
      h('p', { class: 'muted small' }, state, f.error ? ` The latest read failed (${f.error}); these are the steps of the read before it.` : ''),
      f.commit === null ? null : stepList(f.steps, on, `Steps of ${f.path}`));
  });
  return h('section', { class: 'docs-flows', 'aria-labelledby': 'docs-flows-title' },
    h('h3', { id: 'docs-flows-title', tabindex: '-1', 'data-focus': 'flows-title' }, 'Flowcharts', ' ', h('span', { class: 'muted small' }, `(${flows.length})`)),
    h('p', { class: 'muted small flow-not-drawn' }, NOT_DRAWN_LINE),
    h('p', { class: 'muted small' }, 'Each step a %% kbl line binds shows the items that change its file, at the status the log records.'),
    flows.length ? h('ul', { class: 'plain-list' }, ...docs) : h('p', { class: 'muted' }, 'No flowchart is linked yet. Link a .mmd file to see its steps here.'));
}

/** The editor's preview of a flow text: the steps, the problems with the bindings, the diagram as lists and the source. */
export function renderFlowPreview(p: FlowPreview, text: string, href: string | null, on: FlowHandlers): HTMLElement {
  const d = p.read.diagram;
  const kinds = unsupportedKinds(d);
  const unsupported = kinds.length
    ? h('div', { class: 'flow-unsupported', role: 'note' },
      h('p', {}, 'This diagram uses features KBL does not draw. ', href ? h('a', { href, rel: 'noopener noreferrer', target: '_blank' }, 'Open on GitHub') : 'Open on GitHub', '.'),
      h('ul', { class: 'plain-list small' }, ...d.unsupported.slice(0, 20).map((u) => h('li', {}, `Line ${u.line}: ${UNSUPPORTED_WORDS[u.feature] ?? u.feature}.`))))
    : null;
  // Before the page's fold loads, the bindings show without their items.
  const steps: FlowStep[] = p.steps ?? p.read.bindings.map((b) => ({ id: b.id, doc: b.doc, section: b.section ?? null, a: null, items: [], status: 'no_items' }));
  const problems = p.read.problems.length
    ? h('ul', { class: 'plain-list small flow-problems', 'aria-label': 'Problems with the bindings' }, ...p.read.problems.map((x) => h('li', {}, `Line ${x.line}: ${x.message}`)))
    : null;
  const nodes = d.nodes.length
    ? h('ul', { class: 'plain-list flow-nodes', 'aria-label': d.kind === 'sequence' ? 'Participants' : 'Nodes' }, ...d.nodes.map((n) => h('li', {}, h('code', {}, n.id), n.label && n.label !== n.id ? [' ', h('span', {}, n.label)] : null)))
    : null;
  const edges = d.edges.length
    ? h('ul', { class: 'plain-list flow-edges', 'aria-label': d.kind === 'sequence' ? 'Messages' : 'Edges' }, ...d.edges.map((e) => h('li', {}, `${labelOf(d, e.from)} → ${labelOf(d, e.to)}`, e.label ? h('span', { class: 'muted' }, `: ${e.label}`) : null)))
    : null;
  const notes = d.notes.length
    ? h('ul', { class: 'plain-list flow-notes', 'aria-label': 'Notes' }, ...d.notes.map((n) => h('li', {}, `Note over ${n.over.join(', ')}: `, h('span', {}, n.text))))
    : null;
  return h('div', { class: 'flow-preview' },
    h('p', { class: 'muted small flow-not-drawn' }, NOT_DRAWN_LINE),
    unsupported,
    h('h4', {}, 'Bound steps'),
    p.steps === null ? h('p', { class: 'muted small' }, 'The items of each step show once the page has read the log.') : null,
    stepList(steps, p.steps === null ? null : on, 'Bound steps'),
    problems,
    h('h4', {}, 'The diagram as a list'),
    h('p', { class: 'muted small' }, diagramNote(d)),
    nodes, edges, notes,
    h('h4', {}, 'Source'),
    h('pre', { class: 'flow-source', role: 'region', tabindex: '0', 'aria-label': 'Source of the diagram' }, text));
}
