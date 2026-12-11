// The editor's margin for a Markdown text (docs/design/spec-editor.md#modeler-views): each section with the decisions
// its `kbl` marker names and their supersede chains, the current decisions no section names, and, in the feature's spec
// file, the open proposals at the section they name with the feature page's own Accept and Reject. "Cover" adds a
// decision to a section's marker as a text edit in the editor, so it is one step of the text box's undo history. The
// margin writes nothing itself: accept and reject open the feature page's own dialogs.
import type { Control, Proposal } from '../features.ts';
import { decisionList, type Margin, type MarginRuling, type MarginSection, type OutlineSection } from '../spec-marks.ts';
import { byFocus, fill, h } from './dom.ts';

export interface MarginHandlers {
  goTo(line: number): void;
  /** Names decision `n` in the marker under the heading `slug`. Resolves to whether the text changed. */
  cover(slug: string, n: number): boolean;
  accept(p: Proposal, opener: HTMLElement): void;
  reject(p: Proposal, opener: HTMLElement): void;
  say(text: string): void;
}

let ids = 0;

export function specMargin(on: MarginHandlers) {
  const n = ++ids;
  const titleId = `margin-title-${n}`;
  const el = h('section', { class: 'spec-margin', 'aria-labelledby': titleId });
  const title = h('h4', { id: titleId, tabindex: '-1', 'data-focus': 'margin-title' }, 'Decisions in this text');
  const body = h('div', { class: 'spec-margin-body' });
  el.append(title, body);
  /** The section the Cover buttons write under, kept across paints until the text changes it. */
  let target = '';
  let picked = false;
  let last: { m: Margin; edit: Control; caret: OutlineSection | null } | null = null;

  /** A button that stays in the page when it cannot act and says why in the line it is described by. */
  function action(label: string, c: Control, reason: HTMLElement, run: (b: HTMLButtonElement) => void, attrs: Record<string, string>): HTMLButtonElement {
    const b = h('button', { type: 'button', class: 'button small', ...attrs }, label);
    if (!c.enabled) {
      b.setAttribute('aria-disabled', 'true');
      b.setAttribute('aria-describedby', reason.id);
    }
    b.addEventListener('click', () => (c.enabled ? run(b) : on.say(c.reason)));
    return b;
  }

  const reasonLine = (c: Control) => {
    const p = h('p', { class: 'muted small control-reason', id: `margin-r-${n}-${++ids}` }, c.enabled ? '' : c.reason);
    p.hidden = c.enabled;
    return p;
  };

  function ruling(r: MarginRuling): HTMLElement {
    return h('li', { class: 'margin-ruling', 'data-ruling': String(r.n), 'data-current': String(r.current) },
      h('strong', {}, `D${r.n}`), ' ',
      r.title === null ? h('span', { class: 'margin-flag' }, 'unknown') : r.current ? h('span', { dir: 'auto' }, r.title) : h('s', { dir: 'auto' }, r.title),
      !r.current && r.title !== null ? h('span', { class: 'margin-flag' }, ' (replaced)') : null,
      r.chain ? h('span', { class: 'muted small' }, ` · ${r.chain}`) : null);
  }

  function proposal(row: Margin['sections'][number]['proposals'][number], named: string | null): HTMLElement {
    const p = row.proposal;
    const acceptWhy = reasonLine(row.accept);
    // Reject's reason is said only when it differs from Accept's, so a viewer hears one sentence once.
    const rejectWhy = reasonLine(row.reject.enabled || row.reject.reason === row.accept.reason ? { enabled: true, reason: '' } : row.reject);
    return h('li', { class: 'margin-proposal', 'data-proposal': String(p.p) },
      h('p', {}, h('strong', {}, `P${p.p}`), ' ', h('span', { dir: 'auto' }, p.title)),
      h('p', { class: 'muted small' }, row.source, named ? ` · names section “${named}”, which this text does not have` : ''),
      row.flag ? h('p', { class: 'source-flag small' }, row.flag) : null,
      h('p', { class: 'proposal-actions' },
        action('Accept', row.accept, acceptWhy, (b) => on.accept(p, b), { 'data-focus': `margin-accept:${p.p}`, 'aria-label': `Accept P${p.p}` }),
        ' ',
        action('Reject', row.reject, row.reject.enabled || row.reject.reason !== row.accept.reason ? rejectWhy : acceptWhy, (b) => on.reject(p, b), { 'data-focus': `margin-reject:${p.p}`, 'aria-label': `Reject P${p.p}` })),
      acceptWhy, rejectWhy);
  }

  function section(s: MarginSection): HTMLElement {
    return h('li', { class: 'margin-section', 'data-section': s.slug, 'data-level': String(s.level) },
      h('button', { type: 'button', class: 'button ghost small margin-goto', 'data-focus': `margin-section:${s.slug}`, 'aria-label': `Go to line ${s.line}, ${s.title}`, onclick: () => on.goTo(s.line) },
        h('span', { class: 'muted small' }, `Line ${s.line}`), ' ', h('span', { dir: 'auto' }, s.title)),
      s.rulings.length
        ? h('ul', { class: 'plain-list margin-rulings', 'aria-label': `Decisions ${s.title} names` }, ...s.rulings.map(ruling))
        : h('p', { class: 'muted small' }, 'Names no decision.'),
      s.proposals.length ? h('ul', { class: 'plain-list margin-proposals', 'aria-label': `Proposals at ${s.title}` }, ...s.proposals.map((r) => proposal(r, null))) : null);
  }

  /** Paints the margin. The keyboard stays on the control it was on, or comes to the margin's title if that is gone. */
  function paint(m: Margin, edit: Control, caret: OutlineSection | null): void {
    last = { m, edit, caret };
    const active = document.activeElement;
    const had = active instanceof HTMLElement && el.contains(active) ? (active.dataset.focus ?? 'margin-title') : null;
    const slugs = m.sections.map((s) => s.slug);
    // The caret's section, unless the person picked another one since the text last changed.
    if (!picked || !slugs.includes(target)) target = caret?.slug ?? slugs[0] ?? '';
    const editReason = reasonLine(edit);
    const parts: (HTMLElement | null)[] = [];
    parts.push(h('p', { class: 'muted small' }, m.sections.length
      ? `${m.sections.length} ${m.sections.length === 1 ? 'section' : 'sections'}. A section names decisions with a line right under its heading, such as <!-- kbl: D3 D5 -->. It does not show when the file is rendered.`
      : 'No headings yet. Markers sit right under a heading.'));
    if (m.before.length) parts.push(h('div', { class: 'margin-before' }, h('h5', {}, 'Above the first heading'), h('ul', { class: 'plain-list margin-rulings' }, ...m.before.map(ruling))));
    if (m.sections.length) parts.push(h('ol', { class: 'plain-list margin-sections', 'aria-label': 'Sections' }, ...m.sections.map(section)));

    // The current decisions the text names nowhere, with a Cover button each.
    const flagged = m.flagged;
    const pick = h('select', { id: `margin-pick-${n}`, 'data-focus': 'margin-pick' }, ...m.sections.map((s) => h('option', { value: s.slug }, `Line ${s.line}: ${s.title}`)));
    pick.value = target;
    const named = () => m.sections.find((s) => s.slug === pick.value)?.title ?? '';
    const covers: HTMLButtonElement[] = [];
    const relabel = () => covers.forEach((b) => b.setAttribute('aria-label', `Cover ${b.dataset.n ? `D${b.dataset.n}` : ''} under ${named()}`));
    pick.addEventListener('change', () => {
      target = pick.value;
      picked = true;
      relabel();
    });
    const coverOk: Control = !edit.enabled ? edit : m.sections.length ? edit : { enabled: false, reason: 'Add a heading first: a marker sits right under one.' };
    const coverReason = coverOk === edit ? editReason : reasonLine(coverOk);
    parts.push(h('section', { class: 'margin-flagged', 'aria-labelledby': `margin-flagged-${n}` },
      h('h5', { id: `margin-flagged-${n}` }, flagged.length ? `Not named in this text (${flagged.length})` : 'Every current decision is named'),
      flagged.length
        ? [
            h('p', { class: 'muted small' }, 'Publishing this text would not cover these. Cover one to add it to a section’s marker; the change is a step you can undo.'),
            m.sections.length ? h('div', { class: 'field' }, h('label', { for: pick.id }, 'Section to cover in'), pick) : null,
            h('ul', { class: 'plain-list' }, ...flagged.map((r) => {
              const b = action(`Cover D${r.n}`, coverOk, coverReason, () => cover(r.n), { 'data-focus': `margin-cover:${r.n}`, 'data-n': String(r.n) });
              covers.push(b);
              return h('li', { class: 'margin-ruling', 'data-ruling': String(r.n) }, h('strong', {}, `D${r.n}`), ' ', h('span', { dir: 'auto' }, r.title ?? ''), ' ', b);
            })),
            coverReason,
          ]
        : null));
    relabel();

    if (m.proposals) {
      parts.push(h('section', { class: 'margin-unplaced', 'aria-labelledby': `margin-unplaced-${n}` },
        h('h5', { id: `margin-unplaced-${n}` }, `Not placed (${m.unplaced.length})`),
        m.unplaced.length
          ? h('ul', { class: 'plain-list margin-proposals' }, ...m.unplaced.map((u) => proposal(u.row, u.named)))
          : h('p', { class: 'muted small' }, 'Every open proposal names a section of this text, or there is none.')));
    }
    fill(body, ...parts);
    if (had) (byFocus(el, had) ?? title).focus({ preventScroll: true });
  }

  function cover(num: number): void {
    const slug = target;
    const s = last?.m.sections.find((x) => x.slug === slug);
    if (!s) return on.say('Pick a section to cover it in.');
    if (!on.cover(slug, num)) return;
    picked = false;
    on.say(`D${num} is now named under ${s.title}. Undo takes it out.`);
    // The button is gone once the decision is named; the keyboard goes to the section's line in the margin.
    queueMicrotask(() => (byFocus(el, `margin-section:${slug}`) ?? title).focus({ preventScroll: true }));
  }

  /** The text changed: the next paint follows the caret again. */
  function typed(): void {
    picked = false;
  }

  /** The caret moved to `s`: the section picker follows it unless the person picked one. */
  function caret(s: OutlineSection | null): void {
    if (picked || !s || !last) return;
    target = s.slug;
    const pick = byFocus(el, 'margin-pick') as HTMLSelectElement | null;
    if (pick && pick.value !== s.slug) {
      pick.value = s.slug;
      pick.dispatchEvent(new Event('change'));
      picked = false;
    }
  }

  return { el, paint, typed, caret, focus: () => title.focus(), summary: (m: Margin) => (m.flagged.length ? `${m.flagged.length} current ${m.flagged.length === 1 ? 'decision is' : 'decisions are'} named nowhere: ${decisionList(m.flagged.map((r) => r.n))}.` : 'Every current decision is named.') };
}
