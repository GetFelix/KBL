// Home: where the work stands and what to do about it, on one screen. The flow strip
// across the stages, the viewer's own queue with the Needs-you strip's one-click actions,
// the agents working now, and what holds the most back. Every figure is one the board,
// the inbox or the Workers dialog already shows; nothing ranks a person or an agent.
import { diagnose, firstProblem, MOVING_NAMES } from '../moving.ts';
import { ago, holdsUpText, lead } from '../card.ts';
import type { MainRow } from '../fold.ts';
import { featureLights, lightChanges, lightMap, tiedFor, agingPoints, agingText, capAging, countTicks, durationTicks, flowWindow, FLOW_MIN_DAYS, swarm, tickLabel, FLEET_TOP, FLOW, FLOW_BANDS, fleet, flowSegments, flowText, nextUp, queueTop, redMains, rootBlockers, stuckItems, STUCK_TOP, systemHealth, WAITS, waitSummary, type AgePoint, type FleetLine, type Segment, type SystemFlag } from '../home.ts';
import type { LightName } from '../features.ts';
import { inboxKind, kindLabel } from '../inbox.ts';
import { baselines, bindingStage, duration } from '../metrics.ts';
import { loadMark, markOf, resolveMark, saveMark, seenKey, sinceLast, sinceText, type Mark } from '../seen.ts';
import { reviewFull, toAddress, type ViewState } from '../state.ts';
import { stageLabel } from '../stages.ts';
import { decodeView, encodeView } from '../views.ts';
import { byFocus, h, svg } from './dom.ts';
import { inboxActions, type InboxHandlers } from './inbox-actions.ts';
import { itemHref } from './item-list.ts';
import { featureHref } from './features-view.ts';

export interface HomeHandlers extends InboxHandlers {
  open(id: string): void;
  /** What a feature light's link opens. */
  features: {
    openFeature(id: string): void;
    /** The ids the tracker says this person owns, holds work under or may decide; a string is why it could not say. */
    mine(): Promise<{ ids: string[]; truncated: boolean } | string>;
  };
  openView(search: string): void;
  /** Stops each named worker in turn; resolves to why one was refused, or null once all stopped. */
  stop(workers: string[]): Promise<string | null>;
  /** Opens the Workers dialog, which lists every worker. */
  workers(): void;
  /** Opens Queue triage for existing issues for the shown project. */
  queueTriage(): void;
  /** Opens the Sources dialog. */
  sources(): void;
  /** Opens the Metrics dialog. */
  metrics(): void;
}

/** All work filtered to one stage, as a query string. */
export const stageSearch = (stage: string): string => encodeView('', { view: 'all', layout: 'list', query: '', filters: { stage } });

const NEEDS_YOU = encodeView('', { view: 'inbox', layout: 'list', query: '', filters: {} });

/** The address of a view, keeping the page's own parameters such as the gateway. */
const viewHref = (search: string): string => toAddress(location.search, { ...decodeView(search), open: null, feature: null }) || '?';

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** A link that opens in place with a plain click and in a new tab with a modified one. */
function go(href: string, onclick: () => void, attrs: Record<string, string> = {}, ...children: (Node | string | null)[]): HTMLAnchorElement {
  return h('a', {
    href,
    ...attrs,
    onclick: (e) => {
      const m = e as MouseEvent;
      if (m.metaKey || m.ctrlKey || m.shiftKey || m.button !== 0) return;
      e.preventDefault();
      onclick();
    },
  }, ...children);
}

/** What a segment says to a screen reader and in its tooltip: the count, the oldest, and the team's own times. */
function segmentText(g: Segment): string {
  const age = g.oldest === null ? '' : `, oldest ${duration(g.oldest)}${g.tone ? `, past the team's p${g.tone.slice(1)}` : ''}`;
  const team = g.base ? `. Team p50 ${duration(g.base.p50)}, p85 ${duration(g.base.p85)}` : g.count ? '. No history yet' : '';
  return `${g.label}: ${plural(g.count, 'item', 'items')}${age}${team}${g.binding ? '. Slowest to move' : ''}`;
}

// Both charts draw at their real pixel size (one SVG unit is one CSS px), so their text matches the
// page's type scale at any width. Heights are linear in age: nothing is smoothed.
const AGE_LEFT = 44;
const AGE_TOP = 10;
const AGE_BOTTOM = 44;
/** Dot diameter, and the narrowest a stage's column may get before the chart scrolls instead. */
const AGE_DOT = 9;
const AGE_COL_MIN = 64;
const AGE_COLUMNS = FLOW.length + WAITS.length;

/** The dot for one item: a filled circle within the stage's usual time, a triangle past its p50, a diamond past its p85, a hollow circle when the stage has no history. */
function dotShape(x: number, y: number, tone: AgePoint['tone'], known: boolean): SVGElement {
  if (tone === 'p85') return svg('path', { d: `M${x} ${y - 5.5} L${x + 5.5} ${y} L${x} ${y + 5.5} L${x - 5.5} ${y} Z` });
  if (tone === 'p50') return svg('path', { d: `M${x} ${y - 5.5} L${x + 5} ${y + 4} L${x - 5} ${y + 4} Z` });
  // A stage with no history has nothing to be within, so its dots are hollow.
  return svg('circle', { cx: String(x), cy: String(y), r: '4', class: known ? undefined : 'age-none' });
}

/** The pattern each stage's band is filled with, so a band is told apart without its colour. */
const BAND_PATTERN: Readonly<Record<string, string>> = { in_review: 'solid', held: 'diag', ready: 'dots', blocked: 'cross', needs_you: 'horiz', triage: 'vert', proposed: 'open' };

function bandPatterns(): SVGElement {
  const lines = (kind: string): SVGElement[] => {
    switch (kind) {
      case 'diag': return [svg('path', { d: 'M0 6 L6 0', class: 'band-ink' })];
      case 'dots': return [svg('circle', { cx: '3', cy: '3', r: '1.2', class: 'band-fill' })];
      case 'cross': return [svg('path', { d: 'M0 0 L6 6 M6 0 L0 6', class: 'band-ink' })];
      case 'horiz': return [svg('path', { d: 'M0 3 L6 3', class: 'band-ink' })];
      case 'vert': return [svg('path', { d: 'M3 0 L3 6', class: 'band-ink' })];
      default: return [];
    }
  };
  return svg('defs', {}, ...FLOW_BANDS.map((stage) =>
    svg('pattern', { id: `cfd-${stage}`, width: '6', height: '6', patternUnits: 'userSpaceOnUse', 'data-stage': stage },
      svg('rect', { width: '6', height: '6', class: 'band-bg' }), ...lines(BAND_PATTERN[stage]!))));
}

export function homeView(on: HomeHandlers, announce: (text: string) => void = () => {}) {
  const el = h('section', { class: 'home', 'aria-label': 'Home' });
  const inbox = inboxActions(on);
  // A digit presses the numbered button of the card's strip, as in Needs you.
  el.addEventListener('keydown', (e) => {
    if (!/^[1-9]$/.test(e.key) || e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
    const target = e.target as HTMLElement;
    if (target.closest('input, textarea, select')) return;
    if (target.closest('button') && !target.closest('.inbox-act')) return;
    const press = target.closest('.inbox-item')?.querySelector<HTMLElement>(`.inbox-act [data-key="${e.key}"]`);
    if (!press) return;
    e.preventDefault();
    press.click();
  });

  // The flow strip: one link per stage, built once so a changed count can move.
  const segs = new Map<string, { a: HTMLAnchorElement; count: HTMLElement; age: HTMLElement; fill: HTMLElement; n: number }>();
  const seg = (stage: string): HTMLLIElement => {
    const count = h('span', { class: 'flow-count' });
    const age = h('span', { class: 'flow-age muted' });
    const fill = h('span', { class: 'flow-fill' });
    const a = go(viewHref(stageSearch(stage)), () => on.openView(stageSearch(stage)), { class: 'flow-seg', 'data-stage': stage },
      h('span', { class: 'flow-label' }, stageLabel(stage)), count, age, h('span', { class: 'flow-bar', 'aria-hidden': 'true' }, fill));
    segs.set(stage, { a, count, age, fill, n: 0 });
    return h('li', {}, a);
  };
  const pipe = h('ol', { class: 'flow-pipe' }, ...FLOW.map(seg));
  const waits = h('ul', { class: 'flow-waits', 'aria-label': 'Waiting' }, ...WAITS.map(seg));
  const binding = h('p', { class: 'flow-binding muted small' });
  const flow = h('section', { class: 'home-flow', 'aria-labelledby': 'home-flow-title' },
    h('div', { class: 'home-head' },
      h('h2', { id: 'home-flow-title' }, 'Flow'),
      h('p', { class: 'muted small' }, 'Each stage’s count and oldest item against the team’s own p50 and p85. Open a stage to see its work.'),
    ),
    h('div', { class: 'flow-strip' }, pipe, waits),
    binding,
  );
  const segment = (g: Segment, live: boolean) => {
    const s = segs.get(g.stage);
    if (!s) return;
    const href = viewHref(stageSearch(g.stage));
    if (s.a.getAttribute('href') !== href) s.a.setAttribute('href', href);
    const countText = String(g.count);
    if (s.count.textContent !== countText) {
      // A count that moved while live says so once; the animation restarts on each change and is off under reduced motion.
      if (s.count.textContent && live) {
        s.a.dataset.moved = g.count > s.n ? 'up' : 'down';
        s.a.classList.remove('flow-moved');
        void s.a.offsetWidth;
        s.a.classList.add('flow-moved');
      }
      s.count.textContent = countText;
      s.n = g.count;
    }
    const ageText = g.oldest === null ? (g.count ? 'no age' : 'empty') : `oldest ${duration(g.oldest)}`;
    if (s.age.textContent !== ageText) s.age.textContent = ageText;
    s.fill.style.width = `${Math.round((g.fill ?? 0) * 100)}%`;
    s.a.toggleAttribute('data-binding', g.binding);
    s.a.toggleAttribute('data-empty', g.count === 0);
    if (g.tone) s.a.dataset.tone = g.tone;
    else delete s.a.dataset.tone;
    s.a.toggleAttribute('data-nobase', g.fill === null);
    const label = segmentText(g);
    if (s.a.getAttribute('aria-label') !== label) {
      s.a.setAttribute('aria-label', label);
      s.a.title = label;
    }
  };

  // The queue: the viewer's own top few, or the team's waits when nobody is signed in.
  const queue = h('section', { class: 'home-queue home-card', 'aria-labelledby': 'home-queue-title' });
  const cards = new Map<string, HTMLLIElement>();
  let queueKey = '';

  // The fleet: rebuilt when what it shows changes, with the focus put back on the same control.
  const fleetBox = h('section', { class: 'home-fleet home-card', 'aria-labelledby': 'home-fleet-title' });
  let fleetKey = '';
  const stopping = new Set<string>();
  let fleetNote = '';

  const alerts = h('section', { class: 'home-alerts', 'aria-labelledby': 'home-alerts-title' });
  let alertsKey = '';

  const system = h('section', { class: 'home-system home-card', 'aria-labelledby': 'home-system-title' });
  let systemKey = '';

  // Why nothing is moving: the chain from source to worker, the first problem first.
  const moving = h('section', { class: 'home-moving home-card', 'aria-labelledby': 'home-moving-title' });
  let movingKey = '';

  // Items worth a look, each with what was recorded about it. Hidden when there are none.
  const stuck = h('section', { class: 'home-stuck home-card', 'aria-labelledby': 'home-stuck-title' });
  stuck.hidden = true;
  let stuckKey = '';
  let stuckAll = false;

  // The two charts share a row. Each opens Metrics from its head, or from a click off a dot.
  const aging = h('section', { class: 'home-aging home-card', 'aria-labelledby': 'home-aging-title' });
  const cfd = h('section', { class: 'home-cfd home-card', 'aria-labelledby': 'home-cfd-title' });
  let agingKey = '';
  let cfdKey = '';
  let agingFor: { items: unknown; times: unknown; minute: number; w: number } | null = null;
  // The charts' own boxes outlive a redraw; a width change redraws just the two charts.
  const ageBox = h('div', { class: 'chart-box' });
  const cfdBox = h('div', { class: 'chart-box' });
  const widthOf = (box: HTMLElement) => Math.round(box.clientWidth) || 640;
  let drawnW = { aging: 0, cfd: 0 };


  // Since you were last here: the viewer's own mark, private to this browser.
  const since = h('section', { class: 'home-since home-card', 'aria-labelledby': 'home-since-title' });
  let sinceKey = '';
  let marks: { key: string; mark: Mark | null } | null = null;

  // Feature lights: the viewer's features that are red and why, the rest as a count.
  const lights = h('section', { class: 'home-lights home-card', 'aria-labelledby': 'home-lights-title' });
  lights.hidden = true;
  let lightsKey = '';
  let lightsSeen: { viewer: string; lights: Map<string, LightName> } | null = null;
  // What the tracker says the viewer may decide. The log cannot say: grants live in the org log.
  let tied: { key: string; viewer: string; ids: ReadonlySet<string>; truncated: boolean; problem: string } = { key: '', viewer: '', ids: new Set(), truncated: false, problem: '' };
  let stampOf: { rows: unknown; stamp: string } | null = null;
  const fetchTied = async (key: string, viewer: string) => {
    // Another person's answer is never shown to this one while theirs is out.
    tied = { key, viewer, ids: tiedFor(tied, viewer), truncated: false, problem: '' };
    const got = await on.features.mine();
    // The viewer or the features moved on while the tracker answered; the newer fetch owns the state.
    if (tied.key !== key) return;
    tied = typeof got === 'string' ? { key, viewer, ids: new Set(), truncated: false, problem: got } : { key, viewer, ids: new Set(got.ids), truncated: got.truncated, problem: '' };
    lightsKey = '';
    if (latest) render(latest);
  };

  el.append(since, alerts, flow, moving, lights, h('div', { class: 'home-grid' }, queue, fleetBox), stuck, system, h('div', { class: 'home-charts' }, aging, cfd));

  let latest!: ViewState;

  const queueCard = (id: string, s: ViewState): HTMLLIElement => {
    let li = cards.get(id);
    if (!li) {
      li = h('li', { class: 'row-item inbox-item home-queue-item' },
        go('?', () => on.open(id), { class: 'row', 'data-id': id }, h('span', { class: 'row-id row-lead' }), h('span', { class: 'row-title' }), h('span', { class: 'row-waits muted' })));
      cards.set(id, li);
    }
    const item = s.items.find((i) => i.id === id)!;
    const a = li.querySelector<HTMLAnchorElement>('.row')!;
    const href = itemHref(id, s);
    if (a.getAttribute('href') !== href) a.setAttribute('href', href);
    const set = (sel: string, text: string) => {
      const x = li!.querySelector(sel)!;
      if (x.textContent !== text) x.textContent = text;
    };
    set('.row-id', lead(item));
    set('.row-title', item.title);
    const kind = inboxKind(item);
    set('.row-waits', kind ? kindLabel(kind).replace(/s$/, '') : '');
    if (s.open === id) a.setAttribute('aria-current', 'true');
    else a.removeAttribute('aria-current');
    const strip = inbox.strip(item, s);
    const old = li.querySelector('.inbox-act');
    if (old !== strip) {
      const had = old?.contains(document.activeElement);
      const focused = had ? (document.activeElement as HTMLElement).dataset.focus : undefined;
      old ? old.replaceWith(strip) : li.append(strip);
      if (had) ((focused ? byFocus(strip, focused) : null) ?? strip.querySelector<HTMLElement>('[data-focus]'))?.focus({ preventScroll: true });
    }
    return li;
  };

  const renderQueue = (s: ViewState, now: number) => {
    const viewer = s.tracker.kind === 'signed-in' ? s.tracker.person : null;
    if (viewer) {
      const q = queueTop(s.items, viewer, s.waiting);
      const next = q.total ? null : nextUp(s.items, viewer, now);
      const key = JSON.stringify(['in', q.top.map((i) => i.id), q.more, next && [next.item.id, next.item.title, next.why], location.search]);
      if (key !== queueKey) {
        queueKey = key;
        const title = h('h2', { id: 'home-queue-title' }, 'Needs you', q.total ? h('span', { class: 'count muted' }, ` ${q.total}`) : null);
        if (!q.total) {
          queue.replaceChildren(h('div', { class: 'home-head' }, title),
            h('div', { class: 'home-clear' },
              h('span', { class: 'home-clear-mark', 'aria-hidden': 'true' }, '✓'),
              h('div', {},
                h('p', { class: 'home-clear-title' }, 'You’re clear.'),
                next
                  ? h('p', { class: 'muted small' }, 'Next likely to need you: ', go(itemHref(next.item.id, s), () => on.open(next.item.id), { class: 'home-link' }, `${lead(next.item)} ${next.item.title}`), `. ${next.why}.`)
                  : h('p', { class: 'muted small' }, 'Nothing is heading your way yet.'),
              )));
        } else {
          const list = h('ul', { class: 'home-queue-list' });
          queue.replaceChildren(
            h('div', { class: 'home-head' }, title, h('p', { class: 'muted small' }, 'Oldest first. Number keys press a card’s buttons.')),
            list,
            go(viewHref(NEEDS_YOU), () => on.openView(NEEDS_YOU), { class: 'home-more' }, q.more ? `${q.more} more → Needs you` : 'Open Needs you →'),
          );
        }
      }
      const list = queue.querySelector('.home-queue-list');
      if (list) {
        const want = q.top.map((i) => queueCard(i.id, s));
        // Only a changed order moves rows, so a live record does not blur a half-typed answer.
        if (want.length !== list.children.length || want.some((li, at) => list.children[at] !== li)) list.replaceChildren(...want);
      }
      const ids = new Set(q.top.map((i) => i.id));
      for (const id of cards.keys()) if (!ids.has(id)) cards.delete(id);
      inbox.keep(ids);
      return;
    }
    // Signed out: no one's queue to show, so the team's waits, and the way to act.
    const w = waitSummary(s.items, s.waiting);
    const wait = s.waitOnPerson;
    const key = JSON.stringify(['out', w.waiting, w.oldest?.id, w.oldest?.title, w.inReview, w.noReviewer, w.unmerged, s.reviewLoad, wait, s.tracker.kind, location.search]);
    if (key === queueKey) return;
    queueKey = key;
    cards.clear();
    inbox.keep(new Set());
    const review = [w.noReviewer ? `${w.noReviewer} with no reviewer` : '', w.unmerged ? `${w.unmerged} approved upstream and not merged` : ''].filter(Boolean).join(', ');
    queue.replaceChildren(
      h('div', { class: 'home-head' }, h('h2', { id: 'home-queue-title' }, 'Waiting on people')),
      h('dl', { class: 'home-stats' },
        h('div', {}, h('dt', {}, 'Waiting on a person'), h('dd', {}, h('strong', {}, String(w.waiting)), w.oldest ? h('span', { class: 'muted small' }, ' oldest ', go(itemHref(w.oldest.id, s), () => on.open(w.oldest!.id), { class: 'home-link' }, lead(w.oldest))) : null)),
        h('div', {}, h('dt', {}, 'In review'), h('dd', {}, h('strong', {}, String(w.inReview)), review ? h('span', { class: 'muted small' }, ` ${review}`) : null)),
        h('div', {}, h('dt', {}, 'Review load'), h('dd', {}, h('strong', {}, String(s.reviewLoad.load)), h('span', { class: 'muted small' }, ` ${s.reviewLoad.inReview} in review, ${s.reviewLoad.load - s.reviewLoad.inReview} fixes held`))),
        h('div', {}, h('dt', {}, 'Time waiting on a person, per done item'),
          wait && wait.n
            ? h('dd', {}, h('strong', {}, duration(wait.p50_ms)), h('span', { class: 'muted small' }, ' p50 · '), h('strong', {}, duration(wait.p85_ms)), h('span', { class: 'muted small' }, ' p85'))
            : h('dd', {}, h('span', { class: 'muted small' }, 'Too little history yet'))),
      ),
      s.tracker.kind === 'checking'
        ? h('p', { class: 'muted small' }, 'Checking the token…')
        : h('p', { class: 'home-signin small' }, 'Sign in to see what waits on you and act on it here. ', h('button', { type: 'button', class: 'button primary small', onclick: () => on.signIn() }, 'Sign in')),
    );
  };

  const fleetLine = (l: FleetLine, s: ViewState, now: number): HTMLElement => {
    const signedIn = s.tracker.kind === 'signed-in';
    const quiet = l.hold?.active_ms ? `last tracker write ${ago(l.hold.active_ms, now)}` : '';
    const life = l.beat ? l.beat.text : 'no heartbeat recorded';
    const hold = l.hold;
    return h('li', { class: 'fleet-line', 'data-state': l.state, 'data-silent': l.beat?.silent ? 'true' : undefined },
      h('span', { class: 'live-dot', 'aria-hidden': 'true' }),
      h('div', { class: 'fleet-main' },
        h('p', { class: 'fleet-name' },
          h('strong', {}, l.name),
          h('span', { class: 'muted small' }, l.state === 'working' ? ' working' : ' idle', l.supervisor ? `, started by ${l.supervisor}` : ', not started by a supervisor'),
        ),
        hold
          ? h('p', { class: 'fleet-hold small' },
              go(itemHref(hold.item, s), () => on.open(hold.item), { class: 'home-link', 'data-focus': `hold:${l.name}` }, `${hold.item}${hold.title ? ` ${hold.title}` : ''}`),
              h('span', { class: 'muted' }, ` · attempt ${hold.attempt}${hold.stage && hold.stage !== 'held' ? ` · ${stageLabel(hold.stage)}` : ''}`))
          : null,
        h('p', { class: 'fleet-beat muted small' }, [quiet, life].filter(Boolean).join(' · ')),
      ),
      h('div', { class: 'fleet-actions' },
        hold ? h('button', { type: 'button', class: 'button ghost small', 'data-focus': `steer:${l.name}`, 'aria-label': `Steer ${l.name} on ${hold.item}`, onclick: () => steer(hold.item) }, 'Steer') : null,
        l.stoppable && signedIn
          ? h('button', { type: 'button', class: 'button ghost small danger', 'data-focus': `stop:${l.name}`, 'aria-label': `Stop ${l.name}`, disabled: stopping.has(l.name), onclick: () => void stop(l.name) }, stopping.has(l.name) ? 'Stopping…' : 'Stop')
          : null,
      ),
    );
  };

  // Steering lives in the item's panel: open it there, on the steer box.
  const steer = (item: string) => {
    on.open(item);
    requestAnimationFrame(() => document.getElementById('steer-text')?.focus());
  };

  const stop = async (name: string) => {
    stopping.add(name);
    fleetNote = '';
    render(latest);
    const why = await on.stop([name]);
    stopping.delete(name);
    fleetNote = why ? `Could not stop ${name}: ${why}` : `Stopped ${name}. What it held goes back.`;
    render(latest);
  };

  const renderFleet = (s: ViewState, now: number) => {
    const all = fleet(s.workers ?? [], s.items, now);
    const lines = all.slice(0, FLEET_TOP);
    const working = all.filter((l) => l.state === 'working').length;
    const key = JSON.stringify([lines, all.length, working, s.tracker.kind, [...stopping], fleetNote, Math.floor(now / 15_000), location.search]);
    if (key === fleetKey) return;
    fleetKey = key;
    const focused = fleetBox.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.focus : undefined;
    const counts = [working ? `${working} working` : '', all.length - working ? `${all.length - working} idle` : ''].filter(Boolean).join(', ');
    fleetBox.replaceChildren(...[
      h('div', { class: 'home-head' },
        h('h2', { id: 'home-fleet-title' }, 'Agents now', counts ? h('span', { class: 'count muted' }, ` ${counts}`) : null),
        h('p', { class: 'muted small' }, 'What each holds and its last sign of life. Steer opens the item; Stop ends the worker and gives its item back.'),
      ),
      lines.length ? h('ul', { class: 'fleet-list' }, ...lines.map((l) => fleetLine(l, s, now))) : h('p', { class: 'muted home-empty' }, 'No agent is working now.'),
      all.length > lines.length ? h('button', { type: 'button', class: 'home-more', 'data-focus': 'fleet-more', onclick: () => on.workers() }, `${all.length - lines.length} more → Workers`) : null,
      fleetNote ? h('p', { class: 'small', role: 'status' }, fleetNote) : null,
      s.tracker.kind !== 'signed-in' && lines.some((l) => l.stoppable) ? h('p', { class: 'muted small' }, 'Sign in to stop a worker.') : null,
    ].filter((n) => n !== null));
    if (focused) byFocus(fleetBox, focused)?.focus({ preventScroll: true });
  };

  const chartHead = (id: string, title: string, note: string) =>
    h('div', { class: 'home-head' },
      h('h2', { id }, title),
      h('p', { class: 'muted small' }, note),
      h('button', { type: 'button', class: 'home-more home-chart-open', 'data-focus': `${id}-open`, onclick: () => on.metrics() }, 'Metrics →'));

  const renderAging = (s: ViewState, now: number) => {
    // Ages only move by the minute, so the same items and baselines in the same minute draw the same chart.
    const minute = Math.floor(now / 60_000);
    const w = Math.max(widthOf(ageBox), AGE_LEFT + AGE_COL_MIN * AGE_COLUMNS);
    if (agingFor && agingFor.items === s.items && agingFor.times === s.stageTimes && agingFor.minute === minute && agingFor.w === w) return;
    agingFor = { items: s.items, times: s.stageTimes, minute, w };
    const { stages, hidden } = capAging(agingPoints(s.items, now, baselines(s.stageTimes ?? [])));
    const key = JSON.stringify([w, stages.map((g) => [g.stage, g.base, g.points.map((p) => [p.id, p.title, Math.floor(p.age / 60_000), p.tone])]), hidden, location.search]);
    if (key === agingKey) return;
    agingKey = key;
    drawnW.aging = w;
    const focused = aging.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.focus : undefined;
    const label = agingText(stages, hidden);
    const ticks = durationTicks(Math.max(0, ...stages.flatMap((g) => [...g.points.map((p) => p.age), g.base?.p85 ?? 0])));
    const top = ticks[ticks.length - 1]!;
    const hgt = Math.min(300, Math.max(200, Math.round(w * 0.24)));
    const plotH = hgt - AGE_TOP - AGE_BOTTOM;
    const y = (age: number) => Math.round(AGE_TOP + plotH - (Math.min(age, top) / top) * plotH);
    const cw = (w - AGE_LEFT) / stages.length;
    const parts: SVGElement[] = [];
    for (const t of ticks) {
      parts.push(svg('line', { x1: String(AGE_LEFT), x2: String(w), y1: String(y(t)), y2: String(y(t)), class: 'age-grid' }));
      parts.push(svg('text', { x: String(AGE_LEFT - 6), y: String(y(t) + 4), class: 'age-tick', 'text-anchor': 'end' }, tickLabel(t)));
    }
    stages.forEach((g, col) => {
      const x0 = AGE_LEFT + col * cw;
      const cx = Math.round(x0 + cw / 2);
      parts.push(svg('text', { x: String(cx), y: String(hgt - AGE_BOTTOM + 18), class: 'age-stage', 'text-anchor': 'middle' }, g.label));
      parts.push(svg('text', { x: String(cx), y: String(hgt - AGE_BOTTOM + 34), class: 'age-count', 'text-anchor': 'middle' }, plural(g.points.length, 'item', 'items')));
      if (g.base) {
        for (const [name, v] of [['p50', g.base.p50], ['p85', g.base.p85]] as const) {
          const ly = y(v);
          parts.push(svg('line', { x1: String(Math.round(x0 + 4)), x2: String(Math.round(x0 + cw - 4)), y1: String(ly), y2: String(ly), class: `age-line ${name}` }));
          if (cw >= 96) parts.push(svg('text', { x: String(Math.round(x0 + cw - 5)), y: String(ly - 3), class: 'age-line-label', 'text-anchor': 'end' }, `${name} ${duration(v)}`));
        }
      }
      // Dots stack side by side where ages are close, so every item is its own mark.
      const offsets = swarm(g.points.map((p) => y(p.age)), AGE_DOT, Math.max(0, Math.floor((cw / 2 - 8) / AGE_DOT)));
      g.points.forEach((p, k) => {
        const px = Math.round(cx + offsets[k]! * AGE_DOT);
        const py = y(p.age);
        const text = `${p.lead} ${p.title}, ${duration(p.age)} in ${g.label}${p.tone ? `, past p${p.tone.slice(1)}` : ''}${g.base ? '' : ', no history for this stage yet'}`;
        const a = svg('a', { href: itemHref(p.id, s), class: 'age-dot', 'data-tone': p.tone ?? (g.base ? 'ok' : 'none'), 'data-focus': `age:${p.id}`, 'aria-label': text,
          onclick: (e) => {
            const m = e as MouseEvent;
            e.stopPropagation();
            if (m.metaKey || m.ctrlKey || m.shiftKey || m.button !== 0) return;
            e.preventDefault();
            on.open(p.id);
          } }, dotShape(px, py, p.tone, g.base !== null), svg('title', {}, text));
        parts.push(a);
      });
    });
    const chart = svg('svg', { width: String(w), height: String(hgt), viewBox: `0 0 ${w} ${hgt}`, class: 'age-chart', role: 'group', 'aria-label': label, onclick: () => on.metrics() }, ...parts);
    const noHistory = stages.every((g) => !g.base);
    ageBox.replaceChildren(...(s.items.length ? [chart] : [h('p', { class: 'muted home-empty' }, 'No open work.')]));
    aging.replaceChildren(...[
      chartHead('home-aging-title', 'Aging work', 'Each open item by stage, higher is older. Lines mark the stage’s own p50 and p85 once it has history.'),
      ageBox,
      noHistory && s.items.length ? h('p', { class: 'muted small', role: 'status' }, 'No stage history yet, so there are no p50 or p85 lines. They appear once items have moved between stages.') : null,
      h('p', { class: 'muted small age-key' }, h('span', {}, '● within p50'), ' ', h('span', {}, '▲ past p50'), ' ', h('span', {}, '◆ past p85'), ' ', h('span', {}, '○ no history yet'),
        hidden ? h('span', {}, ` · the ${hidden} youngest are not drawn`) : null),
    ].filter((n) => n !== null));
    // Each dot is a link to its item, so a screen reader reads the chart's own summary then the dots.
    aging.querySelector('svg')?.setAttribute('focusable', 'false');
    if (focused) byFocus(aging, focused)?.focus({ preventScroll: true });
  };

  const CFD_H = 150;
  const CFD_LEFT = 34;
  const CFD_TOP = 8;
  const CFD_BOTTOM = 24;
  // The legend follows the Flow row's stage order, not the stacking order of the bands.
  const LEGEND = [...FLOW, ...WAITS] as readonly string[];
  const renderCfd = (s: ViewState) => {
    const { flow: f, plot } = flowWindow(s.flow ?? null);
    const w = widthOf(cfdBox);
    const key = JSON.stringify([f, plot, w, location.search]);
    if (key === cfdKey) return;
    cfdKey = key;
    drawnW.cfd = w;
    const label = flowText(f);
    const head = chartHead('home-cfd-title', 'Cumulative flow, 14 days', 'Open items per stage, one sample every 24 h; the right bar is now.');
    if (!f || !f.days.length) {
      cfd.replaceChildren(head, h('p', { class: 'muted home-empty' }, 'No stage history yet.'));
      return;
    }
    const last = f.days[f.days.length - 1]!;
    const legend = h('ul', { class: 'cfd-legend small' }, ...LEGEND.map((stage) =>
      h('li', {}, svg('svg', { class: 'cfd-swatch', viewBox: '0 0 12 12', 'aria-hidden': 'true' }, svg('rect', { width: '12', height: '12', fill: `url(#cfd-${stage})`, class: 'cfd-band', 'data-stage': stage })),
        h('span', {}, `${stageLabel(stage)} `), h('span', { class: 'muted' }, String(last.counts[stage] ?? 0)))));
    const partial = f.partial ? h('p', { class: 'muted small' }, 'The log kept too few stage times to cover every day, so the earliest may undercount.') : null;
    if (!plot) {
      // A day or two of samples is a number, not a trend; the swatch defs still have to exist for the legend.
      cfdBox.replaceChildren(svg('svg', { class: 'cfd-defs', width: '0', height: '0', 'aria-hidden': 'true' }, bandPatterns()), h('p', { class: 'muted small', role: 'status' }, `Collecting history: ${plural(f.days.length, 'day', 'days')} so far. The chart appears at ${FLOW_MIN_DAYS} days.`));
      cfd.replaceChildren(...[head, cfdBox, legend, partial].filter((n) => n !== null));
      return;
    }
    const n = f.days.length;
    const top = countTicks(Math.max(1, ...f.days.map((d) => d.total)));
    const axisTop = top[top.length - 1]!;
    const plotH = CFD_H - CFD_BOTTOM - CFD_TOP;
    const slot = Math.min(56, Math.max(14, (w - CFD_LEFT - 4) / n));
    const right = CFD_LEFT + slot * n;
    const yAt = (v: number) => Math.round(CFD_H - CFD_BOTTOM - (v / axisTop) * plotH);
    const parts: SVGElement[] = [bandPatterns()];
    for (const t of top) {
      parts.push(svg('line', { x1: String(CFD_LEFT), x2: String(Math.round(right)), y1: String(yAt(t)), y2: String(yAt(t)), class: 'age-grid' }));
      parts.push(svg('text', { x: String(CFD_LEFT - 4), y: String(yAt(t) + 4), class: 'age-tick', 'text-anchor': 'end' }, String(t)));
    }
    f.days.forEach((d, i) => {
      let base = 0;
      for (const stage of FLOW_BANDS) {
        const count = d.counts[stage] ?? 0;
        if (!count) continue;
        const hgt = (count / axisTop) * plotH;
        parts.push(svg('rect', { x: String(Math.round(CFD_LEFT + i * slot + 1)), width: String(Math.max(1, Math.round(slot - 2))), y: String((CFD_H - CFD_BOTTOM - base - hgt).toFixed(1)), height: String(hgt.toFixed(1)), fill: `url(#cfd-${stage})`, class: 'cfd-band', 'data-stage': stage }, svg('title', {}, `${stageLabel(stage)}: ${count} open ${i === n - 1 ? 'now' : `${(n - 1 - i) * 24} h before now`}`)));
        base += hgt;
      }
    });
    parts.push(svg('text', { x: String(CFD_LEFT), y: String(CFD_H - 6), class: 'age-tick' }, `${n - 1} days before`));
    parts.push(svg('text', { x: String(Math.round(right)), y: String(CFD_H - 6), class: 'age-tick', 'text-anchor': 'end' }, 'now'));
    const cw = Math.round(right) + 4;
    const chart = svg('svg', { width: String(cw), height: String(CFD_H), viewBox: `0 0 ${cw} ${CFD_H}`, class: 'cfd-chart', role: 'img', 'aria-label': label, onclick: () => on.metrics() }, ...parts);
    cfdBox.replaceChildren(chart);
    cfd.replaceChildren(...[head, cfdBox, legend, partial].filter((n) => n !== null));
  };

  const renderAlerts = (s: ViewState) => {
    const red: MainRow[] = redMains(s.mains);
    const roots = rootBlockers(s.items);
    const byId = new Map(s.items.map((i) => [i.id, i]));
    const key = JSON.stringify([red, roots.map((i) => [i.id, i.title, i.holds_up]), location.search]);
    if (key === alertsKey) return;
    alertsKey = key;
    alerts.hidden = !red.length && !roots.length;
    alerts.replaceChildren(...[
      h('h2', { id: 'home-alerts-title', class: 'sr-only' }, 'What holds the most back'),
      ...red.map((m) =>
        h('p', { class: 'home-red' },
          h('span', { class: 'status-icon', 'aria-hidden': 'true' }, '■'),
          h('span', {}, h('strong', {}, `main red on ${m.repo}`), m.check ? ` (${m.check})` : '', '. Every merge into it waits.'),
          m.url ? h('a', { class: 'home-link small', href: m.url, target: '_blank', rel: 'noopener' }, 'Failing run') : null,
          m.fix ? go(itemHref(m.fix, s), () => on.open(m.fix!), { class: 'home-link small' }, `Fix: ${byId.get(m.fix) ? lead(byId.get(m.fix)!) : m.fix}`) : null,
        )),
      roots.length
        ? h('div', { class: 'home-roots' },
            h('span', { class: 'muted small' }, 'Finish first:'),
            h('ul', {}, ...roots.map((i) => h('li', {}, go(itemHref(i.id, s), () => on.open(i.id), { class: 'holds-chip home-root' }, h('span', { class: 'row-id' }, lead(i)), ` ${i.title}`, h('span', { class: 'muted' }, ` · ${holdsUpText(i)?.replace(/^Root blocker, holds/, 'holds')}`))))),
          )
        : null,
    ].filter((n) => n !== null));
  };

  const renderSystem = (s: ViewState, now: number) => {
    // Home reads feature rows only for a signed-in person; rows left from before a sign-out are not current.
    const features = s.tracker.kind === 'signed-in' ? (s.features ?? []) : [];
    const sys = systemHealth(s.sources ?? { sources: [], stalled: [] }, s.workers ?? [], now, features);
    // Time-based flags change by the minute at most, so one key per minute is enough.
    const key = JSON.stringify([sys, Math.floor(now / 60_000)]);
    if (key === systemKey) return;
    systemKey = key;
    system.hidden = !sys.flags.length && !sys.quiet;
    if (system.hidden) return;
    const focused = system.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.focus : undefined;
    const link = (f: SystemFlag) => {
      const attrs = { class: 'home-more system-open', 'data-focus': `${f.kind}:${f.subject}` };
      if (f.to === 'feature') return go(featureHref(f.subject), () => on.features.openFeature(f.subject), attrs, 'Feature →');
      return h('button', { type: 'button', ...attrs, onclick: () => (f.to === 'sources' ? on.sources() : on.workers()) }, f.to === 'sources' ? 'Sources →' : 'Workers →');
    };
    system.replaceChildren(
      h('div', { class: 'home-head' }, h('h2', { id: 'home-system-title' }, 'System'), sys.flags.length ? h('span', { class: 'count muted' }, ` ${sys.flags.length}`) : null),
      sys.flags.length
        ? h('ul', { class: 'system-list' }, ...sys.flags.map((f) =>
            h('li', { class: 'system-flag', 'data-kind': f.kind },
              h('span', { class: 'status-icon', 'aria-hidden': 'true' }, '▲'),
              h('span', {}, f.text),
              link(f))))
        : h('p', { class: 'system-quiet muted small', 'data-state': sys.allReported ? 'ok' : 'pending' }, h('span', { class: 'status-icon', 'aria-hidden': 'true' }, sys.allReported ? '✓' : '○'), ` ${sys.quiet}`),
    );
    if (focused) byFocus(system, focused)?.focus({ preventScroll: true });
  };

  const renderMoving = (s: ViewState, now: number) => {
    const rows = diagnose({ items: s.items, sources: s.sources ?? { sources: [], stalled: [] }, workers: s.workers ?? [], eligibility: s.eligibility ?? null, now });
    const first = firstProblem(rows);
    const key = JSON.stringify([rows, location.search]);
    if (key === movingKey) return;
    movingKey = key;
    const focused = moving.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.focus : undefined;
    const ICON: Record<string, string> = { ok: '✓', fail: '▲', skipped: '·', unknown: '○' };
    moving.replaceChildren(...([
      h('div', { class: 'home-head' }, h('h2', { id: 'home-moving-title' }, first ? 'Why nothing is moving' : 'Source to worker')),
      first ? h('p', { class: 'moving-first' }, first.text) : null,
      h('ol', { class: 'moving-chain' }, ...rows.map((r) =>
        h('li', { class: 'moving-row', 'data-row': r.row, 'data-state': r.state },
          h('span', { class: 'status-icon', 'aria-hidden': 'true' }, ICON[r.state]),
          h('span', { class: 'moving-name' }, MOVING_NAMES[r.row]),
          h('span', { class: 'moving-text small' }, r.state === 'skipped' ? 'Not looked at until the problem above is fixed.' : r.text),
          r.counts.length ? h('span', { class: 'moving-counts small' }, ...r.counts.map((c) =>
            go(viewHref(c.search), () => on.openView(c.search), { class: 'home-link', 'data-focus': `moving:${r.row}:${c.label}` }, `${c.n} ${c.label}`))) : null,
          // The #596 way out, for one project at a time: the waiting issues get the triage `admit` would have queued.
          r.row === 'admission' && r.state === 'fail' && s.project && s.project !== 'unassigned' && s.tracker.kind === 'signed-in'
            ? h('button', { type: 'button', class: 'home-more', 'data-focus': 'moving:queue-triage', onclick: () => on.queueTriage() }, 'Queue triage for existing issues →')
            // Where no worker runs, the way to start one, on this page: the Workers dialog's Start agents.
            : r.row === 'start' && (r.state === 'fail' || r.state === 'unknown')
              ? h('button', { type: 'button', class: 'home-more', 'data-focus': 'moving:start-agents', onclick: () => on.workers() }, 'Start agents →')
              : null))),
    ] as (HTMLElement | null)[]).filter((n): n is HTMLElement => n !== null));
    if (focused) byFocus(moving, focused)?.focus({ preventScroll: true });
  };

  const renderStuck = (s: ViewState, now: number, base: ReturnType<typeof baselines>) => {
    const all = stuckItems(s.items, now, base);
    const lines = stuckAll ? all : all.slice(0, STUCK_TOP);
    const key = JSON.stringify([lines, all.length, stuckAll, location.search]);
    if (key === stuckKey) return;
    stuckKey = key;
    stuck.hidden = !all.length;
    const focused = stuck.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.focus : undefined;
    stuck.replaceChildren(...[
      h('div', { class: 'home-head' },
        h('h2', { id: 'home-stuck-title' }, 'Looks stuck', h('span', { class: 'count muted' }, ` ${all.length}`)),
        h('p', { class: 'muted small' }, 'Items worth a look, and what the log recorded about each. Longest in its stage first.'),
      ),
      h('ul', { class: 'home-stuck-list' }, ...lines.map((l) =>
        h('li', {},
          go(itemHref(l.id, s), () => on.open(l.id), { class: 'home-link', 'data-focus': `stuck:${l.id}` }, `${l.lead} ${l.title}`),
          h('span', { class: 'muted small' }, `${stageLabel(l.stage)} · ${l.why.join(' · ')}`)))),
      all.length > STUCK_TOP
        ? h('button', { type: 'button', class: 'home-more', 'data-focus': 'stuck-more', 'aria-expanded': String(stuckAll), onclick: () => { stuckAll = !stuckAll; render(latest); } }, stuckAll ? 'Show fewer' : `Show ${all.length - lines.length} more`)
        : null,
    ].filter((n) => n !== null));
    if (focused) byFocus(stuck, focused)?.focus({ preventScroll: true });
  };

  const renderLights = (s: ViewState) => {
    const viewer = s.tracker.kind === 'signed-in' ? s.tracker.person : null;
    const rows = s.features ?? [];
    if (!viewer || !rows.length) {
      lights.hidden = true;
      lightsSeen = null;
      lightsKey = '';
      return;
    }
    // Asked once the section shows, and again when another person's record moves an owner, a close or the set of features.
    if (stampOf?.rows !== rows) stampOf = { rows, stamp: rows.map((f) => `${f.id}|${f.owner}|${f.closed ? 'c' : 'o'}`).join(',') };
    const want = `${viewer}|${stampOf.stamp}`;
    if (tied.key !== want) void fetchTied(want, viewer);
    const ids = tiedFor(tied, viewer);
    // A light that moved since the last render is said once, politely. The first render says nothing,
    // and nothing is said while the tracker's list for this person is still out.
    const mine = lightMap(rows, viewer, ids);
    if (lightsSeen?.viewer === viewer && tied.key === want) for (const text of lightChanges(lightsSeen.lights, rows, viewer, ids)) announce(text);
    if (tied.key === want || lightsSeen?.viewer !== viewer) lightsSeen = { viewer, lights: mine };
    const { red, calm } = featureLights(rows, viewer, ids);
    lights.hidden = mine.size === 0;
    const key = JSON.stringify([red, calm, tied.truncated, tied.problem, location.search]);
    if (key === lightsKey) return;
    lightsKey = key;
    const focused = lights.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.focus : undefined;
    const rest = calm ? `${plural(calm, 'other feature', 'other features')} of yours ${calm === 1 ? 'is' : 'are'} not red.` : '';
    lights.replaceChildren(
      h('div', { class: 'home-head' },
        h('h2', { id: 'home-lights-title' }, 'Feature lights', red.length ? h('span', { class: 'count muted' }, ` ${red.length} red`) : null),
        h('p', { class: 'muted small' }, 'Features you own, decide or hold work under, and why each red one is red.'),
      ),
      red.length
        ? h('ul', { class: 'home-lights-list' }, ...red.map((f) =>
            h('li', { class: 'home-light', 'data-light': f.light },
              h('span', { class: 'light', 'data-light': f.light }, h('span', { class: 'light-glyph', 'aria-hidden': 'true' }, f.glyph), ` ${f.word}`),
              go(featureHref(f.id), () => on.features.openFeature(f.id), { class: 'home-link', 'data-focus': `light:${f.id}` }, f.title),
              h('span', { class: 'muted small' }, f.reasons.join(', ')))))
        : h('p', { class: 'muted home-empty' }, 'None of your features is red.'),
      ...(rest ? [h('p', { class: 'muted small' }, rest)] : []),
      ...(tied.truncated ? [h('p', { class: 'muted small' }, 'The tracker names the first 200 features you decide, so a few may be missing here.')] : []),
      ...(tied.problem ? [h('p', { class: 'muted small' }, `Features you may decide are not listed: ${tied.problem}`)] : []),
    );
    if (focused) byFocus(lights, focused)?.focus({ preventScroll: true });
  };

  const renderSince = (s: ViewState) => {
    const person = s.tracker.kind === 'signed-in' ? s.tracker.person : null;
    // Items still loading are not a state to mark, and a viewer who is not signed in has no mark.
    if (!person || !s.synced || s.head === undefined) {
      since.hidden = true;
      return;
    }
    const key = seenKey(s.gateway, s.room, person);
    if (marks?.key !== key) {
      const r = resolveMark(key, s.items, s.head);
      marks = { key, mark: r?.mark ?? null };
    }
    // No storage, no mark: the block stays away rather than guessing what the viewer saw.
    if (!marks.mark) {
      since.hidden = true;
      return;
    }
    const entries = sinceLast(s.items, marks.mark);
    const sig = JSON.stringify([key, entries, location.search]);
    since.hidden = entries.length === 0;
    if (sig === sinceKey) return;
    sinceKey = sig;
    const focused = since.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.focus : undefined;
    since.replaceChildren(
      h('div', { class: 'home-head' },
        h('h2', { id: 'home-since-title' }, 'Since you were last here', h('span', { class: 'count muted' }, ` ${entries.length}`)),
        h('p', { class: 'muted small' }, 'Kept in this browser only. Dismiss moves it forward.'),
        h('button', { type: 'button', class: 'button ghost small home-since-dismiss', 'data-focus': 'since-dismiss', onclick: () => {
          marks = { key, mark: markOf(latest.items, latest.head!) };
          saveMark(key, marks.mark!);
          render(latest);
        } }, 'Dismiss')),
      h('ul', { class: 'home-since-list' }, ...entries.map((e) =>
        h('li', {}, go(itemHref(e.item, s), () => on.open(e.item), { class: 'home-link', 'data-kind': e.kind, 'data-focus': `since:${e.item}:${e.kind}` }, sinceText(e))))),
    );
    if (focused) byFocus(since, focused)?.focus({ preventScroll: true });
  };

  // A card changing width redraws just the two charts; everything else on Home is untouched.
  if (typeof ResizeObserver !== 'undefined') {
    new ResizeObserver(() => {
      if (!latest) return;
      const aw = Math.max(widthOf(ageBox), AGE_LEFT + AGE_COL_MIN * AGE_COLUMNS);
      if (aw !== drawnW.aging) renderAging(latest, Date.now());
      if (widthOf(cfdBox) !== drawnW.cfd) renderCfd(latest);
    }).observe(el);
  }

  // Another tab's Dismiss moves the saved mark; read it again so this tab does not write over it.
  addEventListener('storage', (e) => {
    if (e.key !== marks?.key && e.key !== null) return;
    marks = null;
    sinceKey = '';
    if (latest) render(latest);
  });

  function render(s: ViewState) {
    latest = s;
    const now = Date.now();
    const base = baselines(s.stageTimes ?? []);
    for (const g of flowSegments(s.items, now, base)) segment(g, s.connection.kind === 'live');
    const paused = s.tracker.kind === 'signed-in' && reviewFull(s.reviewLoad, s.tracker.reviewLimit) !== null;
    const text = s.items.length ? bindingStage(s.items, now, base, paused) : '';
    if (binding.textContent !== text) binding.textContent = text;
    binding.hidden = !text;
    renderSince(s);
    renderAlerts(s);
    renderLights(s);
    renderStuck(s, now, base);
    renderSystem(s, now);
    renderMoving(s, now);
    renderAging(s, now);
    renderCfd(s);
    renderQueue(s, now);
    renderFleet(s, now);
  }

  return { el, render };
}
