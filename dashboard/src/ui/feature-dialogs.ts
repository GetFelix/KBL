// The dialogs a feature page opens: the commit panel (commit, supersede, accept, finish an accept), publishing a
// spec commit, and the reason box for reject, close and reopen. Each sends its own request with the viewer's token,
// shows the tracker's refusal in place and keeps what was typed, so nothing is lost to a refused write.
import {
  acceptRequest,
  bytesLeft,
  closeRequest,
  commitFrom,
  commitRequest,
  coverable,
  defaultCovers,
  fieldProblem,
  LIMITS,
  movedRulings,
  publishRequest,
  refusalText,
  rejectRequest,
  rulingProblem,
  shortCommit,
  supersedeRequest,
  type BuiltItem,
  type FeaturePage,
  type Proposal,
  type Ruling,
} from '../features.ts';
import type { Outcome, Request } from '../writes.ts';
import { decisionList, markerCovers, previewLines, type PublishPreview } from '../spec-marks.ts';
import { modal } from './dialog.ts';
import { h } from './dom.ts';

export interface Sent {
  outcome: Outcome;
  body: unknown;
}

export type Send = (req: Request) => Promise<Sent>;

/** What a dialog needs once its write lands: say it, and put the focus somewhere real. */
export interface Done {
  said: string;
}

let ids = 0;

/** Runs `go` with the submit button held, so a second press cannot send twice; `fail` shows a refusal. */
export async function sending(button: HTMLButtonElement, label: string, run: () => Promise<boolean>): Promise<void> {
  if (button.getAttribute('aria-disabled') === 'true') return;
  const was = button.textContent;
  button.setAttribute('aria-disabled', 'true');
  button.textContent = label;
  let ok = false;
  try {
    ok = await run();
  } finally {
    // A dialog that closed on success does not need its button back.
    if (!ok) {
      button.removeAttribute('aria-disabled');
      button.textContent = was;
    }
  }
}

/** The bytes left in a field, as text the field is described by. Not live: it would speak on every key. */
function counter(id: string, text: () => string, max: number): { el: HTMLElement; paint(): void } {
  const el = h('p', { id, class: 'muted small field-count' });
  const paint = () => {
    const left = bytesLeft(text(), max);
    el.textContent = left >= 0 ? `${left} of ${max} bytes left` : `${-left} bytes over the ${max} allowed`;
    el.toggleAttribute('data-over', left < 0);
  };
  paint();
  return { el, paint };
}

export type PanelMode = 'commit' | 'supersede' | 'accept' | 'finish';

export interface PanelArgs {
  mode: PanelMode;
  feature: FeaturePage;
  built: BuiltItem[];
  /** The decision a supersede replaces. */
  ruling?: Ruling;
  /** The proposal an accept or a finish takes. */
  proposal?: Proposal;
}

/** The commit panel: title, text, built items to mark stale, and a preview of what will be frozen. */
export function decisionPanel(send: Send, done: (d: Done) => void) {
  const m = modal('Commit a decision', 'decision-panel');
  m.el.setAttribute('aria-labelledby', 'decision-title');
  m.el.removeAttribute('aria-label');
  return {
    el: m.el,
    isOpen: m.isOpen,
    open(a: PanelArgs, opener?: HTMLElement | null) {
      const { mode, feature, proposal, ruling } = a;
      const heading = { commit: 'Commit a decision', supersede: `Supersede D${ruling?.n}: ${ruling?.title ?? ''}`, accept: `Accept P${proposal?.p}: ${proposal?.title ?? ''}`, finish: `Write the decision for P${proposal?.p}` }[mode];
      // The version the person read: if the set moves while this is open, the tracker says so instead of committing past it.
      let version = feature.version;
      const seed = ruling ?? proposal;
      const title = h('input', { id: 'decision-title-field', type: 'text', class: 'field', value: seed?.title ?? '', autocomplete: 'off', 'aria-describedby': 'decision-title-count', 'aria-required': 'true' }) as HTMLInputElement;
      title.value = seed?.title ?? '';
      if (mode === 'accept') title.setAttribute('aria-readonly', 'true'), title.readOnly = true;
      const text = h('textarea', { id: 'decision-text', class: 'field', rows: '6', 'aria-describedby': 'decision-text-count decision-frozen', 'aria-required': 'true' }) as HTMLTextAreaElement;
      text.value = seed?.text ?? '';
      const titleCount = counter('decision-title-count', () => title.value, LIMITS.title);
      const textCount = counter('decision-text-count', () => text.value, LIMITS.ruling);
      const preview = h('pre', { class: 'frozen' });
      const paint = () => {
        titleCount.paint();
        textCount.paint();
        preview.textContent = text.value.trim() ? `${title.value.trim()}\n\n${text.value.trim()}` : '';
      };
      title.addEventListener('input', paint);
      text.addEventListener('input', paint);
      paint();

      // Items built on an older decision set. None is ticked: an empty list leaves them alone.
      const picks = new Map<string, HTMLInputElement>();
      const wording = h('input', { type: 'radio', name: 'rework', id: 'decision-wording', checked: true }) as HTMLInputElement;
      const rework = h('input', { type: 'radio', name: 'rework', id: 'decision-rework' }) as HTMLInputElement;
      const list = h('ul', { class: 'built-list' }, ...a.built.map((i) => {
        const box = h('input', { type: 'checkbox', id: `built-${i.id}`, disabled: true }) as HTMLInputElement;
        picks.set(i.id, box);
        return h('li', {}, box, h('label', { for: box.id }, h('span', { class: 'row-id' }, i.id), ` ${i.work} · ${i.stage ?? 'unknown'} `, h('span', { class: 'muted' }, i.title)));
      }));
      const syncPicks = () => {
        for (const box of picks.values()) {
          box.disabled = !rework.checked;
          if (!rework.checked) box.checked = false;
        }
      };
      wording.addEventListener('change', syncPicks);
      rework.addEventListener('change', syncPicks);
      const built = a.built.length
        ? h('fieldset', { class: 'built' },
            h('legend', {}, 'Built on an older set'),
            h('div', { class: 'radio' }, wording, h('label', { for: wording.id }, 'Wording only, no rework')),
            h('div', { class: 'radio' }, rework, h('label', { for: rework.id }, 'Rework these:')),
            list)
        : h('p', { class: 'muted small' }, 'No built items are waiting on an older set.');

      const moved = h('div', { class: 'moved', hidden: true });
      const error = h('p', { class: 'field-error', role: 'alert' });
      const go = h('button', { type: 'submit', class: 'button primary' }, mode === 'accept' ? 'Accept and commit' : mode === 'supersede' ? 'Supersede' : 'Commit');
      const form = h('form', { method: 'dialog', novalidate: true },
        h('h2', { id: 'decision-title' }, heading),
        moved,
        h('label', { for: title.id, class: 'field-label' }, 'Title'),
        title,
        titleCount.el,
        h('label', { for: text.id, class: 'field-label' }, mode === 'accept' ? 'Text (edit it to commit your own wording; the proposal keeps its own)' : 'Text'),
        text,
        textCount.el,
        built,
        h('section', { class: 'preview', 'aria-labelledby': 'decision-preview' },
          h('h3', { id: 'decision-preview' }, 'Preview'),
          h('p', { id: 'decision-frozen', class: 'muted small' }, 'This text is frozen once committed. It changes only when a later decision supersedes it.'),
          preview),
        h('p', { class: 'muted small' }, 'There is no undo. The only way back is to supersede this decision with a new one.'),
        error,
        h('div', { class: 'dialog-actions' },
          h('span', { class: 'spacer' }),
          h('button', { type: 'button', class: 'button ghost', onclick: () => m.close() }, 'Cancel'),
          go),
      );
      form.addEventListener('submit', (e) => {
        e.preventDefault();
        const problem = rulingProblem(title.value, text.value);
        if (problem) {
          error.textContent = problem;
          const field = fieldProblem('title', title.value, LIMITS.title) ? title : text;
          field.setAttribute('aria-invalid', 'true');
          return field.focus();
        }
        title.removeAttribute('aria-invalid');
        text.removeAttribute('aria-invalid');
        const affects = rework.checked ? [...picks].filter(([, b]) => b.checked).map(([id]) => id) : [];
        if (rework.checked && affects.length === 0) {
          error.textContent = 'Tick the built items to rework, or choose "Wording only, no rework".';
          return rework.focus();
        }
        const req =
          mode === 'supersede'
            ? supersedeRequest(feature.id, { supersedes: ruling!.n, title: title.value, text: text.value, version, affects })
            : mode === 'accept'
              ? acceptRequest(feature.id, { proposal: proposal!.p, version, text: text.value.trim() === proposal!.text.trim() ? undefined : text.value, affects })
              : commitRequest(feature.id, { title: title.value, text: text.value, version, affects, fromProposal: mode === 'finish' ? proposal!.p : null });
        void sending(go, 'Sending…', async () => {
          const { outcome, body } = await send(req);
          if (outcome.status === 'ok') {
            m.close();
            done({ said: mode === 'supersede' ? `Superseded D${ruling!.n}.` : mode === 'accept' ? `Accepted P${proposal!.p}.` : 'Committed the decision.' });
            return true;
          }
          const news = outcome.status === 'refused' ? movedRulings(body) : null;
          if (news) {
            // Keep what was typed; show what changed above it, and commit against the new set on the next press.
            version = news.version;
            moved.hidden = false;
            moved.replaceChildren(
              h('p', { role: 'alert' }, 'Decisions changed while you were writing. Review and commit again.'),
              h('ul', {}, ...news.rulings.filter((r) => news.current.includes(r.n)).map((r) => h('li', {}, h('strong', {}, `D${r.n}`), ` ${r.title}`))));
            error.textContent = '';
            return false;
          }
          error.textContent = refusalText(outcome);
          return false;
        });
      });
      m.body.replaceChildren(form);
      m.el.addEventListener('close', () => opener?.isConnected && opener.focus(), { once: true });
      m.open();
      (mode === 'accept' ? text : title).focus();
    },
  };
}

/** Publishing a spec commit: the commit or a link to it, and the decisions it writes in. */
/** What publishing would do, from the page's own fold, or null when the fold is not loaded. */
export type PreviewPublish = (feature: string, commit: string, covers: number[], resplit: boolean) => PublishPreview | null;

export function publishDialog(send: Send, done: (d: Done) => void, preview?: PreviewPublish) {
  const m = modal('Publish a spec commit', 'publish-dialog');
  m.el.setAttribute('aria-labelledby', 'publish-title');
  m.el.removeAttribute('aria-label');
  return {
    el: m.el,
    isOpen: m.isOpen,
    open(feature: FeaturePage, opener?: HTMLElement | null) {
      const input = h('input', { id: 'publish-commit', type: 'text', class: 'field', autocomplete: 'off', spellcheck: 'false', 'aria-required': 'true', 'aria-describedby': 'publish-help' }) as HTMLInputElement;
      const error = h('p', { class: 'field-error', role: 'alert' });
      const covers = new Map<number, HTMLInputElement>();
      const uncovered = new Set(defaultCovers(feature));
      const current = new Set(feature.current);
      const list = h('ul', { class: 'built-list' }, ...coverable(feature).map((n) => {
        const r = feature.rulings.find((x) => x.n === n)!;
        const box = h('input', { type: 'checkbox', id: `cover-${n}`, checked: uncovered.has(n) }) as HTMLInputElement;
        box.checked = uncovered.has(n);
        covers.set(n, box);
        return h('li', {}, box, h('label', { for: box.id }, h('strong', {}, `D${n}`), ` ${r.title}`, current.has(n) ? '' : ' (replaced)', !uncovered.has(n) && current.has(n) ? ' (already in a published commit)' : ''));
      }));
      const resplit = h('input', { type: 'checkbox', id: 'publish-resplit' }) as HTMLInputElement;
      // Where the ticks came from, said once when they change: the markers at the commit, or the uncovered decisions.
      const from = h('p', { class: 'muted small', id: 'publish-from', role: 'status' });
      const read = feature.spec_read ?? null;
      const useRead = read
        ? h('button', { type: 'button', class: 'button small', 'data-focus': 'publish-use-read' }, `Use ${shortCommit(read.commit)}, the commit ingest last read`)
        : null;
      const previewBox = h('section', { class: 'publish-preview', 'aria-labelledby': 'publish-preview-title' },
        h('h3', { id: 'publish-preview-title' }, 'What publishing does'),
        h('div', { class: 'publish-preview-body' }));
      const previewBody = previewBox.lastElementChild as HTMLElement;
      const previewSaid = h('p', { class: 'sr-only', 'aria-live': 'polite' });
      let ticked: string | null = null;
      let timer = 0;

      /** Ticks the decisions the spec's markers name at the typed commit, when ingest read that commit. */
      function tickFromMarkers(): void {
        const commit = commitFrom(input.value);
        const marked = markerCovers(feature, commit);
        const key = marked ? `${commit}` : null;
        if (key === ticked) return;
        ticked = key;
        if (marked) {
          for (const [n, b] of covers) b.checked = marked.includes(n);
          from.textContent = `Ticked from the kbl markers in the spec at ${shortCommit(commit!)}: ${marked.length ? decisionList(marked) : 'none'}. Check them before you publish; they are your statement.`;
        } else if (commit) {
          from.textContent = read ? `Ingest has not read ${shortCommit(commit)}, so the ticks are the decisions no published commit covers yet.` : 'Ingest has not read the spec file yet, so the ticks are the decisions no published commit covers yet.';
        } else from.textContent = '';
      }

      function paintPreview(): void {
        if (!preview) return void (previewBox.hidden = true);
        const commit = commitFrom(input.value);
        if (!commit) {
          previewBody.replaceChildren(h('p', { class: 'muted small' }, 'Enter the commit to see what publishing it would do.'));
          return;
        }
        const chosen = [...covers].filter(([, b]) => b.checked).map(([n]) => n);
        const p = preview(feature.id, commit, chosen, resplit.checked);
        if (!p) return void previewBody.replaceChildren(h('p', { class: 'muted small' }, 'The preview could not run. Publishing still works.'));
        const lines = previewLines(p, (why) => refusalText({ status: 'refused', why, reason: why }));
        previewBody.replaceChildren(...lines.map((l, i) => h('p', { class: i === 0 ? (p.refused || p.split_refused ? 'small preview-refused' : 'small') : 'muted small' }, l)));
        const said = lines[0] ?? '';
        if (previewSaid.textContent !== said) previewSaid.textContent = said;
      }

      const later = () => {
        window.clearTimeout(timer);
        timer = window.setTimeout(paintPreview, 300);
      };
      input.addEventListener('input', () => {
        tickFromMarkers();
        later();
      });
      for (const b of covers.values()) b.addEventListener('change', later);
      resplit.addEventListener('change', paintPreview);
      useRead?.addEventListener('click', () => {
        input.value = read!.commit;
        input.removeAttribute('aria-invalid');
        tickFromMarkers();
        paintPreview();
        input.focus();
      });

      const go = h('button', { type: 'submit', class: 'button primary' }, 'Publish');
      const form = h('form', { method: 'dialog', novalidate: true },
        h('h2', { id: 'publish-title' }, 'Publish a spec commit'),
        h('label', { for: input.id, class: 'field-label' }, 'Commit'),
        input,
        h('p', { id: 'publish-help', class: 'muted small' },
          feature.published.length ? `A 40-character commit id, or a link to one. The newest is ${shortCommit(feature.published.at(-1)!.commit)}.` : 'A 40-character commit id, or a link to one. The first commit opens the work split.'),
        useRead,
        covers.size
          ? h('fieldset', { class: 'built' }, h('legend', {}, 'Decisions this commit writes in'), list, from, h('p', { class: 'muted small' }, 'This is your statement: the tracker does not read the file.'))
          : h('p', { class: 'muted small' }, 'No decisions to cover yet.'),
        h('div', { class: 'field-check' }, resplit, h('label', { for: resplit.id }, 'Split the work again'), h('p', { class: 'muted small' }, 'Opens a new split item for this commit, if the budget pays for it.')),
        previewBox,
        previewSaid,
        error,
        h('div', { class: 'dialog-actions' },
          h('span', { class: 'spacer' }),
          h('button', { type: 'button', class: 'button ghost', onclick: () => m.close() }, 'Cancel'),
          go));
      form.addEventListener('submit', (e) => {
        e.preventDefault();
        const req = publishRequest(feature.id, input.value, [...covers].filter(([, b]) => b.checked).map(([n]) => n), resplit.checked);
        if (typeof req === 'string') {
          error.textContent = req;
          input.setAttribute('aria-invalid', 'true');
          return input.focus();
        }
        input.removeAttribute('aria-invalid');
        void sending(go, 'Sending…', async () => {
          const { outcome, body } = await send(req);
          if (outcome.status === 'ok') {
            m.close();
            const b = body as { split?: unknown; split_refused?: unknown } | null;
            const split = typeof b?.split === 'string' ? ` It opened ${b.split}.` : b?.split_refused === 'over_budget' ? ' The split was refused as over_budget.' : '';
            done({ said: `Published ${shortCommit(commitFrom(input.value) ?? '')}.${split}` });
            return true;
          }
          error.textContent = refusalText(outcome);
          return false;
        });
      });
      m.body.replaceChildren(form);
      m.el.addEventListener('close', () => {
        window.clearTimeout(timer);
        if (opener?.isConnected) opener.focus();
      }, { once: true });
      paintPreview();
      m.open();
      input.focus();
    },
  };
}

export type ReasonKind = 'reject' | 'close' | 'reopen';

const REASON_COPY: Record<ReasonKind, { title: (n: string) => string; label: string; send: string; cls: string; does: string }> = {
  reject: { title: (n) => `Reject ${n}`, label: 'Why is it rejected?', send: 'Reject', cls: 'button primary danger-fill', does: 'The proposal is closed and commits nothing. It cannot be accepted afterwards.' },
  close: { title: (n) => `Close ${n}`, label: 'Why is the feature closed?', send: 'Close feature', cls: 'button primary danger-fill', does: 'A closed feature takes no more decisions, proposals or thread entries until it is reopened.' },
  reopen: { title: (n) => `Reopen ${n}`, label: 'Why is it reopened?', send: 'Reopen', cls: 'button primary', does: 'What was refused while it was closed stays refused.' },
};

/** A reason, up to 1 KiB, for rejecting a proposal or closing or reopening a feature. */
export function reasonDialog(send: Send, done: (d: Done) => void) {
  const m = modal('Reason', 'reason-dialog');
  m.el.setAttribute('aria-labelledby', 'reason-title');
  m.el.removeAttribute('aria-label');
  return {
    el: m.el,
    isOpen: m.isOpen,
    open(kind: ReasonKind, feature: FeaturePage, proposal: Proposal | null, opener?: HTMLElement | null) {
      const c = REASON_COPY[kind];
      const name = kind === 'reject' ? `P${proposal?.p}` : (feature.title ?? feature.id);
      const field = h('textarea', { id: `reason-text-${++ids}`, class: 'field', rows: '4', 'aria-required': 'true', 'aria-describedby': 'reason-does' }) as HTMLTextAreaElement;
      const error = h('p', { class: 'field-error', role: 'alert' });
      const go = h('button', { type: 'submit', class: c.cls }, c.send);
      const form = h('form', { method: 'dialog', novalidate: true },
        h('h2', { id: 'reason-title' }, c.title(name)),
        h('p', { id: 'reason-does' }, c.does),
        h('label', { for: field.id, class: 'field-label' }, c.label),
        field,
        error,
        h('div', { class: 'dialog-actions' }, h('span', { class: 'spacer' }), h('button', { type: 'button', class: 'button ghost', onclick: () => m.close() }, 'Cancel'), go));
      form.addEventListener('submit', (e) => {
        e.preventDefault();
        const problem = fieldProblem('reason', field.value, LIMITS.reason);
        if (problem) {
          error.textContent = problem;
          field.setAttribute('aria-invalid', 'true');
          return field.focus();
        }
        const req = kind === 'reject' ? rejectRequest(feature.id, proposal!.p, field.value) : closeRequest(feature.id, kind === 'reopen', field.value);
        void sending(go, 'Sending…', async () => {
          const { outcome } = await send(req);
          if (outcome.status === 'ok') {
            m.close();
            done({ said: kind === 'reject' ? `Rejected P${proposal!.p}.` : kind === 'close' ? 'Closed the feature.' : 'Reopened the feature.' });
            return true;
          }
          error.textContent = refusalText(outcome);
          return false;
        });
      });
      m.body.replaceChildren(form);
      m.el.addEventListener('close', () => opener?.isConnected && opener.focus(), { once: true });
      m.open();
      field.focus();
    },
  };
}
