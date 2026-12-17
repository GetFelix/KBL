// The page steps Rust cannot take through the renderer: moving the keyboard, typing into the
// text box, reading a size or the system's theme. One file for every build: the web build
// imports it as a module, because its Content-Security-Policy refuses eval, and desktop and
// phones, which have no such policy, evaluate it (src/dom.rs). Each function takes plain values
// and never builds code from them.

const byId = (id) => document.getElementById(id);

// Runs `act` on the element once it is there and not inside a disabled fieldset, after the
// current draw, looking again every `gap` ms up to `tries` times. Answers whether it ran.
function whenThere(id, act, tries, gap) {
  return new Promise((done) => {
    let n = 0;
    const go = () => {
      const e = byId(id);
      if (e && !e.closest('[disabled]')) {
        act(e);
        done(true);
        return;
      }
      if (++n < tries) {
        setTimeout(go, gap);
        return;
      }
      done(false);
    };
    setTimeout(go, 0);
  });
}

export function focusId(id, still, tries, gap) {
  return whenThere(id, (e) => e.focus({ preventScroll: still }), tries, gap);
}

// Focuses and scrolls into view, opening any fold that holds the element.
export function reveal(id) {
  return whenThere(
    id,
    (e) => {
      for (let p = e; p; p = p.parentElement) if (p.tagName === 'DETAILS') p.open = true;
      e.scrollIntoView({ block: 'nearest' });
      e.focus({ preventScroll: true });
    },
    20,
    40,
  );
}

// A form's control after a change; when it never comes, the form's first control.
export async function focusForm(id) {
  if (!(await focusId(id, false, 20, 40))) {
    document.querySelector('#model-form input, #model-form select, #model-form button')?.focus();
  }
}

// Replaces UTF-16 range start..end of the text box with `text` through the browser's own
// insert, so the box's undo history has it and its input event reaches the draft.
export function typeInto(start, end, text) {
  const b = byId('editor-text');
  if (!b) return;
  b.focus({ preventScroll: true });
  b.setSelectionRange(start, end);
  const ok = text ? document.execCommand('insertText', false, text) : start === end || document.execCommand('delete');
  if (!ok) {
    b.setRangeText(text, start, end, 'end');
    b.dispatchEvent(new Event('input', { bubbles: true }));
  }
}

// Types at the caret of whatever has the keyboard.
export function insertText(text) {
  document.execCommand('insertText', false, text);
}

// Undo or redo in the text box, then the keyboard back on `back`. Answers whether the text changed.
export function editorHistory(cmd, back) {
  const b = byId('editor-text');
  if (!b) return false;
  const before = b.value;
  b.focus({ preventScroll: true });
  document.execCommand(cmd === 'redo' ? 'redo' : 'undo');
  setTimeout(() => byId(back)?.focus(), 0);
  return b.value !== before;
}

// The caret at UTF-16 offset `at`, with line `line` scrolled near the top of the box.
export function goToLine(at, line) {
  const t = byId('editor-text');
  if (!t) return;
  t.focus({ preventScroll: true });
  t.setSelectionRange(at, at);
  const h = parseFloat(getComputedStyle(t).lineHeight) || 20;
  // The box is as tall as its lines and its frame scrolls, so the frame is moved to the line's
  // copy in the backdrop, which sits where the line is drawn, wrapped or not.
  const frame = byId('editor-scroll');
  const row = byId(`editor-line-${line}`);
  if (frame && row) frame.scrollTop = Math.max(0, row.offsetTop - 2 * h);
  else t.scrollTop = Math.max(0, (line - 3) * h);
}

export function selectionStart(id) {
  return byId(id)?.selectionStart ?? 0;
}

// [width, height] of the element's visible box, or null.
export function boxSize(id) {
  const e = byId(id);
  return e ? [e.clientWidth, e.clientHeight] : null;
}

export function scrollBy(id, dx, dy) {
  byId(id)?.scrollBy({ left: dx, top: dy });
}

export function clickId(id) {
  byId(id)?.click();
}

export function clearValue(id) {
  const e = byId(id);
  if (e) e.value = '';
}

export function selectText(id) {
  byId(id)?.select();
}

// Presses the action button `key` of the inbox row for item `item`.
export function pressInboxAct(item, key) {
  for (const row of document.querySelectorAll('.inbox-item')) {
    if (row.dataset.id !== item) continue;
    for (const b of row.querySelectorAll('.inbox-act [data-key]')) {
      if (b.dataset.key === key) {
        b.click();
        return;
      }
    }
  }
}

// Opens the list's filters where they fold away, then the keyboard on the first one.
export function openFilters() {
  setTimeout(() => {
    const t = document.querySelector('.filter-toggle');
    if (t && t.getAttribute('aria-expanded') !== 'true' && t.checkVisibility()) t.click();
    setTimeout(() => document.querySelector('.filters select[data-facet]')?.focus(), 0);
  }, 0);
}

// The story offset of the decision that holds the keyboard, or null.
export function focusedDecisionAt() {
  const a = document.activeElement?.closest('.decision')?.dataset.at;
  return a === undefined ? null : Number(a);
}

export function copyText(text) {
  navigator.clipboard?.writeText(text);
}

export function prefersLight() {
  return window.matchMedia('(prefers-color-scheme: light)').matches;
}

export function setTheme(key) {
  document.documentElement.dataset.theme = key === 'light' ? 'light' : 'dark';
}

export function setAccent(key) {
  document.documentElement.dataset.accent = key === 'orange' ? 'orange' : 'violet';
}

export function setDensity(compact) {
  if (compact) document.documentElement.dataset.density = 'compact';
  else delete document.documentElement.dataset.density;
}

// Opens a <details> fold, so what is inside can take the focus.
export function openFold(id) {
  const d = document.getElementById(id);
  if (d instanceof HTMLDetailsElement) d.open = true;
}

// Moves the focus along the elements `selector` matches: `step` from the one holding it, or
// to the first or last with `edge`. With none focused, down goes to the first and up the last.
export function focusStep(selector, step, edge) {
  const stops = Array.from(document.querySelectorAll(selector));
  if (!stops.length) return;
  const at = stops.findIndex((x) => x === document.activeElement || x.contains(document.activeElement));
  const next =
    edge === 'first' ? 0
    : edge === 'last' ? stops.length - 1
    : at < 0 ? (step > 0 ? 0 : stops.length - 1)
    : Math.max(0, Math.min(stops.length - 1, at + step));
  stops[next].focus();
  stops[next].scrollIntoView({ block: 'nearest' });
}

export function setTitle(title) {
  document.title = title;
}
