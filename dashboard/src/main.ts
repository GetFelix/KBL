// Connect to felix-gateway, fold work.events with the core crate as WebAssembly,
// and show the items. Settings come from the query string:
// ?gateway=ws://127.0.0.1:8787/ws&room=kbl&token=<ID token>&stream=events
// This file owns the side effects: the gateway loop, the address and the keys.
// The views under ui/ only render the store.
import './ui/fonts.css';
import './ui/tokens.css';
import './ui/app.css';
import init, { Folder, check_source_rules, check_template_rules, source_id_problem } from './wasm/kbl_wasm.js';
import { trackWaiting } from './inbox.ts';
import { blocked, items, mains, parseRecord, questionTextOf, reviewLoad, sources, type Fold, type ItemRow } from './fold.ts';
import { alreadyAnswered, noteRecord, type Answered } from './decisions.ts';
import { overlapNotes } from './overlap.ts';
import { activities, type Activities } from './activity.ts';
import { handoffs } from './handoff.ts';
import { redoPoint, stories } from './story.ts';
import { priceAgeDays, priceRequest, spend, type PriceEntry, type PriceUnit } from './spend.ts';
import { follow, FollowError } from './follow.ts';
import { connect, GatewayError } from './gateway.ts';
import { DEFAULT_GATEWAY, gatewayHost, pickSession } from './gateway-url.ts';
import { commandFor, type CommandId } from './keys.ts';
import { boardEdge, flatten, laneEdge, markedShown, move, moveBoard, moveLanes, shownRows, swimlanes, visible } from './list.ts';
import type { Outcome, Request } from './writes.ts';
import { adviceFor, createStore, fromAddress, toAddress, type Density, type View, type ViewState } from './state.ts';
import { deleteView, parseSaved, renameView, saveView, type SavedView } from './views.ts';
import { featureCalls } from './feature-calls.ts';
import { parseSources, sourceChoices, type SourceChoices } from './feature-forms.ts';
import { featureReader, homeShowsFeatures } from './feature-read.ts';
import { NO_GRAPH } from './feature-graph.ts';
import { helpView } from './ui/help-view.ts';
import { paletteView } from './ui/palette-view.ts';
import { shell } from './ui/shell.ts';
import { cumulativeFlow } from './home.ts';
import { BASELINE_DAYS, metrics } from './metrics.ts';
import { metricsView } from './ui/metrics-view.ts';
import { spendView } from './ui/spend-view.ts';
import { itemHref } from './ui/item-list.ts';
import { backfillView } from './ui/backfill-view.ts';
import { projectTarget } from './admission.ts';
import { poolProject } from './pools.ts';
import { workersView } from './ui/workers-view.ts';
import { stopEach, workers, type WorkerRow } from './workers.ts';
import { pricesView } from './ui/prices-view.ts';
import { sourcesView } from './ui/sources-view.ts';
import { parsePlaces, type Place, type Stalled } from './sources.ts';
import { viewDialog } from './ui/view-dialog.ts';
import { assignDialog, blockDialog, confirmDialog, needsDialog, redoDialog, signInDialog, type ConfirmKind } from './ui/write-dialogs.ts';
import { clearDrafts } from './doc-editor.ts';
import { forgetGateway, forgetPerson, loadGateway, loadPerson, saveGateway, savePerson } from './session.ts';
import { plain } from './plain-text.ts';
import { Tracker } from './tracker.ts';
import { pickTeam, sourcesAccess } from './sources-access.ts';
import { Keeper, loginUrl, offer, takeError, type Offer, type Signed } from './sign-in.ts';
import { assigneePerson, assignTarget, canSetNeeds, needsOf, redoBlock, redoStale, CAN, canUndo, marksAfter, jobsFor, NO_WRITES, undoRequest, type Job, type WriteArgs, type WriteKind, sendThen, unflagReturnsWait } from './writes.ts';

const mac = /Mac|iPhone|iPad/.test(navigator.platform);
const q = new URLSearchParams(location.search);
// The token never stays in the address bar, history or a shared link. This tab keeps the
// session in sessionStorage so a reload does not lose it (see session.ts).
// A new link is a new session: the earlier person sign-in does not carry over to it.
// The tracker sends a failed sign-in back with ?sign_in_error=; it is read once and dropped from the address.
const signInError = takeError(location.search);
if (signInError.message) {
  q.delete('sign_in_error');
  history.replaceState(null, '', `${location.pathname}${signInError.search}${location.hash}`);
}
const pick = pickSession(q, loadGateway());
if (pick.kind === 'session' && pick.fresh) {
  forgetPerson();
  saveGateway({ gateway: pick.gateway, room: pick.room, token: pick.token });
}
const refusal = pick.kind === 'refused' ? pick.reason : null;
const token = pick.kind === 'session' ? pick.token : null;
const roomName = pick.kind === 'session' ? pick.room : null;
const gatewayUrl = pick.kind === 'session' ? pick.gateway : null;
if (q.get('token')) {
  q.delete('token');
  history.replaceState(null, '', `${location.pathname}${q.size ? `?${q}` : ''}${location.hash}`);
}
// Saved views and density are per viewer, so they live in this browser. Storage can
// be missing or throw (private windows, blocked site data); the page works without it.
const VIEWS_KEY = 'kbl.dashboard.views';
const DENSITY_KEY = 'kbl.dashboard.density';
const CHILDREN_KEY = 'kbl.dashboard.children';
// Undefined when storage cannot be read at all, null when the key is not set.
const stored = (key: string): string | null | undefined => {
  try {
    return localStorage.getItem(key);
  } catch {
    return undefined;
  }
};
const store_ = (key: string, value: string) => {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Not remembered past this page; nothing else depends on it.
  }
};
const themeParam = q.get('theme');
const address = fromAddress(location.search);
const initial: ViewState = {
  // Without a view link the page first asks the tracker whether someone is signed in.
  connection: refusal ? { kind: 'stopped', reason: refusal, advice: null } : { kind: 'loading', what: 'history' },
  gateway: roomName && token ? gatewayHost(gatewayUrl) : undefined,
  room: roomName && token ? roomName : undefined,
  synced: false,
  items: [],
  blocked: [],
  overlaps: new Map(),
  stories: new Map(),
  reviewLoad: { load: 0, inReview: 0 },
  ...address,
  selected: address.open,
  graph: address.graph ?? NO_GRAPH,
  density: stored(DENSITY_KEY) === 'compact' ? 'compact' : 'comfortable',
  childCards: stored(CHILDREN_KEY) === 'cards',
  expanded: [],
  saved: parseSaved(stored(VIEWS_KEY) ?? null),
  marked: [],
  writes: NO_WRITES,
  tracker: { kind: 'signed-out' },
  questions: new Map(),
  kind: null,
  waiting: new Map(),
  theme: themeParam === 'light' || themeParam === 'dark' ? themeParam : matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark',
};
const store = createStore(initial);

// The viewer's tracker token lives here only: never in the address, storage or the store.
let tracker: Tracker | null = null;
// Single sign-on through the tracker: what it offers, and the session it keeps (sign-in.ts).
// The session's tokens live in the keeper's memory only; its refresh cookie is HttpOnly.
let ssoOffer: Offer | null = null;
let keeper: Keeper | null = null;
const back = () => `${location.pathname}${location.search}${location.hash}`;
const team = q.get('team');
// The team the Sources view manages, and whether the person may connect sources there; set on sign-in.
let trackerTeam: string | null = null;
let orgAdmin = false;
let batches = 0;
let writeIds = 0;

/** What an action applies to: the marked items, else the selected one. */
const targets = (): string[] => {
  const s = store.get();
  const marked = markedShown(s);
  if (marked.length) return marked.map((i) => i.id);
  // As open and mark: a selection the view no longer shows is not acted on.
  return s.selected && shownRows(s).some((r) => r.id === s.selected) ? [s.selected] : [];
};

/**
 * Sends one write per item, in order, each as its own record. One at a time so a bulk
 * action never takes more of the team's in-flight slots than one person clicking.
 */
async function send(kind: WriteKind, jobs: Job[]) {
  const batch = ++batches;
  const list = jobs.map((j) => ({ id: ++writeIds, batch, kind, item: j.item, question: j.question, status: 'pending' as const, undo: j.undo, noUndo: j.noUndo }));
  for (const w of list) store.dispatch({ type: 'write', write: w });
  for (const [i, j] of jobs.entries()) {
    const w = list[i];
    if (typeof j.req === 'string') {
      store.dispatch({ type: 'write', write: { ...w, status: 'refused', reason: j.req, why: undefined, undo: undefined } });
      continue;
    }
    const t = tracker;
    let req = j.req;
    let o: Awaited<ReturnType<Tracker['write']>> | null = null;
    if (t && req.note) {
      // The redo names the note by its offset, so the note must be on the log first.
      const n = await t.write(req.note);
      if (n.status !== 'ok') o = n;
      else if (n.offset === null) o = { status: 'failed', reason: 'The note was written but the tracker did not say where, so the redo was not sent.' };
      else req = { path: req.path, body: { ...req.body, note: n.offset } };
    }
    o ??= t ? await sendThen((r) => t.write(r), req) : { status: 'failed' as const, reason: 'Not signed in to the tracker.' };
    if (o.status === 'ok') store.dispatch({ type: 'write', write: { ...w, status: 'ok' } });
    else {
      store.dispatch({ type: 'write', write: { ...w, status: o.status, reason: o.reason, why: o.status === 'refused' ? o.why : undefined, undo: undefined } });
      if (o.status === 'refused' && o.signedOut && t === tracker) {
        tracker = null;
        forgetPerson();
        store.dispatch({ type: 'tracker', tracker: { kind: 'refused', reason: o.reason } });
      }
    }
  }
}

/**
 * Asks the tracker why each agent gets no work, for Home's chain. Only while Home shows: the
 * answer is a snapshot of the tracker's memory and costs a lock on it. A refusal or an older
 * tracker leaves null, which the chain names as a missing signal.
 */
async function refreshEligibility() {
  const t = tracker;
  if (!t || store.get().view !== 'home') return;
  const r = await t.eligibility();
  if (tracker !== t) return;
  store.dispatch({ type: 'eligibility', eligibility: 'agents' in r ? r : null });
}

const write = (ids: string[], args: WriteArgs) => {
  const s = store.get();
  if (args.kind === 'redo') {
    // The dialog may have been open while the item changed. Refuse here, before the note is written.
    const why = redoStale(s.items.find((i) => i.id === ids[0]), s.stories.get(ids[0]), args);
    if (why) return void send('redo', [{ item: ids[0], req: why }]);
  }
  if (args.kind === 'answer') {
    // Another tab or person answered first: show what they recorded rather than send a second answer.
    const recorded = alreadyAnswered(s.answered ?? new Map(), ids[0], args.question);
    if (recorded) return void send('answer', [{ item: ids[0], question: args.question, req: `${recorded}. Nothing was sent.` }]);
  }
  // Checked against the log as it is now: a confirm dialog may have been open while someone else acted.
  const jobs = jobsFor(ids, args, s.items, s.writes);
  if (!jobs.length) return;
  // Marks are done with once their action is sent, as in GitHub.
  // Marks on items the action did not apply to stay, so the rest of the selection is still there to act on.
  const rest = marksAfter(s.marked, ids);
  if (rest.length !== s.marked.length) store.dispatch({ type: 'marks', ids: rest });
  void send(args.kind, jobs);
};

const undoLast = () => {
  const s = store.get();
  const batch = s.writes.list.filter((w) => w.batch === s.writes.last);
  if (!canUndo(batch, s.items)) return;
  const done = batch.filter((w) => w.status === 'ok' && w.undo);
  void send('undo', done.map((w) => ({ item: w.item, req: undoRequest(w.undo!, s.items) })));
};

const signIn = async (personToken: string): Promise<string | null> => {
  const before = store.get().tracker;
  store.dispatch({ type: 'tracker', tracker: { kind: 'checking' } });
  const t = new Tracker((url, init) => fetch(url, init), personToken, team);
  const me = await t.me();
  if ('person' in me) {
    const reason =
      !team && me.teams.length > 1
        ? `You are in ${me.teams.length} teams; open the page with ?team= naming one (${me.teams.join(', ')}).`
        : team && !me.teams.includes(team)
          ? `You are not in the team ${team}; open the page with ?team= naming one of yours (${me.teams.join(', ')}).`
          : null;
    if (reason) {
      store.dispatch({ type: 'tracker', tracker: tracker && before.kind === 'signed-in' ? before : { kind: 'refused', reason } });
      return reason;
    }
    tracker = t;
    trackerTeam = pickTeam(team, me.teams);
    void refreshEligibility();
    orgAdmin = me.orgAdmin;
    savePerson(personToken);
    store.dispatch({ type: 'tracker', tracker: { kind: 'signed-in', person: me.person, reviewLimit: me.limits[team ?? me.teams[0] ?? ''] ?? 0 } });
    return null;
  }
  const reason = me.status === 'refused' ? `${me.reason} (${me.why})` : me.status === 'failed' ? me.reason : 'The tracker answered without a person.';
  // A refused token is not kept for the next reload; a bad second token leaves a working sign-in as it was.
  if (me.status === 'refused') forgetPerson();
  store.dispatch({ type: 'tracker', tracker: tracker && before.kind === 'signed-in' ? before : { kind: 'refused', reason } });
  return reason;
};

/** Signs in to the tracker with the single sign-on session: the same team checks as a pasted token. */
const signInSso = async (s: Signed) => {
  const t = new Tracker((url, init) => fetch(url, init), () => keeper?.current?.accessToken ?? null, team);
  const me = await t.me();
  if (!('person' in me)) {
    const reason = me.status === 'refused' ? `${me.reason} (${me.why})` : me.status === 'failed' ? me.reason : 'The tracker answered without a person.';
    return store.dispatch({ type: 'tracker', tracker: { kind: 'refused', reason } });
  }
  const reason =
    !team && me.teams.length > 1
      ? `You are in ${me.teams.length} teams; open the page with ?team= naming one (${me.teams.join(', ')}).`
      : team && !me.teams.includes(team)
        ? `You are not in the team ${team}; open the page with ?team= naming one of yours (${me.teams.join(', ')}).`
        : null;
  if (reason) return store.dispatch({ type: 'tracker', tracker: { kind: 'refused', reason } });
  tracker = t;
  trackerTeam = pickTeam(team, me.teams);
  orgAdmin = me.orgAdmin;
  void refreshEligibility();
  forgetPerson();
  store.dispatch({ type: 'tracker', tracker: { kind: 'signed-in', person: me.person, reviewLimit: me.limits[team ?? me.teams[0] ?? ''] ?? 0, email: s.email } });
};

// Drops the token from memory and from this tab's storage. A write still in flight finishes; the next one is not sent.
// A single sign-on session also ends at the tracker; the page then reloads to the sign-in screen,
// which drops the gateway connection made with it.
const signOut = () => ui.features.confirmLeave(doSignOut);
const doSignOut = () => {
  // Only an explicit sign-out drops drafts; a 401 or an expired session keeps them for the same person.
  // Drafts are kept across tabs in localStorage; one an older build kept in the tab goes too.
  clearDrafts(localStorage);
  clearDrafts(sessionStorage);
  tracker = null;
  trackerTeam = null;
  orgAdmin = false;
  forgetPerson();
  store.dispatch({ type: 'tracker', tracker: { kind: 'signed-out' } });
  if (keeper?.current) void keeper.signOut().finally(() => location.reload());
};

const confirmKind = (kind: ConfirmKind, ids: string[]) => {
  const s = store.get();
  if (s.tracker.kind !== 'signed-in') return signInBox.open();
  const list = s.items.filter((i) => ids.includes(i.id) && CAN[kind](i));
  if (list.length) confirm.open(kind, list);
};

// Unflagging an item an agent released as a wait hands it to the next agent, so that one asks first.
const flagItems = (ids: string[], flagged: boolean) => {
  const s = store.get();
  const now = Date.now();
  if (!flagged && s.items.some((i) => ids.includes(i.id) && CAN.unflag(i) && unflagReturnsWait(i, now))) return confirmKind('unflag', ids);
  write(ids, { kind: flagged ? 'flag' : 'unflag' });
};

const blockItem = (id: string) => {
  const s = store.get();
  if (s.tracker.kind !== 'signed-in') return signInBox.open();
  const item = s.items.find((i) => i.id === id);
  if (item && CAN.block(item)) blockBox.open(item);
};

const assignItem = (id: string) => {
  const s = store.get();
  const item = assignTarget(s.items, id, s.tracker.kind === 'signed-in');
  if (item === 'sign-in') return signInBox.open();
  if (!item || s.tracker.kind !== 'signed-in') return;
  const names = [...new Set(s.items.flatMap((i) => assigneePerson(i) ?? []))].sort();
  // The picker opens at once; the agents fill in when the tracker answers.
  const agents = tracker ? tracker.agents().then((a) => (Array.isArray(a) ? a : [])) : Promise.resolve([]);
  assignBox.open(item, s.tracker.person, names, agents);
};

const needsItem = (id: string) => {
  const s = store.get();
  if (s.tracker.kind !== 'signed-in') return signInBox.open();
  const item = s.items.find((i) => i.id === id);
  if (!item || !canSetNeeds(item)) return;
  needsBox.open(item, [...new Set(s.items.flatMap(needsOf))].sort());
};

/**
 * Opens the redo dialog for `id`. `pick` is a decision the person chose; without one it is the
 * last decision of the newest attempt. The dialog states why a redo is not possible rather than
 * the command doing nothing.
 */
const redoItem = (id: string, pick?: number) => {
  const s = store.get();
  if (s.tracker.kind !== 'signed-in') return signInBox.open();
  const item = s.items.find((i) => i.id === id);
  if (!item) return;
  const story = s.stories.get(id);
  const d = redoPoint(story, pick);
  if (typeof d === 'string') return redoBox.open(item, null, d);
  redoBox.open(item, d, redoBlock(item, story, d.attempt));
};

/** The decision the keyboard is on in the story, if any. */
const focusedDecision = (): number | undefined => {
  const at = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>('.story-decision')?.dataset.at;
  return at === undefined ? undefined : Number(at);
};

const openItem = (id: string) => {
  store.dispatch({ type: 'open', id });
  ui.panel.focus();
};
const closeItem = () => {
  const before = store.get();
  store.dispatch({ type: 'open', id: null });
  // The open item may have no visible row (filtered out, or not in the log): keep the focus somewhere real.
  const rows = shownRows(before);
  if (before.open && rows.some((r) => r.id === before.open)) return ui.list.focusSelected();
  // A nested child has no row; the selection is already on its visible root.
  if (before.selected && rows.some((r) => r.id === before.selected)) return ui.list.focusSelected();
  const first = rows[0]?.id;
  if (first) {
    store.dispatch({ type: 'select', id: first });
    ui.list.focusSelected();
  } else ui.search.focus();
};

/** A feature write or read through the viewer's token. A refused token signs out, as for any write; a role refusal does not. */
const featureCall = featureCalls(() => tracker, (reason) => {
  tracker = null;
  forgetPerson();
  store.dispatch({ type: 'tracker', tracker: { kind: 'refused', reason } });
});
const featureSend = featureCall.send;
const featureRead = featureCall.read;

/** The team's connected sources, a page at a time, for the New feature form; or why they could not be read. */
const featureSources = async (): Promise<SourceChoices | string> => {
  const t = tracker;
  if (!t || !trackerTeam) return 'Not signed in to the tracker.';
  const rows: { source: string; vendor: string }[] = [];
  let after: string | null = null;
  for (let page = 0; page < 10; page++) {
    const r = await t.teamCall('GET', trackerTeam, `sources?limit=100${after ? `&after=${encodeURIComponent(after)}` : ''}`);
    if (r.outcome.status !== 'ok') return plain(r.outcome.reason);
    const got = parseSources(r.body);
    if (!got) return 'The tracker answered with sources this page does not read.';
    rows.push(...got.rows);
    if (!got.next) break;
    after = got.next;
  }
  return sourceChoices(rows);
};

const openFeature = (id: string | null) =>
  ui.features.confirmLeave(() => {
    store.dispatch({ type: 'feature', id });
    ui.features.focus();
  });

const showView = (view: View) =>
  ui.features.confirmLeave(() => {
    store.dispatch({ type: 'view', view });
    ui.main.focus();
  });

// The palette lists the features, so it reads them first: they are not kept current while nothing shows them.
const openPalette = (query?: string) => {
  readFeatures?.(true);
  palette.open(query);
};

const run = (id: CommandId): void => {
  const s = store.get();
  switch (id) {
    case 'palette':
      return openPalette();
    case 'help':
      return help.open();
    case 'spend':
      return showSpend();
    case 'workers':
      return showWorkers();
    case 'metrics':
      return metricsBox.open();
    case 'prices':
      return showPrices();
    case 'sources':
      return void sourcesBox.open();
    case 'search':
      ui.search.focus();
      return ui.search.select();
    case 'next':
    case 'previous':
    case 'left':
    case 'right':
    case 'first':
    case 'last': {
      // On the Features view the same keys walk its own rows and thread.
      if (s.view === 'features') return ui.features.move(id === 'previous' || id === 'first' ? -1 : 1);
      const groups = visible(s);
      const rows = flatten(groups);
      const board = s.layout === 'board';
      const lanes = board ? swimlanes(s) : null;
      if (!board && (id === 'left' || id === 'right')) return;
      const dir = ({ next: 'down', previous: 'up', left: 'left', right: 'right' } as const)[id as 'next'];
      const target =
        id === 'first' || id === 'last'
          ? lanes
            ? laneEdge(lanes, s.selected, id)
            : board
            ? boardEdge(groups, s.selected, id)
            : ((id === 'first' ? rows[0] : rows.at(-1))?.id ?? null)
          : lanes
            ? moveLanes(lanes, s.selected, dir)
            : board
              ? moveBoard(groups, s.selected, dir)
              : move(rows, s.selected, id === 'next' ? 1 : -1);
      store.dispatch({ type: 'select', id: target });
      return ui.list.focusSelected();
    }
    case 'open':
      if (s.selected && shownRows(s).some((r) => r.id === s.selected)) openItem(s.selected);
      return;
    case 'close':
      if (ui.menuOpen()) return ui.closeMenu();
      if (document.activeElement === ui.search) ui.search.blur();
      if (s.open) closeItem();
      else if (s.view === 'features' && s.feature) openFeature(null);
      else if (s.query) store.dispatch({ type: 'query', query: '' });
      else if (s.marked.length) store.dispatch({ type: 'marks', ids: [] });
      return;
    case 'theme':
      return store.dispatch({ type: 'theme', theme: s.theme === 'dark' ? 'light' : 'dark' });
    case 'layout': {
      // On a feature's graph the same key switches the graph and its list form.
      if (s.view === 'features' && s.feature && s.graph.tab === 'graph') return void ui.features.toggleGraphMode();
      // Keep the keyboard where it was: on the selected item in the new layout.
      const onItem = ui.list.el.contains(document.activeElement);
      store.dispatch({ type: 'layout', layout: s.layout === 'board' ? 'list' : 'board' });
      if (onItem) ui.list.focusSelected();
      return;
    }
    case 'filter': {
      const first = s.view === 'home' ? null : ui.filters.first();
      // Nothing recorded a facet yet: the palette says so rather than the key doing nothing.
      return first ? first.focus() : openPalette('filter');
    }
    case 'clearFilters':
      if (s.view === 'features' && s.feature && s.graph.tab === 'graph') return store.dispatch({ type: 'graph', graph: { status: undefined, blocked: undefined, critical: undefined } });
      return store.dispatch({ type: 'clearFilters' });
    case 'featureGraph':
      if (s.view === 'features' && s.feature) store.dispatch({ type: 'graph', graph: { tab: s.graph.tab === 'graph' ? 'overview' : 'graph' } });
      return;
    case 'linkProposals':
      // The queue is on the Artifacts tab; the keyboard lands on it once the tab is drawn.
      if (s.view === 'features' && s.feature) {
        if (s.graph.tab !== 'artifacts') store.dispatch({ type: 'graph', graph: { tab: 'artifacts' } });
        ui.features.focusLinks();
      }
      return;
    case 'flowcharts':
      // The flowcharts are on the Artifacts tab; the keyboard lands on them once the tab is drawn.
      if (s.view === 'features' && s.feature) {
        if (s.graph.tab !== 'artifacts') store.dispatch({ type: 'graph', graph: { tab: 'artifacts' } });
        ui.features.focusFlows();
      }
      return;
    case 'groupBy':
      return ui.filters.focusGroup();
    case 'collapseGroups':
    case 'expandGroups':
      return store.dispatch({ type: 'collapseAll', collapsed: id === 'collapseGroups' });
    case 'saveView':
      return views.open(null, ui.suggestName(s));
    case 'density': {
      const density: Density = s.density === 'compact' ? 'comfortable' : 'compact';
      store_(DENSITY_KEY, density);
      return store.dispatch({ type: 'density', density });
    }
    case 'children':
      // On a feature page the same key writes to its thread.
      if (s.view === 'features' && s.feature) return void ui.features.trigger('comment');
      store_(CHILDREN_KEY, s.childCards ? 'nested' : 'cards');
      return store.dispatch({ type: 'childCards', on: !s.childCards });
    case 'view-home':
      return showView('home');
    case 'view-features':
      return showView('features');
    case 'goFeature':
      return openPalette('Go to feature');
    case 'commitDecision':
    case 'publishSpec':
    case 'proposeDecision':
      if (s.view === 'features' && s.feature) ui.features.trigger(id === 'commitDecision' ? 'commit' : id === 'publishSpec' ? 'publish' : 'propose');
      return;
    case 'view-all':
    case 'view-inbox':
    case 'view-blocked':
      return showView(id === 'view-all' ? 'all' : id === 'view-inbox' ? 'inbox' : 'blocked');
    case 'mark':
      if (s.selected && shownRows(s).some((r) => r.id === s.selected)) store.dispatch({ type: 'mark', id: s.selected });
      return;
    case 'markAll':
      return store.dispatch({ type: 'marks', ids: shownRows(s).map((r) => r.id) });
    case 'clearMarks':
      return store.dispatch({ type: 'marks', ids: [] });
    case 'accept':
      return confirmKind('accept', targets());
    case 'closeItems':
      return confirmKind('close', targets());
    case 'flag':
    case 'unflag': {
      if (s.tracker.kind !== 'signed-in') return signInBox.open();
      const picked = targets();
      const ids = s.items.filter((i) => picked.includes(i.id) && CAN[id](i)).map((i) => i.id);
      return ids.length ? flagItems(ids, id === 'flag') : undefined;
    }
    case 'assign': {
      const ids = targets();
      return ids.length === 1 ? assignItem(ids[0]) : undefined;
    }
    case 'needs': {
      const ids = targets();
      return ids.length === 1 ? needsItem(ids[0]) : undefined;
    }
    case 'redo': {
      // A focused decision belongs to the open item, whatever is marked.
      const pick = focusedDecision();
      const ids = pick !== undefined && s.selected ? [s.selected] : targets();
      return ids.length === 1 ? redoItem(ids[0], pick) : undefined;
    }
    case 'undo':
      return undoLast();
    case 'signIn':
      return signInBox.open();
    case 'docSave':
    case 'docMode':
    case 'docProblem':
    case 'docProblems':
    case 'docDiscard':
    case 'docLink':
    case 'docLeave':
      ui.features.editorCommand(id);
      return;
  }
};

const ui = shell(
  document.getElementById('app')!,
  {
    open: openItem,
    select: (id) => {
      if (store.get().selected !== id) store.dispatch({ type: 'select', id });
    },
    closeItem,
    clearSearch: () => {
      store.dispatch({ type: 'query', query: '' });
      ui.search.focus();
    },
    clearFilters: () => {
      store.dispatch({ type: 'clearFilters' });
      ui.search.focus();
    },
    layout: (layout) => store.dispatch({ type: 'layout', layout }),
    children: () => run('children'),
    toggle: (id) => store.dispatch({ type: 'expand', id }),
    filter: (facet, value) => store.dispatch({ type: 'filter', facet, value }),
    group: (group) => store.dispatch({ type: 'group', group }),
    toggleGroup: (key) => store.dispatch({ type: 'collapse', key }),
    saveView: () => run('saveView'),
    openView: (search) => store.dispatch({ type: 'openView', search }),
    editView: (name) => views.open(name),
    query: (text) => store.dispatch({ type: 'query', query: text }),
    palette: () => run('palette'),
    help: () => run('help'),
    spend: () => run('spend'),
    workers: () => run('workers'),
    queueTriage: () => void backfillBox.open(),
    metrics: () => run('metrics'),
    sources: () => run('sources'),
    mark: (id) => store.dispatch({ type: 'mark', id }),
    signIn: () => signInBox.open(),
    signOut,
    features: { openFeature, openItem, setGraph: (graph) => store.dispatch({ type: 'graph', graph }), signIn: () => signInBox.open(), send: featureSend, readTracker: featureRead, mine: featureCall.mine, createRight: featureCall.createRight, sources: featureSources, previewPublish: (...a) => previewPublish?.(...a) ?? null, flowPreview: (...a) => flowPreview?.(...a) ?? null },
    confirm: confirmKind,
    setTier: (ids, tier) => write(ids, { kind: 'tier', tier }),
    acceptNow: (ids, tier) => write(ids, { kind: 'accept', tier }),
    advice: (item, proposal, depends_on, split) => write([item], { kind: 'advice', depends_on, split, proposal }),
    kind: (kind) => store.dispatch({ type: 'kind', kind }),
    project: (project) => store.dispatch({ type: 'project', project }),
    flag: flagItems,
    block: blockItem,
    liftBlock: (item) => write([item], { kind: 'lift_block' }),
    unadmit: (item) => write([item], { kind: 'unadmit' }),
    take: (item) => write([item], { kind: 'take' }),
    assign: assignItem,
    needs: needsItem,
    redo: (item, _attempt, at) => redoItem(item, at),
    steer: (item, attempt, text) => write([item], { kind: 'steer', attempt, text }),
    stop: (names) => stopWorkers(names),
    rate: (item, attempt, accurate) => write([item], { kind: 'rate', attempt, accurate }),
    answer: (item, question, text, chosen) => write([item], { kind: 'answer', question, text, chosen }),
    undo: undoLast,
    dismiss: () => {
      ui.writes.dismiss(store.get().writes.last);
      paint(store.get());
    },
    clearMarks: () => {
      store.dispatch({ type: 'marks', ids: [] });
      ui.main.focus();
    },
  },
  mac,
);
const palette = paletteView(
  store.get,
  { run, openItem, filter: (facet, value) => store.dispatch({ type: 'filter', facet, value }), group: (group) => store.dispatch({ type: 'group', group }), openView: (search) => store.dispatch({ type: 'openView', search }), openFeature },
  mac,
  () => ui.features.editorOpen(),
);
const help = helpView(mac);
// Set once the fold exists; Spend does nothing before then.
let readSpend: (() => ReturnType<typeof spend>) | null = null;
let readMetrics: ((days: number) => ReturnType<typeof metrics>) | null = null;
const setPrice = async (model: string, unit: PriceUnit, dollarsText: string, from = '', replaced: PriceEntry | null = null): Promise<string | null> => {
  const req = priceRequest(model, unit, dollarsText, from, Date.now(), replaced);
  if (typeof req === 'string') return req;
  const o = tracker ? await tracker.write(req) : ({ status: 'failed', reason: 'Not signed in to the tracker.' } as const);
  if (o.status === 'refused' && o.why === 'price_changed') return 'Price changed, review and retry.';
  return o.status === 'ok' ? null : o.reason;
};
const spendBox = spendView({
  open: openItem,
  canSetPrice: () => tracker !== null,
  setPrice,
  openPrices: () => showPrices(),
  now: () => Date.now(),
  priceAgeDays: priceAgeDays(q.get('price_age_days')),
});
const stopWorkers = (names: string[]): Promise<string | null> =>
  stopEach(async (req) => {
    const o = tracker ? await tracker.write(req) : ({ status: 'failed', reason: 'Not signed in to the tracker.' } as const);
    if (o.status === 'refused' && o.signedOut) {
      tracker = null;
      store.dispatch({ type: 'tracker', tracker: { kind: 'refused', reason: o.reason } });
    }
    return o;
  }, names);
// Queue triage for the shown project's imported issues that wait with no agent work (#596).
const backfillBox = backfillView({
  preview: async () => {
    const t = tracker;
    const project = projectTarget(store.get().project);
    if (!t) return 'Not signed in to the tracker.';
    if (!project) return 'Choose a project first: triage is queued for one project at a time.';
    const r = await t.admissionPreview(project);
    if ('waiting' in r) return r;
    return r.status === 'refused' && r.why === '404' ? 'This tracker is older than the page; upgrade it to queue triage from here.' : r.status === 'ok' ? 'The tracker answered without a list.' : r.reason;
  },
  queue: async (items) => {
    const t = tracker;
    const project = projectTarget(store.get().project);
    if (!t || !project) return 'Not signed in to the tracker.';
    const r = await t.admissionBackfill(project, items);
    if ('created' in r) return r;
    return r.status === 'ok' ? 'The tracker answered without a result.' : r.reason;
  },
  href: (id) => itemHref(id, store.get()),
  open: (id) => openItem(id),
});
// Rows and items come from the same fold, so a hold's title is never older than the hold.
let readWorkers: (() => { rows: WorkerRow[]; items: ItemRow[] }) | null = null;
const workersBox = workersView({
  open: openItem,
  canStop: () => tracker !== null,
  stop: stopWorkers,
  signIn: () => signInBox.open(),
  now: () => Date.now(),
  pools: async () => {
    const t = tracker;
    if (!t) return 'Not signed in to the tracker.';
    const r = await t.pools();
    if (Array.isArray(r)) return r;
    if (r.status === 'refused' && r.why === '404') return 'this tracker is older than the page; upgrade it to start agents from here.';
    return r.status === 'ok' ? 'the tracker answered without a list.' : r.reason;
  },
  requestPool: async (request, supervisor, count) => {
    const t = tracker;
    if (!t) return { why: 'signed_out', reason: 'Not signed in to the tracker.' };
    const project = poolProject(store.get().project);
    const o = await t.write({ path: '/v1/work/pools/request', body: { request, supervisor, count, ...(project ? { project } : {}) } });
    if (o.status === 'ok') return null;
    if (o.status === 'refused' && o.signedOut) {
      tracker = null;
      store.dispatch({ type: 'tracker', tracker: { kind: 'refused', reason: o.reason } });
    }
    return o.status === 'refused' ? { why: o.why, reason: o.reason } : { why: 'failed', reason: o.reason };
  },
});
// Workers of a log still being read would be a partial list, so the dialog waits for live and fills in then.
const showWorkers = () => {
  const s = store.get();
  const read = s.connection.kind === 'live' && readWorkers ? readWorkers() : null;
  workersBox.open(read?.rows ?? null, read?.items ?? s.items, s);
};
const metricsBox = metricsView({
  report: (days) => (store.get().connection.kind === 'live' && readMetrics ? readMetrics(days) : null),
  signedIn: () => tracker !== null,
  load: async (days) => {
    const t = tracker;
    const r = t ? await t.summaryTrust(days) : null;
    if (r === null) return 'Not signed in to the tracker.';
    if ('status' in r) return r.status === 'ok' ? 'The tracker answered without numbers.' : r.reason;
    return r;
  },
  signIn: () => signInBox.open(),
});
let readHealth: (() => { places: Place[]; stalled: Stalled[] }) | null = null;
// Set once the fold exists: the publish dialog's split preview runs the tracker's publish on a copy of it.
let previewPublish: ((feature: string, by: string, commit: string, covers: number[], resplit: boolean) => string) | null = null;
/** The editor's flow preview on the page's fold: the text's read and its steps at the items' recorded status. */
let flowPreview: ((feature: string, a: number, text: string) => string) | null = null;
const sourcesBox = sourcesView({
  call: (method, path, body) => {
    const t = tracker;
    if (!t || !trackerTeam) return null;
    return t.teamCall(method, trackerTeam, path, body).then((r) => {
      if (r.outcome.status === 'refused' && r.outcome.signedOut && tracker === t) {
        tracker = null;
        store.dispatch({ type: 'tracker', tracker: { kind: 'refused', reason: r.outcome.reason } });
      }
      return r;
    });
  },
  access: () => sourcesAccess(store.get().tracker, tracker !== null, trackerTeam),
  orgAdmin: () => orgAdmin,
  signIn: () => signInBox.open(),
  // Status from a log still being read would undercount, so it shows once live.
  health: () => (store.get().connection.kind === 'live' && readHealth ? readHealth() : null),
  core: async () => {
    await init();
    return { checkSource: check_source_rules, checkTemplate: check_template_rules, sourceProblem: source_id_problem };
  },
  openSpend: () => run('spend'),
  now: () => Date.now(),
});
const pricesBox = pricesView({ canSetPrice: () => tracker !== null, setPrice, now: () => Date.now() });
// Spend of a log still being read would be a partial total, so the dialog waits for live and fills in then.
const showPrices = () => {
  const s = store.get();
  pricesBox.open(s.connection.kind === 'live' && readSpend ? readSpend() : null);
};
const showSpend = () => {
  const s = store.get();
  spendBox.open(s.connection.kind === 'live' && readSpend ? readSpend() : null, s.items, s);
};
// Another tab may have changed the views since this one read them: every write starts
// from what storage holds now, and a change made elsewhere shows up here as it lands.
const currentSaved = (): SavedView[] => {
  const raw = stored(VIEWS_KEY);
  return raw === undefined ? store.get().saved : parseSaved(raw);
};
const setSaved = (saved: SavedView[]) => {
  store_(VIEWS_KEY, JSON.stringify(saved));
  store.dispatch({ type: 'saved', saved });
};
addEventListener('storage', (e) => {
  if (e.key === VIEWS_KEY || e.key === null) store.dispatch({ type: 'saved', saved: currentSaved() });
});
const views = viewDialog({
  submit(name, editing) {
    const saved = currentSaved();
    const next = editing === null ? saveView(saved, name, store.get()) : renameView(saved, editing, name);
    if (typeof next === 'string') return next;
    setSaved(next);
    return null;
  },
  // A renamed view keeps the keyboard on its Edit button; a new one leaves it where Save was opened.
  saved: (name, editing) => {
    if (editing !== null) ui.focusSaved(name, true);
  },
  remove: (name) => {
    const saved = currentSaved();
    const at = saved.findIndex((v) => v.name === name);
    const next = deleteView(saved, name);
    setSaved(next);
    ui.focusSaved(next[at]?.name ?? null, false);
  },
});
const confirm = confirmDialog(write);
const blockBox = blockDialog(write);
const assignBox = assignDialog(write);
const needsBox = needsDialog(write);
const redoBox = redoDialog(write);
const signInBox = signInDialog(signIn, () =>
  ssoOffer && ssoOffer.providers.length ? { providers: ssoOffer.providers.map((p) => ({ label: p.label, href: loginUrl(p.name, back()) })), paste: ssoOffer.allowTokenPaste } : null,
);
document.body.append(palette.el, help.el, spendBox.el, workersBox.el, backfillBox.el, metricsBox.el, pricesBox.el, sourcesBox.el, ...sourcesBox.extra, views.el, confirm.el, blockBox.el, assignBox.el, needsBox.el, redoBox.el, signInBox.el);

// Browsers rate-limit replaceState, and typing a search would hit the limit: write the
// address at most every 250 ms, always ending on the latest state.
const ADDRESS_MS = 250;
let addressAt = 0;
let addressTimer: ReturnType<typeof setTimeout> | undefined;
const writeAddress = () => {
  addressTimer = undefined;
  addressAt = performance.now();
  const s = store.get();
  const next = toAddress(location.search, s);
  const shape = pageShape(s);
  // Switching a feature's tab or the graph's form is a step Back undoes; filters and the selection are not.
  // So is switching the project, so Back shows the project that was shown before.
  const tab = shape !== '' && lastShape !== '' && shape !== lastShape && shape.split('|')[0] === lastShape.split('|')[0];
  const step = tab || (s.project ?? null) !== lastProject;
  lastProject = s.project ?? null;
  if (next !== location.search) history[step ? 'pushState' : 'replaceState'](null, '', `${location.pathname}${next}${location.hash}`);
  lastShape = shape;
};
/** Which feature, tab and form the page shows, or empty when no feature is open. */
const pageShape = (s: ViewState): string => (s.view === 'features' && s.feature ? `${s.feature}|${s.graph.tab}|${s.graph.mode}` : '');
let lastShape = pageShape(initial);
let lastProject: string | null = initial.project ?? null;
// Back and Forward between a feature's tabs restore the tab and the graph's form, filters and selection.
addEventListener('popstate', () => {
  const a = fromAddress(location.search);
  const s = store.get();
  // Back and Forward between projects show the project the address names.
  if ((a.project ?? null) !== (s.project ?? null)) {
    lastProject = a.project ?? null;
    store.dispatch({ type: 'project', project: a.project ?? null });
  }
  if (!a.feature || a.feature !== s.feature) return;
  const graph = a.graph ?? NO_GRAPH;
  lastShape = `${a.feature}|${graph.tab}|${graph.mode}`;
  store.dispatch({ type: 'graph', graph: { status: undefined, blocked: undefined, critical: undefined, node: undefined, ...graph } });
});
const paint = (s: ViewState) => {
  document.documentElement.dataset.theme = s.theme;
  document.documentElement.dataset.density = s.density;
  ui.render(s);
  if (addressTimer !== undefined) return;
  const wait = addressAt + ADDRESS_MS - performance.now();
  if (wait <= 0) writeAddress();
  else addressTimer = setTimeout(writeAddress, wait);
};
store.subscribe(paint);

// The open item's events and its children's, read from the fold: when the log moves (see `redraw`)
// and when another item opens.
let readFeatures: ((force?: boolean) => void) | null = null;
let readActivity: (() => Activities) | null = null;
let activityFor: string | null = null;
store.subscribe((s) => {
  if (s.open === activityFor) return;
  activityFor = s.open;
  if (readActivity) store.dispatch({ type: 'activity', activity: readActivity() });
});
// The Features view reads its page when it opens or another feature does.
let featuresFor: string | null = null;
store.subscribe((s) => {
  const key = `${s.view}|${s.feature}|${homeShowsFeatures(s)}|${s.graph.tab}`;
  if (key === featuresFor) return;
  featuresFor = key;
  readFeatures?.();
});
// "Last active 3 min ago" ages without a record; redraw in place so it keeps up.
setInterval(() => (ui.render(store.get()), workersBox.tick(), void refreshEligibility()), 30_000);
paint(initial);

let gAt = -Infinity;
document.addEventListener('keydown', (e) => {
  // Open dialogs handle their own keys; the native <dialog> closes itself on Escape.
  if (palette.isOpen() || help.isOpen() || spendBox.isOpen() || workersBox.isOpen() || metricsBox.isOpen() || pricesBox.isOpen() || sourcesBox.isOpen() || ui.features.isOpen() || views.isOpen() || confirm.isOpen() || blockBox.isOpen() || assignBox.isOpen() || needsBox.isOpen() || redoBox.isOpen() || signInBox.isOpen() || e.defaultPrevented || e.isComposing) return;
  const t = e.target as HTMLElement;
  // G then F opens Features, as in Linear's two-key jumps. G still opens Group by on its own.
  const plainKey = !e.metaKey && !e.ctrlKey && !e.altKey && !(t instanceof HTMLInputElement) && !(t instanceof HTMLTextAreaElement) && !t.isContentEditable;
  if (plainKey) {
    const key = e.key.toLowerCase();
    if (key === 'f' && performance.now() - gAt < 1000) {
      gAt = -Infinity;
      e.preventDefault();
      return run('view-features');
    }
    gAt = key === 'g' ? performance.now() : -Infinity;
  }
  // A select owns its arrows and letters; Escape and Mod chords still work there.
  if (t instanceof HTMLSelectElement && e.key !== 'Escape' && !(mac ? e.metaKey : e.ctrlKey)) return;
  const inText = t instanceof HTMLInputElement || t instanceof HTMLTextAreaElement || t.isContentEditable;
  const id = commandFor({ key: e.key, metaKey: e.metaKey, ctrlKey: e.ctrlKey, altKey: e.altKey, inText }, mac);
  if (!id) return;
  // Enter on a focused link or button is that control's own click.
  if (id === 'open' && (inText || t instanceof HTMLAnchorElement || t instanceof HTMLButtonElement)) return;
  // In a field, Mod+Z is the field's own undo.
  if (id === 'undo' && inText) return;
  e.preventDefault();
  run(id);
});

function openActivity(fold: Fold): Activities {
  const open = store.get().open;
  if (!open) return new Map();
  return activities(fold, [open, ...items(fold).filter((i) => i.parent === open).map((i) => i.id)]);
}

/** Follows the log through the gateway. `token` is read at each connect, so a renewed sign-in is used on the next one. */
async function main(url: string, room: string, token: () => string | null, sso: boolean) {
  await init();
  const fold = new Folder();
  const questions = new Map<number, string>();
  let answered: ReadonlyMap<string, Answered> = new Map();
  // Time spent in the fold, read by the browser check's performance budget (check/browser.mjs).
  let foldMs = 0;
  const sink: Fold = {
    apply: (o, p) => {
      const t0 = performance.now();
      const ok = fold.apply(o, p);
      foldMs += performance.now() - t0;
      if (ok) {
        const r = parseRecord(p);
        const text = questionTextOf(r);
        if (text !== null) questions.set(o, text);
        answered = noteRecord(answered, o, r);
      }
      return ok;
    },
    newer: () => fold.newer(),
    format: () => fold.format(),
    at: () => fold.at(),
    stateJson: () => fold.state_json(),
    itemsJson: () => fold.items_json(),
    blockedJson: () => fold.blocked_json(),
    projectsJson: () => fold.projects_json(),
    overlapsJson: () => fold.overlaps_json(),
    storiesJson: () => fold.stories_json(),
    activityJson: (item) => fold.activity_json(item),
    handoffsJson: () => fold.handoffs_json(),
    reviewLoadJson: () => fold.review_load_json(),
    spendJson: () => fold.spend_json(),
    metricsJson: (nowMs, days) => fold.metrics_json(nowMs, days),
    flowJson: (nowMs, days) => fold.flow_json(nowMs, days),
    workersJson: () => fold.workers_json(),
    mainsJson: () => fold.mains_json(),
    sourcesJson: (nowMs) => fold.sources_json(nowMs),
    featureCount: () => fold.feature_count(),
    featuresJson: () => fold.features_json(),
    featureJson: (id) => fold.feature_json(id),
    featureGraphJson: (id) => fold.feature_graph_json(id),
  };
  readSpend = () => spend(sink);
  readWorkers = () => ({ rows: workers(sink), items: items(sink) });
  readMetrics = (days) => metrics(sink, Date.now(), days);
  readActivity = () => openActivity(sink);
  readHealth = () => ({ places: parsePlaces(fold.places_json(Date.now())), stalled: sources(sink, Date.now()).stalled });
  previewPublish = (feature, by, commit, covers, resplit) => fold.publish_preview(feature, by, commit, JSON.stringify(covers), resplit);
  flowPreview = (feature, a, text) => fold.flow_preview(feature, a, text);
  // The flow only moves with the log or as a minute passes, so unchanged snapshots reuse it.
  let flowAt: { at: number; minute: number; flow: ReturnType<typeof cumulativeFlow> } | null = null;
  const readFlow = () => {
    const now = Date.now();
    const at = sink.at();
    const minute = Math.floor(now / 60_000);
    if (!flowAt || flowAt.at !== at || flowAt.minute !== minute) flowAt = { at, minute, flow: cumulativeFlow(sink, now) };
    return flowAt.flow ?? undefined;
  };
  const snapshot = () => {
    const rows = items(sink);
    const m = metrics(sink, Date.now(), BASELINE_DAYS);
    return { type: 'items' as const, head: sink.at(), items: rows, blocked: blocked(sink), overlaps: overlapNotes(sink), stories: stories(sink), handoffs: handoffs(sink), reviewLoad: reviewLoad(sink), mains: mains(sink), flow: readFlow(), stageTimes: m?.stages, waitOnPerson: m?.supervision.wait_on_person, workers: workers(sink), sources: sources(sink, Date.now()), questions: new Map(questions), answered, waiting: trackWaiting(store.get().waiting, rows, sink.at()), activity: openActivity(sink) };
  };
  // Rows are parsed only for the Features view and the palette, the open page only on its page.
  readFeatures = featureReader(
    sink,
    () => store.get(),
    () => palette.isOpen(),
    (r) => store.dispatch({ type: 'features', ...r }),
  );
  // Redraw once per frame however many records arrive.
  let queued = false;
  const redraw = () => {
    if (queued) return;
    queued = true;
    // While the history loads, a redraw rebuilds every row read so far, so a frame per page makes
    // the load quadratic. Twice a second shows progress without that.
    const wait = store.get().connection.kind === 'live' ? 0 : 500;
    setTimeout(() => requestAnimationFrame(() => {
      queued = false;
      store.dispatch(snapshot());
      readFeatures?.();
      if (spendBox.isOpen()) showSpend();
      if (workersBox.isOpen()) showWorkers();
      if (readSpend) pricesBox.refresh(readSpend());
      sourcesBox.refresh();
    }), wait);
  };
  let cursor = 0;
  let refused = 0;
  let refusedBefore = 0; // refusals from earlier connections; follow counts per connection
  let delay = 1000; // grows on failures, resets once a connection goes live
  let renewed = false; // a signed-out gateway gets one fresh sign-in token before the page gives up
  for (;;) {
    try {
      store.dispatch({ type: 'connection', connection: { kind: 'loading', what: cursor === 0 ? 'history' : 'reconnecting' } });
      const now = token();
      if (now === null) throw new GatewayError('signed_out', 'Not signed in.');
      const transport = await connect(url, room, now);
      store.dispatch({ type: 'connection', connection: { kind: 'loading', what: cursor === 0 ? 'history' : 'reconnecting', linked: true } });
      refusedBefore = refused;
      cursor = await follow(transport, sink, {
        stream: q.get('stream') ?? 'events',
        from: cursor, // past refused records too, which the fold does not count
        onApplied: redraw,
        onRefused: (n) => {
          refused = refusedBefore + n;
          if (store.get().connection.kind === 'live') store.dispatch({ type: 'connection', connection: { kind: 'live', refused } });
        },
        onLive: () => {
          delay = 1000;
          renewed = false;
          performance.mark('kbl-live', { detail: { foldMs } });
          store.dispatch(snapshot());
          readFeatures?.();
          store.dispatch({ type: 'connection', connection: { kind: 'live', refused } });
          if (spendBox.isOpen()) showSpend();
          if (workersBox.isOpen()) showWorkers();
          if (readSpend) pricesBox.refresh(readSpend());
        },
      });
    } catch (e) {
      const msg = (e as Error).message;
      // A rejected or expired token, or a refused request, will not pass on a retry.
      // A single sign-on token the gateway calls expired is traded for a new one once.
      if (sso && e instanceof GatewayError && e.code === 'signed_out' && !renewed && keeper) {
        renewed = true;
        if ((await keeper.renew())?.idToken) continue;
      }
      if (e instanceof FollowError || (e instanceof GatewayError && e.fatal)) {
        // The saved session is no use to a reload either; the next one asks for a new link.
        if (!sso) forgetGateway();
        store.dispatch({ type: 'connection', connection: { kind: 'stopped', reason: msg, advice: adviceFor(e.code), code: e.code } });
        return;
      }
      store.dispatch({ type: 'connection', connection: { kind: 'retrying', reason: msg, seconds: Math.round(delay / 1000) } });
    }
    await new Promise((r) => setTimeout(r, delay));
    delay = Math.min(delay * 2, 30000);
  }
}

/**
 * Asks the tracker whether this browser has a single sign-on session. With one, the page signs in
 * to the tracker with it and, without a view link, follows the gateway the tracker names. Without
 * one it shows the providers. A tracker without single sign-on leaves the page as it was.
 */
async function startSso() {
  ssoOffer = await offer((url, init) => fetch(url, init));
  const viewLink = pick.kind === 'session';
  if (!ssoOffer) {
    if (!viewLink && !refusal) store.dispatch({ type: 'connection', connection: { kind: 'setup' } });
    return;
  }
  keeper = new Keeper((url, init) => fetch(url, init), { set: (fn, ms) => setTimeout(fn, ms), clear: (h) => clearTimeout(h as number) }, (s) => {
    // The tracker ended the session (sign-out elsewhere, or the person left the team): start over.
    if (s === null) return location.reload();
  });
  const s = await keeper.renew();
  if (!s) {
    if (!viewLink && !refusal) {
      const providers = ssoOffer.providers.map((p) => ({ name: p.name, label: p.label, href: loginUrl(p.name, back()) }));
      store.dispatch({ type: 'connection', connection: { kind: 'sign-in', providers, error: signInError.message } });
    }
    return;
  }
  if (!loadPerson()) await signInSso(s);
  if (viewLink || refusal) return;
  if (!s.gateway || !s.idToken) {
    store.dispatch({ type: 'connection', connection: { kind: 'setup' } });
    return;
  }
  store.dispatch({ type: 'gateway', gateway: gatewayHost(s.gateway.url), room: s.gateway.room });
  void main(s.gateway.url, s.gateway.room, () => keeper?.current?.idToken ?? null, true);
}

// A reload in this tab signs back in with the person token it kept.
const savedPerson = loadPerson();
if (savedPerson) void signIn(savedPerson);
if (roomName && token) void main(gatewayUrl ?? DEFAULT_GATEWAY, roomName, () => token, false);
void startSso();
