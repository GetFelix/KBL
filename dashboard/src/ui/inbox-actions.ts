// The strip under each Needs-you row: answer a question, accept a proposal or decide what
// to do with a stuck item, without opening the panel. Built once per item and what it
// offers, then updated in place, so a live record never wipes a half-typed answer.
// The writes are the panel's own: the same routes, the same token, the same refusals.
import type { ItemRow } from '../fold.ts';
import { answerRow, inboxKind } from '../inbox.ts';
import { alreadyAnswered, decisionFacts, factsLine } from '../decisions.ts';
import type { ViewState } from '../state.ts';
import { adviceChanged, adviceText, canAdvise, checkAdvice, parseDeps, parseSplit } from '../advice.ts';
import { checkTries, handoffKey } from '../handoff.ts';
import { answerError, CAN, canRate, checkAnswer, pending, shownTier } from '../writes.ts';
import { byFocus, h } from './dom.ts';
import { handoffBlock } from './handoff-block.ts';
import { tierSelect } from './item-actions.ts';

export interface InboxHandlers {
  signIn(): void;
  answer(item: string, question: number, text: string, chosen: string | null): void;
  /** Accepts with the tier shown, in one action. A reject or close still asks first. */
  acceptNow(ids: string[], tier: number | null): void;
  confirm(kind: 'accept' | 'reject' | 'close', ids: string[]): void;
  flag(ids: string[], flagged: boolean): void;
  /** Opens the block dialog for an item released to wait on something outside. */
  block(item: string): void;
  /** Replaces triage's dependencies and split on the answer at offset `proposal`. */
  advice(item: string, proposal: number, depends_on: string[], split: string[]): void;
  /** Marks the summary of `attempt` accurate or not. */
  rate(item: string, attempt: number, accurate: boolean): void;
}

/** A button that a digit key presses while its row has focus. */
const keyed = (n: number, label: string, cls: string, onclick: () => void, extra: Record<string, string> = {}) =>
  h('button', { type: 'button', class: `button small ${cls}`, 'data-key': String(n), 'aria-keyshortcuts': String(n), onclick, ...extra }, h('kbd', {}, String(n)), ` ${label}`);

/** What a person has typed into an advice editor, kept across a rebuild of the strip. `base` is the advice it was opened on. */
interface Draft {
  base: string;
  open: boolean;
  deps: string;
  split: string;
}

const adviceBase = (i: ItemRow): string => `${i.proposal?.at}|${i.proposal?.depends_on.join(',')}|${i.proposal?.split.join('\n')}`;

export function inboxActions(on: InboxHandlers) {
  const strips = new Map<string, { sig: string; el: HTMLElement; status: HTMLElement; facts: HTMLElement }>();
  const drafts = new Map<string, Draft>();
  // Handlers read the newest state, not the one the strip was built from.
  let latest!: ViewState;

  /** Adjusting triage's dependencies and split: key 3 opens it, Enter saves, Escape closes. */
  const adviceEditor = (item: ItemRow, at: number, guard: (run: () => void) => () => void) => {
    const id = item.id;
    const base = adviceBase(item);
    let draft = drafts.get(id);
    // Triage answered again, or the edit landed: the draft was written against advice that is gone.
    if (!draft || draft.base !== base) {
      const t = adviceText(item.proposal!);
      draft = { base, open: false, ...t };
      drafts.set(id, draft);
    }
    const d = draft;
    const err = h('p', { class: 'field-error', id: `inbox-advice-error-${id}`, role: 'alert' });
    const deps = h('input', { type: 'text', class: 'field', id: `inbox-deps-${id}`, 'data-focus': 'advice-deps', autocomplete: 'off', 'aria-describedby': `inbox-advice-error-${id}` });
    const split = h('textarea', { class: 'field textarea', id: `inbox-split-${id}`, 'data-focus': 'advice-split', rows: '3', 'aria-describedby': `inbox-advice-error-${id}` });
    deps.value = d.deps;
    split.value = d.split;
    deps.addEventListener('input', () => { d.deps = deps.value; });
    split.addEventListener('input', () => { d.split = split.value; });
    const toggle = keyed(3, 'Adjust advice…', '', () => setOpen(!d.open), { 'data-focus': 'advice-open', 'aria-expanded': String(d.open), 'aria-controls': `inbox-advice-${id}` });
    const form = h('form', { class: 'inbox-advice', id: `inbox-advice-${id}`, 'aria-label': 'Adjust triage’s advice' },
      h('label', { for: `inbox-deps-${id}`, class: 'inline-label' }, 'Waits on (item ids)'),
      deps,
      h('label', { for: `inbox-split-${id}`, class: 'inline-label' }, 'Split into (one title per line)'),
      split,
      h('button', { type: 'submit', class: 'button small primary', 'data-focus': 'advice-save' }, 'Save'),
      h('button', { type: 'button', class: 'button small', 'data-focus': 'advice-cancel', onclick: () => setOpen(false) }, 'Cancel'),
      err);
    form.hidden = !d.open;
    function setOpen(open: boolean) {
      d.open = open;
      form.hidden = !open;
      toggle.setAttribute('aria-expanded', String(open));
      err.textContent = '';
      if (open) deps.focus();
      else toggle.focus();
    }
    form.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        setOpen(false);
      } else if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        form.requestSubmit();
      }
    });
    form.addEventListener('submit', (e) => {
      e.preventDefault();
      const next = { deps: parseDeps(deps.value), split: parseSplit(split.value) };
      const problem = checkAdvice(item, next.deps, next.split, latest.items) ?? (adviceChanged(item.proposal!, next.deps, next.split) ? null : 'Nothing changed.');
      err.textContent = problem ?? '';
      if (problem) return;
      guard(() => on.advice(id, at, next.deps, next.split))();
    });
    return { toggle, form };
  };

  const build = (item: ItemRow, s: ViewState, signedIn: boolean): { el: HTMLElement; status: HTMLElement; facts: HTMLElement } => {
    const id = item.id;
    const kind = inboxKind(item)!;
    const busy = () => pending(latest.writes, id);
    const guard = (run: () => void) => () => {
      if (!busy()) run();
    };
    const status = h('p', { class: 'field-error', id: `inbox-error-${id}`, role: 'alert' });
    const body: (HTMLElement | null)[] = [];
    if (!signedIn) {
      body.push(h('button', { type: 'button', class: 'button small', 'data-focus': 'sign-in', onclick: on.signIn }, 'Sign in to act'));
    } else if (kind === 'question' && answerRow(item, s.questions)) {
      const row = answerRow(item, s.questions)!;
      const options = row.options.map((o) => o.value);
      const question = row.question;
      body.push(h('p', { class: 'inbox-question' }, row.text));
      // The asking agent's recommendation is shown, and never chosen for the person: only a pressed option or typed words send.
      const recommended = row.options.find((o) => o.default);
      if (recommended) body.push(h('p', { class: 'muted small inbox-recommended' }, `The agent recommends: ${recommended.value}`));
      if (options.length) {
        body.push(h('div', { class: 'inbox-options', role: 'group', 'aria-label': 'Options' },
          ...row.options.slice(0, 9).map((o, i) => keyed(i + 1, o.value + (o.default ? ' (recommended)' : ''), '', guard(() => on.answer(id, question, '', o.value)), { 'data-focus': `option-${i}` }))));
      }
      const text = h('input', { type: 'text', class: 'field', id: `inbox-text-${id}`, 'data-focus': 'answer-text', autocomplete: 'off', 'aria-describedby': `inbox-error-${id}` });
      const form = h('form', { class: 'inbox-answer' },
        h('label', { for: `inbox-text-${id}`, class: 'inline-label' }, options.length ? 'Or answer in words' : 'Answer'),
        text,
        h('button', { type: 'submit', class: 'button small', 'data-focus': 'answer-send' }, 'Send'));
      form.addEventListener('submit', (e) => {
        e.preventDefault();
        if (busy()) return;
        const problem = checkAnswer(options, text.value, null);
        status.textContent = problem ?? '';
        if (problem) {
          text.setAttribute('aria-invalid', 'true');
          return text.focus();
        }
        text.removeAttribute('aria-invalid');
        on.answer(id, question, text.value, null);
      });
      body.push(form);
    } else if ((kind === 'triage' || kind === 'review') && CAN.accept(item)) {
      const p = item.proposal;
      if (p?.why) body.push(h('p', { class: 'inbox-question' }, p.why));
      if (p?.depends_on.length) body.push(h('p', { class: 'muted small' }, `Waits on ${p.depends_on.join(', ')}`));
      if (p?.split.length) body.push(h('p', { class: 'muted small' }, `Split into ${p.split.join(', ')}`));
      const tier = tierSelect(`inbox-tier-${id}`, shownTier(item));
      tier.setAttribute('data-focus', 'tier');
      const editor = p && canAdvise(item) ? adviceEditor(item, p.at!, guard) : null;
      body.push(h('div', { class: 'inbox-row' },
        h('label', { for: `inbox-tier-${id}`, class: 'inline-label' }, 'Tier'),
        tier,
        keyed(1, 'Accept', 'primary', guard(() => on.acceptNow([id], tier.value === '' ? null : Number(tier.value))), { 'data-focus': 'accept' }),
        keyed(2, 'Reject…', 'danger', guard(() => on.confirm('reject', [id])), { 'data-focus': 'reject' }),
        editor?.toggle ?? null));
      if (editor) body.push(editor.form);
    } else {
      if (item.needs === 'flagged' && item.wait) body.push(h('p', { class: 'inbox-question' }, item.wait.reason || 'The release gave no reason.'));
      const actions: HTMLElement[] = [];
      const block = CAN.block(item);
      if (block) actions.push(keyed(actions.length + 1, 'Block until…', 'primary', guard(() => on.block(id)), { 'data-focus': 'block' }));
      if (CAN.unflag(item)) actions.push(keyed(actions.length + 1, item.needs === 'flagged' && item.wait ? 'Unflag…' : 'Unflag', block ? '' : 'primary', guard(() => on.flag([id], false)), { 'data-focus': 'unflag' }));
      if (CAN.close(item)) actions.push(keyed(actions.length + 1, 'Close…', 'danger', guard(() => on.confirm('close', [id])), { 'data-focus': 'close' }));
      body.push(h('div', { class: 'inbox-row' }, ...actions, h('span', { class: 'muted small' }, 'Open the item for retries, notes and assigning.')));
    }
    // data-id lets the list put focus back on this item's row when the item leaves.
    const tries = item.needs === 'check_failed' ? checkTries(item) : [];
    if (tries.length) {
      body.unshift(h('div', { class: 'inbox-tries' }, ...tries.map((t) =>
        h('details', {}, h('summary', {}, t.title), h('a', { href: t.url, rel: 'noreferrer', class: 'small' }, 'Open the job'), h('pre', { class: 'tl-pre' }, t.log)))));
    }
    const ho = s.handoffs?.get(id);
    const trust = ho ? handoffBlock(item, ho, { enabled: signedIn && canRate(item), mark: (attempt, accurate) => guard(() => on.rate(id, attempt, accurate))() }, 'inbox') : null;
    const facts = h('p', { class: 'muted small inbox-facts' });
    return { el: h('div', { class: 'inbox-act', 'data-kind': kind, 'data-id': id }, facts, trust, ...body, status), status, facts };
  };

  return {
    /** The strip for `item`, rebuilt only when what it offers changes. */
    strip(item: ItemRow, s: ViewState): HTMLElement {
      latest = s;
      const signedIn = s.tracker.kind === 'signed-in';
      const sig = [signedIn, item.needs, item.stage, item.question, (item.options ?? []).join('\u0000'), item.default, item.proposed_tier, item.tier, item.flagged, JSON.stringify(item.wait ?? null), item.proposal?.why, JSON.stringify(item.check_tries ?? []), canAdvise(item) ? adviceBase(item) : '', item.format, handoffKey(item, s.handoffs?.get(item.id))].join('|');
      let kept = strips.get(item.id);
      if (!kept || kept.sig !== sig) {
        kept = { sig, ...build(item, s, signedIn) };
        strips.set(item.id, kept);
      }
      // Owner, age and what it holds back change without the strip being rebuilt, so they are set on each draw.
      const f = decisionFacts(item, Date.now());
      const line = factsLine(f);
      if (kept.facts.textContent !== line) kept.facts.textContent = line;
      kept.facts.classList.toggle('overdue', f.overdue);
      // A refused or failed answer leaves the row as it was and says why, until the next one is sent.
      // Refused because someone answered first, it shows the answer they recorded.
      const error = inboxKind(item) === 'question' ? answerError(s.writes, item.id, item.question) : null;
      const failed = error && /not_open_question/.test(error) ? (alreadyAnswered(s.answered ?? new Map(), item.id, item.question) ?? error) : error;
      // Said once per failure, so a later form check is not overwritten by it.
      if (failed !== null && kept.status.dataset.shown !== failed) {
        kept.status.textContent = failed;
        kept.status.dataset.shown = failed;
      } else if (failed === null && kept.status.dataset.shown !== undefined) {
        kept.status.textContent = '';
        delete kept.status.dataset.shown;
      }
      const busy = pending(s.writes, item.id);
      if (busy) kept.el.setAttribute('aria-busy', 'true');
      else kept.el.removeAttribute('aria-busy');
      for (const b of Array.from(kept.el.querySelectorAll('button'))) {
        if (busy) b.setAttribute('aria-disabled', 'true');
        else b.removeAttribute('aria-disabled');
      }
      return kept.el;
    },
    /** Forgets strips of items no longer shown. */
    keep(ids: ReadonlySet<string>) {
      for (const id of strips.keys()) if (!ids.has(id)) { strips.delete(id); drafts.delete(id); }
    },
  };
}
