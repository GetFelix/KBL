// The page layout: skip link, sidebar, top bar with search and status, the list
// and the side panel. Landmarks (nav, main, aside) let a screen reader jump between them.
import { inboxExtras } from './inbox-extras.ts';
import { chordFor, displayChord } from '../keys.ts';
import { decodeView, encodeView, sameView, summary, type SavedView, type ViewSpec } from '../views.ts';
import { INBOX_KINDS, inboxFor, kindCounts, type InboxKind } from '../inbox.ts';
import { myQueue, scopeCounts } from '../list.ts';
import { mainLine, sourceLines, sourcesChip } from '../fold.ts';
import { baselines, bindingStage } from '../metrics.ts';
import { reviewFull, toAddress, type View, type ViewState } from '../state.ts';
import { projectKnown, projectList, scopeLabel, type ProjectEntry } from '../projects.ts';
import { boardView } from './board-view.ts';
import { h, kbd } from './dom.ts';
import { filterBar, type FilterHandlers } from './filter-bar.ts';
import { itemList, type ListHandlers } from './item-list.ts';
import { itemPanel } from './item-panel.ts';
import { bulkBar } from './bulk-bar.ts';
import { homeView, type HomeHandlers } from './home-view.ts';
import { featuresView, type FeatureHandlers } from './features-view.ts';
import type { WriteHandlers } from './item-actions.ts';
import { statusBar } from './status-bar.ts';

export interface ShellHandlers extends ListHandlers, FilterHandlers, WriteHandlers, Pick<HomeHandlers, 'stop'> {
  query(text: string): void;
  /** Shows one kind of Needs-you item, or every kind with null. */
  kind(kind: InboxKind | null): void;
  /** Shows one project's work, or every project's with null. */
  project(project: string | null): void;
  /** Opens a saved view by its query string. */
  openView(search: string): void;
  editView(name: string): void;
  closeItem(): void;
  palette(): void;
  help(): void;
  spend(): void;
  workers(): void;
  /** Opens Queue triage for existing issues for the shown project. */
  queueTriage(): void;
  metrics(): void;
  /** Settings › Sources. */
  sources(): void;
  /** Forgets the tracker token in this tab. */
  signOut(): void;
  /** What the Features view asks of the page: open, write, and read what the tracker allows. */
  features: FeatureHandlers;
}

const VIEWS: readonly [View, string][] = [
  ['home', 'Home'],
  ['all', 'All work'],
  ['inbox', 'Needs you'],
  ['blocked', 'Blocked'],
  ['features', 'Features'],
];

const plain = (view: View): ViewSpec => ({ view, layout: 'list', query: '', filters: {} });

const MARK = 'M8 12H36V28H52V56H8Z';

function mark(): SVGSVGElement {
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  svg.setAttribute('viewBox', '0 0 64 64');
  svg.setAttribute('aria-hidden', 'true');
  const body = document.createElementNS(ns, 'path');
  body.setAttribute('d', MARK);
  body.setAttribute('class', 'brand-mark');
  const bite = document.createElementNS(ns, 'rect');
  for (const [k, v] of Object.entries({ x: '40', y: '8', width: '16', height: '16', class: 'brand-bite' })) bite.setAttribute(k, v);
  svg.append(body, bite);
  return svg;
}

export function shell(root: HTMLElement, on: ShellHandlers, mac: boolean) {
  // Polite and separate from the connection status, so a moved or vanished item is said once.
  const announcer = h('p', { class: 'sr-only announce', 'aria-live': 'polite' });
  const announce = (text: string) => {
    announcer.textContent = text;
  };
  const board = boardView(on, announce);
  const list = itemList(on, board, announce);
  const extras = inboxExtras(on);
  const filters = filterBar(on, mac);
  const panel = itemPanel(on);
  const writes = bulkBar(on);
  const home = homeView(on, announce);
  const features = featuresView(on.features, announce);
  const status = statusBar();
  const full = h('p', { class: 'review-full', role: 'status', 'aria-live': 'polite' });
  full.hidden = true;
  // A red default branch, said once when it turns red.
  const red = h('p', { class: 'review-full main-red', role: 'status', 'aria-live': 'polite' });
  red.hidden = true;
  // Where the work comes from: a disclosure, so it opens with Enter or a click and needs no key of its own.
  const sourcesSummary = h('summary', { class: 'chip' });
  const sourcesList = h('ul', { class: 'sources-list' });
  const sourcesManage = h('button', { type: 'button', class: 'button small', onclick: () => { sourcesBox.open = false; on.sources(); } }, 'Manage sources');
  const sourcesBox = h('details', { class: 'sources-chip', hidden: true }, sourcesSummary, sourcesList);
  let sourcesShown = '';
  // The stage that is slowest to move and why. Not live: it changes with every record.
  const flow = h('p', { class: 'flow-footer muted small' });
  const search = h('input', {
    id: 'search',
    type: 'search',
    'aria-label': 'Search items by id or title',
    placeholder: 'Search',
    autocomplete: 'off',
    oninput: (e) => on.query((e.target as HTMLInputElement).value),
  });
  // One sidebar link per view, each opening it plain: no filters or search, as a list.
  // The palette's Show commands change only the view, keeping the rest. A modified click opens a tab.
  const nav = VIEWS.map(([view, label]) => {
    const search = encodeView('', plain(view));
    const count = h('span', { class: 'count muted' });
    const a = h('a', {
      'data-view': view,
      onclick: (e) => {
        const m = e as MouseEvent;
        if (m.metaKey || m.ctrlKey || m.shiftKey || m.button !== 0) return;
        e.preventDefault();
        setMenu(false);
        on.openView(search);
      },
    }, label, count);
    return { view, label, a, count };
  });
  // The kinds under Needs you, with a count each. Buttons, not links: they filter the view, they do not leave it.
  const kindButtons = new Map<InboxKind | 'all', { button: HTMLButtonElement; count: HTMLElement }>();
  const kindList = h('ul', { class: 'nav kinds', 'aria-label': 'Needs you by kind', hidden: true },
    ...([['all', 'Everything'], ...INBOX_KINDS] as const).map(([k, label]) => {
      const count = h('span', { class: 'count muted' });
      const button = h('button', { type: 'button', class: 'kind', 'aria-pressed': 'false', onclick: () => on.kind(k === 'all' ? null : k) }, label, count);
      kindButtons.set(k, { button, count });
      return h('li', {}, button);
    }));
  const savedList = h('ul', { class: 'nav saved', 'aria-label': 'Saved views' });
  // The projects the log has work in, each a link that keeps the view and changes only the scope. Closed, it is
  // one row naming the scope, so a team with many projects does not push the rest of the sidebar off the screen.
  const projectsList = h('ul', { class: 'project-list', 'aria-label': 'Projects' });
  const projectsSummary = h('summary', {}, 'Project: All projects');
  const projectsBox = h('details', { class: 'projects-box' }, projectsSummary, projectsList);
  let projectsShown = '';
  // A link to a project the log does not have: said, and nothing else shown, rather than every project's work.
  const unavailable = h('p', { class: 'review-full project-unavailable', role: 'status' });
  unavailable.hidden = true;
  // Who the writes are made as, and the way to stop: one button, so the focus stays on it either way.
  const who = h('p', { class: 'account-who muted small' });
  let signedIn = false;
  // The link reads the board; acting needs the person token, a separate sign-in.
  const hint = h('p', { class: 'account-hint muted small' }, 'Reading only. Signing in lets you accept, reject, assign and close work.');
  const account = h('button', { type: 'button', class: 'button ghost account-button', onclick: () => (setMenu(false), signedIn ? on.signOut() : on.signIn()) }, 'Sign in to act');
  const heading = h('h1', {}, 'Home');
  // Below 720 px the sidebar is a drawer behind this button, so Commands and
  // Shortcuts stay in the same place on every screen (WCAG 3.2.6).
  const menu = h('button', {
    type: 'button',
    class: 'button ghost menu-button',
    'aria-expanded': 'false',
    'aria-controls': 'sidebar',
    onclick: () => setMenu(menu.getAttribute('aria-expanded') !== 'true'),
  }, 'Menu');
  const sidebar = h('nav', { id: 'sidebar', class: 'sidebar', 'aria-label': 'Views' });
  const backdrop = h('div', { class: 'drawer-backdrop', hidden: true });
  const skip = h('a', { class: 'skip', href: '#work' }, 'Skip to the work');
  const page = h('div', { class: 'main' });
  // While the drawer is open the page behind it is inert, as behind a modal: Tab stays
  // in the drawer and a screen reader does not wander into the list underneath.
  const setMenu = (open: boolean) => {
    const was = menu.getAttribute('aria-expanded') === 'true';
    if (was === open) return;
    menu.setAttribute('aria-expanded', String(open));
    sidebar.toggleAttribute('data-open', open);
    backdrop.hidden = !open;
    page.inert = open;
    skip.inert = open;
    if (open) sidebar.querySelector<HTMLElement>('a, button')?.focus();
    else if (sidebar.contains(document.activeElement) || document.activeElement === document.body) menu.focus();
  };
  // Tab wraps inside the open drawer instead of leaving for the browser's own controls.
  sidebar.addEventListener('keydown', (e) => {
    if (e.key !== 'Tab' || !sidebar.hasAttribute('data-open')) return;
    const stops = Array.from(sidebar.querySelectorAll<HTMLElement>('a[href], button')).filter((x) => x.checkVisibility());
    const [first, end] = [stops[0], stops.at(-1)];
    if (e.shiftKey ? document.activeElement === first : document.activeElement === end) {
      e.preventDefault();
      (e.shiftKey ? end : first)?.focus();
    }
  });
  // Widening the window turns the drawer back into the sidebar; nothing may stay inert.
  matchMedia('(max-width: 720px)').addEventListener('change', (e) => {
    if (!e.matches) setMenu(false);
  });
  // A click outside the open drawer closes it, as in any app's side menu.
  document.addEventListener('click', (e) => {
    if (menu.getAttribute('aria-expanded') === 'true' && !sidebar.contains(e.target as Node) && e.target !== menu) setMenu(false);
  });
  const workTitle = h('h2', { id: 'work-title', class: 'sr-only' }, 'Work list');
  const main = h('main', { id: 'work', tabindex: '-1', 'aria-labelledby': 'work-title' }, workTitle, filters.el, writes.el, list.el, extras.el, announcer);
  // Home, the Features view and the list take turns in the main region; only one is in the page, so their ids never clash.
  let mode: 'home' | 'features' | 'list' | null = null;
  const showMode = (next: 'home' | 'features' | 'list') => {
    if (next === mode) return;
    mode = next;
    workTitle.textContent = next === 'home' ? 'Home' : next === 'features' ? 'Features' : 'Work list';
    main.replaceChildren(workTitle, ...(next === 'home' ? [home.el, writes.el] : next === 'features' ? [features.el] : [filters.el, writes.el, list.el, extras.el]), announcer);
  };
  let savedShown = '';
  page.append(
    h('header', { class: 'topbar' },
      menu,
      heading,
      h('label', { class: 'search' }, search, kbd(displayChord(chordFor('search'), mac))),
      red,
      unavailable,
      sourcesBox,
      full,
      status.el,
    ),
    h('div', { class: 'content' },
      main,
      panel.el,
    ),
    h('footer', { class: 'flow' }, flow),
  );
  root.replaceChildren(skip, h('div', { class: 'shell' }, sidebar, backdrop, page));
  sidebar.append(
    h('div', { class: 'brand' }, mark(), 'KBL'),
    h('ul', { class: 'nav' }, ...nav.map((n) => h('li', {}, n.a))),
    kindList,
    projectsBox,
    h('h2', { class: 'nav-title', id: 'saved-title' }, 'Saved views'),
    savedList,
    h('div', { class: 'sidebar-foot' },
      h('div', { class: 'account' }, who, hint, account),
      h('button', { type: 'button', class: 'button ghost', onclick: () => (setMenu(false), on.spend()) }, 'Spend'),
      h('button', { type: 'button', class: 'button ghost', onclick: () => (setMenu(false), on.workers()) }, 'Workers'),
      h('button', { type: 'button', class: 'button ghost', onclick: () => (setMenu(false), on.metrics()) }, 'Metrics'),
      h('button', { type: 'button', class: 'button ghost', onclick: () => (setMenu(false), on.sources()) }, 'Sources'),
      h('button', { type: 'button', class: 'button ghost', onclick: () => (setMenu(false), on.palette()) }, 'Commands', kbd(displayChord(chordFor('palette'), mac))),
      h('button', { type: 'button', class: 'button ghost', onclick: () => (setMenu(false), on.help()) }, 'Shortcuts', kbd(displayChord(chordFor('help'), mac))),
    ),
  );
  savedList.setAttribute('aria-labelledby', 'saved-title');

  const renderProjects = (s: ViewState, list: ProjectEntry[]) => {
    const key = JSON.stringify([list, s.project ?? null, location.search]);
    if (key === projectsShown) return;
    projectsShown = key;
    const link = (project: string | null, label: string, open: number | null) => {
      const count = h('span', { class: 'count muted' }, open ? String(open) : '');
      const a = h('a', {
        'data-project': project ?? '',
        href: toAddress(location.search, { ...s, project }) || '?',
        onclick: (e) => {
          const m = e as MouseEvent;
          if (m.metaKey || m.ctrlKey || m.shiftKey || m.button !== 0) return;
          e.preventDefault();
          setMenu(false);
          projectsBox.open = false;
          on.project(project);
        },
      }, label, count);
      if ((s.project ?? null) === project) a.setAttribute('aria-current', 'true');
      return h('li', {}, a);
    };
    projectsList.replaceChildren(link(null, 'All projects', null), ...list.map((p) => link(p.key, p.label, p.open)));
    projectsSummary.textContent = `Project: ${scopeLabel(list, s.project)}`;
  };
  savedList.removeAttribute('aria-label');

  const renderSaved = (saved: SavedView[]) => {
    const key = JSON.stringify(saved);
    if (key === savedShown) return;
    savedShown = key;
    savedList.replaceChildren(
      ...(saved.length
        ? saved.map((v) =>
            h('li', { class: 'saved-row' },
              h('a', {
                'data-search': v.search,
                onclick: (e) => {
                  const m = e as MouseEvent;
                  if (m.metaKey || m.ctrlKey || m.shiftKey) return;
                  e.preventDefault();
                  setMenu(false);
                  on.openView(v.search);
                },
              }, v.name),
              // The drawer closes first, so the dialog is the only thing open and Cancel returns to Menu.
              h('button', { type: 'button', class: 'button ghost small', 'aria-label': `Edit view ${v.name}`, onclick: () => (setMenu(false), on.editView(v.name)) }, 'Edit'),
            ))
        : [h('li', { class: 'muted nav-empty' }, 'Filter or search, then Save view.')]),
    );
  };

  return {
    writes,
    features,
    search,
    list,
    panel,
    filters,
    /** A starting name for Save view: the active filters and search in words. */
    suggestName: (s: ViewState) => [s.view === 'blocked' ? 'Blocked' : s.view === 'inbox' ? 'Needs you' : s.view === 'home' ? 'Home' : '', summary(s.filters), s.query && `“${s.query}”`, s.layout === 'board' ? 'board' : ''].filter(Boolean).join(', '),
    menuOpen: () => menu.getAttribute('aria-expanded') === 'true',
    /**
     * After a saved-view change: focus `name`'s Edit button (`edit`) or its link, else Save
     * view. In the closed phone drawer the row is not showing, so Menu takes it instead.
     */
    focusSaved(name: string | null, edit: boolean) {
      const row = Array.from(savedList.querySelectorAll<HTMLElement>('.saved-row')).find((r) => r.querySelector('a')?.textContent === name);
      const target = row?.querySelector<HTMLElement>(edit ? 'button' : 'a');
      if (!target) return filters.focusSave();
      if (target.checkVisibility()) return target.focus();
      menu.focus();
    },
    closeMenu: () => setMenu(false),
    main,
    render(s: ViewState) {
      // Until there is work to show, or once the page has stopped, the list says why on Home too.
      const homeNow = s.view === 'home' && s.items.length > 0 && s.connection.kind !== 'stopped';
      renderSaved(s.saved);
      const all = s.everything?.items ?? s.items;
      const projects = projectList(all);
      renderProjects(s, projects);
      const known = projectKnown(all, s.project, s.synced);
      unavailable.hidden = known;
      if (!known) {
        const text = `Project unavailable: ${s.project} has no work in this team's log.`;
        if (unavailable.firstChild?.textContent !== text) {
          unavailable.replaceChildren(h('span', {}, text), ' ', h('button', { type: 'button', class: 'button small', onclick: () => on.project(null) }, 'Show all projects'));
        }
      }
      signedIn = s.tracker.kind === 'signed-in';
      const whoText = s.tracker.kind === 'signed-in' ? `Signed in as ${s.tracker.person}${s.tracker.email ? ` (${s.tracker.email})` : ''}` : s.tracker.kind === 'checking' ? 'Checking the token…' : 'Viewing (read-only)';
      if (who.textContent !== whoText) who.textContent = whoText;
      const label = signedIn ? 'Sign out' : 'Sign in to act';
      hint.hidden = signedIn || s.tracker.kind === 'checking';
      if (account.textContent !== label) account.textContent = label;
      const named = s.saved.find((v) => sameView(s, decodeView(v.search)));
      for (const n of nav) {
        // Home is not a list of items, so it has no count of its own.
        const { shown, children } = n.view === 'home' ? { shown: 0, children: 0 } : n.view === 'features' ? { shown: s.featureCount ?? 0, children: 0 } : scopeCounts({ ...s, view: n.view, kind: null });
        n.count.textContent = shown ? String(shown) : '';
        if (children) {
          const sub = h('span', { class: 'sub-count', title: `${children} sub-task${children === 1 ? '' : 's'}, nested under their parents` }, `+${children}`);
          n.count.append(' ', sub);
        }
        n.a.setAttribute('href', toAddress(location.search, { ...plain(n.view), open: null, feature: null, project: s.project }) || '?');
        if (!named && sameView(s, plain(n.view))) n.a.setAttribute('aria-current', 'page');
        else n.a.removeAttribute('aria-current');
      }
      const here = s.view === 'inbox';
      kindList.hidden = !here;
      if (here) {
        const counts = kindCounts(inboxFor(s.items, s.tracker.kind === 'signed-in' ? s.tracker.person : null));
        for (const [k, { button, count }] of kindButtons) {
          const n = k === 'all' ? Object.values(counts).reduce((a, b) => a + b, 0) : counts[k];
          const text = n ? String(n) : '';
          if (count.textContent !== text) count.textContent = text;
          button.setAttribute('aria-pressed', String((k === 'all' ? null : k) === s.kind));
        }
      }
      const viewTitle = s.view === 'features' && s.feature ? (s.featurePage?.title ?? s.feature) : (named?.name ?? VIEWS.find(([v]) => v === s.view)?.[1] ?? 'Home');
      // The scope leads the heading, so whoever reads the page knows whose work it is.
      const title = s.project ? `${scopeLabel(projects, s.project)} / ${viewTitle}` : viewTitle;
      if (heading.textContent !== title) heading.textContent = title;
      for (const a of Array.from(savedList.querySelectorAll<HTMLAnchorElement>('a[data-search]'))) {
        const v = decodeView(a.dataset.search ?? '');
        a.setAttribute('href', toAddress(location.search, { ...v, open: null, feature: null, project: s.project }) || '?');
        if (a.textContent === named?.name) a.setAttribute('aria-current', 'page');
        else a.removeAttribute('aria-current');
      }
      filters.render(s);
      writes.render(s);
      if (search.value !== s.query) search.value = s.query;
      status.render(s);
      const line = s.tracker.kind === 'signed-in' ? reviewFull(s.reviewLoad, s.tracker.reviewLimit) : null;
      full.hidden = !line;
      if (line && full.textContent !== `▲${line}`) full.replaceChildren(h('span', { class: 'status-icon', 'aria-hidden': 'true' }, '▲'), line);
      const redLine = mainLine(s.mains ?? []);
      red.hidden = !redLine;
      if (redLine && red.textContent !== `■${redLine}`) red.replaceChildren(h('span', { class: 'status-icon', 'aria-hidden': 'true' }, '■'), redLine);
      const src = s.sources ?? { sources: [], stalled: [] };
      const chip = sourcesChip(src);
      const srcKey = JSON.stringify(src);
      if (srcKey !== sourcesShown) {
        sourcesShown = srcKey;
        sourcesBox.hidden = chip === null;
        sourcesBox.toggleAttribute('data-stalled', src.stalled.length > 0);
        sourcesSummary.textContent = chip ?? '';
        sourcesList.replaceChildren(...sourceLines(src).map((l) => h('li', {}, l)), h('li', {}, sourcesManage));
      }
      const paused = s.tracker.kind === 'signed-in' && reviewFull(s.reviewLoad, s.tracker.reviewLimit) !== null;
      const flowText = s.items.length ? bindingStage(s.items, Date.now(), baselines(s.stageTimes ?? []), paused) : '';
      if (flow.textContent !== flowText) flow.textContent = flowText;
      // Home says it beside the flow strip.
      flow.hidden = flowText === '' || homeNow;
      // The queue's count in the tab title, so it shows without opening the tab.
      const queued = myQueue(s.items, s.tracker.kind === 'signed-in' ? s.tracker.person : null).length;
      const tabTitle = queued ? `(${queued}) KBL` : 'KBL';
      if (document.title !== tabTitle) document.title = tabTitle;
      showMode(s.view === 'features' ? 'features' : homeNow ? 'home' : 'list');
      if (s.view === 'features') features.render(s);
      else if (homeNow) home.render(s);
      else {
        list.render(s);
        extras.render(s);
      }
      panel.render(s);
    },
  };
}
