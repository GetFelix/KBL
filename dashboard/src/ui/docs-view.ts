// The Artifacts tab of a feature: the files it links grouped by kind, how they relate, which items change or read
// them, and the edges that follow. Everything comes from the tracker's docs read, so what shows is what the log holds;
// a button that cannot act stays in the page and says who can. The routes decide again on every write.
import {
  analysisControl,
  analysisRequest,
  docControls,
  docName,
  docsGet,
  docState,
  DOC_LIMITS,
  edgeRequest,
  groupDocs,
  itemDocRemoveRequest,
  itemDocRequest,
  KIND_LABEL,
  KIND_ORDER,
  kindFor,
  linkAcceptRequest,
  linkControls,
  linkQueue,
  linkRejectProblem,
  linkRejectRequest,
  linkRequest,
  linksOf,
  linksStamp,
  linkStateText,
  linkText,
  LINK_REJECT_MAX,
  parseDocs,
  pathProblem,
  relRemoveRequest,
  relRequest,
  relText,
  repoProblem,
  saveState,
  takeSaveResult,
  REL_LABEL,
  ROLE_LABEL,
  titleProblem,
  unlinkRequest,
  type DocKind,
  type DocRole,
  type DocsPage,
  type LinkRow,
  type RelKind,
} from '../feature-docs.ts';
import { refusalText, type ControlContext, type FeaturePage, type Proposal } from '../features.ts';
import type { Request } from '../writes.ts';
import type { ViewState } from '../state.ts';
import type { Send } from './feature-dialogs.ts';
import { docEditor } from './doc-editor-view.ts';
import { renderFlows } from './flow-view.ts';
import { codeView } from './code-view.ts';
import { flowsOf } from '../flow.ts';
import { fill, h } from './dom.ts';
import type { CommandId } from '../keys.ts';

export interface DocsHandlers {
  send: Send;
  say(text: string): void;
  signIn(): void;
  /** The feature page's own Accept and Reject, for a proposal in the editor's margin. */
  accept(p: Proposal, opener: HTMLElement): void;
  reject(p: Proposal, opener: HTMLElement): void;
  /** The steps an unsaved flow text binds, against the page's own fold (`Folder.flow_preview`), or null before it loads. */
  flowPreview?(feature: string, a: number, text: string): string | null;
}

let ids = 0;
const mac = /Mac|iPhone|iPad/.test(navigator.platform);

/** What became of a save, read once from the address GitHub sent the browser back to, and dropped from it. */
function takeSaved(): { message: string | null; failed: boolean } {
  const r = takeSaveResult(location.search);
  if (r.message) history.replaceState(history.state, '', `${location.pathname}${r.search}${location.hash}`);
  return r;
}
const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

export function docsView(on: DocsHandlers) {
  const el = h('section', { class: 'docs', 'aria-labelledby': 'docs-title', hidden: true });
  const title = h('h2', { id: 'docs-title' }, 'Artifacts');
  const intro = h('p', { class: 'muted small' }, 'The files this feature is built from. Ingest reads each one from its repo’s default branch and the tracker keeps a short summary, never the file itself.');
  const status = h('p', { class: 'muted small', role: 'status' });
  const body = h('div', { class: 'docs-body' });
  const editor = docEditor({
    say: on.say,
    send: on.send,
    go: (url) => location.assign(url),
    here: () => `${location.pathname}${location.search}${location.hash}`,
    leave: () => leaveEditor(),
    link: () => {
      const go = () => {
        leaveEditor();
        body.querySelector<HTMLElement>('form[aria-label="Link an artifact"] input, form[aria-label="Link an artifact"] select')?.focus();
      };
      editor.dirty() ? editor.leave() : go();
    },
    linkFile: (path, kind) => linkFile(path, kind),
    openDoc: (a) => {
      const d = page?.docs.find((x) => x.a === a);
      if (!d) return on.say('That artifact is no longer linked.');
      // The guard asks first when the open text has changes; the draft stays in this browser either way.
      editor.confirmLeave(() => {
        editor.close();
        editor.open(d, person, feature, context());
        draw();
        editor.focus();
      });
    },
    accept: (p, b) => on.accept(p, b),
    reject: (p, b) => on.reject(p, b),
    flowPreview: (a, text) => on.flowPreview?.(feature, a, text) ?? null,
  }, mac, window.localStorage);
  const saved = takeSaved();
  const savedNote = h('p', { class: saved.failed ? 'field-error docs-saved' : 'small docs-saved', role: saved.failed ? 'alert' : 'status', hidden: !saved.message }, saved.message ?? '');
  let savedSaid = false;
  el.append(title, intro, savedNote, status, body, editor.el);

  let page: DocsPage | null = null;
  let feature = '';
  let signedIn = false;
  let checking = false;
  let problem = '';
  let readId = 0;
  let person = '';
  /** The fold's page of the feature and what the tracker says the viewer may do on it, for the editor's margin. */
  let featurePage: FeaturePage | null = null;
  let decide: ControlContext | undefined;
  /** The page's fold's view of the queue when the tracker was last read, so a new proposal reads the tab again. */
  let linksSeen = '';
  /** The proposal whose Reject form is open, if any. */
  let rejecting: number | null = null;
  /** Set by the palette: the next draw puts the keyboard on the proposed links. */
  let wantLinks = false;
  /** Set by the palette: the next draw puts the keyboard on the flowcharts. */
  let wantFlows = false;
  /** The Flowcharts section, painted from the page's fold on every new record without redrawing the forms around it. */
  const flowsBox = h('div', { class: 'docs-flows-box' });
  /** What the Flowcharts section was last painted from. */
  let flowsKey = '';
  const context = () => ({ signedIn, checking, page, feature: featurePage, decide });
  /** The Code section: code links, each repo's call graph and the slice around the links. */
  const code = codeView({ send: on.send, say: on.say, write: (req, err, b, said) => write(req, err, b, said), redraw: () => draw() });

  /** Opens a linked artifact in the editor from a flow step. */
  function openFromFlow(a: number): void {
    const d = page?.docs.find((x) => x.a === a);
    if (!d) return on.say('That artifact is no longer linked.');
    editor.open(d, person, feature, context());
    draw();
    editor.focus();
  }

  /** The live overlay of the feature's flow docs, from the page's fold: the items' recorded status, read again on every record. */
  function paintFlows(force = false): void {
    const flows = flowsOf(featurePage);
    const key = JSON.stringify([flows, featurePage?.source ?? null]);
    if (!force && key === flowsKey) return;
    flowsKey = key;
    const had = flowsBox.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.focus : undefined;
    fill(flowsBox, renderFlows(flows, featurePage?.source ?? null, { open: openFromFlow }));
    if (had) flowsBox.querySelector<HTMLElement>(`[data-focus="${CSS.escape(had)}"]`)?.focus({ preventScroll: true });
  }

  /** Back to the list: the artifact that was open has the keyboard, so Back lands where the person came from. */
  function leaveEditor(): void {
    const a = editor.docNumber();
    editor.close();
    draw();
    if (a !== null) body.querySelector<HTMLElement>(`[data-focus="open:${a}"]`)?.focus();
  }

  async function refresh(): Promise<void> {
    const mine = ++readId;
    const f = feature;
    checking = true;
    linksSeen = linksStamp(featurePage?.links);
    const r = await on.send(docsGet(f));
    if (mine !== readId || f !== feature) return;
    checking = false;
    if (r.outcome.status !== 'ok') {
      page = null;
      problem = refusalText(r.outcome);
    } else {
      page = parseDocs(r.body);
      problem = page ? '' : 'The tracker answered with a page this build does not read. Reload the page.';
    }
    draw();
  }

  /** Sends one write, shows a refusal in `err`, and reads the page again when it lands. */
  async function write(req: Request, err: HTMLElement, button: HTMLButtonElement, said: string): Promise<boolean> {
    if (button.getAttribute('aria-disabled') === 'true') return false;
    button.setAttribute('aria-disabled', 'true');
    err.textContent = '';
    try {
      const r = await on.send(req);
      if (r.outcome.status !== 'ok') {
        err.textContent = refusalText(r.outcome);
        return false;
      }
      on.say(said);
      await refresh();
      return true;
    } finally {
      button.removeAttribute('aria-disabled');
    }
  }

  /**
   * Links a file the open artifact names, in that artifact's repo, by the same route and checks as the link form. The
   * route decides again; a refusal is said, and the editor keeps its text.
   */
  async function linkFile(path: string, kind: DocKind): Promise<boolean> {
    const c = docControls({ signedIn, checking, page }).link;
    if (!c.enabled) return (on.say(c.reason), false);
    const open = page?.docs.find((d) => d.a === editor.docNumber());
    if (!open) return false;
    const title = path.split('/').pop() ?? path;
    const why = pathProblem(path) || titleProblem(title);
    if (why) return (on.say(why), false);
    const r = await on.send(linkRequest(feature, { kind, repo: open.repo, path, title }));
    if (r.outcome.status !== 'ok') return (on.say(refusalText(r.outcome)), false);
    on.say(`${path} linked.`);
    await refresh();
    return true;
  }

  const field = (label: string, input: HTMLElement, hint = '') => {
    const id = `docs-f-${++ids}`;
    input.id = id;
    return h('div', { class: 'field' }, h('label', { for: id }, label), input, hint ? h('p', { class: 'muted small' }, hint) : null);
  };
  const select = (opts: readonly [string, string][], value = '') => {
    const s = h('select', {}, ...opts.map(([v, l]) => h('option', { value: v }, l)));
    s.value = value || opts[0]![0];
    return s;
  };
  const reasonFor = (enabled: boolean, reason: string) => {
    const p = h('p', { class: 'muted small control-reason', id: `docs-r-${++ids}`, tabindex: '-1' }, enabled ? '' : reason);
    p.hidden = enabled;
    return p;
  };
  /** A submit button that stays in the page when it cannot act, and says why in the line below it. */
  const submit = (label: string, enabled: boolean, reason: string) => {
    const note = reasonFor(enabled, reason);
    const b = h('button', { type: 'submit', class: 'button small' }, label);
    if (!enabled) {
      b.setAttribute('aria-disabled', 'true');
      b.setAttribute('aria-describedby', note.id);
    }
    return { b, note };
  };

  function linkForm(p: DocsPage): HTMLElement {
    const c = docControls({ signedIn, checking, page: p }).link;
    const kind = select(KIND_ORDER.map((k) => [k, KIND_LABEL[k]]), 'spec');
    const repo = h('input', { type: 'text', autocomplete: 'off', spellcheck: 'false', placeholder: 'owner/name' });
    const path = h('input', { type: 'text', autocomplete: 'off', spellcheck: 'false', placeholder: 'docs/design/retention.md' });
    const name = h('input', { type: 'text', autocomplete: 'off', maxlength: String(DOC_LIMITS.title) });
    const err = h('p', { class: 'field-error', role: 'alert' });
    const { b, note } = submit('Link artifact', c.enabled, c.reason);
    path.addEventListener('input', () => { if (!(path as HTMLInputElement).value.includes('\u0000')) kind.value = kindFor((path as HTMLInputElement).value); });
    const form = h('form', { class: 'docs-form', 'aria-label': 'Link an artifact', novalidate: true },
      h('h3', {}, 'Link an artifact'),
      field('Kind', kind), field('Repo', repo), field('Path in the repo', path), field('Title', name), err, b, note);
    form.addEventListener('submit', (e) => {
      e.preventDefault();
      if (!c.enabled) return on.say(c.reason);
      const msg = repoProblem((repo as HTMLInputElement).value) || pathProblem((path as HTMLInputElement).value) || titleProblem((name as HTMLInputElement).value);
      err.textContent = msg;
      if (msg) return void (!repoProblem((repo as HTMLInputElement).value) ? (!pathProblem((path as HTMLInputElement).value) ? name : path) : repo).focus();
      void write(linkRequest(feature, { kind: kind.value as DocKind, repo: (repo as HTMLInputElement).value, path: (path as HTMLInputElement).value, title: (name as HTMLInputElement).value }), err, b, 'Artifact linked.');
    });
    return form;
  }

  function docRow(p: DocsPage, d: DocsPage['docs'][number], link: boolean): HTMLElement {
    const c = docControls({ signedIn, checking, page: p }).link;
    const err = h('p', { class: 'field-error', role: 'alert' });
    const note = reasonFor(c.enabled, c.reason);
    const un = h('button', { type: 'button', class: 'button small', 'data-focus': `unlink:${d.a}`, 'aria-label': `Unlink ${d.path}` }, 'Unlink');
    if (!c.enabled) {
      un.setAttribute('aria-disabled', 'true');
      un.setAttribute('aria-describedby', note.id);
    }
    un.addEventListener('click', () => (c.enabled ? void write(unlinkRequest(feature, d.a), err, un, 'Artifact unlinked.') : on.say(c.reason)));
    const edit = h('button', { type: 'button', class: 'button small', 'data-focus': `open:${d.a}`, 'aria-label': `Open ${d.path} in the editor` }, 'Open');
    edit.addEventListener('click', () => {
      editor.open(d, person, feature, context());
      draw();
      editor.focus();
    });
    const said = saveState(d);
    const pr = d.pr?.pr ?? null;
    return h('li', { class: 'doc-row', 'data-doc': String(d.a) },
      h('div', { class: 'doc-head' }, h('strong', {}, d.title), ' ', h('code', {}, d.path), ' ', h('span', { class: 'muted small' }, d.repo)),
      h('p', { class: d.failing ? 'small doc-state doc-failing' : 'muted small doc-state' }, docState(d)),
      said || pr ? h('p', { class: d.save?.state === 'failed' ? 'small doc-save doc-failing' : 'muted small doc-save' }, said, pr ? [' ', h('a', { href: pr, rel: 'noopener noreferrer', target: '_blank', 'aria-label': `Open the pull request for ${d.path}` }, 'Open the pull request')] : null) : null,
      link ? h('div', { class: 'doc-actions' }, edit, un, note, err) : null);
  }

  function relForm(p: DocsPage): HTMLElement {
    const c = docControls({ signedIn, checking, page: p }).wire;
    const docs = p.docs.map((d) => [String(d.a), d.path] as [string, string]);
    const from = select(docs.length ? docs : [['', 'No artifacts yet']]);
    const to = select(docs.length ? docs : [['', 'No artifacts yet']]);
    if (docs.length > 1) to.value = docs[1]![0];
    const rel = select((Object.keys(REL_LABEL) as RelKind[]).map((k) => [k, REL_LABEL[k]]), 'references');
    const err = h('p', { class: 'field-error', role: 'alert' });
    const ok = c.enabled && docs.length > 1;
    const { b, note } = submit('Add relation', ok, c.enabled ? 'Link at least two artifacts first.' : c.reason);
    const form = h('form', { class: 'docs-form', 'aria-label': 'Relate two artifacts' }, h('h3', {}, 'Relate two artifacts'), field('This artifact', from), field('Relation', rel), field('That artifact', to), err, b, note);
    form.addEventListener('submit', (e) => {
      e.preventDefault();
      if (!ok) return on.say(c.enabled ? 'Link at least two artifacts first.' : c.reason);
      if (from.value === to.value) return void (err.textContent = 'Pick two different artifacts.');
      void write(relRequest(feature, { from: Number(from.value), to: Number(to.value), rel: rel.value as RelKind }), err, b, 'Relation added.');
    });
    return form;
  }

  function itemForm(p: DocsPage): HTMLElement {
    const c = docControls({ signedIn, checking, page: p }).wire;
    const none: [string, string][] = [['', 'None yet']];
    const item = select(p.items.length ? p.items.map((i) => [i.id, `${i.id}  ${i.title}`] as [string, string]) : none);
    const doc = select(p.docs.length ? p.docs.map((d) => [String(d.a), d.path] as [string, string]) : none);
    const role = select([['changes', 'changes it'], ['reads', 'only reads it']]);
    const section = h('input', { type: 'text', autocomplete: 'off', maxlength: String(DOC_LIMITS.section) });
    const err = h('p', { class: 'field-error', role: 'alert' });
    const ok = c.enabled && p.items.length > 0 && p.docs.length > 0;
    const { b, note } = submit('Link item to artifact', ok, c.enabled ? 'The feature needs an item and an artifact first.' : c.reason);
    const form = h('form', { class: 'docs-form', 'aria-label': 'Link an item to an artifact' }, h('h3', {}, 'Which item touches which artifact'),
      field('Item', item), field('Artifact', doc), field('How', role), field('Section (optional)', section, 'A heading or definition name. Two items that change the same one are flagged.'), err, b, note);
    form.addEventListener('submit', (e) => {
      e.preventDefault();
      if (!ok) return on.say(c.enabled ? 'The feature needs an item and an artifact first.' : c.reason);
      void write(itemDocRequest(feature, { item: item.value, doc: Number(doc.value), role: role.value as DocRole, section: (section as HTMLInputElement).value }), err, b, 'Item linked to the artifact.');
    });
    return form;
  }

  function edgeForm(p: DocsPage): HTMLElement {
    const c = docControls({ signedIn, checking, page: p }).wire;
    const opts: [string, string][] = p.items.length ? p.items.map((i) => [i.id, `${i.id}  ${i.title}`]) : [['', 'None yet']];
    const item = select(opts);
    const on_ = select(opts);
    if (opts.length > 1) on_.value = opts[1]![0];
    const why = h('input', { type: 'text', autocomplete: 'off', maxlength: String(DOC_LIMITS.why) });
    const err = h('p', { class: 'field-error', role: 'alert' });
    const ok = c.enabled && p.items.length > 1;
    const { b, note } = submit('Add dependency', ok, c.enabled ? 'The feature needs two items first.' : c.reason);
    const form = h('form', { class: 'docs-form', 'aria-label': 'Add a dependency' }, h('h3', {}, 'Add a dependency by hand'), field('This item', item), field('Waits for', on_), field('Why (optional)', why), err, b, note);
    form.addEventListener('submit', (e) => {
      e.preventDefault();
      if (!ok) return on.say(c.enabled ? 'The feature needs two items first.' : c.reason);
      if (item.value === on_.value) return void (err.textContent = 'An item cannot wait for itself.');
      void write(edgeRequest(feature, 'add', item.value, on_.value, (why as HTMLInputElement).value), err, b, 'Dependency added.');
    });
    return form;
  }

  function mini(label: string, aria: string, enabled: boolean, reason: string, run: (b: HTMLButtonElement, err: HTMLElement) => void, focus: string): HTMLElement {
    const err = h('p', { class: 'field-error', role: 'alert' });
    const note = reasonFor(enabled, reason);
    const b = h('button', { type: 'button', class: 'button small', 'aria-label': aria, 'data-focus': focus }, label);
    if (!enabled) {
      b.setAttribute('aria-disabled', 'true');
      b.setAttribute('aria-describedby', note.id);
    }
    b.addEventListener('click', () => (enabled ? run(b, err) : on.say(reason)));
    return h('span', { class: 'mini' }, b, note, err);
  }

  /** One proposal: what it adds, the agent's reason as text, who proposed it, and Accept and Reject or how it ended. */
  function linkRow(p: DocsPage, l: LinkRow): HTMLElement {
    const c = linkControls({ signedIn, checking, page: p }, l);
    const what = linkText(p, l.link);
    const cited = l.docs.length ? h('span', { class: 'muted small' }, ` Cites ${l.docs.map((a) => docName(p, a)).join(', ')}.`) : null;
    const head = h('div', { class: 'link-head' }, h('span', { class: 'link-q muted small' }, `L${l.q}`), ' ', h('strong', {}, what));
    const why = h('p', { class: 'small link-reason' }, h('span', { class: 'muted' }, `${l.by} on ${l.item}: `), l.reason, cited);
    if (l.state.state !== 'open') {
      return h('li', { class: 'link-row', 'data-link': String(l.q), 'data-state': l.state.state }, head, why, h('p', { class: 'muted small' }, linkStateText(l.state)));
    }
    const accept = mini('Accept', `Accept L${l.q}: ${what}`, c.accept.enabled, c.accept.reason, (b, e) => void write(linkAcceptRequest(feature, l.q), e, b, `Accepted: ${what}.`), `link-accept:${l.q}`);
    const reject = mini('Reject', `Reject L${l.q}: ${what}`, c.reject.enabled, c.reject.reason, () => {
      rejecting = l.q;
      draw();
      body.querySelector<HTMLElement>(`[data-focus="link-reason:${l.q}"]`)?.focus();
    }, `link-reject:${l.q}`);
    const form = rejecting === l.q ? rejectForm(l, what) : null;
    return h('li', { class: 'link-row', 'data-link': String(l.q), 'data-state': 'open' }, head, why, h('div', { class: 'link-actions' }, accept, reject), form);
  }

  /** The reason a reject needs, asked in place under the proposal. Cancel puts the keyboard back on Reject. */
  function rejectForm(l: LinkRow, what: string): HTMLElement {
    const reason = h('input', { type: 'text', autocomplete: 'off', maxlength: String(LINK_REJECT_MAX), 'data-focus': `link-reason:${l.q}` });
    const err = h('p', { class: 'field-error', role: 'alert' });
    const send = h('button', { type: 'submit', class: 'button small' }, 'Reject proposal');
    const cancel = h('button', { type: 'button', class: 'button small' }, 'Cancel');
    const back = () => {
      rejecting = null;
      draw();
      body.querySelector<HTMLElement>(`[data-focus="link-reject:${l.q}"]`)?.focus();
    };
    cancel.addEventListener('click', back);
    const form = h('form', { class: 'link-reject', 'aria-label': `Reject L${l.q}`, novalidate: true }, field('Why reject it', reason, 'The agent and the next person read this.'), err, h('div', { class: 'link-actions' }, send, cancel));
    form.addEventListener('keydown', (e) => {
      if ((e as KeyboardEvent).key === 'Escape') {
        e.stopPropagation();
        back();
      }
    });
    form.addEventListener('submit', (e) => {
      e.preventDefault();
      const text = (reason as HTMLInputElement).value;
      const msg = linkRejectProblem(text);
      err.textContent = msg;
      if (msg) return void reason.focus();
      void write(linkRejectRequest(feature, l.q, text), err, send, `Rejected: ${what}.`).then((ok) => {
        if (!ok || rejecting !== l.q) return;
        rejecting = null;
        focusLinks();
      });
    });
    return form;
  }

  /** The analysis queue: what agents proposed for this feature's artifacts and work, and the ask for an agent. */
  function linksSection(p: DocsPage): HTMLElement {
    const rows = linkQueue(p);
    const open = rows.filter((l) => l.state.state === 'open').length;
    const ask = analysisControl({ signedIn, checking, page: p });
    const err = h('p', { class: 'field-error', role: 'alert' });
    const asking = mini('Ask an agent to map the artifacts', 'Ask an agent to map the artifacts', ask.enabled, ask.reason, (b, e) => void write(analysisRequest(feature), e, b, 'An agent is asked to map the artifacts.'), 'analysis-request');
    return h('section', { class: 'docs-links', 'aria-labelledby': 'docs-links-title' },
      h('h3', { id: 'docs-links-title', tabindex: '-1', 'data-focus': 'links-title' }, 'Proposed links', ' ', h('span', { class: 'muted small' }, `(${open} open)`)),
      h('p', { class: 'muted small' }, p.analysis ? `An agent maps the artifacts on ${p.analysis}. What it proposes links nothing until someone accepts it.` : 'An agent proposes how artifacts and items relate. Nothing is linked until someone accepts it.'),
      p.analysis ? null : h('div', { class: 'link-actions' }, asking, err),
      rows.length ? h('ul', { class: 'plain-list' }, ...rows.map((l) => linkRow(p, l))) : h('p', { class: 'muted' }, 'No proposals yet.'));
  }

  function draw(): void {
    const p = page;
    // The editor owns the tab while it is open; a refresh only tells it what the person may now do.
    intro.hidden = body.hidden = editor.isOpen();
    if (editor.isOpen()) {
      status.textContent = '';
      return editor.sync(context());
    }
    if (!signedIn) {
      status.textContent = '';
      return fill(body, h('p', { class: 'muted' }, 'Sign in to the tracker to see this feature’s artifacts. Sign in to act.'),
        h('button', { type: 'button', class: 'button small', 'data-focus': 'sign-in', onclick: () => on.signIn() }, 'Sign in'));
    }
    if (!p) {
      status.textContent = checking ? 'Reading the artifacts.' : '';
      return fill(body, problem ? h('p', { class: 'field-error', role: 'alert' }, problem) : null);
    }
    const c = docControls({ signedIn, checking, page: p });
    status.textContent = `${plural(p.docs.length, 'artifact')}, ${plural(p.rels.length + p.derivedRels.length, 'relation')}.`;
    // Said once, the first time the list is drawn after GitHub sent the browser back.
    if (saved.message && !savedSaid) {
      savedSaid = true;
      on.say(saved.message);
    }
    const groups = groupDocs(p.docs);
    const sections: (HTMLElement | null)[] = [];
    sections.push(groups.length
      ? h('div', { class: 'docs-groups' }, ...groups.map((g) => h('section', { class: 'doc-group', 'aria-label': KIND_LABEL[g.kind] }, h('h3', {}, KIND_LABEL[g.kind], ' ', h('span', { class: 'muted small' }, `(${g.docs.length})`)), h('ul', { class: 'plain-list' }, ...g.docs.map((d) => docRow(p, d, true))))))
      : h('p', { class: 'muted' }, 'No artifacts are linked yet. Link a spec, a design, an API or a data model below.'));
    const unlinked = p.unlinkedRefs.length
      ? h('section', { class: 'docs-unlinked', 'aria-label': 'References to files that are not linked' }, h('h3', {}, 'Mentioned but not linked'),
        h('p', { class: 'muted small' }, 'These files are named inside a linked artifact. Link one to see how it relates.'),
        h('ul', { class: 'plain-list' }, ...p.unlinkedRefs.map((u) => h('li', {}, h('code', {}, u.path), ' ', h('span', { class: 'muted small' }, `in ${docName(p, u.doc)}`)))))
      : null;
    sections.push(unlinked);
    paintFlows(true);
    sections.push(flowsBox);
    sections.push(linksSection(p));
    const relRows = [
      ...p.rels.map((r) => h('li', { class: 'rel-row' }, relText(p, r), ' ', h('span', { class: 'muted small' }, 'by hand'), ' ',
        mini('Remove', `Remove: ${relText(p, r)}`, c.wire.enabled, c.wire.reason, (b, err) => void write(relRemoveRequest(feature, r.l), err, b, 'Relation removed.'), `rel:${r.l}`))),
      ...p.derivedRels.map((r) => h('li', { class: 'rel-row' }, relText(p, r), ' ', h('span', { class: 'muted small' }, 'read from the file'))),
    ];
    sections.push(h('section', { class: 'docs-rels', 'aria-label': 'Relations' }, h('h3', {}, 'How artifacts relate'), relRows.length ? h('ul', { class: 'plain-list' }, ...relRows) : h('p', { class: 'muted' }, 'No relations yet. Ingest adds the ones it can read from the files.')));
    const itemRows = p.itemLinks.map((l) => h('li', { class: 'item-link-row' }, h('code', {}, l.item), ' ', ROLE_LABEL[l.role], ' ', h('code', {}, docName(p, l.a)), l.section ? [' in ', h('em', {}, l.section)] : null, ' ',
      mini('Remove', `Remove: ${l.item} ${ROLE_LABEL[l.role]} ${docName(p, l.a)}`, c.wire.enabled, c.wire.reason, (b, err) => void write(itemDocRemoveRequest(feature, l.item, l.a), err, b, 'Item unlinked.'), `itemdoc:${l.item}:${l.a}`)));
    sections.push(h('section', { class: 'docs-items', 'aria-label': 'Items and artifacts' }, h('h3', {}, 'Items and the artifacts they touch'),
      itemRows.length ? h('ul', { class: 'plain-list' }, ...itemRows) : h('p', { class: 'muted' }, 'No item is linked to an artifact yet.'),
      p.overlaps.length ? h('ul', { class: 'plain-list docs-overlaps' }, ...p.overlaps.map((o) => h('li', { class: 'small' }, `${o.a} and ${o.b} both change ${docName(p, o.doc)}.`))) : null));
    const edgeRows = p.edges.map((e) => h('li', { class: 'edge-row', 'data-kind': e.kind }, h('code', {}, e.item), ' waits for ', h('code', {}, e.on), ' ',
      h('span', { class: 'muted small' }, e.kind === 'hard' ? (e.why ? `by hand: ${e.why}` : 'by hand') : (e.reason ?? 'read from the artifacts')), ' ',
      e.kind === 'hard'
        ? mini('Remove', `Remove: ${e.item} waits for ${e.on}`, c.wire.enabled, c.wire.reason, (b, err) => void write(edgeRequest(feature, 'remove', e.item, e.on), err, b, 'Dependency removed.'), `edge:${e.item}:${e.on}`)
        : mini('Dismiss', `Dismiss: ${e.item} waits for ${e.on}`, c.wire.enabled, c.wire.reason, (b, err) => void write(edgeRequest(feature, 'dismiss', e.item, e.on), err, b, 'Dependency dismissed.'), `edge:${e.item}:${e.on}`)));
    const dismissed = p.dismissed.map((d) => h('li', { class: 'edge-row' }, h('code', {}, d.item), ' no longer waits for ', h('code', {}, d.on), ' ',
      mini('Restore', `Restore: ${d.item} waits for ${d.on}`, c.wire.enabled, c.wire.reason, (b, err) => void write(edgeRequest(feature, 'restore', d.item, d.on), err, b, 'Dependency restored.'), `restore:${d.item}:${d.on}`)));
    sections.push(code.section(p, { signedIn, checking }));
    sections.push(h('section', { class: 'docs-edges', 'aria-label': 'Dependencies' }, h('h3', {}, 'Dependencies'),
      edgeRows.length ? h('ul', { class: 'plain-list' }, ...edgeRows) : h('p', { class: 'muted' }, 'No dependencies yet.'),
      p.notApplied.length ? h('ul', { class: 'plain-list' }, ...p.notApplied.map((n) => h('li', { class: 'small muted' }, `Not applied: ${n.item} waits for ${n.on} (${n.cycle ? 'it would make a loop' : n.reason}).`))) : null,
      dismissed.length ? h('div', {}, h('h4', {}, 'Dismissed'), h('ul', { class: 'plain-list' }, ...dismissed)) : null));
    sections.push(h('div', { class: 'docs-forms' }, linkForm(p), relForm(p), itemForm(p), edgeForm(p)));
    const had = el.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.focus : undefined;
    fill(body, ...sections);
    const links = wantLinks && !el.hidden ? body.querySelector<HTMLElement>('[data-focus="links-title"]') : null;
    const flows = wantFlows && !el.hidden ? body.querySelector<HTMLElement>('[data-focus="flows-title"]') : null;
    if (links) {
      wantLinks = false;
      links.focus();
    } else if (flows) {
      wantFlows = false;
      flows.focus();
    } else if (had) body.querySelector<HTMLElement>(`[data-focus="${CSS.escape(had)}"]`)?.focus({ preventScroll: true });
  }

  /** The palette's "Show proposed links": the keyboard goes to the queue once the tab is drawn. */
  function focusLinks(): void {
    // The editor owns the tab while it is open; its own Back leads to the list.
    if (editor.isOpen()) return on.say('Leave the editor to see the proposed links.');
    wantLinks = true;
    if (page) draw();
  }

  /** The palette's "Show flowcharts": the keyboard goes to the Flowcharts section once the tab is drawn. */
  function focusFlows(): void {
    if (editor.isOpen()) return on.say('Leave the editor to see the flowcharts.');
    wantFlows = true;
    if (page) draw();
  }

  /** Called on every render: shows the tab, and reads when the feature or the sign-in changed. */
  function render(s: ViewState, viewer?: ControlContext): void {
    const open = s.view === 'features' && !!s.feature && s.graph.tab === 'artifacts';
    el.hidden = !open;
    // Out of the tab the editor is not open: the palette, F8 and Link must not reach it. The draft stays in this browser.
    if (!open) return editor.close();
    const who = s.tracker.kind === 'signed-in' ? s.tracker.person : '';
    const f = s.feature!;
    person = who;
    // A new record or a new answer from the tracker repaints the margin: a proposal placed, a decision committed.
    const nextPage = s.featurePage ?? null;
    if (nextPage !== featurePage || JSON.stringify(viewer) !== JSON.stringify(decide)) {
      featurePage = nextPage;
      decide = viewer;
      if (f === feature && editor.isOpen()) editor.sync(context());
      // The overlay is the items' recorded status: a new record repaints it in place, the forms around it untouched.
      if (f === feature && page && !editor.isOpen()) paintFlows();
    }
    // The palette asked for the queue before the tab was shown: draw it now that it is.
    if ((wantLinks || wantFlows) && f === feature && page) draw();
    // An agent proposed, or someone decided, since the tab was read: read it again. A read under way says when it ends.
    if (f === feature && signedIn && !!who && page && !checking && linksStamp(featurePage?.links) !== linksSeen) void refresh();
    if (f === feature && !!who === signedIn && (page || problem || checking)) return;
    // The guard ran before this (main.ts), so a change here only closes the editor. The draft stays in this browser.
    editor.close();
    feature = f;
    signedIn = !!who;
    page = null;
    problem = '';
    rejecting = null;
    if (signedIn) void refresh();
    draw();
  }

  return { el, render, refresh, confirmLeave: editor.confirmLeave, editorOpen: editor.isOpen, editorCommand: (id: CommandId) => editor.run(id), isOpen: editor.dialogOpen, focusLinks, focusFlows, focus: () => el.querySelector<HTMLElement>('input, select, button')?.focus() };
}
