// A tiny element builder, so views are short and never build HTML from strings
// (titles come from upstream issues and must not be parsed as markup).

// No `style`: the page's Content-Security-Policy refuses inline style attributes, so set
// `el.style` properties instead.
type Attrs = Record<string, string | boolean | undefined | ((e: Event) => void)> & { style?: never };
type Child = Node | string | null | undefined | false | Child[];

function add(el: Element, c: Child): void {
  if (Array.isArray(c)) for (const x of c) add(el, x);
  else if (c) el.append(c);
}

/** Replaces what `el` holds with `children`, skipping the empty ones. */
export function fill(el: Element, ...children: Child[]): void {
  el.replaceChildren();
  for (const c of children) add(el, c);
}

export function h<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Attrs = {}, ...children: Child[]): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (typeof v === 'function') el.addEventListener(k.slice(2), v);
    else if (v === true) el.setAttribute(k, '');
    else if (typeof v === 'string') el.setAttribute(k, v);
  }
  for (const c of children) add(el, c);
  return el;
}

/** Keyboard chords as `<kbd>` elements. */
export function kbd(parts: string[]): HTMLElement {
  return h('span', { class: 'chord' }, ...parts.map((p) => h('kbd', {}, p)));
}

/** The element in `root` whose `data-focus` is `key`. The key can hold recorded text, so it is escaped. */
export function byFocus(root: ParentNode, key: string): HTMLElement | null {
  return root.querySelector<HTMLElement>(`[data-focus="${CSS.escape(key)}"]`);
}

type SvgChild = Node | string | null | undefined | false;

/** The same builder for SVG elements, which need their own namespace. Still no `style`. */
export function svg<K extends keyof SVGElementTagNameMap>(tag: K, attrs: Attrs = {}, ...children: SvgChild[]): SVGElementTagNameMap[K] {
  const el = document.createElementNS('http://www.w3.org/2000/svg', tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (typeof v === 'function') el.addEventListener(k.slice(2), v);
    else if (v === true) el.setAttribute(k, '');
    else if (typeof v === 'string') el.setAttribute(k, v);
  }
  for (const c of children) if (c) el.append(c);
  return el;
}
