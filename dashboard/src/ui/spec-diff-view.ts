// The diff between two published spec commits (docs/design/spec-editor.md#modeler-views): the tracker's stored copy of
// each, read with the viewer's own token, compared line by line by the core through wasm, with the decisions each change
// brings in or drops from the markers and from what each publish said it covers. It reads; it writes nothing.
import { refusalText, shortCommit, type FeaturePage } from '../features.ts';
import { comparable, coversChange, decisionList, diffSummary, parseCopy, readDiff, specCopyRequest, type Hunk, type SpecCore } from '../spec-marks.ts';
import init, { spec_cover, spec_diff, spec_outline } from '../wasm/kbl_wasm.js';
import type { Send } from './feature-dialogs.ts';
import { fill, h } from './dom.ts';

export function specDiffView(send: Send, say: (text: string) => void) {
  const el = h('section', { class: 'spec-diff', 'aria-labelledby': 'spec-diff-title' });
  const title = h('h3', { id: 'spec-diff-title' }, 'Compare published commits');
  const from = h('select', { id: 'spec-diff-from', 'data-focus': 'diff-from' });
  const to = h('select', { id: 'spec-diff-to', 'data-focus': 'diff-to' });
  const go = h('button', { type: 'button', class: 'button small', 'data-focus': 'diff-go' }, 'Compare');
  const note = h('p', { class: 'muted small' });
  const status = h('p', { class: 'small', role: 'status' });
  const out = h('div', { class: 'spec-diff-out', role: 'group', tabindex: '-1', 'aria-label': 'Differences' });
  const form = h('div', { class: 'form-row spec-diff-pick' },
    h('label', { for: from.id }, 'From'), from, h('label', { for: to.id }, 'To'), to, go);
  el.append(title, note, form, status, out);

  let feature: FeaturePage | null = null;
  let signedIn = false;
  let key = '';
  let busy = false;
  let core: SpecCore | null = null;

  /** Keeps the person's choice across redraws; a new published commit only adds an option. */
  function render(f: FeaturePage, isSignedIn: boolean): void {
    const choices = comparable(f);
    const next = `${f.id}|${isSignedIn}|${choices.map((c) => c.commit).join(',')}`;
    if (next === key) return;
    const sameFeature = feature?.id === f.id;
    feature = f;
    signedIn = isSignedIn;
    key = next;
    if (!sameFeature) {
      fill(out);
      status.textContent = '';
    }
    const was = [from.value, to.value];
    const opts = () => choices.map((c, i) => h('option', { value: c.commit }, `${shortCommit(c.commit)}${i === 0 ? ' (newest)' : ''}`));
    fill(from, ...opts());
    fill(to, ...opts());
    // Newest against the one before it, unless the person picked others that are still there.
    to.value = choices.some((c) => c.commit === was[1]) && sameFeature ? was[1]! : (choices[0]?.commit ?? '');
    from.value = choices.some((c) => c.commit === was[0]) && sameFeature ? was[0]! : (choices[1]?.commit ?? '');
    const enough = choices.length >= 2;
    form.hidden = !enough;
    note.textContent = !enough
      ? 'Two published commits with a stored copy are needed. Ingest stores a copy of each commit after it is published.'
      : signedIn
        ? 'The tracker’s stored copy of each commit, compared line by line. Markers that change say which decisions a change brings in or drops.'
        : 'Sign in to the tracker to compare: the copies are read with your own access.';
    if (!signedIn) go.setAttribute('aria-disabled', 'true');
    else go.removeAttribute('aria-disabled');
  }

  async function copy(f: FeaturePage, commit: string): Promise<string> {
    const r = await send(specCopyRequest(f.id, commit));
    if (r.outcome.status !== 'ok') throw new Error(`${shortCommit(commit)}: ${refusalText(r.outcome)}`);
    const text = parseCopy(r.body, commit);
    if (text === null) throw new Error(`${shortCommit(commit)}: the tracker answered with a copy this build does not read.`);
    return text;
  }

  async function compare(): Promise<void> {
    const f = feature;
    if (!f || busy) return;
    if (!signedIn) return say('Sign in to the tracker to compare.');
    if (from.value === to.value) return void (status.textContent = 'Pick two different commits.');
    busy = true;
    go.setAttribute('aria-disabled', 'true');
    status.textContent = 'Reading the two copies.';
    try {
      const [a, b] = await Promise.all([copy(f, from.value), copy(f, to.value)]);
      if (!core) {
        await init();
        core = { spec_outline, spec_cover, spec_diff };
      }
      const d = readDiff(core, a, b);
      if (!d) throw new Error('The diff could not be read.');
      const covers = (c: string) => comparable(f).find((x) => x.commit === c)?.covers ?? [];
      const said = coversChange(covers(from.value), covers(to.value));
      const summary = `${shortCommit(from.value)} to ${shortCommit(to.value)}: ${diffSummary(d)}`;
      status.textContent = summary;
      fill(out,
        h('p', { class: 'small' }, 'Published covers: ',
          said.brought.length || said.dropped.length
            ? [said.brought.length ? `the newer publish adds ${decisionList(said.brought)}` : '', said.brought.length && said.dropped.length ? '; ' : '', said.dropped.length ? `it no longer names ${decisionList(said.dropped)}` : ''].join('')
            : 'the same decisions at both commits.'),
        d.too_large ? null : h('ol', { class: 'plain-list spec-hunks' }, ...d.hunks.map(hunk)),
        d.omitted ? h('p', { class: 'muted small' }, `${d.omitted} more lines are not shown.`) : null);
    } catch (e) {
      status.textContent = e instanceof Error ? e.message : 'The copies could not be read.';
    } finally {
      busy = false;
      if (signedIn) go.removeAttribute('aria-disabled');
    }
  }

  function hunk(x: Hunk): HTMLElement {
    const where = x.section ? `In section ${x.section}` : 'Above the first heading';
    const marks = [x.brought.length ? `brings in ${decisionList(x.brought)}` : '', x.dropped.length ? `drops ${decisionList(x.dropped)}` : ''].filter(Boolean).join(', ');
    return h('li', { class: 'spec-hunk' },
      h('h4', {}, where, marks ? h('span', { class: 'muted small' }, ` · markers ${marks}`) : null),
      h('ol', { class: 'plain-list diff-lines' }, ...x.lines.map((l) =>
        h('li', { class: 'diff-line', 'data-change': l.change },
          h('span', { class: 'diff-num', 'aria-hidden': 'true' }, String(l.change === 'removed' ? l.old : l.new)),
          h('span', { class: 'diff-sign', 'aria-hidden': 'true' }, l.change === 'added' ? '+' : l.change === 'removed' ? '−' : ' '),
          h('span', { class: 'sr-only' }, l.change === 'added' ? `Added, line ${l.new}: ` : l.change === 'removed' ? `Removed, line ${l.old}: ` : `Line ${l.new}: `),
          h('code', { dir: 'auto' }, l.text)))));
  }

  go.addEventListener('click', () => void compare());
  return { el, render };
}
