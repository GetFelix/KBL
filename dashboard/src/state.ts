// The page's view state and a small store. Views read a snapshot and send actions;
// only main.ts talks to the gateway. The view, item and search are kept in the address so
// a link opens the same view for someone else.
import type { Answered } from './decisions.ts';
import type { Eligibility } from './moving.ts';
import type { BlockedRow, ItemRow, MainRow, ReviewLoad, Sources } from './fold.ts';
import type { CumulativeFlow } from './home.ts';
import type { StageTime } from './metrics.ts';
import type { WorkerRow } from './workers.ts';
import { defaultGroup } from './group-by.ts';
import { selectionFor, settleSelection, visible } from './list.ts';
import { decodeView, encodeView, type Facet, type Filters, type Layout, type SavedView, setFilter, type View } from './views.ts';
import type { Overlaps } from './overlap.ts';
import type { Activities } from './activity.ts';
import type { Handoffs } from './handoff.ts';
import type { InboxKind, Waiting } from './inbox.ts';
import type { FeaturePage, FeatureRow } from './features.ts';
import { decodeGraph, encodeGraph, NO_GRAPH, type FeatureGraph, type GraphView } from './feature-graph.ts';
import type { Stories } from './story.ts';
import { putWrite, type Write, type Writes } from './writes.ts';
import { featureProject, projectFromAddress, projectToAddress, scopeBlocked, scopeFeatures, scopeItems } from './projects.ts';

/** The viewer's sign-in to the tracker, which every write needs. The token itself is held in main.ts only. */
export type TrackerState =
  | { kind: 'signed-out' }
  | { kind: 'checking' }
  | { kind: 'signed-in'; person: string; /** Agent PRs in In review at which agents pause; 0 is no limit. */ reviewLimit: number; /** Set when the person signed in through an identity provider rather than with a pasted token. */ email?: string }
  | { kind: 'refused'; reason: string };

export type Connection =
  | { kind: 'setup' }
  /** The tracker offers single sign-on and nobody is signed in. `error` is why the last sign-in failed. */
  | { kind: 'sign-in'; providers: { name: string; label: string; href: string }[]; error: string | null }
  | { kind: 'loading'; what: 'history' | 'reconnecting'; /** The socket is joined and the log is being read. */ linked?: boolean }
  | { kind: 'live'; refused: number }
  | { kind: 'retrying'; reason: string; seconds: number }
  | { kind: 'stopped'; reason: string; advice: Advice; /** The gateway's stop code, when it gave one. */ code?: string };

/** The next step a stop reason backs: a new sign-in link, a reload for a newer page, or nothing to suggest. */
export type Advice = 'sign-in' | 'reload' | null;

/** What a person reads for a stop code; the code and the gateway's words stay in a details line. */
export const STOP_TEXT: Record<string, string> = {
  signed_out: 'Your session ended.',
  forbidden: 'This link no longer gives access.',
  newer_format: 'This page is older than the log.',
};

/** The advice for a stop code. Only codes that say why get a hint; the rest show the reason alone. */
export function adviceFor(code: string): Advice {
  if (code === 'signed_out' || code === 'forbidden') return 'sign-in';
  if (code === 'newer_format') return 'reload';
  return null;
}

export type { View };

export interface ViewState {
  connection: Connection;
  /** The host of the gateway this tab sends its token to, shown beside the connection status. */
  gateway?: string;
  /** The room that gateway follows; a mark kept for "since you were last here" is per room. */
  room?: string;
  /** True once the page has read the whole log and gone live, so an empty list means the log is empty. */
  synced: boolean;
  items: ItemRow[];
  /** The log offset the fold has read to, which "since you were last here" marks. */
  head?: number;
  /** The Blocked items with what each waits on, from the same fold as `items`. */
  blocked: BlockedRow[];
  /** File overlaps per item, from the same fold as `items`. */
  overlaps: Overlaps;
  /** The story of each item with a recorded decision, from the same fold as `items`. */
  stories: Stories;
  /** What each item's latest finished attempt handed off, from the same fold as `items`. */
  handoffs?: Handoffs;
  /** The tracker's review load, from the same fold as `items`. */
  reviewLoad: ReviewLoad;
  /** Each followed repo's default branch, from the same fold as `items`. */
  mains?: MainRow[];
  /** The team's time in each stage over the last `BASELINE_DAYS`, which the board's ages and footer compare to. */
  stageTimes?: StageTime[];
  /** Open items per stage per day over the last 14 days, from the same fold as `items`, for Home's cumulative flow. */
  flow?: CumulativeFlow;
  /** The team's time waiting on a person per done item over the same window, for Home when signed out. */
  waitOnPerson?: WaitOnPerson;
  /** Every agent session the log recorded, from the same fold as `items`, for Home's fleet. */
  workers?: WorkerRow[];
  /** What each source brought in and which repositories it cannot read, for the header chip. */
  sources?: Sources;
  /** What happened on the open item and its children, from the same fold as `items`. */
  activity?: Activities;
  /**
   * The project whose work the page shows (`github:getfelix/kbl`, or `unassigned`); absent or null is every project.
   * Part of the address, and never of a saved view, so opening one cannot widen or move the scope.
   */
  project?: string | null;
  /** Every item and Blocked row before the scope, so a switch scopes again without waiting for the log. */
  everything?: { items: ItemRow[]; blocked: BlockedRow[]; features?: FeatureRow[] };
  view: View;
  query: string;
  selected: string | null;
  /** The item shown in the side panel. */
  open: string | null;
  /** The feature whose page the Features view shows; null is the list. Part of the address. */
  feature: string | null;
  /** How many features the log holds; the sidebar counts them without computing any light. */
  featureCount?: number;
  /** Each feature's row, read while the Features view or the palette needs them. */
  features?: FeatureRow[];
  /** The open feature as the log holds it; null when the log has no such feature. */
  featurePage?: FeaturePage | null;
  /** Which tab of the open feature, and the graph's form, filters and selection. Part of the address. */
  graph: GraphView;
  /** The open feature's dependency graph, read while its graph tab is open. */
  featureGraph?: FeatureGraph | null;
  theme: 'light' | 'dark';
  layout: Layout;
  filters: Filters;
  /** What the list groups by; absent is the view's default. Part of the address and of a saved view. */
  group?: string;
  /** Folded-away groups, as `collapseKey`s. Per view and grouping; not part of the address. */
  collapsed?: string[];
  density: Density;
  /** Child work (triage, augment, review) shows as cards of its own instead of under its root. */
  childCards?: boolean;
  /** Roots whose children are listed open under the card. */
  expanded?: string[];
  /** This viewer's saved views, from local storage. */
  saved: SavedView[];
  /** Items picked for a bulk action, in the order they were picked. */
  marked: string[];
  writes: Writes;
  tracker: TrackerState;
  /** The text of each open question by its offset, read from the record as it was folded. */
  questions: ReadonlyMap<number, string>;
  /** Each item's latest recorded answer, and the worker that picked it up since. See decisions.ts. */
  answered?: ReadonlyMap<string, Answered>;
  /** Why each agent that asked for work gets none, from the tracker; null until it answers. See moving.ts. */
  eligibility?: Eligibility | null;
  /** The kind of inbox item shown in Needs you, or null for every kind. Not part of the address. */
  kind: InboxKind | null;
  /** When each item began waiting on a person, as a log offset. */
  waiting: ReadonlyMap<string, Waiting>;
}

export type Density = 'comfortable' | 'compact';

/** How long finished work waited on a person, as the fold's metrics measure it. */
export interface WaitOnPerson {
  n: number;
  p50_ms: number | null;
  p85_ms: number | null;
}

export type Action =
  | { type: 'connection'; connection: Connection }
  | { type: 'items'; head?: number; items: ItemRow[]; blocked: BlockedRow[]; overlaps: Overlaps; stories?: Stories; handoffs?: Handoffs; reviewLoad?: ReviewLoad; mains?: MainRow[]; stageTimes?: StageTime[]; flow?: CumulativeFlow; waitOnPerson?: WaitOnPerson; workers?: WorkerRow[]; sources?: Sources; questions?: ReadonlyMap<number, string>; answered?: ReadonlyMap<string, Answered>; waiting?: ReadonlyMap<string, Waiting>; activity?: Activities }
  | { type: 'kind'; kind: InboxKind | null }
  /** The features read from the fold: how many, and the rows and the open page when they were read. */
  | { type: 'features'; count: number; features?: FeatureRow[]; page?: FeaturePage | null; graph?: FeatureGraph | null }
  /** Changes the open feature's tab, or the graph's form, filters or selection. */
  | { type: 'graph'; graph: Partial<GraphView> }
  /** Opens a feature's page in the Features view, or the list with null. */
  | { type: 'feature'; id: string | null }
  /** What happened on the open item, read when it opens or the log moves. */
  | { type: 'activity'; activity: Activities }
  /** Marks or unmarks one item for a bulk action. */
  | { type: 'mark'; id: string }
  | { type: 'marks'; ids: string[] }
  | { type: 'write'; write: Write }
  | { type: 'tracker'; tracker: TrackerState }
  /** The gateway host a single sign-on session follows. */
  | { type: 'gateway'; gateway: string; room?: string }
  | { type: 'view'; view: View }
  | { type: 'query'; query: string }
  | { type: 'select'; id: string | null }
  | { type: 'open'; id: string | null }
  | { type: 'theme'; theme: 'light' | 'dark' }
  | { type: 'layout'; layout: Layout }
  | { type: 'filter'; facet: Facet; value: string | null }
  | { type: 'clearFilters' }
  /** Picks what the list groups by; undefined goes back to the view's default. */
  | { type: 'group'; group: string | undefined }
  /** Folds one group away, or opens it; `collapsed` forces the state. */
  | { type: 'collapse'; key: string; collapsed?: boolean }
  /** Folds or opens every group the list shows. */
  | { type: 'collapseAll'; collapsed: boolean }
  | { type: 'density'; density: Density }
  | { type: 'childCards'; on: boolean }
  /** Opens or closes the child list under one root. */
  | { type: 'expand'; id: string }
  | { type: 'saved'; saved: SavedView[] }
  /** Opens a saved view: its scope, layout, search and filters replace the current ones. */
  | { type: 'openView'; search: string }
  /** Shows one project's work, or every project's with null. */
  | { type: 'project'; project: string | null }
  | { type: 'eligibility'; eligibility: Eligibility | null };

/** The state with its selection moved off any row the groups hide. */
const settled = (s: ViewState): ViewState => ({ ...s, selected: settleSelection(s) });

/** Home lists nothing, so asking it to search, filter or lay out the list goes to All work. */
const listing = (s: ViewState): ViewState => (s.view === 'home' || s.view === 'features' ? { ...s, view: 'all' } : s);

export function reduce(s: ViewState, a: Action): ViewState {
  switch (a.type) {
    case 'connection':
      return { ...s, connection: a.connection, synced: s.synced || a.connection.kind === 'live' };
    case 'items':
      // `open` stays even when the log has no such item: the panel says so rather than the link silently doing nothing.
      // A mark on an item the log no longer has, or that is outside the project, would act on nothing.
      const scoped = scopeItems(a.items, s.project);
      const next: ViewState = {
        ...s,
        everything: { ...s.everything, items: a.items, blocked: a.blocked },
        items: scoped,
        blocked: scopeBlocked(a.blocked, scoped),
        overlaps: a.overlaps,
        stories: a.stories ?? s.stories,
        handoffs: a.handoffs ?? s.handoffs,
        reviewLoad: a.reviewLoad ?? s.reviewLoad,
        mains: a.mains ?? s.mains,
        stageTimes: a.stageTimes ?? s.stageTimes,
        flow: a.flow ?? s.flow,
        waitOnPerson: a.waitOnPerson ?? s.waitOnPerson,
        workers: a.workers ?? s.workers,
        sources: a.sources ?? s.sources,
        questions: a.questions ?? s.questions,
        answered: a.answered ?? s.answered,
        activity: a.activity ?? s.activity,
        head: a.head ?? s.head,
        waiting: a.waiting ?? s.waiting,
        marked: s.marked.filter((id) => scoped.some((i) => i.id === id)),
      };
      // A link straight to a nested child seeds the selection before the items arrive.
      const seeded = next.selected && next.selected === next.open ? { ...next, selected: selectionFor(next, next.selected) } : next;
      // An update can land an item in a collapsed group; the selection must not sit on a row that is not drawn.
      return { ...seeded, selected: settleSelection(seeded) };
    case 'activity':
      return { ...s, activity: a.activity };
    case 'features':
    {
      // Scoped like the items. Under a project the count is the scoped list's, and unknown until the list is read.
      const allFeatures = a.features ?? s.everything?.features;
      const features = allFeatures && scopeFeatures(allFeatures, s.project);
      const featureCount = s.project ? features?.length : a.count;
      return { ...s, featureCount, features: features ?? s.features, everything: { ...(s.everything ?? { items: s.items, blocked: s.blocked }), features: allFeatures }, featurePage: a.page === undefined ? s.featurePage : a.page, featureGraph: a.graph === undefined ? s.featureGraph : a.graph };
    }
    case 'graph':
      return { ...s, graph: { ...s.graph, ...a.graph } };
    case 'feature':
      // A page read for another feature is not this one's: drop it until the next read lands.
      return { ...s, view: 'features', feature: a.id, featurePage: a.id === s.feature ? s.featurePage : undefined, featureGraph: a.id === s.feature ? s.featureGraph : undefined, graph: a.id === s.feature ? s.graph : NO_GRAPH };
    case 'mark':
      return { ...s, marked: s.marked.includes(a.id) ? s.marked.filter((x) => x !== a.id) : [...s.marked, a.id] };
    case 'marks':
      return { ...s, marked: a.ids };
    case 'write':
      return { ...s, writes: putWrite(s.writes, a.write) };
    case 'tracker':
      return { ...s, tracker: a.tracker };
    case 'gateway':
      return { ...s, gateway: a.gateway, room: a.room ?? s.room };
    case 'view':
      return settled({ ...s, view: a.view, feature: null });
    case 'kind':
      return { ...s, kind: a.kind };
    case 'query':
      return a.query ? settled({ ...listing(s), query: a.query }) : { ...s, query: a.query };
    case 'select':
      return { ...s, selected: a.id };
    case 'open':
      // The activity read is for the item that was open; the next read follows right behind.
      return { ...s, open: a.id, selected: a.id ? selectionFor(s, a.id) : s.selected, activity: a.id === s.open ? s.activity : undefined };
    case 'theme':
      return { ...s, theme: a.theme };
    case 'layout':
      return settled({ ...listing(s), layout: a.layout });
    case 'filter':
      return settled({ ...(a.value === null ? s : listing(s)), filters: setFilter(s.filters, a.facet, a.value) });
    case 'clearFilters':
      return { ...s, filters: {} };
    case 'group': {
      // Picking the view's own default is no choice, so it follows the view when that changes.
      const next = { ...s, group: a.group === defaultGroup(s.view) ? undefined : a.group };
      return { ...next, selected: settleSelection(next) };
    }
    case 'collapse': {
      const was = (s.collapsed ?? []).includes(a.key);
      const fold = a.collapsed ?? !was;
      const next = { ...s, collapsed: fold ? (was ? s.collapsed : [...(s.collapsed ?? []), a.key]) : (s.collapsed ?? []).filter((k) => k !== a.key) };
      return { ...next, selected: settleSelection(next) };
    }
    case 'collapseAll': {
      const keys = visible(s).flatMap((g) => (g.toggle ? [g.toggle] : []));
      const rest = (s.collapsed ?? []).filter((k) => !keys.includes(k));
      const next = { ...s, collapsed: a.collapsed ? [...rest, ...keys] : rest };
      return { ...next, selected: settleSelection(next) };
    }
    case 'density':
      return { ...s, density: a.density };
    case 'childCards':
      return { ...s, childCards: a.on };
    case 'expand': {
      const open = s.expanded ?? [];
      return { ...s, expanded: open.includes(a.id) ? open.filter((x) => x !== a.id) : [...open, a.id] };
    }
    case 'saved':
      return { ...s, saved: a.saved };
    case 'openView':
      return settled({ ...s, group: undefined, ...decodeView(a.search), kind: null, feature: null });
    case 'eligibility':
      return { ...s, eligibility: a.eligibility };
    case 'project': {
      if ((a.project ?? null) === (s.project ?? null)) return s;
      // Marks and the open item belong to the project that was shown: a bulk action or a panel
      // must never act on another project's work. Filters, search and the view stay.
      const all = s.everything ?? { items: s.items, blocked: s.blocked };
      const items = scopeItems(all.items, a.project);
      const features = all.features && scopeFeatures(all.features, a.project);
      const featureCount = features ? features.length : a.project ? undefined : s.featureCount;
      // A feature page from the project that was shown goes back to the list. Its unsaved editor text stays: the
      // draft is kept under the feature's own document key, so it is there when the feature opens again.
      const page = all.features?.find((f) => f.id === s.feature);
      const away = !!a.project && !!page && featureProject(page) !== a.project;
      const feature = away ? { feature: null, featurePage: undefined, featureGraph: undefined, graph: NO_GRAPH } : {};
      return settled({ ...s, project: a.project, everything: all, items, blocked: scopeBlocked(all.blocked, items), features: features ?? s.features, featureCount, marked: [], open: null, selected: null, activity: undefined, ...feature });
    }
  }
}

export interface Store {
  get(): ViewState;
  dispatch(a: Action): void;
  subscribe(listener: (s: ViewState) => void): void;
}

export function createStore(initial: ViewState): Store {
  let state = initial;
  const listeners: ((s: ViewState) => void)[] = [];
  return {
    get: () => state,
    dispatch(a) {
      state = reduce(state, a);
      for (const l of listeners) l(state);
    },
    subscribe: (l) => void listeners.push(l),
  };
}

export type AddressState = Pick<ViewState, 'view' | 'query' | 'open' | 'feature' | 'layout' | 'filters' | 'group'> & Partial<Pick<ViewState, 'graph' | 'project'>>;

/**
 * Reads the view (`view`, `layout`, `q`, filters) and `item` from a query string. A link to an item from before Home
 * was the bare address has no view, and still opens the item over All work.
 */
export function fromAddress(search: string): AddressState {
  const q = new URLSearchParams(search);
  const open = q.get('item');
  const spec = decodeView(search);
  // A feature link opens the Features view whatever else the address says; the page never lists items.
  const feature = q.get('feature');
  const project = projectFromAddress(search);
  return { ...spec, view: feature ? 'features' : open && !q.get('view') ? 'all' : spec.view, open, feature: feature || null, ...(feature ? { graph: decodeGraph(search) } : {}), ...(project ? { project } : {}) };
}

/** Writes the view into a query string, keeping every other parameter as it was. */
export function toAddress(search: string, s: AddressState): string {
  const q = new URLSearchParams(encodeView(search, s));
  if (s.open) q.set('item', s.open);
  else q.delete('item');
  if (s.view === 'features' && s.feature) q.set('feature', s.feature);
  else q.delete('feature');
  // A bare address with an item opens All work (see `fromAddress`), so Home names itself here.
  if (s.open && s.view === 'home' && !q.has('view')) q.set('view', 'home');
  // The scope is kept on every view, Home included, so a refresh or a copied link shows the same project.
  const out = encodeGraph(projectToAddress(q.toString(), s.project), s.graph ?? NO_GRAPH, s.view === 'features' ? s.feature : null);
  return out ? `?${out}` : '';
}

/** The header line when the review load is at the tracker's limit: the same count the pause uses, split into its parts. */
export function reviewFull(load: ReviewLoad, limit: number): string | null {
  if (limit <= 0 || load.load < limit) return null;
  const held = load.load - load.inReview;
  const parts = [load.inReview > 0 ? `${load.inReview} in review` : '', held > 0 ? `${held} in progress` : ''].filter(Boolean);
  return `review full: agents paused, ${load.load}/${limit}: ${parts.join(', ')}`;
}

/** One line for the status bar, and how loudly to say it. */
export function describe(c: Connection, count: number): { text: string; tone: 'ok' | 'busy' | 'warn' | 'error' } {
  switch (c.kind) {
    case 'setup':
      return { text: 'Not connected', tone: 'warn' };
    case 'sign-in':
      return { text: 'Not signed in', tone: 'warn' };
    case 'loading':
      return { text: c.what === 'history' ? 'Reading history' : 'Reconnecting', tone: 'busy' };
    case 'live': {
      const unread = c.refused ? `, ${c.refused} ${c.refused === 1 ? 'record' : 'records'} this build does not read` : '';
      return { text: `Live, ${count} ${count === 1 ? 'item' : 'items'}${unread}`, tone: c.refused ? 'warn' : 'ok' };
    }
    case 'retrying':
      return { text: `Disconnected: ${c.reason}. Retrying in ${c.seconds} s`, tone: 'warn' };
    case 'stopped':
      return { text: `Stopped: ${(c.code && STOP_TEXT[c.code]?.replace(/\.$/, '')) || c.reason}`, tone: 'error' };
  }
}
