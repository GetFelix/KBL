// The Workers dialog: each supervisor with the workers it started, what each holds now, how
// the ones that ended ended, and a stop for one worker or for a whole group. Everything shown is
// a recorded field of `worker_started`, `worker_stopped`, `worker_finished` or `worker_alive`, or of the hold.
import { since } from '../activity.ts';
import type { ItemRow } from '../fold.ts';
import type { ViewState } from '../state.ts';
import { beat } from '../card.ts';
import { newRequestId, poolStatus, poolsFor, REFUSED_TEXT, requestCount, type PoolRow } from '../pools.ts';
import { groups, launchText, liveCount, liveNames, STATE_TEXT, summary, type Group, type WorkerLine, type WorkerRow } from '../workers.ts';
import { modal } from './dialog.ts';
import { h } from './dom.ts';
import { itemHref } from './item-list.ts';

export interface WorkersHandlers {
  /** Opens an item in the panel, after the dialog closed. */
  open(id: string): void;
  /** Whether the viewer is signed in to the tracker, which is what a stop needs. */
  canStop(): boolean;
  /** Stops each named worker in turn; resolves to why one was refused, or null once all stopped. */
  stop(workers: string[]): Promise<string | null>;
  signIn(): void;
  now(): number;
  /** Each supervisor's pool, or why the tracker would not say. */
  pools(): Promise<PoolRow[] | string>;
  /** Records a request for `count` workers from `supervisor`; null once recorded, else why not, with the tracker's code. */
  requestPool(request: string, supervisor: string, count: number): Promise<{ why: string; reason: string } | null>;
}

/** How often the open dialog reads the pools again, so Requested turns into Acknowledged and the counts. */
const POOLS_EVERY_MS = 3_000;

function holdCell(w: WorkerLine, s: ViewState, now: number, open: (id: string) => void, close: () => void): Node {
  if (!w.hold) return h('span', { class: 'muted' }, 'Nothing held');
  const hold = w.hold;
  const link = h('a', {
    href: itemHref(hold.item, s),
    'data-item': hold.item,
    onclick: (e) => {
      const k = e as MouseEvent;
      if (k.metaKey || k.ctrlKey || k.shiftKey || k.button !== 0) return;
      e.preventDefault();
      close();
      open(hold.item);
    },
  }, hold.title ? `${hold.item} ${hold.title}` : hold.item);
  const quiet = hold.active_ms ? `last tracker write ${since(hold.active_ms, now)}` : '';
  return h('span', {}, link, h('span', { class: 'muted small' }, ` attempt ${hold.attempt}${quiet ? `, ${quiet}` : ''}`));
}

/** What the supervisor's last heartbeat says about a live worker's process; nothing for one that was never named in one. */
function beatLine(w: WorkerLine, now: number): Node | null {
  const b = w.state === 'working' || w.state === 'idle' ? beat(w.alive_ms, now) : null;
  return b ? h('div', { class: `beat small ${b.silent ? 'silent' : 'muted'}`, 'data-beat': b.silent ? 'silent' : 'running' }, b.text) : null;
}

function ended(w: WorkerLine, now: number): string {
  if (w.stopped_ms === null) return `started ${since(w.started_ms, now)}`;
  return `${w.finished ? 'finished' : 'stopped'} ${since(w.stopped_ms, now)}`;
}

export function workersView(on: WorkersHandlers) {
  const m = modal('Workers', 'workers');
  let drawn = '';
  // The group whose Stop all waits for its second click, or '*' for every group.
  let confirming: string | null = null;
  let message = '';
  let busy = false;
  let last: { rows: readonly WorkerRow[]; items: readonly ItemRow[]; s: ViewState } | null = null;
  const close = h('button', { type: 'button', class: 'button ghost', onclick: () => m.close() }, 'Close');
  const status = h('p', { class: 'muted small', role: 'status' });
  // Pools as the tracker last listed them, or why not; what the person typed per supervisor.
  let pools: PoolRow[] | string | null = null;
  const counts = new Map<string, string>();
  let poolMessage = '';
  let asking = false;
  let timer: ReturnType<typeof setInterval> | null = null;

  const loadPools = async () => {
    if (!on.canStop()) {
      pools = null;
      return;
    }
    pools = await on.pools();
    draw();
  };
  const watchPools = () => {
    if (timer !== null) return;
    timer = setInterval(() => {
      if (!m.isOpen()) {
        if (timer !== null) clearInterval(timer);
        timer = null;
        return;
      }
      void loadPools();
    }, POOLS_EVERY_MS);
  };

  const ask = async (r: PoolRow, count: number) => {
    if (asking) return;
    asking = true;
    poolMessage = count === 0 ? `Asking ${r.supervisor} to stop its pool...` : `Asking ${r.supervisor} for ${count}...`;
    draw(true);
    const refused = await on.requestPool(newRequestId(on.now()), r.supervisor, count);
    asking = false;
    poolMessage = refused ? (REFUSED_TEXT[refused.why] ?? refused.reason) : count === 0 ? `Asked ${r.supervisor} to stop.` : `Asked ${r.supervisor} for ${count}.`;
    await loadPools();
    draw(true);
  };

  const poolLine = (r: PoolRow, now: number) => {
    const st = poolStatus(r, now);
    const id = `pool-count-${r.supervisor}`;
    const typed = counts.get(r.supervisor) ?? String(r.target || 2);
    const count = requestCount(typed);
    const input = h('input', {
      id,
      type: 'number',
      min: '1',
      max: '64',
      value: typed,
      class: 'pool-count',
      'data-pool-count': r.supervisor,
      oninput: (e) => counts.set(r.supervisor, (e.target as HTMLInputElement).value),
    });
    const live = r.live > 0 || (r.target ?? 0) > 0;
    return h('li', { class: 'pool-line', 'data-pool': r.supervisor, 'data-pool-state': st.tone },
      h('div', {},
        h('strong', {}, r.supervisor),
        h('span', { class: 'muted small' }, r.repo ? ` serves ${r.repo}` : ' has no project'),
        h('div', {}, h('span', { class: `pool-state ${st.tone}`, 'data-pool-label': '' }, st.label), h('span', { class: 'muted small' }, ` ${st.detail}`)),
      ),
      r.project && on.canStop()
        ? h('div', { class: 'pool-actions' },
          h('label', { for: id, class: 'small' }, 'Workers '),
          input,
          h('button', { type: 'button', class: 'button', 'data-pool-start': r.supervisor, disabled: asking || count === null || count === 0, onclick: () => {
            const n = requestCount(counts.get(r.supervisor) ?? typed);
            if (n) void ask(r, n);
          } }, 'Start'),
          live ? h('button', { type: 'button', class: 'button ghost', 'data-pool-stop': r.supervisor, disabled: asking, onclick: () => void ask(r, 0) }, 'Stop pool') : null,
        )
        : null,
    );
  };

  // What the section shows, so a poll that only moves a supervisor's last check-in redraws nothing.
  const shownPools = (now: number) => (typeof pools === 'object' && pools !== null ? pools.map((r) => [r.supervisor, r.repo, poolStatus(r, now), r.target, r.live]) : pools);

  const poolSection = (s: ViewState, now: number): Node => {
    const head = h('h3', {}, 'Start agents');
    if (!on.canStop()) return h('section', { class: 'pools' }, head, h('p', { class: 'muted small' }, 'Sign in to the tracker to start a project\'s agents.'));
    if (pools === null) return h('section', { class: 'pools' }, head, h('p', { class: 'muted small', role: 'status' }, 'Reading the supervisors...'));
    if (typeof pools === 'string') return h('section', { class: 'pools' }, head, h('p', { class: 'muted small' }, `The supervisors are not known: ${pools}`));
    const mine = poolsFor(pools, s.project);
    const none = s.project
      ? 'No supervisor serves this project. Run kbl-mcp with a supervise config whose [project] names its repo; it appears here within seconds.'
      : 'No supervisor has checked in with the tracker. Run kbl-mcp with a supervise config; it appears here within seconds.';
    return h('section', { class: 'pools', 'aria-label': 'Start agents' },
      head,
      mine.length === 0 ? h('p', { class: 'muted small' }, none) : h('ul', { class: 'pool-list' }, ...mine.map((r) => poolLine(r, now))),
      h('p', { class: 'muted small', role: 'status', 'data-pool-message': '' }, poolMessage),
      h('p', { class: 'muted small spend-note' }, 'A request names the supervisor and a number of workers; the supervisor applies it with its own pool, on its project only, and answers. A pool starts a worker only when ready work matches.'),
    );
  };

  const run = async (names: string[], what: string) => {
    if (busy || names.length === 0) return;
    busy = true;
    confirming = null;
    message = `Stopping ${what}...`;
    draw(true);
    const why = await on.stop(names);
    busy = false;
    message = why ?? `Stopped ${what}.`;
    draw(true);
  };

  const stopAll = (gs: readonly Group[], supervisor: string | null, label: string) => {
    const names = liveNames(gs, supervisor);
    if (names.length === 0) return null;
    const key = supervisor ?? '*';
    const noun = `${names.length} ${names.length === 1 ? 'worker' : 'workers'}`;
    if (confirming !== key) {
      return h('button', { type: 'button', class: 'button ghost', 'data-stop-all': key, disabled: busy, onclick: () => ((confirming = key), (message = ''), draw(true)) }, label);
    }
    return h('span', { class: 'stop-confirm' },
      h('span', { class: 'small' }, `Stop ${noun}? Each token stops working and what it holds goes back.`),
      h('button', { type: 'button', class: 'button danger', 'data-confirm-stop': key, onclick: () => void run(names, noun) }, `Stop ${noun}`),
      h('button', { type: 'button', class: 'button ghost', onclick: () => ((confirming = null), draw(true)) }, 'Cancel'),
    );
  };

  const group = (g: Group, gs: readonly Group[], s: ViewState, now: number) => {
    const id = `workers-${g.supervisor}`;
    return h('section', { 'data-supervisor': g.supervisor },
      h('div', { class: 'workers-head' },
        h('h3', { id }, h('strong', { class: 'supervisor' }, g.supervisor), h('span', { class: 'muted small' }, ` started ${g.workers.length} ${g.workers.length === 1 ? 'worker' : 'workers'}: ${summary(g)}`)),
        on.canStop() ? stopAll(gs, g.supervisor, `Stop all (${g.live})`) : null,
      ),
      h('table', { class: 'spend-table workers-table', 'aria-labelledby': id },
        h('thead', {}, h('tr', {}, ...['Worker', 'State', 'Launched with', 'Holding', ''].map((c) => h('th', { scope: 'col' }, c)))),
        h('tbody', {}, ...g.workers.map((w) => {
          const live = w.state === 'working' || w.state === 'idle';
          return h('tr', { 'data-worker': w.worker, 'data-state': w.state },
            h('th', { scope: 'row' }, w.worker, h('div', { class: 'muted small' }, ended(w, now))),
            h('td', {}, h('span', { class: `worker-state ${w.state}` }, STATE_TEXT[w.state]), beatLine(w, now)),
            h('td', {}, launchText(w) || null),
            h('td', {}, holdCell(w, s, now, on.open, () => m.close())),
            h('td', { class: 'num' }, live && on.canStop()
              ? h('button', { type: 'button', class: 'button ghost', 'data-stop': w.worker, 'aria-label': `Stop ${w.worker}`, disabled: busy, onclick: () => void run([w.worker], w.worker) }, 'Stop')
              : null),
          );
        })),
      ),
    );
  };

  function draw(force = false) {
    if (!last) return;
    const { rows, items, s } = last;
    const now = on.now();
    const gs = groups(rows, items);
    // A live record that changes nothing shown must not rebuild the dialog and drop the keyboard focus.
    const key = JSON.stringify([gs, confirming, message, busy, on.canStop(), Math.floor(now / 15_000), shownPools(now), poolMessage, asking, s.project]);
    if (!force && key === drawn) return;
    drawn = key;
    status.textContent = message;
    const wasOpen = m.isOpen();
    const focus = (document.activeElement as HTMLElement | null)?.dataset;
    const parts: (Node | null)[] = [
      h('header', { class: 'dialog-head' }, h('h2', {}, 'Workers'), close),
      poolSection(s, now),
      gs.length === 0
        ? h('p', { class: 'muted' }, 'No supervisor has started a worker yet.')
        : h('p', { class: 'workers-total' }, h('strong', {}, String(liveCount(gs))), ` live of ${rows.length} started, under ${gs.length} ${gs.length === 1 ? 'supervisor' : 'supervisors'}`),
      !on.canStop() && gs.some((g) => g.live > 0)
        ? h('p', { class: 'muted small' }, 'Sign in to the tracker to stop a worker. ', h('button', { type: 'button', class: 'button ghost', onclick: () => (m.close(), on.signIn()) }, 'Sign in'))
        : null,
      gs.length > 1 ? stopAll(gs, null, `Stop every live worker (${liveCount(gs)})`) : null,
      ...gs.map((g) => group(g, gs, s, now)),
      status,
      h('p', { class: 'muted small spend-note' }, 'A stop ends the worker at once: its token stops working and the item it holds goes back without costing a try; Releasing is the moment between the stop and that release. A worker that reported it finished shows Finished.'),
    ];
    m.body.replaceChildren(...parts.filter((n): n is Node => n !== null));
    if (!wasOpen) return;
    // Keep the keyboard on the control it was on across a redraw.
    const pool = focus?.poolCount ? `[data-pool-count="${CSS.escape(focus.poolCount)}"]` : focus?.poolStart ? `[data-pool-start="${CSS.escape(focus.poolStart)}"]` : focus?.poolStop ? `[data-pool-stop="${CSS.escape(focus.poolStop)}"]` : '';
    if (pool) {
      m.body.querySelector<HTMLElement>(pool)?.focus();
      return;
    }
    const again = focus?.stop ? `[data-stop="${CSS.escape(focus.stop)}"]` : focus?.stopAll ? `[data-stop-all="${CSS.escape(focus.stopAll)}"],[data-confirm-stop="${CSS.escape(focus.stopAll)}"]` : focus?.confirmStop ? `[data-confirm-stop="${CSS.escape(focus.confirmStop)}"],[data-stop-all="${CSS.escape(focus.confirmStop)}"]` : '';
    if (again) m.body.querySelector<HTMLElement>(again)?.focus();
  }

  return {
    el: m.el,
    isOpen: m.isOpen,
    /** Redraws in place if open, so ages keep up between records. */
    tick() {
      if (m.isOpen()) draw();
    },
    /** Draws the groups, or a loading note when `rows` is null, and opens the dialog; if it is open, a live record redraws it in place. */
    open(rows: readonly WorkerRow[] | null, items: readonly ItemRow[], s: ViewState) {
      if (rows === null) {
        last = null;
        drawn = '';
        m.body.replaceChildren(
          h('header', { class: 'dialog-head' }, h('h2', {}, 'Workers'), close),
          h('p', { class: 'muted', role: 'status' }, 'Still reading the history. Workers appear when it is loaded.'),
        );
        if (!m.isOpen()) {
          m.open();
          close.focus();
        }
        return;
      }
      const wasOpen = m.isOpen();
      if (!wasOpen) message = '';
      last = { rows, items, s };
      draw();
      if (wasOpen) return;
      poolMessage = '';
      m.open();
      close.focus();
      void loadPools();
      watchPools();
    },
  };
}
